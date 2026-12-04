//! `POST /api/workspaces/clone`：下载项目 ZIP，校验后展开到所选位置的新目录。
use super::{
    super::{Fail, guard, strictObject, text, trimmed},
    Out, Scope, blocking,
    fsPath::{self, badRequest, fail},
    outbound::{self, DownloadError},
};
use crate::mcpClient::archive::{self, File};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// ACT: 复用内存 ZIP 校验，压缩包和解压内容各限 512 MB、2 万条目；更大项目需改为流式暂存与解压。
const maxBytes: usize = 512 * 1024 * 1024;
const maxEntries: usize = 20000;
const maxCanvasBytes: usize = 20 * 1024 * 1024;
const budget: Duration = Duration::from_secs(300);

fn timedOut() -> Fail {
    fail(
        StatusCode::GATEWAY_TIMEOUT,
        "项目克隆超时（5 分钟），请检查网络后重试",
    )
}

fn canvas(content: &[u8]) -> bool {
    let content = content.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(content);
    let Ok(value) = serde_json::from_slice::<Value>(content) else {
        return false;
    };
    let number = |key: &str| value["viewport"][key].as_f64().filter(|n| n.is_finite());
    let (Some(nodes), Some(edges)) = (value["nodes"].as_array(), value["edges"].as_array()) else {
        return false;
    };
    if value["codaCanvas"] != true
        || number("x").is_none()
        || number("y").is_none()
        || number("zoom").is_none_or(|zoom| zoom <= 0.0)
    {
        return false;
    }
    let mut ids = HashSet::new();
    nodes.iter().all(|node| {
        node["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty() && ids.insert(id))
    }) && edges.iter().all(|edge| {
        ["source", "target"]
            .iter()
            .all(|key| edge[*key].as_str().is_some_and(|id| ids.contains(id)))
    })
}

fn unpack(bytes: &[u8]) -> Result<Vec<File>, Fail> {
    let files = archive::unzip(bytes, maxBytes, maxEntries).map_err(|error| {
        fail(
            StatusCode::from_u16(error.status).unwrap_or(StatusCode::BAD_REQUEST),
            error.message.replace("DXT 包", "项目包"),
        )
    })?;
    let hasCanvas = files.iter().any(|file| {
        let lower = file.path.to_ascii_lowercase();
        lower.ends_with(".json")
            && file.bytes.len() <= maxCanvasBytes
            && !lower.split('/').any(|part| part == "assets")
            && canvas(&file.bytes)
    });
    if !hasCanvas {
        return Err(badRequest("项目包必须包含有效的 Coda Bot 工作台 JSON 文件"));
    }
    Ok(files)
}

fn directoryName(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c < ' ' || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned: String = cleaned
        .trim_end_matches(['.', ' '])
        .chars()
        .take(80)
        .collect();
    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'));
    if cleaned.is_empty() || reserved {
        "Coda Bot".into()
    } else {
        cleaned
    }
}

#[cfg(unix)]
fn identity(info: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (info.dev(), info.ino())
}

// ACT: Windows 上只靠真实路径与链接检查确认还是本次建出的目录。
#[cfg(not(unix))]
fn identity(_: &fs::Metadata) -> (u64, u64) {
    (0, 0)
}

fn createDirectory(parent: &Path, name: &str) -> Result<PathBuf, Fail> {
    let suffix = Uuid::new_v4().simple().to_string();
    let directory = parent.join(format!("{name}-{}", &suffix[..6]));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&directory).map_err(fsPath::ioFail)?;
    Ok(directory)
}

/// 只删除仍是本次建出、且确在所选位置内的目录。
fn cleanup(parent: &Path, directory: &Path, created: (u64, u64)) -> Result<(), String> {
    let current = fs::symlink_metadata(directory).map_err(|e| e.to_string())?;
    let actual = coda_core::path::canonicalizePath(directory).map_err(|e| e.to_string())?;
    if coda_core::path::isSymlinkMeta(&current)
        || identity(&current) != created
        || !coda_core::path::isSameOrWithinPath(directory, &actual)
        || !coda_core::path::isSameOrWithinPath(&actual, directory)
        || !fsPath::isWithin(parent, &actual)
        || coda_core::path::isSameOrWithinPath(directory, parent)
    {
        return Err("项目目录已变更，未自动删除".into());
    }
    fs::remove_dir_all(directory).map_err(|e| e.to_string())
}

fn writeProject(
    parent: &Path,
    name: &str,
    files: &[File],
    cancel: &CancellationToken,
    deadline: Instant,
) -> Result<PathBuf, Fail> {
    let alive = || {
        if cancel.is_cancelled() {
            Err(fail(StatusCode::CONFLICT, "项目克隆已取消"))
        } else if Instant::now() >= deadline {
            Err(timedOut())
        } else {
            Ok(())
        }
    };
    alive()?;
    let directory = createDirectory(parent, &directoryName(name))?;
    let created = identity(&fs::symlink_metadata(&directory).map_err(fsPath::ioFail)?);
    let written = (|| {
        let root = fsPath::canonical(&directory)?;
        if !fsPath::isWithin(parent, &root) {
            return Err(badRequest("项目下载目录超出所选位置"));
        }
        let _guard = fsPath::writeLock(&[&root])?;
        for file in files {
            alive()?;
            let candidate = fsPath::resolve(&root, &file.path, true)?;
            if let Some(folder) = candidate.parent() {
                fs::create_dir_all(folder).map_err(fsPath::ioFail)?;
            }
            let target = fsPath::resolve(&root, &file.path, false)?;
            fsPath::writeAtomic(&target, &file.bytes, true)?;
        }
        alive()
    })();
    match written {
        Ok(()) => Ok(directory),
        Err(mut cause) => {
            if let Err(reason) = cleanup(parent, &directory, created) {
                cause = fail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!(
                        "项目克隆失败，未能清理下载目录 {}：{reason}",
                        directory.to_string_lossy()
                    ),
                );
            }
            Err(cause)
        }
    }
}

async fn run(
    parent: PathBuf,
    url: String,
    name: String,
    cancel: CancellationToken,
) -> Result<PathBuf, Fail> {
    let deadline = Instant::now() + budget;
    let url = outbound::remoteAddress(&url, true)?;
    let download = outbound::download(url, maxBytes, "项目包", true, "*/*");
    let bytes = tokio::select! {
        _ = cancel.cancelled() => return Err(fail(StatusCode::CONFLICT, "项目克隆已取消")),
        result = tokio::time::timeout(budget, download) => match result {
            Err(_) => return Err(timedOut()),
            Ok(Err(DownloadError::Rejected(rejected))) => return Err(rejected),
            Ok(Err(DownloadError::Network)) => {
                return Err(fail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "项目下载连接失败，请检查网络或 HTTPS 证书",
                ));
            }
            Ok(Ok(bytes)) => bytes,
        },
    };
    blocking(move || {
        let files = unpack(&bytes)?;
        drop(bytes);
        writeProject(&parent, &name, &files, &cancel, deadline)
    })
    .await
}

pub(super) async fn handle(scope: Scope, input: Map<String, Value>) -> Result<Out, Fail> {
    strictObject(&input, &["directory", "url", "name"])?;
    let directory = text(&input, "directory", 1, 4096)?.to_owned();
    let url = text(&input, "url", 1, 16384)?.to_owned();
    let name = trimmed(&input, "name", 1, 200)?.to_owned();
    guard::appRequest(&scope.caller)?;
    let parent = blocking(move || scope.root(&directory)).await?;
    // 客户端断开时本处理器会被丢弃：任务独立运行，丢弃时发出取消，让它清理已建目录。
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let target = tokio::spawn(run(parent, url, name, cancel))
        .await
        .map_err(|_| super::super::unavailable())??;
    Ok(Out::Data(json!({"directory": target.to_string_lossy()})))
}
