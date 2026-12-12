//! 配对设备的内部文件保护，对照 `lib/restrictedDevice.ts` 的 `restrictedDeviceWorkspace` 与 `assertDeviceBotFile`。
//! 配对设备没有核验账号身份，不能经文件接口读写 Coda 家目录里的登记、会话、清单、共用技能与未共享目录；
//! 同账号接力与本机来源不受此限。所有比较按真实路径、忽略大小写，覆盖符号链接与相对路径。
//! 参数取自处理器实际使用的同一份映射，保证检查的与执行的是同一组值。
use super::{
    super::Fail,
    Op, Scope,
    fsPath::{self, forbidden, ioFail},
};
use crate::dispatch::RequestSource;
use serde_json::{Map, Value};
use std::{
    io,
    path::{Path, PathBuf},
};

const avatarDenied: &str = "头像只能在电脑本机或登录同一账号的接力设备上更换";
const internalDenied: &str = "共享连接不能访问 Coda 内部文件或未共享目录";
const treeDenied: &str = "共享连接不能整体复制、移动或删除 Coda 文件夹，请逐个操作普通文件";
const internalNames: &[&str] = &[".agent", ".memory", ".coda.json", "bots.json", "skill"];

fn folded(path: &Path) -> PathBuf {
    let simplified = coda_core::path::simplifyPath(path);
    let text = simplified.to_string_lossy().to_lowercase();
    if cfg!(windows)
        && let Some(rest) = text.strip_prefix(r"\\wsl$\")
    {
        return PathBuf::from(format!(r"\\wsl.localhost\{rest}"));
    }
    PathBuf::from(text)
}

/// `cd-<uuid>`：39 个字符，后 36 个只含十六进制与连字符。
fn botFolder(name: &str) -> bool {
    name.strip_prefix("cd-").is_some_and(|rest| {
        rest.chars().count() == 36 && rest.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
    })
}

/// `root` 是已转小写的家目录真实路径，`target` 同样已转小写。家目录本身与其上级目录一律拒绝。
fn deviceBotFile(root: &Path, target: &Path) -> Result<(), Fail> {
    let denied = || forbidden(internalDenied);
    match target.strip_prefix(root) {
        Ok(rest) => {
            let parts: Vec<String> = rest
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            let shared = parts
                .first()
                .is_some_and(|top| top == "shared" || top == "assets" || botFolder(top));
            if !shared
                || parts
                    .iter()
                    .any(|part| internalNames.contains(&part.as_str()))
            {
                return Err(denied());
            }
            Ok(())
        }
        Err(_) if root.starts_with(target) => Err(denied()),
        Err(_) => Ok(()),
    }
}

fn strings<'a>(input: &'a Map<String, Value>, keys: &[&str]) -> Vec<&'a str> {
    keys.iter()
        .filter_map(|key| input.get(*key).and_then(Value::as_str))
        .collect()
}

pub(super) fn check(op: Op, scope: &Scope, input: &Map<String, Value>) -> Result<(), Fail> {
    if !matches!(scope.caller.source, RequestSource::Paired(_)) {
        return Ok(());
    }
    // 非字符串的工作目录由各处理器自己的校验以 400 拒绝。
    let Some(Value::String(requested)) = input.get("directory") else {
        return Ok(());
    };
    let home = match coda_core::path::canonicalizePath(&scope.bots) {
        Ok(home) => home,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(ioFail(error)),
    };
    let root = folded(&home);
    let avatars = root.join("assets").join("avatars");

    // 头像目录作为工作目录时只放行读文件与列目录；工作目录在别处时，另按下面的写入目标判断。
    if Path::new(requested).is_absolute() && !matches!(op, Op::FileRead | Op::FileList) {
        match coda_core::path::canonicalizePath(Path::new(requested)) {
            Ok(dir) if folded(&dir).starts_with(&avatars) => return Err(forbidden(avatarDenied)),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(ioFail(error)),
        }
    }
    let files = matches!(
        op,
        Op::Clone
            | Op::FileCopy
            | Op::FileImportImage
            | Op::FileList
            | Op::FileMkdir
            | Op::FileOpen
            | Op::FileRead
            | Op::FileRemove
            | Op::FileRename
            | Op::FileReveal
            | Op::FileWrite
    );
    if !files {
        return Ok(());
    }

    let directory = scope.root(requested)?;
    let requestedPaths = match op {
        Op::Clone => vec![""],
        // 聊天图片固定写入 assets/chatImages；用实际写入目标判断。
        Op::FileImportImage => vec!["assets/chatImages"],
        _ => strings(input, &["path", "target"]),
    };
    let targets = if requestedPaths.is_empty() {
        vec![""]
    } else {
        requestedPaths
    };
    // 目录整体复制、移动、删除会连带内部文件；Coda 目录只开放普通文件的这些操作。
    let changesTree = matches!(
        op,
        Op::Clone | Op::FileCopy | Op::FileRename | Op::FileRemove
    );
    for item in targets {
        let resolved = fsPath::resolve(&directory, item, true)?;
        let target = folded(&resolved);
        deviceBotFile(&root, &target)?;
        if changesTree && target.starts_with(&root) {
            match std::fs::metadata(&resolved) {
                Ok(info) if info.is_dir() => return Err(forbidden(treeDenied)),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(ioFail(error)),
            }
        }
    }

    // 配对设备也不能把文件写入、删除、移入移出头像目录，或把它作为复制目标。
    let written = match op {
        Op::FileCopy => strings(input, &["target"]),
        Op::FileWrite | Op::FileRemove | Op::FileMkdir | Op::FileRename => {
            strings(input, &["path", "target"])
        }
        _ => Vec::new(),
    };
    for item in written {
        if folded(&fsPath::resolve(&directory, item, true)?).starts_with(&avatars) {
            return Err(forbidden(avatarDenied));
        }
    }
    Ok(())
}

/// 音乐路由的配对设备保护，对照 `lib/restrictedDevice.ts`：
/// - 任何路由都不能把头像目录作为工作目录；
/// - `/api/ai/music/uploads/create` 额外阻止把 Coda 内部文件（`.agent`、`.coda.json`、`bots.json`、`skill` 或未共享目录）上传到外部站点。
pub(in crate::routes) fn checkMusic(
    bots: &Path,
    data: &Path,
    caller: &super::super::Caller,
    input: &Map<String, Value>,
    isUploadCreate: bool,
) -> Result<(), Fail> {
    if !matches!(caller.source, RequestSource::Paired(_)) {
        return Ok(());
    }
    let Some(Value::String(requested)) = input.get("directory") else {
        return Ok(());
    };
    let home = match coda_core::path::canonicalizePath(bots) {
        Ok(home) => home,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(ioFail(error)),
    };
    let root = folded(&home);
    let avatars = root.join("assets").join("avatars");
    if Path::new(requested).is_absolute() {
        match coda_core::path::canonicalizePath(Path::new(requested)) {
            Ok(dir) if folded(&dir).starts_with(&avatars) => return Err(forbidden(avatarDenied)),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(ioFail(error)),
        }
    }
    if !isUploadCreate {
        return Ok(());
    }
    let directory = fsPath::workspaceRoot(data, bots, caller, requested)?;
    let requestedPaths = strings(input, &["path", "target"]);
    let targets = if requestedPaths.is_empty() {
        vec![""]
    } else {
        requestedPaths
    };
    for item in targets {
        let target = folded(&fsPath::resolve(&directory, item, true)?);
        deviceBotFile(&root, &target)?;
    }
    Ok(())
}

/// 音频转写路由的配对设备保护，对照 `lib/restrictedDevice.ts`：
/// 禁止把头像目录当作工作目录，也禁止借 `/api/workspaces/audio/transcribe` 读取 Coda 内部文件或未共享目录。
pub(in crate::routes) fn checkAudioTranscribe(
    bots: &Path,
    data: &Path,
    caller: &super::super::Caller,
    input: &Map<String, Value>,
) -> Result<(), Fail> {
    checkMusic(bots, data, caller, input, true)
}

/// `/api/ai/generate` 与 `/api/ai/media/generate` 的配对设备内部文件与头像目录保护，
/// 完整对照 `lib/restrictedDevice.ts` 的 `restrictedDeviceWorkspace`。
pub(in crate::routes) fn checkAiOrMedia(
    bots: &Path,
    data: &Path,
    caller: &super::super::Caller,
    input: &Map<String, Value>,
    isMediaGenerate: bool,
) -> Result<(), Fail> {
    if !matches!(caller.source, RequestSource::Paired(_)) {
        return Ok(());
    }
    let Some(Value::String(requested)) = input.get("directory") else {
        return Ok(());
    };
    let home = match coda_core::path::canonicalizePath(bots) {
        Ok(home) => home,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(ioFail(error)),
    };
    let root = folded(&home);
    let avatars = root.join("assets").join("avatars");
    if Path::new(requested).is_absolute() {
        match coda_core::path::canonicalizePath(Path::new(requested)) {
            Ok(dir) if folded(&dir).starts_with(&avatars) => return Err(forbidden(avatarDenied)),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(ioFail(error)),
        }
    }
    let directory = fsPath::workspaceRoot(data, bots, caller, requested)?;
    let mut targets: Vec<String> = Vec::new();
    if isMediaGenerate {
        for key in ["mask", "firstFrame", "lastFrame"] {
            if let Some(p) = input
                .get(key)
                .and_then(Value::as_object)
                .and_then(|o| o.get("path"))
                .and_then(Value::as_str)
            {
                targets.push(p.to_owned());
            }
        }
        for key in ["images", "videos", "audios"] {
            if let Some(arr) = input.get(key).and_then(Value::as_array) {
                for item in arr {
                    if let Some(p) = item
                        .as_object()
                        .and_then(|o| o.get("path"))
                        .and_then(Value::as_str)
                    {
                        targets.push(p.to_owned());
                    }
                }
            }
        }
        let outDir = input
            .get("outputDirectory")
            .and_then(Value::as_str)
            .unwrap_or("assets/generated");
        targets.push(outDir.to_owned());
        if folded(&fsPath::resolve(&directory, outDir, true)?).starts_with(&avatars) {
            return Err(forbidden(avatarDenied));
        }
    } else if let Some(arr) = input.get("references").and_then(Value::as_array) {
        for item in arr {
            if let Some(url) = item
                .as_object()
                .and_then(|o| o.get("value"))
                .and_then(Value::as_object)
                .and_then(|v| v.get("url"))
                .and_then(Value::as_str)
            {
                targets.push(url.to_owned());
            }
        }
    }
    for item in targets {
        let target = folded(&fsPath::resolve(&directory, &item, true)?);
        deviceBotFile(&root, &target)?;
    }
    Ok(())
}

/// 文档会话 `/api/docs/*` 专用的配对设备路径守卫：拦截 Coda 内部文件（`.agent` / `.memory` / `.coda.json` / `bots.json` / `skill`）、
/// 未共享目录与头像目录写入。
#[cfg(feature = "docsSession")]
pub(in crate::routes) fn checkDocPath(
    bots: &Path,
    data: &Path,
    caller: &super::super::Caller,
    directory: &str,
    relPath: &str,
    isWrite: bool,
) -> Result<(), Fail> {
    if !matches!(caller.source, RequestSource::Paired(_)) {
        return Ok(());
    }
    let home = match coda_core::path::canonicalizePath(bots) {
        Ok(home) => home,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(ioFail(error)),
    };
    let root = folded(&home);
    let avatars = root.join("assets").join("avatars");
    if isWrite && Path::new(directory).is_absolute() {
        match coda_core::path::canonicalizePath(Path::new(directory)) {
            Ok(dir) if folded(&dir).starts_with(&avatars) => return Err(forbidden(avatarDenied)),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(ioFail(error)),
        }
    }
    let dir = fsPath::workspaceRoot(data, bots, caller, directory)?;
    let resolved = fsPath::resolve(&dir, relPath, true)?;
    let target = folded(&resolved);
    deviceBotFile(&root, &target)?;
    if isWrite && target.starts_with(&avatars) {
        return Err(forbidden(avatarDenied));
    }
    Ok(())
}
