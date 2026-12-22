//! 工程文件索引（`GET /api/harness/git/files`）：供快速搜索与 @ 引用按文件名查找，只返回相对路径，不读内容。
//! Git 工程用 `git ls-files` 列出已跟踪与未忽略的文件，其余目录有界遍历并跳过依赖与构建目录。
use super::{
    Caller, Control, Fail, GitRunError, Out, fsPath, queryMap, runGitWithOptions, strictObject, text,
};
use crate::turn::TurnError;
use axum::http::{StatusCode, request::Parts};
use serde_json::json;
use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const maxFiles: usize = 50_000;
const maxListBytes: usize = 16 * 1024 * 1024;
const listTimeout: Duration = Duration::from_secs(20);
const maxWalkDirs: usize = 20_000;
const walkTimeout: Duration = Duration::from_secs(10);
/// Coda 写在工程里的会话、占用与记忆目录，不当作工程文件。
const internalDirs: &[&str] = &[".agent", ".coda", ".memory"];
/// 遍历非 Git 目录时跳过的依赖、缓存与构建目录（任意层级，按目录名）。
const skippedDirs: &[&str] = &[
    ".git", ".hg", ".svn", "node_modules", "target", "dist", "build", "out", ".next", ".nuxt", ".svelte-kit",
    ".turbo", ".cache", ".parcel-cache", ".gradle", ".venv", "venv", "__pycache__", ".pytest_cache", ".mypy_cache",
    ".ruff_cache", ".tox", ".dart_tool", ".angular", "Pods", "DerivedData",
];

/// `-z` 输出按 NUL 切分；被字节上限截断时丢掉最后半条。
fn records(bytes: &[u8], truncated: bool) -> impl Iterator<Item = &str> {
    let end = if truncated {
        bytes.iter().rposition(|&b| b == 0).unwrap_or(0)
    } else {
        bytes.len()
    };
    bytes[..end]
        .split(|&b| b == 0)
        .filter_map(|raw| std::str::from_utf8(raw).ok())
        .filter(|raw| !raw.is_empty())
}

fn internal(path: &str) -> bool {
    path.split('/').next().is_some_and(|first| internalDirs.contains(&first))
}

/// 解析 `ls-files -c -d -s -t -z`（`标记 模式 对象 阶段\t路径`）：去掉已删除、稀疏检出未落盘的条目、子模块与符号链接。
fn trackedFiles(bytes: &[u8], truncated: bool) -> Vec<String> {
    let mut files = Vec::new();
    let mut removed = HashSet::new();
    for record in records(bytes, truncated) {
        let Some((head, path)) = record.split_once('\t') else { continue };
        let mut fields = head.split(' ');
        match (fields.next(), fields.next()) {
            (Some("R"), _) => {
                removed.insert(path);
            }
            (Some("S"), _) | (_, Some("120000" | "160000")) => {}
            _ => files.push(path),
        }
    }
    files.retain(|path| !removed.contains(path));
    // 合并冲突的文件每个阶段各一条，相邻出现
    files.dedup();
    files.into_iter().map(str::to_owned).collect()
}

/// 不是 Git 工程、没装 git 或 git 没列出文件（如工程目录整个被上级仓库忽略）时返回 `None`。
async fn gitFiles(root: &Path) -> Result<Option<(Vec<String>, bool)>, Fail> {
    let (tracked, others) = tokio::join!(
        runGitWithOptions(root, &["ls-files", "-c", "-d", "-s", "-t", "-z"], maxListBytes, true, listTimeout, true, None),
        runGitWithOptions(root, &["ls-files", "-o", "--exclude-standard", "-z"], maxListBytes, true, listTimeout, true, None),
    );
    let tracked = match tracked {
        Ok(out) if out.code == Some(0) => out,
        Ok(_) | Err(GitRunError::NotFound) => return Ok(None),
        Err(GitRunError::Timeout) => {
            return Err(TurnError::new(StatusCode::GATEWAY_TIMEOUT, "读取工程文件超时").into());
        }
        Err(GitRunError::Failed) => return Err(super::super::unavailable()),
    };
    let mut files = trackedFiles(&tracked.stdout, tracked.truncated);
    let mut truncated = tracked.truncated;
    // 未跟踪文件要扫工作区，可能超时；此时仍给出已跟踪的部分并标明不完整。
    match others {
        Ok(out) if out.code == Some(0) => {
            truncated |= out.truncated;
            // 以 `/` 结尾的是嵌套的其他仓库
            let mut found = records(&out.stdout, out.truncated)
                .filter(|path| !path.ends_with('/') && !internal(path))
                .map(str::to_owned)
                .collect::<Vec<_>>();
            truncated |= found.len() > maxFiles;
            found.truncate(maxFiles);
            files.extend(withoutLinks(root, found).await?);
        }
        _ => truncated = true,
    }
    Ok((!files.is_empty()).then_some((files, truncated)))
}

/// 未跟踪的符号链接不能当文件打开。
/// ACT: WSL 工程经网络路径逐个读属性很慢，不做这项核对，误列的链接打开时由文件接口拒绝。
async fn withoutLinks(root: &Path, mut files: Vec<String>) -> Result<Vec<String>, Fail> {
    if files.is_empty() || coda_core::path::parseWslUncPath(root).is_some() {
        return Ok(files);
    }
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        files.retain(|path| fs::symlink_metadata(root.join(path)).is_ok_and(|meta| meta.is_file()));
        files
    })
    .await
    .map_err(|_| super::super::unavailable())
}

/// 逐层遍历，浅层文件先列出；不进入符号链接，读不了的子目录跳过。
fn walk(root: &Path) -> Result<(Vec<String>, bool), Fail> {
    let deadline = Instant::now() + walkTimeout;
    let mut dirs = VecDeque::from([(root.to_owned(), String::new())]);
    let mut files = Vec::new();
    let mut visited = 0;
    while let Some((dir, prefix)) = dirs.pop_front() {
        visited += 1;
        if visited > maxWalkDirs || Instant::now() > deadline {
            return Ok((files, true));
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if prefix.is_empty() => return Err(fsPath::ioFail(error)),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else { continue };
            let path = format!("{prefix}{name}");
            if kind.is_file() {
                if files.len() >= maxFiles {
                    return Ok((files, true));
                }
                files.push(path);
            } else if kind.is_dir() && !skippedDirs.contains(&name.as_str()) && !internal(&path) {
                dirs.push_back((entry.path(), path + "/"));
            }
        }
    }
    Ok((files, false))
}

async fn list(root: PathBuf) -> Result<Out, Fail> {
    let (mut files, mut truncated) = match gitFiles(&root).await? {
        Some(found) => found,
        None => tokio::task::spawn_blocking(move || walk(&root))
            .await
            .map_err(|_| super::super::unavailable())??,
    };
    // 已跟踪的排在前面，超出上限时先舍弃未跟踪的
    truncated |= files.len() > maxFiles;
    files.truncate(maxFiles);
    files.sort_unstable();
    Ok(Out::Data(json!({ "files": files, "truncated": truncated })))
}

pub(super) async fn handle(control: &Control, caller: &Caller, parts: &Parts) -> Result<Out, Fail> {
    let query = queryMap(parts);
    strictObject(&query, &["directory"])?;
    let directory = text(&query, "directory", 1, 4096)?;
    list(fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?).await
}
