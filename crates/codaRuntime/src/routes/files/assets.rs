//! 全局素材库（`<data>/assets`），对照 `utils/assets/index.ts` 与 `routes/assets/*`。
//! 业务方法（`readFile`、`writeFile`、`createDirectory`、`moveAsset`、`removeAsset`、`queryAssets`）
//! 同时供 HTTP 素材路由（N4-B）与插件 `assets` 服务桥（N2-B）复用，边界由调用方传入的根目录决定。
//! ACT: Bun 侧未迁移前仍可能持有独立的检索游标，原生改名/删除时只能失效本进程内的原生游标。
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
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(crate) const maxAssetBytes: usize = 100 * 1024 * 1024;
const maxQueryDepth: usize = 64;
const maxQueryCursors: usize = 4;
const maxQueryScanPerPage: usize = 2000;
const queryCursorTtl: Duration = Duration::from_secs(60);

static collator: LazyLock<Option<CollatorBorrowed<'static>>> = LazyLock::new(|| {
    let mut preferences = CollatorPreferences::from(icu_locale_core::locale!("zh-CN"));
    preferences.numeric_ordering = Some(CollationNumericOrdering::True);
    Collator::try_new(preferences, CollatorOptions::default()).ok()
});

struct QueryCursor {
    key: String,
    directory: PathBuf,
    entries: Vec<WalkEntry>,
    offset: usize,
    touched: Instant,
}

struct WalkEntry {
    name: String,
    path: String,
    isDir: bool,
    dataType: Option<&'static str>,
}

static queryCursors: LazyLock<Mutex<HashMap<String, QueryCursor>>> =
    LazyLock::new(Default::default);

pub(crate) struct AssetFile {
    pub path: String,
    pub bytes: Vec<u8>,
    pub revision: String,
}

pub(crate) struct AssetWritten {
    pub path: String,
    pub revision: String,
}

pub(crate) struct AssetPage {
    pub items: Vec<Value>,
    pub nextCursor: Option<String>,
}

/// 对应 `localeCompare(b, "zh-CN", { numeric: true })`。
pub(in crate::routes) fn compareNames(a: &str, b: &str) -> Ordering {
    collator
        .as_ref()
        .map_or_else(|| a.cmp(b), |c| c.compare(a, b))
}

pub(in crate::routes) fn assetsRoot(data: &Path) -> Result<PathBuf, Fail> {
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

fn sha256Hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn readRegularBytes(path: &Path) -> Result<Vec<u8>, Fail> {
    let info = fs::symlink_metadata(path).map_err(ioFail)?;
    if !info.is_file() {
        return Err(coded(
            StatusCode::BAD_REQUEST,
            "只能读取普通素材文件",
            "ENOTFILE",
        ));
    }
    if info.len() > maxAssetBytes as u64 {
        return Err(badRequest("素材文件不能超过 100 MB"));
    }
    let bytes = fs::read(path).map_err(ioFail)?;
    if bytes.len() > maxAssetBytes {
        return Err(badRequest("素材文件不能超过 100 MB"));
    }
    Ok(bytes)
}

fn invalidateCursors(path: &Path) {
    let mut cursors = queryCursors.lock();
    cursors.retain(|_, cursor| {
        !fsPath::isWithin(path, &cursor.directory) && !fsPath::isWithin(&cursor.directory, path)
    });
}

/// 对应 `packages/contracts/src/documentFormats.ts` 的 `getDocumentMimeType`。
pub(crate) fn documentMimeType(path: &str) -> Option<&'static str> {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)?;
    Some(match ext.as_str() {
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "docm" => "application/vnd.ms-word.document.macroenabled.12",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsm" => "application/vnd.ms-excel.sheet.macroenabled.12",
        "xlsb" => "application/vnd.ms-excel.sheet.binary.macroenabled.12",
        "ppt" | "pps" | "pot" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "pptm" => "application/vnd.ms-powerpoint.presentation.macroenabled.12",
        "ppsx" => "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
        "ppsm" => "application/vnd.ms-powerpoint.slideshow.macroenabled.12",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "rtf" => "application/rtf",
        "epub" => "application/epub+zip",
        "csv" => "text/csv",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

fn textMimeType(path: &str) -> Option<&'static str> {
    let filename = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    if matches!(
        filename.as_str(),
        "readme" | "license" | "licence" | "notice" | "changelog" | "authors" | "copying"
    ) {
        return Some("text/plain");
    }
    if matches!(
        filename.as_str(),
        "dockerfile"
            | "makefile"
            | "gemfile"
            | ".gitignore"
            | ".gitattributes"
            | ".editorconfig"
            | ".npmrc"
            | ".env"
    ) || filename.starts_with(".env.")
    {
        return Some("text/x-config");
    }
    let ext = Path::new(&filename)
        .extension()
        .and_then(|s| s.to_str())?;
    Some(match ext {
        "txt" | "text" => "text/plain",
        "log" => "text/x-log",
        "html" | "htm" => "text/html",
        "xhtml" => "application/xhtml+xml",
        "md" | "markdown" => "text/markdown",
        "mdx" => "text/mdx",
        "rst" => "text/x-rst",
        "adoc" => "text/asciidoc",
        "json" | "ipynb" => "application/json",
        "jsonc" => "application/jsonc",
        "json5" => "application/json5",
        "jsonl" | "ndjson" => "application/x-ndjson",
        "xml" | "xsd" => "application/xml",
        "xsl" | "xslt" => "application/xslt+xml",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "ini" | "cfg" => "text/x-ini",
        "conf" => "text/x-config",
        "env" => "text/x-env",
        "properties" => "text/x-properties",
        "js" | "mjs" | "cjs" => "text/javascript",
        "jsx" => "text/jsx",
        "ts" | "mts" | "cts" => "text/typescript",
        "tsx" => "text/tsx",
        "vue" => "text/x-vue",
        "svelte" => "text/x-svelte",
        "astro" => "text/x-astro",
        "css" => "text/css",
        "scss" => "text/x-scss",
        "sass" => "text/x-sass",
        "less" => "text/x-less",
        "py" | "pyw" => "text/x-python",
        "java" => "text/x-java",
        "kt" | "kts" => "text/x-kotlin",
        "cs" => "text/x-csharp",
        "c" | "h" => "text/x-c",
        "cpp" | "cxx" | "cc" | "hpp" => "text/x-c++",
        "go" => "text/x-go",
        "rs" => "text/x-rust",
        "rb" => "text/x-ruby",
        "php" => "text/x-php",
        "swift" => "text/x-swift",
        "m" => "text/x-objectivec",
        "mm" => "text/x-objectivec++",
        "sh" | "bash" | "zsh" => "text/x-shellscript",
        "ps1" | "psm1" => "text/x-powershell",
        "bat" | "cmd" => "text/x-bat",
        "sql" => "application/sql",
        "graphql" | "gql" => "application/graphql",
        "proto" => "text/x-protobuf",
        "lua" => "text/x-lua",
        "r" => "text/x-r",
        "dart" => "text/x-dart",
        "tex" => "text/x-tex",
        "bib" => "text/x-bibtex",
        "srt" => "application/x-subrip",
        "vtt" => "text/vtt",
        "tsv" => "text/tab-separated-values",
        "diff" | "patch" => "text/x-diff",
        _ => return None,
    })
}

/// 对应 `packages/contracts/src/agent/mentionSources.ts` 的 `mentionAssetType`。
pub(crate) fn mentionAssetType(path: &str) -> (&'static str, &'static str) {
    if let Some(mime) = documentMimeType(path) {
        return (mime, "FILE");
    }
    if let Some(mime) = textMimeType(path) {
        return (mime, "STRING");
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "apng" => "image/apng",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "ogv" => "video/ogg",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        _ => return ("application/octet-stream", "FILE"),
    };
    let dataType = if mime.starts_with("image/") {
        "IMAGE"
    } else if mime.starts_with("video/") {
        "VIDEO"
    } else if mime.starts_with("audio/") {
        "AUDIO"
    } else {
        "STRING"
    };
    (mime, dataType)
}

/// 读取全局素材文件正文及 SHA-256 修订摘要。
pub(crate) fn readFile(data: &Path, path: &str) -> Result<AssetFile, Fail> {
    let root = assetsRoot(data)?;
    let target = assetPath(&root, path)?;
    let _guard = fsPath::readLock(&target)?;
    let bytes = readRegularBytes(&target)?;
    let revision = sha256Hex(&bytes);
    Ok(AssetFile {
        path: fsPath::relative(&root, &target),
        bytes,
        revision,
    })
}

/// 新建或按修订摘要替换全局素材文件；`revision` 为 `None` 时独占新建，绝不覆盖已有文件。
pub(crate) fn writeFile(
    data: &Path,
    path: &str,
    bytes: &[u8],
    revision: Option<&str>,
) -> Result<AssetWritten, Fail> {
    if bytes.len() > maxAssetBytes {
        return Err(badRequest("素材文件不能超过 100 MB"));
    }
    let root = assetsRoot(data)?;
    let target = assetPath(&root, path)?;
    let _guard = fsPath::writeLock(&[&target])?;
    if let Some(expected) = revision {
        let current = sha256Hex(&readRegularBytes(&target)?);
        if !current.eq_ignore_ascii_case(expected) {
            return Err(coded(
                StatusCode::CONFLICT,
                "素材已被修改，请重新读取后再更新",
                "ESTALE",
            ));
        }
    }
    fsPath::writeAtomic(&target, bytes, revision.is_none())?;
    Ok(AssetWritten {
        path: fsPath::relative(&root, &target),
        revision: sha256Hex(bytes),
    })
}

/// 新建全局素材文件夹（单层，不递归）。
pub(crate) fn createDirectory(data: &Path, path: &str) -> Result<(), Fail> {
    let root = assetsRoot(data)?;
    let target = assetPath(&root, path)?;
    let _guard = fsPath::writeLock(&[&target])?;
    fs::create_dir(&target).map_err(ioFail)
}

/// 移动或重命名全局素材（保留请求里的文件名大小写，不覆盖目标）。
pub(crate) fn moveAsset(data: &Path, path: &str, target: &str) -> Result<(), Fail> {
    let root = assetsRoot(data)?;
    let source = assetPath(&root, path)?;
    let resolved = assetPath(&root, target)?;
    let destination = match (
        resolved.parent(),
        fsPath::lexical(&root, target).file_name(),
    ) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => resolved.clone(),
    };
    let _guard = fsPath::writeLock(&[&source, &destination])?;
    if fs::symlink_metadata(&source).map_err(ioFail)?.is_dir() {
        if source != destination && fsPath::isWithin(&source, &destination) {
            return Err(fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "不能把素材文件夹移动到自身的子目录",
            ));
        }
        invalidateCursors(&source);
        invalidateCursors(&destination);
    }
    fsPath::rename(&source, &destination)
}

/// 删除单个普通素材文件或空文件夹。
pub(crate) fn removeAsset(data: &Path, path: &str) -> Result<(), Fail> {
    let root = assetsRoot(data)?;
    let target = assetPath(&root, path)?;
    let _guard = fsPath::writeLock(&[&target])?;
    let info = fs::symlink_metadata(&target).map_err(ioFail)?;
    if info.is_dir() {
        invalidateCursors(&target);
        fs::remove_dir(&target).map_err(ioFail)
    } else if info.is_file() {
        fs::remove_file(&target).map_err(ioFail)
    } else {
        Err(fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "只能删除普通素材文件或空文件夹",
        ))
    }
}

fn walkQuery(
    root: &Path,
    rel: &str,
    recursive: bool,
    depth: usize,
    out: &mut Vec<WalkEntry>,
) -> Result<(), Fail> {
    if depth > maxQueryDepth {
        return Ok(());
    }
    let resolved = fsPath::resolve(root, rel, false)?;
    let mut rows = Vec::new();
    for entry in fs::read_dir(&resolved).map_err(ioFail)? {
        let entry = entry.map_err(ioFail)?;
        let kind = entry.file_type().map_err(ioFail)?;
        if kind.is_file() || kind.is_dir() {
            rows.push((
                entry.file_name().to_string_lossy().into_owned(),
                kind.is_dir(),
            ));
        }
    }
    rows.sort_by(|a, b| compareNames(&a.0, &b.0));
    for (name, isDir) in rows {
        let relativePath = if !rel.is_empty() && rel != "." {
            format!("{rel}/{name}")
        } else {
            name.clone()
        };
        let dataType = (!isDir).then(|| mentionAssetType(&name).1);
        out.push(WalkEntry {
            name,
            path: relativePath.clone(),
            isDir,
            dataType,
        });
        if recursive && isDir {
            walkQuery(root, &relativePath, true, depth + 1, out)?;
        }
    }
    Ok(())
}

/// 分页查询全局素材库，对齐 `utils/assets/index.ts` 的 `queryAssets`。
pub(crate) fn queryAssets(
    data: &Path,
    path: Option<&str>,
    query: Option<&str>,
    cursor: Option<&str>,
    limit: Option<usize>,
) -> Result<AssetPage, Fail> {
    let root = assetsRoot(data)?;
    let rel = path.filter(|p| !p.is_empty()).unwrap_or(".");
    let resolved = fsPath::resolve(&root, rel, false)?;
    let normalizedQuery = query.unwrap_or("").trim().to_lowercase();
    let key = json!([root.to_string_lossy(), rel, normalizedQuery]).to_string();
    let pageLimit = limit.unwrap_or(20).clamp(1, 50);

    let _guard = fsPath::readLock(&resolved)?;
    let now = Instant::now();
    let mut store = queryCursors.lock();
    store.retain(|_, c| now.duration_since(c.touched) <= queryCursorTtl);

    let id = match cursor {
        Some(raw) => {
            let Some((cid, expectedOffset)) = raw.split_once(':') else {
                return Err(fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"));
            };
            let Some(existing) = store.get(cid) else {
                return Err(fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"));
            };
            if existing.key != key || existing.offset.to_string() != expectedOffset {
                return Err(fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"));
            }
            cid.to_owned()
        }
        None => {
            let mut walked = Vec::new();
            walkQuery(&root, rel, !normalizedQuery.is_empty(), 0, &mut walked)?;
            let id = Uuid::new_v4().to_string();
            if store.len() >= maxQueryCursors
                && let Some(oldest) = store
                    .iter()
                    .min_by_key(|(_, c)| c.touched)
                    .map(|(k, _)| k.clone())
            {
                store.remove(&oldest);
            }
            store.insert(
                id.clone(),
                QueryCursor {
                    key,
                    directory: resolved,
                    entries: walked,
                    offset: 0,
                    touched: now,
                },
            );
            id
        }
    };

    let Some(entry) = store.get_mut(&id) else {
        return Err(fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"));
    };
    let mut items = Vec::new();
    let mut scanned = 0usize;
    while scanned < maxQueryScanPerPage
        && items.len() < pageLimit
        && entry.offset < entry.entries.len()
    {
        let item = &entry.entries[entry.offset];
        entry.offset += 1;
        scanned += 1;
        let matched = normalizedQuery.is_empty()
            || (!item.isDir
                && format!("{} {}", item.name, item.path)
                    .to_lowercase()
                    .contains(&normalizedQuery));
        if matched {
            let mut row = json!({
                "name": item.name,
                "path": item.path,
                "type": if item.isDir { "directory" } else { "file" },
            });
            if let Some(dt) = item.dataType {
                row["dataType"] = json!(dt);
            }
            items.push(row);
        }
    }
    let done = entry.offset >= entry.entries.len();
    let nextCursor = if done {
        store.remove(&id);
        None
    } else {
        entry.touched = Instant::now();
        Some(format!("{id}:{}", entry.offset))
    };
    Ok(AssetPage { items, nextCursor })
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
    match op {
        Op::AssetRename => {
            let target = text(input, "target", 1, 4096)?;
            moveAsset(&scope.data, requested, target)?;
        }
        Op::AssetMkdir => createDirectory(&scope.data, requested)?,
        _ => removeAsset(&scope.data, requested)?,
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
        writeFile(&scope.data, &requested, &bytes, None)?;
        Ok(Out::Data(Value::Null))
    })
    .await
}
