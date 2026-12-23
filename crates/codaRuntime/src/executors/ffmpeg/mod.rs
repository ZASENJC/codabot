//! `FfmpegBridge` 的原生实现：probe、链式配置、能力查询、截图、拼接与保存。
mod argv;
mod chain;
pub(super) mod queries;

use super::{
    Caller, Root, RootResolver, failure, forbidden, internal, invalid, normalize, process,
    reservedOnWindows,
};
use chain::{Chain, Paths};
pub(crate) use chain::mapFilterInputs;
use coda_contracts::{
    FileRoot, HostFailure, HostFfmpegInput, HostFfmpegInputOperation, ScopedPath,
};
use coda_core::{
    lease::Leases,
    storage::{
        StorageError,
        queue::{LockKind, PathKey, WriteGuard, WriteQueue},
    },
};
use coda_host::{
    BoxFuture, FfmpegBridge, FfmpegContext, defaultFfmpegProbeTimeout, maxPendingFfmpegCalls,
    validateProbeArgs,
};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock},
    time::{Duration, SystemTime},
};
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct FfmpegPrograms {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

/// 宿主按设置里的下载版或系统版给出可用程序；不可用时返回 `None`。
pub trait ProgramProvider: Send + Sync {
    fn programs(&self) -> Option<FfmpegPrograms>;
}

pub struct NativeFfmpegBridge {
    roots: Arc<dyn RootResolver>,
    programs: Arc<dyn ProgramProvider>,
    slots: Semaphore,
}

pub(crate) fn missingFfmpeg() -> HostFailure {
    failure(
        424,
        "FFMPEG_REQUIRED",
        "当前操作需要 FFmpeg，请在插件管理下载安装或配置可用版本后重试。",
    )
}

/// 单次调用只允许一个授权根。
struct Scope {
    root: Root,
    roots: Arc<dyn RootResolver>,
    leaseClient: Option<String>,
    inputs: HashMap<String, String>,
    outputs: HashSet<String>,
}

fn checkWriteLease(root: &Root, client: Option<&str>) -> Result<(), HostFailure> {
    Leases::assertWrite(root.path(), client).map_err(|error| match error {
        StorageError::Lost => failure(409, "leaseLost", "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目"),
        _ => failure(503, "SERVICE_UNAVAILABLE", "工作区占用校验失败"),
    })
}

impl Scope {
    fn absolute(&self, relative: &str) -> Result<String, HostFailure> {
        let (path, _) = self.root.walk(relative)?;
        path.into_os_string()
            .into_string()
            .map_err(|_| invalid("路径不是有效的 UTF-8"))
    }

    fn directory(&self, relative: &str) -> Result<PathBuf, HostFailure> {
        match self.root.walk(relative)? {
            (path, Some(meta)) if meta.is_dir() => Ok(path),
            _ => Err(invalid("目录目标不是有效目录")),
        }
    }

    fn declared(&self, relative: &str) -> Result<(), HostFailure> {
        match self.outputs.contains(relative) {
            true => Ok(()),
            false => Err(invalid("输出路径必须在已授权的 outputs 中")),
        }
    }
}

impl Paths for Scope {
    fn input(&self, raw: &str) -> Result<String, HostFailure> {
        self.inputs
            .get(&normalize(raw, false)?)
            .cloned()
            .ok_or_else(|| invalid("输入路径必须在已授权的 inputs 中"))
    }

    fn output(&self, raw: &str) -> Result<String, HostFailure> {
        let relative = normalize(raw, false)?;
        self.declared(&relative)?;
        self.absolute(&relative)
    }

    fn outputDir(&self, raw: &str) -> Result<PathBuf, HostFailure> {
        let relative = normalize(raw, true)?;
        self.declared(&relative)?;
        let (folder, found) = self.root.walk(&relative)?;
        if found.as_ref().is_some_and(|meta| !meta.is_dir()) {
            return Err(invalid("截图输出目录不是目录"));
        }
        if found.is_none() {
            self.roots.checkWritable(&folder)?;
        }
        checkWriteLease(&self.root, self.leaseClient.as_deref())?;
        Ok(folder)
    }

    fn filterFile(&self, raw: &str) -> Result<String, HostFailure> {
        let relative = normalize(raw, false)?;
        match self.inputs.contains_key(&relative) && !relative.contains('%') {
            true => Ok(relative),
            false => Err(invalid("滤镜引用的文件必须在已授权的 inputs 中")),
        }
    }
}

/// 失败或取消时删掉本次新建的输出；原有文件不动。
#[derive(Default)]
struct Cleanup {
    files: Vec<PathBuf>,
    sequences: Vec<(PathBuf, regex::Regex)>,
    existing: HashMap<PathBuf, (u64, Option<SystemTime>)>,
    armed: bool,
}

fn entries(directory: &Path) -> impl Iterator<Item = String> {
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
}

impl Cleanup {
    fn watch(&mut self, target: &Path) -> Result<(), HostFailure> {
        let name = target.file_name().map(|n| n.to_string_lossy().into_owned());
        match (target.parent(), name) {
            (Some(parent), Some(name)) if name.contains('%') => {
                let matcher = argv::sequenceMatcher(&name)?;
                for entry in entries(parent).filter(|e| matcher.is_match(e)) {
                    let path = parent.join(entry);
                    let meta = path.symlink_metadata().map_err(|_| invalid("无法检查已有序列文件"))?;
                    self.existing.insert(path, (meta.len(), meta.modified().ok()));
                }
                self.sequences.push((parent.to_owned(), matcher));
            }
            _ => {
                if target.symlink_metadata().is_err() {
                    self.files.push(target.to_owned());
                }
            }
        }
        Ok(())
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for file in &self.files {
            let _ = std::fs::remove_file(file);
        }
        for (directory, matcher) in &self.sequences {
            for name in entries(directory) {
                if matcher.is_match(&name) && !self.existing.contains_key(&directory.join(&name)) {
                    let _ = std::fs::remove_file(directory.join(name));
                }
            }
        }
    }
}

/// 本次要占用的具体文件。序列输出占用现有匹配项与模式名本身（哨兵键），不占用目录：
/// 目录是原生回合会话文件的祖先，占用它会与整轮持有的会话锁互斥，也会挡住其他写入。
// ACT: 序列新生成的文件不单独占用；需要时按预期帧数预先列出文件名。
fn lockTargets(outputs: &[String]) -> Result<Vec<PathBuf>, HostFailure> {
    let mut targets = Vec::new();
    for output in outputs {
        let path = PathBuf::from(output);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if let (Some(parent), Some(name)) = (path.parent(), name)
            && name.contains('%')
        {
            let matcher = argv::sequenceMatcher(&name)?;
            targets.extend(
                entries(parent)
                    .filter(|entry| matcher.is_match(entry))
                    .map(|entry| parent.join(entry)),
            );
        }
        targets.push(path);
    }
    if targets.iter().any(|target| target.is_dir()) {
        return Err(invalid("输出目标不能是目录"));
    }
    Ok(targets)
}

async fn lock(paths: Vec<PathBuf>) -> Result<WriteGuard, HostFailure> {
    tokio::task::spawn_blocking(move || {
        let keys = paths
            .iter()
            .map(|path| PathKey::resolve(path))
            .collect::<Result<Vec<_>, _>>()?;
        WriteQueue::global().acquireLocal(
            &keys,
            LockKind::Write,
            false,
            None,
            Some(Duration::from_secs(30)),
        )
    })
    .await
    .map_err(|_| internal("写入排队任务失败"))?
    .map_err(|_| failure(409, "FILE_BUSY", "文件正在使用，请稍后重试"))
}

fn stringArray(value: Option<&Value>) -> Result<Vec<String>, HostFailure> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| invalid("FFprobe 选项必须是字符串数组")),
        Some(_) => Err(invalid("FFprobe 选项必须是字符串数组")),
    }
}

/// `timemarks` 接受秒数、`hh:mm:ss` 与百分比（需要总时长）。
fn timemark(value: &Value, duration: Option<f64>) -> Result<f64, HostFailure> {
    let bad = || invalid("无效的截图时间点");
    if let Some(seconds) = value.as_f64() {
        return Ok(seconds);
    }
    let raw = value.as_str().ok_or_else(bad)?;
    if let Some(percent) = raw.strip_suffix('%') {
        let percent: f64 = percent.parse().map_err(|_| bad())?;
        return Ok(
            duration.ok_or_else(|| invalid("无法获取时长，请指定固定时间点"))? * percent / 100.0,
        );
    }
    raw.split(':')
        .try_fold(0.0, |total, part| {
            part.parse::<f64>().map(|part| total * 60.0 + part)
        })
        .map_err(|_| bad())
}

fn largestVideo(metadata: &Value) -> Option<&Value> {
    metadata["streams"]
        .as_array()?
        .iter()
        .filter(|stream| stream["codec_type"] == "video")
        .max_by_key(|stream| {
            stream["width"].as_u64().unwrap_or(0) * stream["height"].as_u64().unwrap_or(0)
        })
}

const maxScreenshots: usize = 256;

/// fluent 的截图配方。返回生成的文件名。
async fn screenshots(
    chain: &mut Chain,
    paths: &dyn Paths,
    args: &[Value],
    ffprobe: &Path,
    timeout: Duration,
) -> Result<Vec<String>, HostFailure> {
    let config = match args.first() {
        Some(Value::Object(config)) => config.clone(),
        Some(value @ Value::Number(_)) => Map::from_iter([("count".to_owned(), value.clone())]),
        _ => Map::from_iter([("count".to_owned(), json!(1))]),
    };
    let rawFolder = config
        .get("folder")
        .and_then(Value::as_str)
        .or_else(|| args.get(1).and_then(Value::as_str))
        .unwrap_or("");
    let source = chain
        .inputs
        .last()
        .map(|input| input.source.clone())
        .ok_or_else(|| invalid("尚未指定输入"))?;
    let marks: Vec<Value> = match config.get("timestamps").or_else(|| config.get("timemarks")) {
        Some(Value::Array(marks)) => marks.clone(),
        Some(_) => return Err(invalid("timemarks 必须是数组")),
        None => {
            let count = config.get("count").and_then(Value::as_u64).unwrap_or(0);
            if count == 0 || count > maxScreenshots as u64 {
                return Err(invalid("请指定截图数量或时间点"));
            }
            let interval = 100.0 / (1.0 + count as f64);
            (1..=count)
                .map(|index| json!(format!("{}%", interval * index as f64)))
                .collect()
        }
    };
    if marks.is_empty() || marks.len() > maxScreenshots {
        return Err(invalid("截图数量超出范围"));
    }
    let size = config.get("size").and_then(Value::as_str);
    let mut pattern = config
        .get("filename")
        .and_then(Value::as_str)
        .unwrap_or("tn.png")
        .to_owned();
    if !pattern.contains('.') {
        pattern.push_str(".png");
    }
    let needsDuration = marks
        .iter()
        .any(|mark| mark.as_str().is_some_and(|mark| mark.ends_with('%')));
    let needsSize = ["%w", "%h", "%r"]
        .iter()
        .any(|token| pattern.contains(token));
    let metadata = match needsDuration || needsSize {
        true => Some(queries::probe(ffprobe, &[], Path::new(&source), None, timeout).await?),
        false => None,
    };
    let video = metadata.as_ref().and_then(largestVideo);
    let duration = video
        .and_then(|stream| stream["duration"].as_str())
        .or_else(|| metadata.as_ref()?["format"]["duration"].as_str())
        .and_then(|value| value.parse::<f64>().ok());
    let mut seconds = marks
        .iter()
        .map(|mark| timemark(mark, duration))
        .collect::<Result<Vec<_>, _>>()?;
    seconds.sort_by(f64::total_cmp);
    if seconds.len() > 1 && !pattern.contains("%s") && !pattern.contains("%i") {
        let (stem, ext) = pattern.rsplit_once('.').unwrap_or((&pattern, "png"));
        pattern = format!("{stem}_%i.{ext}");
    }
    let sourcePath = Path::new(&source);
    let text = |name: Option<&std::ffi::OsStr>| {
        name.map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    pattern = pattern
        .replace("%f", &text(sourcePath.file_name()))
        .replace("%b", &text(sourcePath.file_stem()));
    if needsSize {
        let fixed = size
            .and_then(|size| size.split_once('x'))
            .and_then(|(w, h)| Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?)));
        let (width, height) = match fixed {
            Some(fixed) => fixed,
            None => {
                let video = video.ok_or_else(|| invalid("输入没有视频流"))?;
                let w = video["width"].as_f64().unwrap_or(0.0);
                let h = video["height"].as_f64().unwrap_or(0.0);
                let scaled = match size {
                    Some(size) if size.ends_with("x?") => size
                        .trim_end_matches("x?")
                        .parse()
                        .ok()
                        .map(|n: f64| (n, h * n / w)),
                    Some(size) if size.starts_with("?x") => size
                        .trim_start_matches("?x")
                        .parse()
                        .ok()
                        .map(|n: f64| (w * n / h, n)),
                    Some(size) => size
                        .strip_suffix('%')
                        .and_then(|n| n.parse::<f64>().ok())
                        .map(|n| (w * n / 100.0, h * n / 100.0)),
                    None => None,
                };
                let (w, h) = scaled.unwrap_or((w, h));
                ((w / 2.0).round() * 2.0, (h / 2.0).round() * 2.0)
            }
        };
        pattern = pattern
            .replace("%r", "%wx%h")
            .replace("%w", &(width as i64).to_string())
            .replace("%h", &(height as i64).to_string());
    }
    let mut names = Vec::with_capacity(seconds.len());
    for (index, second) in seconds.iter().enumerate() {
        let mut name = pattern.replace("%s", &second.to_string());
        for width in (0..=6).rev() {
            let token = format!("%{}i", "0".repeat(width));
            name = name.replace(&token, &format!("{:0>1$}", index + 1, width + 1));
        }
        if name.contains(['/', '\\', ':', '%'])
            || name.contains("..")
            || (cfg!(windows) && reservedOnWindows(&name))
        {
            return Err(invalid("截图 filename 必须是安全纯文件名"));
        }
        names.push(name);
    }
    // 探测媒体可能耗时，在实际建目录前再解析目录并校验写租约。
    let folder = paths.outputDir(rawFolder)?;
    if !folder.exists() {
        std::fs::create_dir(&folder).map_err(|_| invalid("无法创建截图目录"))?;
    }

    let mut split = json!({"filter": "split", "options": seconds.len()});
    let mut filters = Vec::new();
    if let Some(size) = size {
        filters = chain.takeSizeFilters(size.to_owned())?;
        for (index, filter) in filters.iter_mut().enumerate() {
            if index > 0 {
                filter["inputs"] = json!(format!("size{}", index - 1));
            }
            filter["outputs"] = json!(format!("size{index}"));
        }
        split["inputs"] = json!(format!("size{}", filters.len().saturating_sub(1)));
    }
    let streams: Vec<String> = (0..seconds.len()).map(|i| format!("screen{i}")).collect();
    split["outputs"] = json!(streams);
    filters.push(split);
    for (index, (name, stream)) in names.iter().zip(&streams).enumerate() {
        if index == 0 {
            chain.seekInput(&seconds[0].to_string())?;
        }
        let target = folder.join(name).to_string_lossy().into_owned();
        chain.addOutput(target);
        chain.frames("1");
        chain.map(stream);
        if index > 0 {
            chain.seekOutput(&(seconds[index] - seconds[0]).to_string());
        }
    }
    chain.complexFilter(&filters, None)?;
    Ok(names)
}

impl NativeFfmpegBridge {
    pub fn new(roots: Arc<dyn RootResolver>, programs: Arc<dyn ProgramProvider>) -> Self {
        Self {
            roots,
            programs,
            slots: Semaphore::new(maxPendingFfmpegCalls),
        }
    }

    fn root(&self, context: &FfmpegContext, root: FileRoot) -> Result<Root, HostFailure> {
        let caller = Caller {
            instanceId: &context.instanceId,
            pluginId: &context.pluginId,
            callId: &context.callId,
            workspaceId: context.workspaceId.as_deref(),
        };
        let directory = self
            .roots
            .root(&caller, root)
            .ok_or_else(|| forbidden("未授权访问该文件系统根目录"))?;
        Root::open(&directory)
    }

    async fn probe(
        &self,
        context: &FfmpegContext,
        input: &HostFfmpegInput,
        timeout: Duration,
    ) -> Result<Value, HostFailure> {
        let [source]: &[ScopedPath; 1] = input
            .inputs
            .as_slice()
            .try_into()
            .map_err(|_| invalid("FFprobe 仅接受单个输入"))?;
        if !input.outputs.is_empty() {
            return Err(invalid("FFprobe 不允许输出"));
        }
        let options = stringArray(input.options.get("probeArgs").map(|value| &value.0))?;
        validateProbeArgs(&options)?;
        let root = self.root(context, source.root)?;
        let relative = normalize(source.relative.as_str(), false)?;
        if relative.contains('%') {
            return Err(invalid("FFprobe 不接受文件序列"));
        }
        let (path, _) = root.file(&relative)?;
        argv::checkInput(&root, &path.to_string_lossy())?;
        let programs = self.programs.programs().ok_or_else(missingFfmpeg)?;
        queries::probe(
            &programs.ffprobe,
            &options,
            &path,
            Some(root.path()),
            timeout,
        )
        .await
    }

    fn scope(
        &self,
        context: &FfmpegContext,
        input: &HostFfmpegInput,
    ) -> Result<Scope, HostFailure> {
        let mut roots = input.inputs.iter().chain(&input.outputs).map(|p| p.root);
        let kind = roots.next().unwrap_or(FileRoot::Workspace);
        if roots.any(|other| other != kind) {
            return Err(invalid("输入与输出不能混用不同的文件根"));
        }
        let mut scope = Scope {
            root: self.root(context, kind)?,
            roots: self.roots.clone(),
            leaseClient: if kind == FileRoot::Workspace { context.leaseClient.clone() } else { None },
            inputs: HashMap::new(),
            outputs: HashSet::new(),
        };
        for item in &input.inputs {
            let relative = normalize(item.relative.as_str(), false)?;
            if relative.contains('%') {
                argv::sequenceMatcher(relative.rsplit('/').next().unwrap_or_default())?;
            } else {
                scope.root.file(&relative)?;
            }
            let absolute = scope.absolute(&relative)?;
            argv::checkInput(&scope.root, &absolute)?;
            scope.inputs.insert(relative, absolute);
        }
        for item in &input.outputs {
            scope
                .outputs
                .insert(normalize(item.relative.as_str(), true)?);
        }
        Ok(scope)
    }

    fn outputInfo(root: &Root, output: &str, cleanup: &Cleanup) -> Result<Value, HostFailure> {
        let path = root.relative(Path::new(output))?;
        let missing = || failure(500, "FFMPEG_OUTPUT_MISSING", format!("FFmpeg 未在工作区生成可用文件：{path}，请检查输出路径、格式和时长"));
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", &path));
        if !name.contains('%') {
            let (_, meta) = root.file(&path).map_err(|_| missing())?;
            if meta.len() == 0 {
                return Err(missing());
            }
            return Ok(json!({ "path": path, "bytes": meta.len() }));
        }
        // 序列可能有大量分片，只返回模式和汇总，避免把每个文件名送进模型上下文。
        let matcher = argv::sequenceMatcher(name)?;
        let (directory, _) = root.walk(parent)?;
        let mut count = 0usize;
        let mut bytes = 0u64;
        for entry in entries(&directory).filter(|entry| matcher.is_match(entry)) {
            let relative = root.relative(&directory.join(entry))?;
            let (file, meta) = root.file(&relative)?;
            if cleanup.existing.get(&file) == Some(&(meta.len(), meta.modified().ok())) {
                continue;
            }
            count += 1;
            bytes = bytes.saturating_add(meta.len());
        }
        if bytes == 0 {
            return Err(missing());
        }
        Ok(json!({ "path": path, "count": count, "bytes": bytes }))
    }

    async fn execute(
        &self,
        context: &FfmpegContext,
        input: &HostFfmpegInput,
    ) -> Result<Value, HostFailure> {
        let options = |key: &str| input.options.get(key).map(|value| &value.0);
        let steps = options("steps")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("FFmpeg run 必须提供 steps 数组"))?
            .iter()
            .map(chain::step)
            .collect::<Result<Vec<_>, _>>()?;
        let (method, args) = match options("operation") {
            Some(operation) => chain::step(operation)?,
            None => ("run".to_owned(), Vec::new()),
        };
        if method.starts_with("available") || method.starts_with("getAvailable") {
            let programs = self.programs.programs().ok_or_else(missingFfmpeg)?;
            return queries::capabilities(&programs.ffmpeg, &method, defaultFfmpegProbeTimeout)
                .await;
        }

        let scope = self.scope(context, input)?;
        let programs = self.programs.programs().ok_or_else(missingFfmpeg)?;
        let mut runTimeout = None;
        let mut source = None;
        let mut cwd = scope.root.path().to_owned();
        if let Some(settings) = options("ffmpegOptions").and_then(Value::as_object) {
            if let Some(value) = settings.get("source").and_then(Value::as_str) {
                source = Some(scope.input(value)?);
            }
            if let Some(value) = settings.get("cwd").and_then(Value::as_str) {
                cwd = scope.directory(&normalize(value, true)?)?;
            }
            runTimeout = explicitTimeout(settings.get("timeout").and_then(Value::as_f64));
        }
        let mut chain = Chain::new(source);
        for (method, args) in &steps {
            chain.apply(method, args, &scope)?;
        }

        if method == "ffprobe" {
            let (index, flags) = match args.first() {
                Some(Value::Number(index)) => (index.as_u64(), args.get(1)),
                Some(Value::Object(config)) => (
                    config.get("index").and_then(Value::as_u64),
                    config.get("options"),
                ),
                other => (None, other),
            };
            let flags = stringArray(flags)?;
            validateProbeArgs(&flags)?;
            let item = match index {
                Some(index) => chain.inputs.get(index as usize),
                None => chain.inputs.last(),
            }
            .ok_or_else(|| invalid("FFprobe 必须指定单个输入"))?;
            if item.source.contains('%') {
                return Err(invalid("FFprobe 不接受文件序列"));
            }
            return queries::probe(
                &programs.ffprobe,
                &flags,
                Path::new(&item.source),
                Some(&cwd),
                defaultFfmpegProbeTimeout,
            )
            .await;
        }

        let mut filenames = None;
        match method.as_str() {
            "run" => {}
            "save" | "saveToFile" => {
                let raw = args.first().and_then(Value::as_str).unwrap_or_default();
                chain.addOutput(scope.output(raw)?);
            }
            "mergeToFile" | "concat" | "concatenate" => {
                let raw = args.first().and_then(Value::as_str).unwrap_or_default();
                let target = scope.output(raw)?;
                let first = chain
                    .inputs
                    .first()
                    .ok_or_else(|| invalid("尚未指定输入"))?;
                let metadata = queries::probe(
                    &programs.ffprobe,
                    &[],
                    Path::new(&first.source),
                    Some(&cwd),
                    defaultFfmpegProbeTimeout,
                )
                .await?;
                let has = |kind: &str| {
                    u8::from(metadata["streams"].as_array().is_some_and(|streams| {
                        streams.iter().any(|stream| stream["codec_type"] == kind)
                    }))
                };
                let spec = json!({"filter": "concat", "options": {
                    "n": chain.inputs.len(), "v": has("video"), "a": has("audio")}});
                chain.addOutput(target);
                chain.complexFilter(&[spec], None)?;
            }
            "takeScreenshots" | "thumbnail" | "thumbnails" | "screenshot" | "screenshots" => {
                filenames = Some(
                    screenshots(
                        &mut chain,
                        &scope,
                        &args,
                        &programs.ffprobe,
                        defaultFfmpegProbeTimeout,
                    )
                    .await?,
                );
            }
            _ => return Err(invalid("不支持的 FFmpeg 执行方法")),
        }

        let inputs: Vec<String> = chain.inputs.iter().map(|i| i.source.clone()).collect();
        let outputs: Vec<String> = chain
            .outputs
            .iter()
            .filter_map(|output| output.target.clone())
            .collect();
        if outputs.is_empty() {
            return Err(invalid("FFmpeg 没有指定输出"));
        }
        let (arguments, fileOutputs) = argv::validate(&chain.arguments()?, &inputs, &outputs, &scope.root, &cwd)?;
        // 复核通过（含符号链接）后校验受保护清单并占用。声明顺序决定释放顺序：先清理半成品，再放开占用。
        let targets = lockTargets(&outputs)?;
        for target in &targets {
            self.roots.checkWritable(target)?;
        }
        let _guard = lock(targets).await?;
        let mut cleanup = Cleanup::default();
        for output in &outputs {
            cleanup.watch(Path::new(output))?;
        }
        checkWriteLease(&scope.root, scope.leaseClient.as_deref())?;
        cleanup.armed = true;

        let mut command = Command::new(&programs.ffmpeg);
        command.args(&arguments).current_dir(&cwd);
        let output = process::run(command, 64 * 1024, runTimeout).await?;
        if !output.status.success() {
            return Err(failure(
                500,
                "FFMPEG_ERROR",
                format!(
                    "FFmpeg 执行失败：{}",
                    queries::extractError(&output.stderrTail)
                ),
            ));
        }
        let verified = fileOutputs.iter()
            .map(|path| Self::outputInfo(&scope.root, path, &cleanup))
            .collect::<Result<Vec<_>, _>>()?;
        cleanup.armed = false;
        let mut result = Map::new();
        result.insert("ok".into(), json!(true));
        result.insert("outputs".into(), Value::Array(verified));
        if let Some(names) = filenames {
            result.insert("filenames".into(), json!(names));
        }
        if let Some(data) = queries::codecData(&output.stderrHead) {
            result.insert("codecData".into(), data);
        }
        Ok(Value::Object(result))
    }
}

impl FfmpegBridge for NativeFfmpegBridge {
    fn call<'a>(
        &'a self,
        context: &'a FfmpegContext,
        input: HostFfmpegInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async move {
            if context.restricted {
                return Err(forbidden("当前宿主回合未开放 FFmpeg 能力"));
            }
            let _slot = self
                .slots
                .try_acquire()
                .map_err(|_| failure(429, "BUSY", "FFmpeg 并发调用过多"))?;
            match input.operation {
                HostFfmpegInputOperation::Probe => {
                    tokio::time::timeout(
                        defaultFfmpegProbeTimeout,
                        self.probe(context, &input, defaultFfmpegProbeTimeout),
                    )
                    .await
                    .map_err(|_| failure(504, "TIMEOUT", "FFmpeg 调用超时"))?
                }
                // 与旧 fluent-ffmpeg 一致：运行类任务未传 timeout 或为 0 时不设外层期限，
                // 仅保留显式 timeout、取消与丢弃回收；查询类子调用仍沿用 30 秒短期限。
                HostFfmpegInputOperation::Run => self.execute(context, &input).await,
            }
        })
    }
}

/// HTTP `POST /api/ffmpeg/execute` 的流式执行请求，复用本执行器的链式还原、参数校验与进程原语。
pub(crate) struct ExecuteRequest {
    pub workspaceRoot: PathBuf,
    pub source: Option<String>,
    pub cwd: Option<String>,
    pub stdoutLines: Option<usize>,
    pub timeout: Option<f64>,
    pub calls: Vec<(String, Vec<Value>)>,
    pub operation: (String, Vec<Value>),
    pub lease: Option<String>,
}

/// 与 `packages/ffmpeg/src/browserTypes.ts` 一致的 SSE 事件帧。
#[derive(Clone, Debug, Serialize)]
pub(crate) struct RemoteEvent {
    pub event: &'static str,
    pub args: Vec<Value>,
}

/// 与 fluent-ffmpeg 一致：未传或 0 表示不限时，显式正值按原值执行、不封顶。
fn explicitTimeout(seconds: Option<f64>) -> Option<Duration> {
    seconds
        .filter(|&s| s.is_finite() && s > 0.0)
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
}

fn hasProtocolPrefix(raw: &str) -> bool {
    static proto: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*:").expect("static pattern"));
    static winDrive: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[a-z]:[\\/]").expect("static pattern"));
    proto.is_match(raw) && !winDrive.is_match(raw)
}

fn lexicalResolve(root: &Path, raw: &str) -> PathBuf {
    let candidate = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        root.join(raw)
    };
    let mut out = PathBuf::new();
    for component in candidate.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn isWithinRoot(root: &Path, target: &Path) -> bool {
    coda_core::path::isSameOrWithinPath(root, target)
}

struct WorkspacePaths {
    root: Root,
}

impl WorkspacePaths {
    fn resolve(&self, raw: &str, folder: bool) -> Result<PathBuf, HostFailure> {
        if raw.is_empty() && folder {
            return Ok(self.root.path().to_owned());
        }
        if raw.is_empty()
            || raw.chars().any(|c| (c as u32) < 0x20)
            || hasProtocolPrefix(raw)
        {
            return Err(invalid("FFmpeg 文件路径无效，不能使用协议或设备路径"));
        }
        let target = lexicalResolve(self.root.path(), raw);
        if cfg!(windows) {
            for component in target.components() {
                if let Component::Normal(part) = component {
                    let segment = part.to_string_lossy();
                    if segment.contains(':') || reservedOnWindows(&segment) {
                        return Err(invalid("FFmpeg 文件路径无效"));
                    }
                }
            }
        }
        let mut parent = target.clone();
        let actual = loop {
            match coda_core::path::canonicalizePath(&parent) {
                Ok(realParent) => {
                    let rest = target
                        .strip_prefix(&parent)
                        .unwrap_or_else(|_| Path::new(""));
                    break realParent.join(rest);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if std::fs::symlink_metadata(&parent)
                        .is_ok_and(|meta| coda_core::path::isSymlinkMeta(&meta))
                    {
                        return Err(invalid("FFmpeg 不能操作悬空符号链接"));
                    }
                    let Some(ancestor) = parent.parent().map(Path::to_path_buf) else {
                        return Err(forbidden("FFmpeg 只能操作当前工作区内的文件"));
                    };
                    if ancestor == parent {
                        return Err(forbidden("FFmpeg 只能操作当前工作区内的文件"));
                    }
                    parent = ancestor;
                }
                Err(_) => return Err(forbidden("无法访问目标路径")),
            }
        };
        if !isWithinRoot(self.root.path(), &actual) {
            return Err(forbidden("FFmpeg 只能操作当前工作区内的文件"));
        }
        if !folder && actual == self.root.path() {
            return Err(invalid("FFmpeg 文件路径不能是工作区根目录"));
        }
        let relative = self.root.relative(&actual)?;
        let (walked, _) = self.root.walk(&relative)?;
        Ok(walked)
    }

    fn resolveString(&self, raw: &str, folder: bool) -> Result<String, HostFailure> {
        self.resolve(raw, folder)?
            .into_os_string()
            .into_string()
            .map_err(|_| invalid("路径不是有效的 UTF-8"))
    }
}

impl Paths for WorkspacePaths {
    fn input(&self, raw: &str) -> Result<String, HostFailure> {
        let resolved = self.resolveString(raw, false)?;
        argv::checkInput(&self.root, &resolved)?;
        Ok(resolved)
    }

    fn output(&self, raw: &str) -> Result<String, HostFailure> {
        self.resolveString(raw, false)
    }

    fn outputDir(&self, raw: &str) -> Result<PathBuf, HostFailure> {
        let folder = self.resolve(raw, true)?;
        if let Ok(meta) = std::fs::symlink_metadata(&folder)
            && !meta.is_dir()
        {
            return Err(invalid("截图输出目录不是目录"));
        }
        Ok(folder)
    }

    fn filterFile(&self, raw: &str) -> Result<String, HostFailure> {
        let resolved = self.resolve(raw, false)?;
        let relative = self.root.relative(&resolved)?;
        if relative.contains('%') {
            return Err(invalid("滤镜引用的文件不能是序列路径"));
        }
        self.root.file(&relative)?;
        Ok(relative)
    }
}

fn serializeHostFailure(error: &HostFailure) -> Value {
    let mut obj = Map::new();
    obj.insert("name".into(), json!("Error"));
    obj.insert("message".into(), json!(error.message));
    obj.insert("code".into(), json!(error.code.as_str()));
    Value::Object(obj)
}

fn parseTimemarkSecs(raw: &str) -> Option<f64> {
    let mut parts = raw.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !h.is_finite() || !m.is_finite() || !s.is_finite() {
        return None;
    }
    Some(h * 3600.0 + m * 60.0 + s)
}

fn parseProgressLine(line: &str, totalDuration: Option<f64>) -> Option<Value> {
    static timeRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"time=\s*([0-9]+:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?)").expect("static"));
    static frameRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"frame=\s*(\d+)").expect("static"));
    static fpsRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"fps=\s*([0-9]+(?:\.[0-9]+)?)").expect("static"));
    static bitrateRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"bitrate=\s*([0-9]+(?:\.[0-9]+)?)kbits/s").expect("static"));
    static sizeRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"L?size=\s*(\d+)\s*(kB|KiB|B)").expect("static"));

    let timemark = timeRe.captures(line)?.get(1)?.as_str();
    let frames = frameRe
        .captures(line)
        .and_then(|c| c[1].parse::<u64>().ok())
        .unwrap_or(0);
    let currentFps = fpsRe
        .captures(line)
        .and_then(|c| c[1].parse::<f64>().ok())
        .unwrap_or(0.0);
    let currentKbps = bitrateRe
        .captures(line)
        .and_then(|c| c[1].parse::<f64>().ok())
        .unwrap_or(0.0);
    let targetSize = sizeRe
        .captures(line)
        .and_then(|c| {
            let value = c[1].parse::<u64>().ok()?;
            Some(if &c[2] == "B" { value / 1024 } else { value })
        })
        .unwrap_or(0);
    let mut progress = Map::new();
    progress.insert("frames".into(), json!(frames));
    progress.insert("currentFps".into(), json!(currentFps));
    progress.insert("currentKbps".into(), json!(currentKbps));
    progress.insert("targetSize".into(), json!(targetSize));
    progress.insert("timemark".into(), json!(timemark));
    if let (Some(total), Some(current)) = (totalDuration, parseTimemarkSecs(timemark))
        && total > 0.0
    {
        progress.insert("percent".into(), json!((current / total) * 100.0));
    }
    Some(Value::Object(progress))
}

#[derive(Default)]
struct CodecTracker {
    lines: String,
    seenInput: bool,
    emitted: bool,
    durationSecs: Option<f64>,
}

impl CodecTracker {
    fn feed(&mut self, line: &str) -> Option<Value> {
        if self.emitted {
            return None;
        }
        if line.starts_with("Input #") {
            if self.seenInput {
                return self.finish();
            }
            self.seenInput = true;
            self.lines.push_str(line);
            self.lines.push('\n');
            return None;
        }
        if !self.seenInput {
            return None;
        }
        if line.starts_with("Output #") || line.contains("Stream mapping:") {
            return self.finish();
        }
        self.lines.push_str(line);
        self.lines.push('\n');
        None
    }

    fn finish(&mut self) -> Option<Value> {
        if self.emitted || !self.seenInput {
            return None;
        }
        self.emitted = true;
        let mut data = queries::codecData(&self.lines)?;
        if let Some(obj) = data.as_object_mut() {
            if let Some(dur) = obj.get("duration").and_then(Value::as_str) {
                self.durationSecs = parseTimemarkSecs(dur.trim());
            }
            obj.entry("duration").or_insert_with(|| json!(""));
            obj.entry("audio").or_insert_with(|| json!(""));
            obj.entry("audio_details").or_insert_with(|| json!([]));
            obj.entry("video").or_insert_with(|| json!(""));
            obj.entry("video_details").or_insert_with(|| json!([]));
        }
        Some(data)
    }
}

fn formatCommandLine(program: &Path, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(program.to_string_lossy().into_owned());
    parts.extend(args.iter().cloned());
    parts.join(" ")
}

fn tailLines(text: &str, maxLines: Option<usize>) -> String {
    let limit = maxLines.unwrap_or(100);
    if limit == 0 {
        return text.to_owned();
    }
    let lines: Vec<&str> = text.lines().collect();
    let skip = lines.len().saturating_sub(limit);
    lines[skip..].join("\n")
}

fn isQueryMethod(method: &str) -> bool {
    matches!(
        method,
        "ffprobe"
            | "availableFilters"
            | "getAvailableFilters"
            | "availableCodecs"
            | "getAvailableCodecs"
            | "availableEncoders"
            | "getAvailableEncoders"
            | "availableFormats"
            | "getAvailableFormats"
    )
}

fn isRunMethod(method: &str) -> bool {
    matches!(
        method,
        "run"
            | "save"
            | "saveToFile"
            | "takeScreenshots"
            | "thumbnail"
            | "thumbnails"
            | "screenshot"
            | "screenshots"
            | "mergeToFile"
            | "concatenate"
            | "concat"
    )
}

impl NativeFfmpegBridge {
    /// 供 HTTP `POST /api/ffmpeg/execute` 调用的流式执行入口，复用 N2-C 的链式还原、白名单校验、
    /// `WriteQueue` 锁、半成品清理与进程组/Windows Job 回收，避免被插件 120 秒外层期限切断。
    pub(crate) async fn executeStream(
        &self,
        programs: FfmpegPrograms,
        request: ExecuteRequest,
        cancel: CancellationToken,
        events: mpsc::UnboundedSender<RemoteEvent>,
    ) {
        let send = |event: &'static str, args: Vec<Value>| {
            let _ = events.send(RemoteEvent { event, args });
        };
        let cancelled = || {
            json!({
                "name": "AbortError",
                "message": "FFmpeg 已取消",
            })
        };

        let result = self
            .runExecuteStream(programs, request, cancel.clone(), &events)
            .await;
        match result {
            Ok(()) => {}
            Err(process::StreamError::Cancelled) => send("error", vec![cancelled()]),
            Err(process::StreamError::Timeout) => send(
                "error",
                vec![json!({"name": "Error", "message": "FFmpeg 调用超时"})],
            ),
            Err(process::StreamError::Failed(error)) => {
                if cancel.is_cancelled() {
                    send("error", vec![cancelled()]);
                } else {
                    send("error", vec![serializeHostFailure(&error)]);
                }
            }
        }
    }

    async fn runExecuteStream(
        &self,
        programs: FfmpegPrograms,
        request: ExecuteRequest,
        cancel: CancellationToken,
        events: &mpsc::UnboundedSender<RemoteEvent>,
    ) -> Result<(), process::StreamError> {
        use process::StreamError;
        if cancel.is_cancelled() {
            return Err(StreamError::Cancelled);
        }
        let (opMethod, opArgs) = &request.operation;
        if !isQueryMethod(opMethod) && !isRunMethod(opMethod) {
            return Err(StreamError::Failed(invalid(format!(
                "FFmpeg 执行方法不可用：{opMethod}"
            ))));
        }

        let queryTimeout = defaultFfmpegProbeTimeout;
        let runTimeout = explicitTimeout(request.timeout);

        if opMethod.starts_with("available") || opMethod.starts_with("getAvailable") {
            let data = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(StreamError::Cancelled),
                res = queries::capabilities(&programs.ffmpeg, opMethod, queryTimeout) => {
                    res.map_err(StreamError::Failed)?
                }
            };
            let _ = events.send(RemoteEvent {
                event: "result",
                args: vec![data],
            });
            return Ok(());
        }

        let paths = WorkspacePaths {
            root: Root::open(&request.workspaceRoot).map_err(StreamError::Failed)?,
        };
        let source = match request.source.as_deref() {
            Some(src) => Some(paths.input(src).map_err(StreamError::Failed)?),
            None => None,
        };
        let cwd = match request.cwd.as_deref() {
            Some(dir) => {
                let resolved = paths.resolve(dir, true).map_err(StreamError::Failed)?;
                if !resolved.is_dir() {
                    return Err(StreamError::Failed(invalid("目录目标不是有效目录")));
                }
                resolved
            }
            None => paths.root.path().to_owned(),
        };

        let mut chain = Chain::new(source);
        for (method, args) in &request.calls {
            if matches!(
                method.as_str(),
                "input" | "addInput" | "mergeAdd" | "output" | "addOutput"
            ) && args.first().and_then(Value::as_str).is_none()
            {
                return Err(StreamError::Failed(invalid(
                    "浏览器 FFmpeg 输入、输出必须使用工作区文件路径",
                )));
            }
            chain.apply(method, args, &paths).map_err(|err| {
                if err.message == "不支持的 FFmpeg 方法" {
                    StreamError::Failed(invalid(format!("FFmpeg 配置方法不可用：{method}")))
                } else {
                    StreamError::Failed(err)
                }
            })?;
        }

        if opMethod == "ffprobe" {
            let (index, flags) = match opArgs.first() {
                Some(Value::Number(index)) => (index.as_u64(), opArgs.get(1)),
                Some(Value::Object(config)) => (
                    config.get("index").and_then(Value::as_u64),
                    config.get("options"),
                ),
                other => (None, other),
            };
            let flags = stringArray(flags).map_err(StreamError::Failed)?;
            validateProbeArgs(&flags).map_err(StreamError::Failed)?;
            let item = match index {
                Some(index) => chain.inputs.get(index as usize),
                None => chain.inputs.last(),
            }
            .ok_or_else(|| StreamError::Failed(invalid("FFprobe 必须使用工作区内的单个媒体文件")))?;
            argv::checkInput(&paths.root, &item.source).map_err(StreamError::Failed)?;
            if item.source.contains('%') {
                return Err(StreamError::Failed(invalid(
                    "FFprobe 不接受文件序列或 glob 通配符，请选择单个文件",
                )));
            }
            let data = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(StreamError::Cancelled),
                res = queries::probe(&programs.ffprobe, &flags, Path::new(&item.source), Some(&cwd), queryTimeout) => {
                    res.map_err(StreamError::Failed)?
                }
            };
            let _ = events.send(RemoteEvent {
                event: "result",
                args: vec![data],
            });
            return Ok(());
        }

        let mut filenames = None;
        match opMethod.as_str() {
            "run" => {}
            "save" | "saveToFile" => {
                let raw = opArgs.first().and_then(Value::as_str).ok_or_else(|| {
                    StreamError::Failed(invalid("浏览器 FFmpeg 输入、输出必须使用工作区文件路径"))
                })?;
                chain.addOutput(paths.output(raw).map_err(StreamError::Failed)?);
            }
            "mergeToFile" | "concat" | "concatenate" => {
                let raw = opArgs.first().and_then(Value::as_str).ok_or_else(|| {
                    StreamError::Failed(invalid("浏览器 FFmpeg 输入、输出必须使用工作区文件路径"))
                })?;
                let target = paths.output(raw).map_err(StreamError::Failed)?;
                let first = chain
                    .inputs
                    .first()
                    .ok_or_else(|| StreamError::Failed(invalid("尚未指定输入")))?;
                let metadata = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(StreamError::Cancelled),
                    res = queries::probe(&programs.ffprobe, &[], Path::new(&first.source), Some(&cwd), queryTimeout) => {
                        res.map_err(StreamError::Failed)?
                    }
                };
                let has = |kind: &str| {
                    u8::from(metadata["streams"].as_array().is_some_and(|streams| {
                        streams.iter().any(|stream| stream["codec_type"] == kind)
                    }))
                };
                let spec = json!({"filter": "concat", "options": {
                    "n": chain.inputs.len(), "v": has("video"), "a": has("audio")}});
                chain.addOutput(target);
                chain
                    .complexFilter(&[spec], None)
                    .map_err(StreamError::Failed)?;
            }
            "takeScreenshots" | "thumbnail" | "thumbnails" | "screenshot" | "screenshots" => {
                let names = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(StreamError::Cancelled),
                    res = screenshots(&mut chain, &paths, opArgs, &programs.ffprobe, queryTimeout) => {
                        res.map_err(StreamError::Failed)?
                    }
                };
                filenames = Some(names);
            }
            _ => {
                return Err(StreamError::Failed(invalid(format!(
                    "FFmpeg 执行方法不可用：{opMethod}"
                ))));
            }
        }

        let inputs: Vec<String> = chain.inputs.iter().map(|i| i.source.clone()).collect();
        let outputs: Vec<String> = chain
            .outputs
            .iter()
            .filter_map(|output| output.target.clone())
            .collect();
        if outputs.is_empty() {
            return Err(StreamError::Failed(invalid("FFmpeg 没有指定输出")));
        }
        let rawArgs = chain.arguments().map_err(StreamError::Failed)?;
        let (arguments, _) = argv::validate(&rawArgs, &inputs, &outputs, &paths.root, &cwd)
            .map_err(StreamError::Failed)?;

        let targets = lockTargets(&outputs).map_err(StreamError::Failed)?;
        let _guard = lock(targets).await.map_err(StreamError::Failed)?;
        // ACT: `packages/ffmpeg/src/browser.ts` 暂不携带 `x-coda-lease`（与旧 TS 一致）；
        // 若调用方显式传了租约头，则在持有写锁后核验租约，防止失权客户端覆盖输出。
        if let Some(lease) = request.lease.as_deref().filter(|s| !s.is_empty()) {
            checkWriteLease(&paths.root, Some(lease)).map_err(StreamError::Failed)?;
        }
        let mut cleanup = Cleanup::default();
        for output in &outputs {
            cleanup.watch(Path::new(output)).map_err(StreamError::Failed)?;
        }
        cleanup.armed = true;

        if let Some(names) = filenames {
            let _ = events.send(RemoteEvent {
                event: "filenames",
                args: vec![json!(names)],
            });
        }

        let mut command = Command::new(&programs.ffmpeg);
        command.args(&arguments).current_dir(&cwd);
        let _ = events.send(RemoteEvent {
            event: "start",
            args: vec![json!(formatCommandLine(&programs.ffmpeg, &arguments))],
        });

        let (stderrTx, mut stderrRx) = mpsc::unbounded_channel::<String>();
        let eventsForStderr = events.clone();
        let parser = tokio::spawn(async move {
            let mut codec = CodecTracker::default();
            while let Some(line) = stderrRx.recv().await {
                let _ = eventsForStderr.send(RemoteEvent {
                    event: "stderr",
                    args: vec![json!(line)],
                });
                if let Some(data) = codec.feed(&line) {
                    let _ = eventsForStderr.send(RemoteEvent {
                        event: "codecData",
                        args: vec![data],
                    });
                }
                if let Some(progress) = parseProgressLine(&line, codec.durationSecs) {
                    let _ = eventsForStderr.send(RemoteEvent {
                        event: "progress",
                        args: vec![progress],
                    });
                }
            }
            if let Some(data) = codec.finish() {
                let _ = eventsForStderr.send(RemoteEvent {
                    event: "codecData",
                    args: vec![data],
                });
            }
        });

        let output =
            process::runStreaming(command, 64 * 1024, runTimeout, cancel, stderrTx).await?;
        let _ = parser.await;

        let stdoutStr = tailLines(
            &String::from_utf8_lossy(&output.stdout),
            request.stdoutLines,
        );
        let stderrStr = tailLines(&output.stderrTail, request.stdoutLines);
        if !output.status.success() {
            let message = format!(
                "FFmpeg 执行失败：{}",
                queries::extractError(&output.stderrTail)
            );
            let _ = events.send(RemoteEvent {
                event: "error",
                args: vec![
                    json!({"name": "Error", "message": message}),
                    json!(stdoutStr),
                    json!(stderrStr),
                ],
            });
            return Ok(());
        }
        cleanup.armed = false;
        let _ = events.send(RemoteEvent {
            event: "end",
            args: vec![json!(stdoutStr), json!(stderrStr)],
        });
        Ok(())
    }
}
