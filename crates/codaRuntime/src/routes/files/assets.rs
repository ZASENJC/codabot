//! 全局素材库（`<data>/assets`），对照 `utils/assets/index.ts` 与 `routes/assets/*`。
//! ACT: 素材检索分页游标仍在 Bun 内存里并持有目录读锁，原生改名或删除该目录时关不掉它，
//! 最长 60 秒内返回 409 `EBUSY`；检索迁入原生后一并解决。
use super::{
    super::{Fail, text},
    Op, Out, Scope, blocking, choice,
    fsPath::{self, badRequest, coded, fail, ioFail},
    rawBody, sendFile,
};
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
};
use icu_collator::{
    Collator, CollatorBorrowed, CollatorPreferences, options::CollatorOptions,
    preferences::CollationNumericOrdering,
};
use serde_json::{Map, Value, json};
use std::{
    cmp::Ordering,
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

const maxAssetBytes: usize = 100 * 1024 * 1024;

static collator: LazyLock<Option<CollatorBorrowed<'static>>> = LazyLock::new(|| {
    let mut preferences = CollatorPreferences::from(icu_locale_core::locale!("zh-CN"));
    preferences.numeric_ordering = Some(CollationNumericOrdering::True);
    Collator::try_new(preferences, CollatorOptions::default()).ok()
});

/// 对应 `localeCompare(b, "zh-CN", { numeric: true })`。
pub(super) fn compareNames(a: &str, b: &str) -> Ordering {
    collator
        .as_ref()
        .map_or_else(|| a.cmp(b), |c| c.compare(a, b))
}

fn assetsRoot(data: &Path) -> Result<PathBuf, Fail> {
    let directory = data.join("assets");
    if !directory.exists() {
        fs::create_dir_all(&directory).map_err(ioFail)?;
    }
    fsPath::canonical(&directory)
}

fn assetPath(root: &Path, path: &str) -> Result<PathBuf, Fail> {
    let target = fsPath::resolve(root, path, false)?;
    fsPath::protectRoot(root, &target)?;
    Ok(target)
}

fn entries(root: &Path, directory: &Path) -> Result<Vec<Value>, Fail> {
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).map_err(ioFail)? {
        let entry = entry.map_err(ioFail)?;
        let kind = entry.file_type().map_err(ioFail)?;
        if kind.is_file() || kind.is_dir() {
            found.push((
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
                kind.is_dir(),
            ));
        }
    }
    found.sort_by(|a, b| compareNames(&a.0, &b.0));
    found
        .into_iter()
        .map(|(name, path, isDirectory)| {
            let mut value = json!({
                "name": name,
                "path": fsPath::relative(root, &path),
                "type": if isDirectory { "directory" } else { "file" },
            });
            if isDirectory {
                value["children"] = Value::Array(entries(root, &path)?);
            }
            Ok(value)
        })
        .collect()
}

pub(super) fn handle(op: Op, scope: &Scope, input: &Map<String, Value>) -> Result<Out, Fail> {
    if op == Op::AssetList {
        let root = assetsRoot(&scope.data)?;
        let _guard = fsPath::readLock(&root)?;
        return Ok(Out::Data(json!({"entries": entries(&root, &root)?})));
    }
    let requested = text(input, "path", 1, 4096)?;
    let target = match op {
        Op::AssetRename => Some(text(input, "target", 1, 4096)?),
        _ => None,
    };
    let root = assetsRoot(&scope.data)?;
    let source = assetPath(&root, requested)?;
    match target {
        Some(target) => {
            let resolved = assetPath(&root, target)?;
            // 保留请求里的大小写：解析结果取父目录，文件名取请求值。
            let destination = match (
                resolved.parent(),
                fsPath::lexical(&root, target).file_name(),
            ) {
                (Some(parent), Some(name)) => parent.join(name),
                _ => resolved.clone(),
            };
            let _guard = fsPath::writeLock(&[&source, &destination])?;
            if fs::symlink_metadata(&source).map_err(ioFail)?.is_dir()
                && source != destination
                && fsPath::isWithin(&source, &destination)
            {
                return Err(fail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "不能把素材文件夹移动到自身的子目录",
                ));
            }
            fsPath::rename(&source, &destination)?;
        }
        None => {
            let _guard = fsPath::writeLock(&[&source])?;
            if op == Op::AssetMkdir {
                fs::create_dir(&source).map_err(ioFail)?;
            } else {
                let info = fs::symlink_metadata(&source).map_err(ioFail)?;
                if info.is_dir() {
                    fs::remove_dir(&source).map_err(ioFail)?;
                } else if info.is_file() {
                    fs::remove_file(&source).map_err(ioFail)?;
                } else {
                    return Err(fail(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "只能删除普通素材文件或空文件夹",
                    ));
                }
            }
        }
    }
    Ok(Out::Data(Value::Null))
}

pub(super) async fn read(
    scope: Scope,
    parts: &Parts,
    input: Map<String, Value>,
) -> Result<Out, Fail> {
    let requested = text(&input, "path", 1, 4096)?.to_owned();
    let download = choice(&input, "download", &["true"])?.is_some();
    let path = blocking(move || {
        let root = assetsRoot(&scope.data)?;
        let path = assetPath(&root, &requested)?;
        if !fs::symlink_metadata(&path).map_err(ioFail)?.is_file() {
            return Err(coded(StatusCode::BAD_REQUEST, "只能读取文件", "ENOTFILE"));
        }
        Ok(path)
    })
    .await?;
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if download {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if let Some(value) = name.and_then(|name| sendFile::attachment(&name)) {
            headers.insert(header::CONTENT_DISPOSITION, value);
        }
    }
    sendFile::send(path, &parts.method, &parts.headers, headers)
        .await
        .map(Out::Raw)
}

pub(super) async fn save(scope: Scope, parts: &Parts, body: Body) -> Result<Out, Fail> {
    let query = super::super::queryMap(parts);
    let requested = text(&query, "path", 1, 4096)?.to_owned();
    let bytes = rawBody(parts, body, maxAssetBytes).await?;
    blocking(move || {
        if bytes.len() > maxAssetBytes {
            return Err(badRequest("素材文件不能超过 100 MB"));
        }
        let root = assetsRoot(&scope.data)?;
        let path = assetPath(&root, &requested)?;
        let _guard = fsPath::writeLock(&[&path])?;
        fsPath::writeAtomic(&path, &bytes, true)?;
        Ok(Out::Data(Value::Null))
    })
    .await
}
