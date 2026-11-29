//! `FfmpegBridge` 的原生实现：probe、链式配置、能力查询、截图、拼接与保存。
mod argv;
mod chain;
pub(super) mod queries;

use super::{
    Caller, Root, RootResolver, failure, forbidden, internal, invalid, normalize, process,
    reservedOnWindows,
};
use chain::{Chain, Paths};
use coda_contracts::{
    FileRoot, HostFailure, HostFfmpegInput, HostFfmpegInputOperation, ScopedPath,
};
use coda_core::storage::queue::{LockKind, PathKey, WriteGuard, WriteQueue};
use coda_host::{
    BoxFuture, FfmpegBridge, FfmpegContext, defaultFfmpegProbeTimeout, defaultFfmpegRunTimeout,
    maxPendingFfmpegCalls, validateProbeArgs,
};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;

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

pub(super) fn missingFfmpeg() -> HostFailure {
    failure(
        424,
        "FFMPEG_REQUIRED",
        "当前操作需要 FFmpeg，请在插件管理下载安装或配置可用版本后重试。",
    )
}

/// 单次调用只允许一个授权根。
struct Scope {
    root: Root,
    inputs: HashMap<String, String>,
    outputs: HashSet<String>,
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
    sequences: Vec<(PathBuf, regex::Regex, HashSet<String>)>,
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
                let existing = entries(parent).filter(|e| matcher.is_match(e)).collect();
                self.sequences.push((parent.to_owned(), matcher, existing));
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
        for (directory, matcher, existing) in &self.sequences {
            for name in entries(directory) {
                if matcher.is_match(&name) && !existing.contains(&name) {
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
    scope: &Scope,
    args: &[Value],
    ffprobe: &Path,
    timeout: Duration,
) -> Result<Vec<String>, HostFailure> {
    let config = match args.first() {
        Some(Value::Object(config)) => config.clone(),
        Some(value @ Value::Number(_)) => Map::from_iter([("count".to_owned(), value.clone())]),
        _ => Map::from_iter([("count".to_owned(), json!(1))]),
    };
    let relative = normalize(
        config
            .get("folder")
            .and_then(Value::as_str)
            .or_else(|| args.get(1).and_then(Value::as_str))
            .unwrap_or(""),
        true,
    )?;
    scope.declared(&relative)?;
    let (folder, found) = scope.root.walk(&relative)?;
    if found.is_some_and(|meta| !meta.is_dir()) {
        return Err(invalid("截图输出目录不是目录"));
    }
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

    async fn execute(
        &self,
        context: &FfmpegContext,
        input: &HostFfmpegInput,
        timeout: Duration,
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
            return queries::capabilities(&programs.ffmpeg, &method, timeout).await;
        }

        let scope = self.scope(context, input)?;
        let programs = self.programs.programs().ok_or_else(missingFfmpeg)?;
        let mut timeout = timeout;
        let mut source = None;
        let mut cwd = scope.root.path().to_owned();
        if let Some(settings) = options("ffmpegOptions").and_then(Value::as_object) {
            if let Some(value) = settings.get("source").and_then(Value::as_str) {
                source = Some(scope.input(value)?);
            }
            if let Some(value) = settings.get("cwd").and_then(Value::as_str) {
                cwd = scope.directory(&normalize(value, true)?)?;
            }
            if let Some(seconds) = settings.get("timeout").and_then(Value::as_f64)
                && seconds > 0.0
            {
                timeout = timeout.min(Duration::from_secs_f64(seconds.min(3600.0)));
            }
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
                timeout,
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
                    timeout,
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
                filenames =
                    Some(screenshots(&mut chain, &scope, &args, &programs.ffprobe, timeout).await?);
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
        let arguments = argv::validate(&chain.arguments()?, &inputs, &outputs, &scope.root, &cwd)?;
        // 复核通过（含符号链接）后才占用。声明顺序决定释放顺序：先清理半成品，再放开占用。
        let _guard = lock(lockTargets(&outputs)?).await?;
        let mut cleanup = Cleanup::default();
        for output in &outputs {
            cleanup.watch(Path::new(output))?;
        }
        cleanup.armed = true;

        let mut command = Command::new(&programs.ffmpeg);
        command.args(&arguments).current_dir(&cwd);
        let output = process::run(command, 64 * 1024, timeout).await?;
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
        cleanup.armed = false;
        let mut result = Map::new();
        result.insert("ok".into(), json!(true));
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
            let limit = match input.operation {
                HostFfmpegInputOperation::Probe => defaultFfmpegProbeTimeout,
                HostFfmpegInputOperation::Run => defaultFfmpegRunTimeout,
            };
            let work = async {
                match input.operation {
                    HostFfmpegInputOperation::Probe => self.probe(context, &input, limit).await,
                    HostFfmpegInputOperation::Run => self.execute(context, &input, limit).await,
                }
            };
            tokio::time::timeout(limit, work)
                .await
                .map_err(|_| failure(504, "TIMEOUT", "FFmpeg 调用超时"))?
        })
    }
}
