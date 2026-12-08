//! 工作台「库」（2026-12-08 起取代全局素材库）：按工程列出工作台生成与导入的图片、视频、音频。
//! 库是虚拟视图，条目就是工程 `assets/` 里画布在用的那份文件，不另存副本：
//! `assets/generated/` 是生成结果，各节点目录（`assets/<节点 ID>/`）第一层是导入文件与节点处理结果；
//! 聊天、文档附件与临时目录不收，节点目录更深的层级（抠图引导、抽帧等中间文件）也不收。
//! 显示名与导入时的原始文件名记在 `.coda/library.json`，生成时的提示词与模型取自 `.coda/tasks.json`。
//! 配对设备整体拒绝；导出只给本机桌面客户端页面。
use super::{
    super::{Fail, guard, strictObject, text},
    Out, Scope, blocking,
    fsPath::{self, badRequest, forbidden, ioFail},
};
use crate::dispatch::RequestSource;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const libraryFile: &str = ".coda/library.json";
const tasksFile: &str = ".coda/tasks.json";
const maxItems: usize = 5000;
const maxNameChars: usize = 120;
const maxRecordItems: usize = 200;
const maxExportItems: usize = 500;
const maxTasksBytes: u64 = 64 * 1024 * 1024;
// 聊天附件、文档附件与临时文件不是画布内容。
const skippedFolders: &[&str] = &["audiotemp", "chat", "chatimages", "documentattachments"];

const imageExtensions: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "avif", "apng", "bmp", "svg", "ico",
];
const videoExtensions: &[&str] = &[
    "mp4", "m4v", "webm", "mov", "mkv", "avi", "flv", "ts", "mts", "m2ts", "wmv", "mpg", "mpeg",
    "3gp", "ogv",
];
const audioExtensions: &[&str] = &["mp3", "wav", "ogg", "opus", "flac", "m4a", "aac"];

#[derive(Default, Serialize, Deserialize)]
struct Library {
    #[serde(default)]
    formatVersion: u32,
    #[serde(default)]
    items: BTreeMap<String, Entry>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    originalName: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

impl Entry {
    fn isEmpty(&self) -> bool {
        self.name.is_none() && self.originalName.is_none() && self.source.is_none()
    }
}

/// 生成任务里与结果文件对应的信息。
#[derive(Default, Clone)]
struct Generation {
    prompt: Option<String>,
    model: Option<String>,
    title: Option<String>,
    createdAt: Option<i64>,
}

struct Found {
    path: String,
    folder: String,
    fileName: String,
    kind: &'static str,
    size: u64,
    modifiedAt: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    List,
    Rename,
    Record,
    Export,
}

pub(super) async fn handle(action: Action, scope: Scope, input: Map<String, Value>) -> Result<Out, Fail> {
    if matches!(scope.caller.source, RequestSource::Paired(_)) {
        return Err(forbidden("配对设备不能使用工作台的库"));
    }
    match action {
        Action::List => {
            strictObject(&input, &["directory"])?;
            let directory = text(&input, "directory", 1, 4096)?.to_owned();
            blocking(move || list(&scope, &directory)).await
        }
        Action::Rename => {
            strictObject(&input, &["directory", "path", "name"])?;
            let directory = text(&input, "directory", 1, 4096)?.to_owned();
            let path = text(&input, "path", 1, 4096)?.to_owned();
            let name = cleanName(text(&input, "name", 0, 1024)?)?;
            blocking(move || rename(&scope, &directory, &path, name)).await
        }
        Action::Record => {
            strictObject(&input, &["directory", "items"])?;
            let directory = text(&input, "directory", 1, 4096)?.to_owned();
            let items = recordItems(&input)?;
            blocking(move || record(&scope, &directory, items)).await
        }
        Action::Export => {
            guard::desktopPost(&scope.caller)?;
            strictObject(&input, &["directory", "paths", "target"])?;
            let directory = text(&input, "directory", 1, 4096)?.to_owned();
            let target = text(&input, "target", 1, 4096)?.to_owned();
            let paths = stringList(&input, "paths", maxExportItems)?;
            blocking(move || export(&scope, &directory, &paths, &target)).await
        }
    }
}

fn kindOf(name: &str) -> Option<&'static str> {
    let extension = Path::new(name)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    let extension = extension.as_str();
    if imageExtensions.contains(&extension) {
        Some("image")
    } else if videoExtensions.contains(&extension) {
        Some("video")
    } else if audioExtensions.contains(&extension) {
        Some("audio")
    } else {
        None
    }
}

/// 节点上传文件名是 `<随机 UUID><扩展名>`；没有导入记录的旧文件据此算作导入。
fn uuidStem(name: &str) -> bool {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    stem.len() == 36
        && stem.char_indices().all(|(index, ch)| match index {
            8 | 13 | 18 | 23 => ch == '-',
            _ => ch.is_ascii_hexdigit(),
        })
}

fn millis(info: &fs::Metadata) -> i64 {
    info.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

/// 列出 `assets/generated/` 与各节点目录第一层的媒体文件；软链接一律跳过。
fn scan(root: &Path) -> Result<(Vec<Found>, bool), Fail> {
    let assets = root.join("assets");
    let mut found = Vec::new();
    if !fsPath::lstat(&assets)?.is_some_and(|info| info.is_dir()) {
        return Ok((found, false));
    }
    let mut truncated = false;
    for folder in fs::read_dir(&assets).map_err(ioFail)? {
        let folder = folder.map_err(ioFail)?;
        if !folder.file_type().map_err(ioFail)?.is_dir() {
            continue;
        }
        let folderName = folder.file_name().to_string_lossy().into_owned();
        if folderName.starts_with('.') || skippedFolders.contains(&folderName.to_lowercase().as_str())
        {
            continue;
        }
        let entries = match fs::read_dir(folder.path()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(ioFail(error)),
        };
        for file in entries {
            let file = file.map_err(ioFail)?;
            if !file.file_type().map_err(ioFail)?.is_file() {
                continue;
            }
            let fileName = file.file_name().to_string_lossy().into_owned();
            let Some(kind) = kindOf(&fileName) else { continue };
            let Ok(info) = file.metadata() else { continue };
            if found.len() >= maxItems {
                truncated = true;
                break;
            }
            found.push(Found {
                path: fsPath::relative(root, &file.path()),
                folder: folderName.clone(),
                fileName,
                kind,
                size: info.len(),
                modifiedAt: millis(&info),
            });
        }
    }
    Ok((found, truncated))
}

/// 宽松读取库记录：文件缺失或损坏时按空记录显示，写入时另行拒绝覆盖损坏的文件。
fn readLibrary(root: &Path) -> Library {
    let Ok(path) = fsPath::resolve(root, libraryFile, true) else {
        return Library::default();
    };
    fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn slashPath(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_owned()
}

/// 从 `.coda/tasks.json` 取生成结果的提示词、模型与歌名；读不了时不带这些信息。
fn readGenerations(root: &Path) -> HashMap<String, Generation> {
    let mut map = HashMap::new();
    let Ok(path) = fsPath::resolve(root, tasksFile, true) else {
        return map;
    };
    let Ok(Some(info)) = fsPath::lstat(&path) else {
        return map;
    };
    if !info.is_file() || info.len() > maxTasksBytes {
        return map;
    }
    let Ok(_guard) = fsPath::readLock(&path) else {
        return map;
    };
    let Some(Value::Array(tasks)) = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return map;
    };
    let read = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    for task in &tasks {
        let Some(data) = task.get("result").and_then(|result| result.get("data")) else {
            continue;
        };
        let assets = match data {
            Value::Array(items) => items,
            Value::Object(object) => match object.get("assets") {
                Some(Value::Array(items)) => items,
                _ => continue,
            },
            _ => continue,
        };
        let base = Generation {
            prompt: read(task, "prompt"),
            model: read(task, "modelId"),
            title: None,
            createdAt: task.get("createdAt").and_then(Value::as_i64),
        };
        for asset in assets {
            let Some(file) = asset.get("path").and_then(Value::as_str) else {
                continue;
            };
            let mut generation = base.clone();
            generation.title = asset.get("music").and_then(|music| read(music, "title"));
            map.insert(slashPath(file), generation);
        }
    }
    map
}

fn sourceOf(found: &Found, entry: Option<&Entry>, generated: bool) -> &'static str {
    match entry.and_then(|entry| entry.source.as_deref()) {
        Some("imported") => return "imported",
        Some("generated") => return "generated",
        _ => {}
    }
    let folder = found.folder.to_lowercase();
    if folder == "generated" || generated {
        "generated"
    } else if folder == "imported" || uuidStem(&found.fileName) {
        "imported"
    } else {
        "generated"
    }
}

/// 显示名：用户起的名字 → 导入时的原始文件名 → 生成歌曲的歌名 → 磁盘上的文件名。
fn displayName(fileName: &str, entry: Option<&Entry>, generation: Option<&Generation>) -> String {
    entry
        .and_then(|entry| entry.name.clone().or_else(|| entry.originalName.clone()))
        .or_else(|| generation.and_then(|generation| generation.title.clone()))
        .unwrap_or_else(|| fileName.to_owned())
}

fn list(scope: &Scope, directory: &str) -> Result<Out, Fail> {
    let root = scope.root(directory)?;
    let (mut found, truncated) = scan(&root)?;
    let library = readLibrary(&root);
    let generations = readGenerations(&root);
    found.sort_by(|a, b| b.modifiedAt.cmp(&a.modifiedAt).then_with(|| a.path.cmp(&b.path)));
    let items: Vec<Value> = found
        .iter()
        .map(|item| {
            let entry = library.items.get(&item.path);
            let generation = generations.get(&item.path);
            let mut value = json!({
                "path": item.path,
                "name": displayName(&item.fileName, entry, generation),
                "fileName": item.fileName,
                "kind": item.kind,
                "source": sourceOf(item, entry, generation.is_some()),
                "size": item.size,
                "modifiedAt": item.modifiedAt,
                "renamed": entry.is_some_and(|entry| entry.name.is_some()),
            });
            if let Some(original) = entry.and_then(|entry| entry.originalName.as_deref()) {
                value["originalName"] = json!(original);
            }
            if let Some(generation) = generation {
                if let Some(prompt) = &generation.prompt {
                    value["prompt"] = json!(prompt);
                }
                if let Some(model) = &generation.model {
                    value["model"] = json!(model);
                }
                if let Some(createdAt) = generation.createdAt {
                    value["createdAt"] = json!(createdAt);
                }
            }
            value
        })
        .collect();
    Ok(Out::Data(json!({
        "items": items,
        "truncated": truncated,
    })))
}

/// 去掉首尾空白与控制字符；空字符串表示恢复默认名称。
fn cleanName(raw: &str) -> Result<Option<String>, Fail> {
    let name: String = raw.chars().filter(|ch| !ch.is_control()).collect();
    let name = name.trim();
    if name.is_empty() {
        return Ok(None);
    }
    if name.chars().count() > maxNameChars {
        return Err(badRequest("名称不能超过 120 个字符"));
    }
    Ok(Some(name.to_owned()))
}

/// 只认库里会列出的文件：`assets/` 下第一层目录中的图片、视频、音频普通文件。
fn libraryPath(root: &Path, requested: &str) -> Result<(PathBuf, String), Fail> {
    let path = fsPath::resolve(root, requested, false)?;
    let relative = fsPath::relative(root, &path);
    let parts: Vec<&str> = relative.split('/').collect();
    let listed = parts.len() == 3
        && parts[0] == "assets"
        && !parts[1].starts_with('.')
        && !skippedFolders.contains(&parts[1].to_lowercase().as_str())
        && kindOf(parts[2]).is_some();
    if !listed {
        return Err(badRequest("只能操作库里的图片、视频与音频"));
    }
    match fsPath::lstat(&path)? {
        Some(info) if info.is_file() => Ok((path, relative)),
        Some(_) => Err(badRequest("只能操作库里的图片、视频与音频")),
        None => Err(fsPath::fail(StatusCode::NOT_FOUND, "文件不存在或已被删除")),
    }
}

/// 改写库记录：持有记录文件写锁并确认本端仍占用工程；顺带清掉指向已删除文件的条目。
fn update(scope: &Scope, root: &Path, change: impl FnOnce(&mut Library)) -> Result<(), Fail> {
    let folder = fsPath::resolve(root, ".coda", true)?;
    match fsPath::lstat(&folder)? {
        Some(info) if info.is_dir() => {}
        Some(_) => return Err(badRequest("工程里的 .coda 不是文件夹")),
        None => fs::create_dir_all(&folder).map_err(ioFail)?,
    }
    let target = fsPath::resolve(root, libraryFile, false)?;
    let _guard = fsPath::writeLock(&[&target])?;
    fsPath::assertLease(root, scope.leaseFor(root))?;
    let mut library = match fs::read(&target) {
        Ok(bytes) => serde_json::from_slice::<Library>(&bytes).map_err(|_| {
            fsPath::fail(StatusCode::CONFLICT, "库记录无法读取，已保留原文件")
        })?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Library::default(),
        Err(error) => return Err(ioFail(error)),
    };
    change(&mut library);
    library.formatVersion = 1;
    library.items.retain(|path, entry| {
        !entry.isEmpty()
            && fsPath::resolve(root, path, false)
                .ok()
                .and_then(|file| fs::symlink_metadata(file).ok())
                .is_some_and(|info| info.is_file())
    });
    let bytes = serde_json::to_vec_pretty(&library).map_err(|_| super::super::unavailable())?;
    fsPath::writeAtomic(&target, &bytes, false)
}

fn rename(scope: &Scope, directory: &str, path: &str, name: Option<String>) -> Result<Out, Fail> {
    let root = scope.root(directory)?;
    let (_, relative) = libraryPath(&root, path)?;
    update(scope, &root, |library| {
        library.items.entry(relative.clone()).or_default().name = name.clone();
    })?;
    Ok(Out::Data(json!({ "path": relative, "name": name })))
}

fn recordItems(input: &Map<String, Value>) -> Result<Vec<(String, String)>, Fail> {
    let Some(Value::Array(items)) = input.get("items") else {
        return Err(super::super::invalidField("items"));
    };
    if items.is_empty() || items.len() > maxRecordItems {
        return Err(super::super::invalidField("items"));
    }
    items
        .iter()
        .map(|item| {
            let Value::Object(item) = item else {
                return Err(super::super::invalidField("items"));
            };
            strictObject(item, &["path", "originalName"])?;
            let path = text(item, "path", 1, 4096)?.to_owned();
            // 只留文件名本身，去掉拖放来源可能带的目录部分。
            let original = text(item, "originalName", 1, 1024)?
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .chars()
                .filter(|ch| !ch.is_control())
                .take(255)
                .collect::<String>();
            let original = original.trim().to_owned();
            if original.is_empty() {
                return Err(super::super::invalidField("originalName"));
            }
            Ok((path, original))
        })
        .collect()
}

/// 导入画布的文件记下原始文件名并标为导入。不属于库的路径（如库不收录的格式）跳过，不连累同批其他文件。
fn record(scope: &Scope, directory: &str, items: Vec<(String, String)>) -> Result<Out, Fail> {
    let root = scope.root(directory)?;
    let resolved: Vec<(String, String)> = items
        .into_iter()
        .filter_map(|(path, original)| {
            libraryPath(&root, &path)
                .ok()
                .map(|(_, relative)| (relative, original))
        })
        .collect();
    let count = resolved.len();
    if count == 0 {
        return Ok(Out::Data(json!({ "recorded": 0 })));
    }
    update(scope, &root, |library| {
        for (relative, original) in resolved {
            let entry = library.items.entry(relative).or_default();
            entry.originalName = Some(original);
            entry.source = Some("imported".to_owned());
        }
    })?;
    Ok(Out::Data(json!({ "recorded": count })))
}

fn stringList(input: &Map<String, Value>, key: &str, max: usize) -> Result<Vec<String>, Fail> {
    let Some(Value::Array(items)) = input.get(key) else {
        return Err(super::super::invalidField(key));
    };
    if items.is_empty() || items.len() > max {
        return Err(super::super::invalidField(key));
    }
    items
        .iter()
        .map(|item| match item {
            Value::String(value) if !value.is_empty() && value.len() <= 4096 => Ok(value.clone()),
            _ => Err(super::super::invalidField(key)),
        })
        .collect()
}

fn windowsReserved(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit())
}

/// 导出文件名：显示名去掉各系统不允许的字符，保留原扩展名。
fn exportFileName(name: &str, extension: &str) -> String {
    let suffix = format!(".{extension}");
    let mut base = name.trim().to_owned();
    if base.to_lowercase().ends_with(&suffix.to_lowercase()) {
        base.truncate(base.len() - suffix.len());
    }
    let mut base: String = base
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                ch
            }
        })
        .take(100)
        .collect();
    base = base.trim_matches(|ch: char| ch == '.' || ch.is_whitespace()).to_owned();
    if base.is_empty() {
        base = "未命名".to_owned();
    }
    if windowsReserved(&base) {
        base.insert(0, '_');
    }
    format!("{base}{suffix}")
}

/// 目标文件夹里已有同名文件时依次加「 (2)」「 (3)」…，绝不覆盖。
fn createUnique(folder: &Path, fileName: &str) -> Result<(PathBuf, fs::File), Fail> {
    let path = Path::new(fileName);
    let stem = path.file_stem().and_then(|v| v.to_str()).unwrap_or("未命名");
    let extension = path.extension().and_then(|v| v.to_str()).unwrap_or_default();
    for index in 1..=999 {
        let candidate = if index == 1 {
            fileName.to_owned()
        } else {
            format!("{stem} ({index}).{extension}")
        };
        let target = folder.join(&candidate);
        match fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(file) => return Ok((target, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(ioFail(error)),
        }
    }
    Err(badRequest("目标文件夹里同名文件过多"))
}

fn exportOne(root: &Path, requested: &str, folder: &Path, name: &str) -> Result<String, Fail> {
    let (source, _) = libraryPath(root, requested)?;
    let extension = source
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let _guard = fsPath::readLock(&source)?;
    let mut input = fs::File::open(&source).map_err(ioFail)?;
    let (target, mut output) = createUnique(folder, &exportFileName(name, &extension))?;
    let copied = io::copy(&mut input, &mut output).and_then(|_| output.flush());
    drop(output);
    if let Err(error) = copied {
        let _ = fs::remove_file(&target);
        return Err(ioFail(error));
    }
    Ok(target
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default())
}

/// 把选中的库文件复制到本机文件夹，按显示名命名；单个失败不影响其他文件。
fn export(scope: &Scope, directory: &str, paths: &[String], target: &str) -> Result<Out, Fail> {
    let root = scope.root(directory)?;
    let folder = Path::new(target);
    if !folder.is_absolute() {
        return Err(badRequest("请选择要导出到的文件夹"));
    }
    let folder = fsPath::canonical(folder)?;
    if !fs::metadata(&folder).map_err(ioFail)?.is_dir() {
        return Err(badRequest("请选择要导出到的文件夹"));
    }
    let library = readLibrary(&root);
    let generations = readGenerations(&root);
    let mut exported = Vec::new();
    let mut failed = Vec::new();
    for requested in paths {
        let key = slashPath(requested);
        let fileName = Path::new(&key)
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = displayName(&fileName, library.items.get(&key), generations.get(&key));
        match exportOne(&root, requested, &folder, &name) {
            Ok(file) => exported.push(json!({ "path": key, "file": file })),
            Err(error) => failed.push(json!({
                "path": key,
                "message": error.turnError().message.clone(),
            })),
        }
    }
    Ok(Out::Data(json!({
        "folder": folder.to_string_lossy(),
        "exported": exported,
        "failed": failed,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exportFileNameKeepsExtensionAndDropsUnsafeCharacters() {
        assert_eq!(exportFileName("猫咪/封面?", "png"), "猫咪_封面_.png");
        assert_eq!(exportFileName("IMG_01.PNG", "png"), "IMG_01.png");
        assert_eq!(exportFileName(" ..  ", "mp4"), "未命名.mp4");
        assert_eq!(exportFileName("con", "wav"), "_con.wav");
        assert_eq!(exportFileName("a.b", "mp3"), "a.b.mp3");
    }

    #[test]
    fn uuidStemMatchesUploadNames() {
        assert!(uuidStem("0f8c3a1e-5b2d-4c7a-9e1f-2a3b4c5d6e7f.png"));
        assert!(!uuidStem("audio.mp3"));
        assert!(!uuidStem("0f8c3a1e5b2d4c7a9e1f2a3b4c5d6e7f.png"));
    }

    #[test]
    fn createUniqueNeverOverwrites() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.png"), b"old").unwrap();
        let (first, _) = createUnique(dir.path(), "a.png").ok().unwrap();
        assert_eq!(first.file_name().unwrap(), "a (2).png");
        assert_eq!(fs::read(dir.path().join("a.png")).unwrap(), b"old");
        let (second, _) = createUnique(dir.path(), "a.png").ok().unwrap();
        assert_eq!(second.file_name().unwrap(), "a (3).png");
    }

    #[test]
    fn scanListsGeneratedAndNodeFilesOnly() {
        let dir = tempfile::tempdir().unwrap();
        let root = fsPath::canonical(dir.path()).ok().unwrap();
        let write = |path: &str| {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"x").unwrap();
        };
        write("assets/generated/g.png");
        write("assets/0f8c3a1e-5b2d-4c7a-9e1f-2a3b4c5d6e7f/0f8c3a1e-5b2d-4c7a-9e1f-2a3b4c5d6e70.mp4");
        write("assets/n1/audio.mp3");
        write("assets/n1/content.md");
        write("assets/n1/inpaint/guide.png");
        write("assets/chat/c.png");
        write("assets/audioTemp/t.wav");
        write("cover.png");
        let (found, truncated) = scan(&root).ok().unwrap();
        assert!(!truncated);
        let mut paths: Vec<_> = found.iter().map(|item| item.path.as_str()).collect();
        paths.sort();
        assert_eq!(
            paths,
            vec![
                "assets/0f8c3a1e-5b2d-4c7a-9e1f-2a3b4c5d6e7f/0f8c3a1e-5b2d-4c7a-9e1f-2a3b4c5d6e70.mp4",
                "assets/generated/g.png",
                "assets/n1/audio.mp3",
            ]
        );
        let source = |path: &str| {
            let item = found.iter().find(|item| item.path == path).unwrap();
            sourceOf(item, None, false)
        };
        assert_eq!(source("assets/generated/g.png"), "generated");
        assert_eq!(source("assets/n1/audio.mp3"), "generated");
        assert_eq!(
            source("assets/0f8c3a1e-5b2d-4c7a-9e1f-2a3b4c5d6e7f/0f8c3a1e-5b2d-4c7a-9e1f-2a3b4c5d6e70.mp4"),
            "imported"
        );
    }

    #[test]
    fn displayNamePrefersUserNameThenOriginalThenTitle() {
        let entry = Entry {
            name: None,
            originalName: Some("IMG_1.png".into()),
            source: Some("imported".into()),
        };
        let generation = Generation {
            title: Some("夜曲".into()),
            ..Generation::default()
        };
        assert_eq!(displayName("x.png", Some(&entry), None), "IMG_1.png");
        assert_eq!(displayName("x.mp3", None, Some(&generation)), "夜曲");
        assert_eq!(displayName("x.png", None, None), "x.png");
        let renamed = Entry {
            name: Some("封面".into()),
            ..entry
        };
        assert_eq!(displayName("x.png", Some(&renamed), Some(&generation)), "封面");
    }
}
