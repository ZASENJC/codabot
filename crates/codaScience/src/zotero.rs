use crate::{
    error::{ScienceError, ScienceResult},
    sources::normalizeDoi,
    workspace::isSymlinkMeta,
};
use regex::Regex;
use reqwest::{Client, redirect::Policy};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs, io,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};
use tempfile::TempDir;

const sensitiveZoteroPathSegments: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".gpg",
    ".aws",
    ".coda",
    ".kube",
    ".azure",
    ".gcloud",
    ".docker",
    ".git",
    ".hg",
    ".svn",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".password-store",
    ".helm",
    ".terraform",
    ".vault-token",
    ".mozilla",
    ".chrome",
    ".env",
];

fn isValidAttachmentKey(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key != "."
        && key != ".."
        && !key.contains("..")
        && !key.contains(['/', '\\', '\0', ':'])
        && !key.chars().any(char::is_control)
}

fn isValidStorageFileName(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0', ':'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn isSensitivePathSegment(seg: &str) -> bool {
    let lower = seg.trim().to_ascii_lowercase();
    sensitiveZoteroPathSegments.iter().any(|s| *s == lower) || lower.starts_with(".env.")
}

fn hasPdfExtension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

fn validatePathNoSensitiveSegments(path: &Path) -> ScienceResult<()> {
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                return Err(ScienceError::forbidden("Zotero 附件路径禁止包含 .."));
            }
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    ScienceError::forbidden("Zotero 附件路径包含无效 UTF-8 片段")
                })?;
                if isSensitivePathSegment(s) {
                    return Err(ScienceError::forbidden(format!(
                        "Zotero 附件路径禁止访问敏感目录或文件：{s}"
                    )));
                }
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    Ok(())
}

fn validateExternalPdfCandidateSyntax(path: &Path) -> ScienceResult<()> {
    if !path.is_absolute() {
        return Err(ScienceError::forbidden("Zotero 外部链接附件必须是绝对路径"));
    }
    if !hasPdfExtension(path) {
        return Err(ScienceError::forbidden("Zotero 外部链接附件仅允许 .pdf 文件"));
    }
    validatePathNoSensitiveSegments(path)
}

static zoteroPrefRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"user_pref\(\s*"extensions\.zotero\.dataDir"\s*,\s*"((?:[^"\\]|\\.)*)"\s*\)"#)
        .expect("static zotero pref regex")
});

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroCollection {
    pub collectionKey: String,
    pub name: String,
    pub parentKey: Option<String>,
    pub itemCount: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroAttachment {
    pub attachmentKey: String,
    pub linkMode: i64,
    pub contentType: Option<String>,
    pub rawPath: Option<String>,
    pub resolvedPath: Option<String>,
    pub exists: bool,
    pub sizeBytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroItem {
    pub itemKey: String,
    pub itemType: String,
    pub title: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub venue: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub abstractText: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub collections: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<ZoteroAttachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroStatus {
    pub available: bool,
    pub dataDir: Option<String>,
    pub runningLocalApi: bool,
    pub collectionCount: usize,
    pub itemCount: usize,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroSearchResponse {
    pub dataDir: String,
    pub runningLocalApi: bool,
    pub collections: Vec<ZoteroCollection>,
    pub items: Vec<ZoteroItem>,
}

fn unescapeJsString(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn pushProfileCandidate(
    profilesRoot: &Path,
    rawPath: Option<String>,
    isRelative: bool,
    isDefault: bool,
    preferred: &mut Vec<PathBuf>,
    others: &mut Vec<PathBuf>,
) {
    let Some(raw) = rawPath else {
        return;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let resolved = if isRelative {
        let rel = Path::new(trimmed);
        if rel.is_absolute() || rel.components().any(|c| matches!(c, Component::ParentDir)) {
            None
        } else {
            Some(profilesRoot.join(rel))
        }
    } else {
        let abs = PathBuf::from(trimmed);
        abs.is_absolute().then_some(abs)
    };
    if let Some(dir) = resolved {
        let target = if isDefault { preferred } else { others };
        if !target.contains(&dir) {
            target.push(dir);
        }
    }
}

#[cfg(target_os = "linux")]
fn readProfileDirsFromIni(profilesRoot: &Path) -> Vec<PathBuf> {
    let Ok(content) = fs::read_to_string(profilesRoot.join("profiles.ini")) else {
        return Vec::new();
    };
    let mut preferred = Vec::new();
    let mut others = Vec::new();
    let mut curPath: Option<String> = None;
    let mut curIsRelative = true;
    let mut curIsDefault = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            pushProfileCandidate(
                profilesRoot,
                curPath.take(),
                curIsRelative,
                curIsDefault,
                &mut preferred,
                &mut others,
            );
            curIsRelative = true;
            curIsDefault = false;
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("Path") {
                curPath = Some(val.to_owned());
            } else if key.eq_ignore_ascii_case("IsRelative") {
                curIsRelative = val != "0";
            } else if key.eq_ignore_ascii_case("Default") {
                curIsDefault = val == "1";
            }
        }
    }
    pushProfileCandidate(
        profilesRoot,
        curPath.take(),
        curIsRelative,
        curIsDefault,
        &mut preferred,
        &mut others,
    );
    for dir in others {
        if !preferred.contains(&dir) {
            preferred.push(dir);
        }
    }
    preferred
}

fn readCustomDataDirFromPrefs(profilesRoot: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    let profileDirs = {
        let mut profileDirs = readProfileDirsFromIni(profilesRoot);
        if let Ok(entries) = fs::read_dir(profilesRoot) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && !profileDirs.contains(&path) {
                    profileDirs.push(path);
                }
            }
        }
        profileDirs
    };
    #[cfg(not(target_os = "linux"))]
    let profileDirs: Vec<PathBuf> = fs::read_dir(profilesRoot)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    for profileDir in profileDirs {
        let prefs = profileDir.join("prefs.js");
        if !prefs.is_file() {
            continue;
        }
        let Ok(content) = fs::read_to_string(&prefs) else {
            continue;
        };
        if let Some(cap) = zoteroPrefRegex.captures(&content) {
            let unescaped = unescapeJsString(&cap[1]);
            let candidate = PathBuf::from(unescaped);
            if candidate.is_absolute() && candidate.join("zotero.sqlite").is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn detectZoteroDataDir(explicitDir: Option<&Path>) -> ScienceResult<PathBuf> {
    if let Some(dir) = explicitDir {
        if !dir.is_absolute() {
            return Err(ScienceError::bad("Zotero 数据目录必须是绝对路径"));
        }
        let canon = dunce::canonicalize(dir)
            .map_err(|_| ScienceError::notFound("指定的 Zotero 数据目录不存在"))?;
        if !canon.join("zotero.sqlite").is_file() {
            return Err(ScienceError::notFound("指定目录下未找到 zotero.sqlite"));
        }
        return Ok(canon);
    }

    let home = std::env::home_dir()
        .ok_or_else(|| ScienceError::notFound("无法解析用户主目录以探测 Zotero"))?;

    let profileRoots = {
        // 标明元素类型：Android 等没有 Zotero 安装位置的平台上下面一项都不加，否则推断不出 Vec 的元素类型。
        #[allow(unused_mut)]
        let mut roots: Vec<PathBuf> = Vec::with_capacity(if cfg!(target_os = "linux") { 3 } else { 2 });
        #[cfg(target_os = "macos")]
        roots.push(home.join("Library/Application Support/Zotero/Profiles"));
        #[cfg(target_os = "linux")]
        {
            roots.push(home.join(".zotero/zotero"));
            roots.push(home.join(".var/app/org.zotero.Zotero/.zotero/zotero"));
            roots.push(home.join("snap/zotero-snap/common/.zotero/zotero"));
        }
        #[cfg(windows)]
        if let Some(appdata) = std::env::var_os("APPDATA") {
            roots.push(PathBuf::from(appdata).join("Zotero/Zotero/Profiles"));
        }
        roots
    };

    for profilesDir in profileRoots {
        if let Some(found) = readCustomDataDirFromPrefs(&profilesDir) {
            return Ok(dunce::canonicalize(found)?);
        }
    }

    let defaultDataDirs = {
        #[allow(unused_mut)]
        let mut dirs = vec![home.join("Zotero")];
        #[cfg(target_os = "linux")]
        {
            dirs.push(home.join(".var/app/org.zotero.Zotero/Zotero"));
            dirs.push(home.join(".var/app/org.zotero.Zotero/data/zotero"));
            dirs.push(home.join("snap/zotero-snap/common/Zotero"));
        }
        dirs
    };

    for defaultDir in defaultDataDirs {
        if defaultDir.join("zotero.sqlite").is_file() {
            return Ok(dunce::canonicalize(defaultDir)?);
        }
    }

    let notFoundMsg = if cfg!(target_os = "linux") {
        "未探测到本机 Zotero 数据目录（已检查配置目录、~/Zotero 及 Flatpak / Snap 默认目录）"
    } else {
        "未探测到本机 Zotero 数据目录（已检查配置目录与 ~/Zotero）"
    };
    Err(ScienceError::notFound(notFoundMsg))
}

struct ZoteroSnapshot {
    _tempDir: TempDir,
    conn: Connection,
    dataDir: PathBuf,
}

fn openZoteroSnapshot(dataDir: &Path) -> ScienceResult<ZoteroSnapshot> {
    let tempDir = TempDir::new()?;
    let srcDb = dataDir.join("zotero.sqlite");
    if !srcDb.is_file() {
        return Err(ScienceError::notFound("未找到 zotero.sqlite"));
    }
    let dstDb = tempDir.path().join("zotero.sqlite");
    fs::copy(&srcDb, &dstDb)?;
    for suffix in ["-wal", "-shm"] {
        let srcSide = dataDir.join(format!("zotero.sqlite{suffix}"));
        if srcSide.is_file() {
            let dstSide = tempDir.path().join(format!("zotero.sqlite{suffix}"));
            let _ = fs::copy(&srcSide, &dstSide);
        }
    }
    let conn = Connection::open_with_flags(&dstDb, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    Ok(ZoteroSnapshot {
        _tempDir: tempDir,
        conn,
        dataDir: dataDir.to_path_buf(),
    })
}

/// 仅限对本机 `127.0.0.1:23119` 做 800ms 只读状态探测，确认 Zotero 本地接口是否运行。
/// 工作区 `reqwest` 启用了 `rustls-no-provider`，须显式传入空根证书的 `ring` TLS 配置避免建客户端时 panic。
pub async fn probeZoteroLocalApi() -> bool {
    let Ok(tls) = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map(|b| {
        b.with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth()
    }) else {
        return false;
    };
    let Ok(client) = Client::builder()
        .tls_backend_preconfigured(tls)
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_millis(800))
        .build()
    else {
        return false;
    };
    for path in ["/api/ping", "/connector/ping"] {
        let url = format!("http://127.0.0.1:23119{path}");
        if let Ok(resp) = client.get(&url).send().await
            && resp.status().is_success()
        {
            return true;
        }
    }
    false
}

pub async fn zoteroStatus(explicitDir: Option<&Path>) -> ZoteroStatus {
    let runningLocalApi = probeZoteroLocalApi().await;
    let Ok(dataDir) = detectZoteroDataDir(explicitDir) else {
        return ZoteroStatus {
            available: false,
            dataDir: None,
            runningLocalApi,
            collectionCount: 0,
            itemCount: 0,
            message: Some("未发现本机 Zotero 数据目录".to_owned()),
        };
    };
    let dirStr = dataDir.to_string_lossy().into_owned();
    let snap = tokio::task::spawn_blocking(move || -> ScienceResult<(usize, usize)> {
        let s = openZoteroSnapshot(&dataDir)?;
        let cols: usize = s
            .conn
            .query_row("select count(*) from collections", [], |r| r.get(0))?;
        let items: usize = s.conn.query_row(
            "select count(*) from items i join itemTypes t on t.itemTypeID = i.itemTypeID where i.itemID not in (select itemID from deletedItems) and t.typeName not in ('attachment', 'note', 'annotation')",
            [],
            |r| r.get(0),
        )?;
        Ok((cols, items))
    })
    .await;

    match snap {
        Ok(Ok((collectionCount, itemCount))) => ZoteroStatus {
            available: true,
            dataDir: Some(dirStr),
            runningLocalApi,
            collectionCount,
            itemCount,
            message: None,
        },
        Ok(Err(err)) => ZoteroStatus {
            available: false,
            dataDir: Some(dirStr),
            runningLocalApi,
            collectionCount: 0,
            itemCount: 0,
            message: Some(err.message),
        },
        Err(_) => ZoteroStatus {
            available: false,
            dataDir: Some(dirStr),
            runningLocalApi,
            collectionCount: 0,
            itemCount: 0,
            message: Some("读取 Zotero 快照任务失败".to_owned()),
        },
    }
}

pub async fn queryZoteroLibrary(
    explicitDir: Option<&Path>,
    collectionKey: Option<&str>,
    query: Option<&str>,
    limit: usize,
) -> ScienceResult<ZoteroSearchResponse> {
    let dataDir = detectZoteroDataDir(explicitDir)?;
    let runningLocalApi = probeZoteroLocalApi().await;
    let colFilter = collectionKey
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let queryFilter = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let cappedLimit = limit.clamp(1, 200);
    let dataDirClone = dataDir.clone();

    let (collections, items) = tokio::task::spawn_blocking(move || {
        let snap = openZoteroSnapshot(&dataDirClone)?;
        let cols = loadCollections(&snap.conn)?;
        let items = loadItems(
            &snap.conn,
            &snap.dataDir,
            colFilter.as_deref(),
            queryFilter.as_deref(),
            cappedLimit,
        )?;
        Ok::<_, ScienceError>((cols, items))
    })
    .await
    .map_err(|_| ScienceError::internal("读取 Zotero 快照失败"))??;

    Ok(ZoteroSearchResponse {
        dataDir: dataDir.to_string_lossy().into_owned(),
        runningLocalApi,
        collections,
        items,
    })
}

fn loadCollections(conn: &Connection) -> ScienceResult<Vec<ZoteroCollection>> {
    let mut idToKey: HashMap<i64, String> = HashMap::new();
    {
        let mut stmt = conn.prepare("select collectionID, key from collections")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            idToKey.insert(row.get(0)?, row.get(1)?);
        }
    }

    let mut stmt = conn.prepare(
        "select c.collectionID, c.key, c.collectionName, c.parentCollectionID,
                (select count(*) from collectionItems ci
                 join items i on i.itemID = ci.itemID
                 join itemTypes t on t.itemTypeID = i.itemTypeID
                 where ci.collectionID = c.collectionID
                   and i.itemID not in (select itemID from deletedItems)
                   and t.typeName not in ('attachment', 'note', 'annotation'))
         from collections c
         order by c.collectionName collate nocase",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let parentId: Option<i64> = row.get(3)?;
        let count: i64 = row.get(4)?;
        out.push(ZoteroCollection {
            collectionKey: row.get(1)?,
            name: row.get(2)?,
            parentKey: parentId.and_then(|id| idToKey.get(&id).cloned()),
            itemCount: usize::try_from(count.max(0)).unwrap_or(0),
        });
    }
    Ok(out)
}

fn fieldsTableName(conn: &Connection) -> &'static str {
    let hasFieldsCombined: bool = conn
        .query_row(
            "select exists(select 1 from sqlite_master where type in ('table','view') and name = 'fieldsCombined')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if hasFieldsCombined {
        "fieldsCombined"
    } else {
        "fields"
    }
}

fn loadItems(
    conn: &Connection,
    dataDir: &Path,
    collectionKey: Option<&str>,
    query: Option<&str>,
    limit: usize,
) -> ScienceResult<Vec<ZoteroItem>> {
    let fieldsTbl = fieldsTableName(conn);
    let mut itemRows: Vec<(i64, String, String)> = Vec::new();

    if let Some(ck) = collectionKey {
        let mut stmt = conn.prepare(
            "select i.itemID, i.key, t.typeName
             from items i
             join itemTypes t on t.itemTypeID = i.itemTypeID
             join collectionItems ci on ci.itemID = i.itemID
             join collections c on c.collectionID = ci.collectionID
             where c.key = ?
               and i.itemID not in (select itemID from deletedItems)
               and t.typeName not in ('attachment', 'note', 'annotation')
             order by i.dateModified desc",
        )?;
        let mut rows = stmt.query([ck])?;
        while let Some(row) = rows.next()? {
            itemRows.push((row.get(0)?, row.get(1)?, row.get(2)?));
        }
    } else {
        let mut stmt = conn.prepare(
            "select i.itemID, i.key, t.typeName
             from items i
             join itemTypes t on t.itemTypeID = i.itemTypeID
             where i.itemID not in (select itemID from deletedItems)
               and t.typeName not in ('attachment', 'note', 'annotation')
             order by i.dateModified desc",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            itemRows.push((row.get(0)?, row.get(1)?, row.get(2)?));
        }
    }

    let queryLower = query.map(|q| q.to_ascii_lowercase());
    let mut items = Vec::new();

    let fieldSql = format!(
        "select f.fieldName, v.value
         from itemData id
         join {fieldsTbl} f on f.fieldID = id.fieldID
         join itemDataValues v on v.valueID = id.valueID
         where id.itemID = ?"
    );
    let mut fieldStmt = conn.prepare(&fieldSql)?;
    let mut creatorStmt = conn.prepare(
        "select c.firstName, c.lastName, c.fieldMode
         from itemCreators ic
         join creators c on c.creatorID = ic.creatorID
         where ic.itemID = ?
         order by ic.orderIndex asc",
    )?;
    let mut attachStmt = conn.prepare(
        "select ai.key, ia.linkMode, ia.contentType, ia.path
         from itemAttachments ia
         join items ai on ai.itemID = ia.itemID
         where ia.parentItemID = ?
           and ai.itemID not in (select itemID from deletedItems)",
    )?;
    let mut tagStmt = conn.prepare(
        "select t.name
         from itemTags it
         join tags t on t.tagID = it.tagID
         where it.itemID = ?
         order by t.name",
    )?;
    let mut colStmt = conn.prepare(
        "select c.key
         from collectionItems ci
         join collections c on c.collectionID = ci.collectionID
         where ci.itemID = ?",
    )?;

    for (itemId, itemKey, itemType) in itemRows {
        let mut fieldsMap: HashMap<String, String> = HashMap::new();
        {
            let mut rows = fieldStmt.query([itemId])?;
            while let Some(row) = rows.next()? {
                let k: String = row.get(0)?;
                let v: String = row.get(1)?;
                fieldsMap.insert(k, v);
            }
        }
        let title = fieldsMap
            .get("title")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| itemKey.clone());
        let authors: Vec<String> = creatorStmt
            .query_map([itemId], |row| {
                let first: Option<String> = row.get(0)?;
                let last: Option<String> = row.get(1)?;
                let mode: Option<i64> = row.get(2)?;
                Ok((first, last, mode))
            })?
            .filter_map(|r| r.ok())
            .filter_map(|(first, last, mode)| {
                let f = first.unwrap_or_default().trim().to_owned();
                let l = last.unwrap_or_default().trim().to_owned();
                if mode == Some(1) || f.is_empty() {
                    (!l.is_empty()).then_some(l)
                } else if l.is_empty() {
                    Some(f)
                } else {
                    Some(format!("{f} {l}"))
                }
            })
            .collect();

        let dateStr = fieldsMap.get("date").map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let year = dateStr.as_deref().and_then(extractYear);
        let venue = ["publicationTitle", "proceedingsTitle", "bookTitle", "university"]
            .iter()
            .find_map(|k| fieldsMap.get(*k))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let doi = fieldsMap.get("DOI").and_then(|s| normalizeDoi(s));
        let url = fieldsMap.get("url").map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let abstractText = fieldsMap
            .get("abstractNote")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        let tags: Vec<String> = tagStmt
            .query_map([itemId], |r| r.get::<_, String>(0))?
            .filter_map(|r| r.ok())
            .collect();

        if let Some(q) = queryLower.as_deref() {
            let haystack = format!(
                "{} {} {} {} {} {}",
                title.to_ascii_lowercase(),
                authors.join(" ").to_ascii_lowercase(),
                venue.as_deref().unwrap_or("").to_ascii_lowercase(),
                doi.as_deref().unwrap_or("").to_ascii_lowercase(),
                abstractText.as_deref().unwrap_or("").to_ascii_lowercase(),
                tags.join(" ").to_ascii_lowercase(),
            );
            if !q.split_whitespace().all(|tok| haystack.contains(tok)) {
                continue;
            }
        }

        let collections: Vec<String> = colStmt
            .query_map([itemId], |r| r.get::<_, String>(0))?
            .filter_map(|r| r.ok())
            .collect();

        let attachments = attachStmt
            .query_map([itemId], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?
            .filter_map(|r| r.ok())
            .map(|(attachKey, linkMode, contentType, rawPath)| {
                resolveAttachment(
                    dataDir,
                    attachKey,
                    linkMode,
                    contentType,
                    rawPath,
                )
            })
            .collect();

        items.push(ZoteroItem {
            itemKey,
            itemType,
            title,
            authors,
            year,
            date: dateStr,
            venue,
            doi,
            url,
            abstractText,
            tags,
            collections,
            attachments,
        });
        if items.len() >= limit {
            break;
        }
    }

    Ok(items)
}

fn verifyStorageContainer(
    dataDir: &Path,
    attachmentKey: &str,
) -> ScienceResult<(PathBuf, Option<PathBuf>)> {
    if !isValidAttachmentKey(attachmentKey) {
        return Err(ScienceError::forbidden("Zotero 附件键名包含非法路径片段"));
    }
    let storageBase = dataDir.join("storage");
    match fs::symlink_metadata(&storageBase) {
        Ok(meta) => {
            if isSymlinkMeta(&meta) || !meta.is_dir() {
                return Err(ScienceError::forbidden("Zotero storage 目录不能是符号链接"));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok((storageBase.join(attachmentKey), None));
        }
        Err(err) => return Err(err.into()),
    }
    let storageDir = storageBase.join(attachmentKey);
    match fs::symlink_metadata(&storageDir) {
        Ok(meta) => {
            if isSymlinkMeta(&meta) || !meta.is_dir() {
                return Err(ScienceError::forbidden("Zotero 附件存储目录不能是符号链接"));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok((storageDir, None));
        }
        Err(err) => return Err(err.into()),
    }
    let canonBase = fs::canonicalize(&storageBase)?;
    let canonDir = fs::canonicalize(&storageDir)?;
    if !canonDir.starts_with(&canonBase) {
        return Err(ScienceError::forbidden("Zotero 附件存储目录越出合法根目录"));
    }
    Ok((storageDir, Some(canonDir)))
}

fn resolveAttachmentChecked(
    dataDir: &Path,
    attachmentKey: &str,
    linkMode: i64,
    contentType: Option<String>,
    rawPath: Option<String>,
) -> ScienceResult<ZoteroAttachment> {
    if !isValidAttachmentKey(attachmentKey) {
        return Err(ScienceError::forbidden("Zotero 附件键名包含非法路径片段"));
    }

    let trimmedRaw = rawPath
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (exists, sizeBytes, resolvedPath) = if matches!(linkMode, 0 | 1) {
        let (storageDir, canonDirOpt) = verifyStorageContainer(dataDir, attachmentKey)?;
        let mut candidate: Option<PathBuf> = None;

        if let Some(raw) = trimmedRaw
            && let Some(fileName) = raw.strip_prefix("storage:")
        {
            if !isValidStorageFileName(fileName) {
                return Err(ScienceError::forbidden("Zotero storage 附件文件名非法"));
            }
            candidate = Some(storageDir.join(fileName));
        } else if canonDirOpt.is_some()
            && let Ok(rd) = fs::read_dir(&storageDir)
        {
            for entry in rd.flatten() {
                let nameOs = entry.file_name();
                let Some(nameStr) = nameOs.to_str() else {
                    continue;
                };
                if !isValidStorageFileName(nameStr) {
                    continue;
                }
                let path = entry.path();
                if let Ok(meta) = fs::symlink_metadata(&path)
                    && !isSymlinkMeta(&meta)
                    && meta.is_file()
                    && hasPdfExtension(&path)
                {
                    candidate = Some(path);
                    break;
                }
            }
        }

        match candidate {
            Some(path) => match fs::symlink_metadata(&path) {
                Ok(meta) => {
                    if isSymlinkMeta(&meta) || !meta.is_file() {
                        return Err(ScienceError::forbidden("Zotero 附件不能是符号链接"));
                    }
                    let canonDir = canonDirOpt
                        .ok_or_else(|| ScienceError::forbidden("Zotero 附件存储目录无效"))?;
                    let canonPath = fs::canonicalize(&path)?;
                    if !canonPath.starts_with(&canonDir) {
                        return Err(ScienceError::forbidden("Zotero 附件路径越出 storage 目录"));
                    }
                    (
                        true,
                        Some(meta.len()),
                        Some(path.to_string_lossy().into_owned()),
                    )
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    (false, None, Some(path.to_string_lossy().into_owned()))
                }
                Err(err) => return Err(err.into()),
            },
            None => (false, None, None),
        }
    } else if matches!(linkMode, 2) {
        if let Some(raw) = trimmedRaw {
            let candidate = PathBuf::from(raw);
            validateExternalPdfCandidateSyntax(&candidate)?;
            match fs::symlink_metadata(&candidate) {
                Ok(meta) => {
                    if isSymlinkMeta(&meta) || !meta.is_file() {
                        return Err(ScienceError::forbidden("Zotero 外部链接附件不能是符号链接"));
                    }
                    let canonPath = fs::canonicalize(&candidate)?;
                    validateExternalPdfCandidateSyntax(&canonPath)?;
                    (
                        true,
                        Some(meta.len()),
                        Some(candidate.to_string_lossy().into_owned()),
                    )
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    (false, None, Some(candidate.to_string_lossy().into_owned()))
                }
                Err(err) => return Err(err.into()),
            }
        } else {
            (false, None, None)
        }
    } else {
        (false, None, None)
    };

    Ok(ZoteroAttachment {
        attachmentKey: attachmentKey.to_owned(),
        linkMode,
        contentType,
        rawPath,
        resolvedPath,
        exists,
        sizeBytes,
    })
}

fn resolveAttachment(
    dataDir: &Path,
    attachmentKey: String,
    linkMode: i64,
    contentType: Option<String>,
    rawPath: Option<String>,
) -> ZoteroAttachment {
    match resolveAttachmentChecked(
        dataDir,
        &attachmentKey,
        linkMode,
        contentType.clone(),
        rawPath.clone(),
    ) {
        Ok(att) => att,
        Err(_) => ZoteroAttachment {
            attachmentKey,
            linkMode,
            contentType,
            rawPath,
            resolvedPath: None,
            exists: false,
            sizeBytes: None,
        },
    }
}

fn extractYear(raw: &str) -> Option<i32> {
    let bytes = raw.as_bytes();
    for i in 0..=bytes.len().saturating_sub(4) {
        if bytes[i..i + 4].iter().all(u8::is_ascii_digit)
            && let Ok(y) = raw[i..i + 4].parse::<i32>()
            && (1500..=2100).contains(&y)
        {
            return Some(y);
        }
    }
    None
}

pub fn readZoteroAttachmentPdfBytes(
    explicitDir: Option<&Path>,
    attachmentKey: &str,
    maxBytes: usize,
) -> ScienceResult<(Vec<u8>, String)> {
    if !isValidAttachmentKey(attachmentKey) {
        return Err(ScienceError::forbidden("Zotero 附件键名包含非法路径片段"));
    }
    let dataDir = detectZoteroDataDir(explicitDir)?;
    let snap = openZoteroSnapshot(&dataDir)?;
    let mut stmt = snap.conn.prepare(
        "select ai.key, ia.linkMode, ia.contentType, ia.path
         from itemAttachments ia
         join items ai on ai.itemID = ia.itemID
         where ai.key = ?
           and ai.itemID not in (select itemID from deletedItems)",
    )?;
    let row = stmt.query_row([attachmentKey], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    if !isValidAttachmentKey(&row.0) {
        return Err(ScienceError::forbidden("Zotero 附件键名包含非法路径片段"));
    }
    if !matches!(row.1, 0..=2) {
        return Err(ScienceError::forbidden("仅支持读取 Zotero 本地存储或外部链接 PDF 附件"));
    }
    let resp = resolveAttachmentChecked(&snap.dataDir, &row.0, row.1, row.2, row.3)?;

    let pathStr = resp
        .resolvedPath
        .ok_or_else(|| ScienceError::notFound("该 Zotero 附件没有可读的本地文件路径"))?;
    let path = Path::new(&pathStr);
    if !hasPdfExtension(path) {
        return Err(ScienceError::forbidden("Zotero 附件仅允许读取 .pdf 文件"));
    }
    validatePathNoSensitiveSegments(path)?;

    let meta = fs::symlink_metadata(path).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => ScienceError::notFound("本地 Zotero 附件文件不存在"),
        _ => ScienceError::from(err),
    })?;
    if isSymlinkMeta(&meta) || !meta.is_file() {
        return Err(ScienceError::forbidden("Zotero 附件不能是符号链接"));
    }
    let canonPath = fs::canonicalize(path)?;
    if !hasPdfExtension(&canonPath) {
        return Err(ScienceError::forbidden("Zotero 附件仅允许读取 .pdf 文件"));
    }
    validatePathNoSensitiveSegments(&canonPath)?;
    if matches!(row.1, 0 | 1) {
        let (_, canonDirOpt) = verifyStorageContainer(&snap.dataDir, &row.0)?;
        let canonDir = canonDirOpt
            .ok_or_else(|| ScienceError::notFound("本地 Zotero storage 附件目录不存在"))?;
        if !canonPath.starts_with(&canonDir) {
            return Err(ScienceError::forbidden("Zotero 附件路径越出 storage 目录"));
        }
    }
    if meta.len() > maxBytes as u64 {
        return Err(ScienceError::tooLarge("Zotero 附件体积超过安全限制"));
    }
    let bytes = fs::read(path)?;
    let headerSlice = &bytes[..bytes.len().min(1024)];
    if !headerSlice.windows(5).any(|w| w == b"%PDF-") {
        return Err(ScienceError::forbidden("目标 Zotero 附件不是有效的 PDF 文档"));
    }
    Ok((bytes, pathStr))
}
