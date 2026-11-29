//! N4-G3：技能目录与文件管理原生路由（10 条）。
//!
//! 路由清单：
//! - `GET /api/skills/get`
//! - `GET /api/skills/list`
//! - `GET /api/skills/read`
//! - `POST /api/skills/create`
//! - `POST /api/skills/install`
//! - `PUT /api/skills/move`
//! - `PUT /api/skills/order`
//! - `PUT /api/skills/save`
//! - `PUT /api/skills/setEnabled`
//! - `DELETE /api/skills/uninstall`
//!
//! 与 N2-B `plugins::services::skills::SkillService` 共用 `ScopedFiles` 扫描、`.gitignore` 过滤、
//! frontmatter 解析与内置技能保护；安装包解包与版本比较复用 N2-D `plugins::installer` 原语。
#![allow(non_snake_case, non_upper_case_globals)]
use super::{
    Caller, Control, Fail, Reply,
    files::{
        fsPath::{badRequest, fail, forbidden},
        outbound::{self, DownloadError},
    },
    invalidField, strictObject, text,
};
use crate::{
    plugins::{
        installer::{
            maxArchiveEntries, maxArtifactBytes, requireNewerVersion, unpackTarArchive, unpackZip,
            validSkillName,
        },
        services::skills::{Scope, Skill, SkillService, frontmatter},
    },
    registry::teams::{isSafeSegment, normalizeTeamFilePath},
    turn::TurnError,
};
use axum::http::{Method, StatusCode};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_core::storage::{FileKind, LockKind, PathKey, ScopedFiles, WriteMode, WriteQueue};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;
use uuid::Uuid;

const maxSkillBytes: usize = 20 * 1024 * 1024;
const maxSkillFiles: usize = 2000;
const maxBase64Len: usize = maxSkillBytes.div_ceil(3) * 4;
const orderFileName: &str = ".codaOrder.json";
const lockWait: Duration = Duration::from_secs(10);
const remoteTimeout: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Get,
    List,
    Read,
    Create,
    Install,
    Move,
    Order,
    Save,
    SetEnabled,
    Uninstall,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        let del = *method == Method::DELETE;
        Some(match path {
            "/api/skills/get" if get => Self::Get,
            "/api/skills/list" if get => Self::List,
            "/api/skills/read" if get => Self::Read,
            "/api/skills/create" if post => Self::Create,
            "/api/skills/install" if post => Self::Install,
            "/api/skills/move" if put => Self::Move,
            "/api/skills/order" if put => Self::Order,
            "/api/skills/save" if put => Self::Save,
            "/api/skills/setenabled" if put => Self::SetEnabled,
            "/api/skills/uninstall" if del => Self::Uninstall,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        matches!(self, Self::List | Self::Read)
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    match op {
        Op::Get => handleGet(control).await,
        Op::List => handleList(control, caller, input).await,
        Op::Read => handleRead(control, caller, input).await,
        Op::Create => handleCreate(control, caller, input).await,
        Op::Install => handleInstall(control, caller, input).await,
        Op::Move => handleMove(control, caller, input).await,
        Op::Order => handleOrder(control, caller, input).await,
        Op::Save => handleSave(control, caller, input).await,
        Op::SetEnabled => handleSetEnabled(control, caller, input).await,
        Op::Uninstall => handleUninstall(control, caller, input).await,
    }
}

fn requireLocal(caller: &Caller, message: &'static str) -> Result<(), Fail> {
    if !caller.localOwner {
        return Err(forbidden(message));
    }
    Ok(())
}

fn skillService(control: &Control) -> SkillService {
    SkillService::new(control.data.clone(), control.bundleTools())
}

fn assertAgentCanMutate(
    service: &SkillService,
    caller: &Caller,
    name: &str,
    action: &str,
) -> Result<(), Fail> {
    if caller.agentOperation && service.isBuiltin(name) {
        return Err(fail(
            StatusCode::FORBIDDEN,
            format!(
                "禁止{action}系统内置技能“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
            ),
        ));
    }
    Ok(())
}

/// 在 `WriteQueue` 对 `<data>/skills` 的写锁内执行技能目录读写。
fn withSkillsLock<T>(data: &Path, op: impl FnOnce(&str) -> Result<T, Fail>) -> Result<T, Fail> {
    let canonical = fs::canonicalize(data).map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "数据目录不可访问"))?;
    let lockKey = PathKey::resolve(&canonical)
        .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.to_string()))?
        .joinParts(&["skills"]);
    let scope = Uuid::new_v4().to_string();
    let _guard = WriteQueue::global()
        .acquireLocal(
            std::slice::from_ref(&lockKey),
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )
        .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT), e.to_string()))?;
    op(&scope)
}

fn verifySkillsRoot(data: &Path) -> Result<PathBuf, Fail> {
    let root = data.join("skills");
    let meta = fs::symlink_metadata(&root).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            fail(StatusCode::NOT_FOUND, "技能不存在")
        } else {
            forbidden("技能根目录必须是非符号链接目录")
        }
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(forbidden("技能根目录必须是非符号链接目录"));
    }
    Ok(root)
}

struct ResolvedSkill {
    /// 相对 `<data>/skills` 的主文件路径（如 `mySkill/SKILL.md` 或 `solo.md`）。
    mainRelFromSkills: String,
    /// 若为一级目录技能，则是 `<data>/skills/<dir>` 的目录名。
    dirName: Option<String>,
    /// 相对 `<data>` 的主文件路径（如 `skills/mySkill/SKILL.md`）。
    mainRelFromData: String,
}

fn resolveSkillScoped(
    data: &Path,
    service: &SkillService,
    name: &str,
    scope: &str,
) -> Result<ResolvedSkill, Fail> {
    let _ = verifySkillsRoot(data)?;
    let dataFiles = ScopedFiles::openUnleasedScoped(data, scope)
        .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::FORBIDDEN), e.to_string()))?;
    let found: Skill = service
        .scan(&dataFiles, Scope::Global)
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "技能不存在"))?;
    let Some(relFromSkills) = found.fileRel.strip_prefix("skills/") else {
        return Err(forbidden("技能文件超出目录范围"));
    };
    // 验证主文件存在、非符号链接、大小不超限。
    let meta = dataFiles.stat(&found.fileRel).map_err(|e| {
        if e.code() == "ENOENT" {
            fail(StatusCode::NOT_FOUND, "文件不存在")
        } else {
            forbidden("技能路径不能包含符号链接、特殊文件或越界目录")
        }
    })?;
    if meta.kind != FileKind::File {
        return Err(forbidden("技能路径不能包含符号链接、特殊文件或越界目录"));
    }
    if meta.size > maxSkillBytes as u64 {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "技能文件不能超过 20 MB"));
    }
    let dirName = relFromSkills
        .strip_suffix("/SKILL.md")
        .filter(|dir| !dir.is_empty() && !dir.contains('/'))
        .map(str::to_owned);
    Ok(ResolvedSkill {
        mainRelFromSkills: relFromSkills.to_owned(),
        dirName,
        mainRelFromData: found.fileRel,
    })
}

fn validateRelativeParts(path: &str) -> Result<Vec<&str>, Fail> {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    if parts.is_empty() || parts.iter().any(|part| !isSafeSegment(part)) {
        return Err(badRequest("文件路径无效"));
    }
    Ok(parts)
}

fn readOrderFile(scoped: &ScopedFiles) -> Vec<String> {
    let Ok(bytes) = scoped.read(orderFileName, 1024 * 1024) else {
        return Vec::new();
    };
    serde_json::from_slice::<Vec<String>>(&bytes).unwrap_or_default()
}

fn listSkillFilesScoped(
    data: &Path,
    resolved: &ResolvedSkill,
    scope: &str,
) -> Result<(String, Vec<String>), Fail> {
    let Some(ref dirName) = resolved.dirName else {
        return Ok((
            resolved.mainRelFromSkills.clone(),
            vec![resolved.mainRelFromSkills.clone()],
        ));
    };
    let skillDir = data.join("skills").join(dirName);
    let scoped = ScopedFiles::openUnleasedScoped(&skillDir, scope)
        .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::FORBIDDEN), e.to_string()))?;
    let mut files = Vec::new();
    fn walk(scoped: &ScopedFiles, prefix: &str, files: &mut Vec<String>) -> Result<(), Fail> {
        let entries = scoped
            .list(prefix)
            .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.to_string()))?;
        for entry in entries {
            if prefix.is_empty() && entry.name == orderFileName {
                continue;
            }
            if files.len() >= maxSkillFiles {
                return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "技能文件过多，无法列出"));
            }
            let rel = if prefix.is_empty() {
                entry.name
            } else {
                format!("{prefix}/{}", entry.name)
            };
            match entry.kind {
                FileKind::Directory => walk(scoped, &rel, files)?,
                FileKind::File => files.push(rel),
            }
        }
        Ok(())
    }
    walk(&scoped, "", &mut files)?;
    let known: HashSet<&str> = files.iter().map(String::as_str).collect();
    let order: Vec<String> = readOrderFile(&scoped)
        .into_iter()
        .filter(|p| p != "SKILL.md" && known.contains(p.as_str()))
        .collect();
    let ordered: HashSet<&str> = order.iter().map(String::as_str).collect();
    let mut remaining: Vec<String> = files
        .iter()
        .filter(|p| p.as_str() != "SKILL.md" && !ordered.contains(p.as_str()))
        .cloned()
        .collect();
    remaining.sort();
    let mut result = Vec::with_capacity(files.len());
    result.push("SKILL.md".to_owned());
    result.extend(order);
    result.extend(remaining);
    Ok(("SKILL.md".to_owned(), result))
}

fn locateTargetScoped(
    data: &Path,
    resolved: &ResolvedSkill,
    path: Option<&str>,
    scope: &str,
) -> Result<(PathBuf, String, bool), Fail> {
    let Some(path) = path else {
        return Ok((data.to_path_buf(), resolved.mainRelFromData.clone(), true));
    };
    let Some(ref dirName) = resolved.dirName else {
        return Err(badRequest("该技能没有可编辑的附属文件"));
    };
    let parts = validateRelativeParts(path)?;
    if parts.len() == 1 && parts[0].eq_ignore_ascii_case(orderFileName) {
        return Err(forbidden("该文件由系统管理，不能直接编辑"));
    }
    let rel = parts.join("/");
    let skillDir = data.join("skills").join(dirName);
    let scoped = ScopedFiles::openUnleasedScoped(&skillDir, scope)
        .map_err(|_| forbidden("技能路径不能包含符号链接、特殊文件或越界目录"))?;
    let meta = scoped.stat(&rel).map_err(|e| {
        if e.code() == "ENOENT" {
            fail(StatusCode::NOT_FOUND, "文件不存在")
        } else {
            forbidden("技能路径不能包含符号链接、特殊文件或越界目录")
        }
    })?;
    if meta.kind != FileKind::File {
        return Err(forbidden("技能路径不能包含符号链接、特殊文件或越界目录"));
    }
    if meta.size > maxSkillBytes as u64 {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "技能文件不能超过 20 MB"));
    }
    let isMain = rel == "SKILL.md";
    Ok((skillDir, rel, isMain))
}

fn resolveNewFileRel(
    data: &Path,
    resolved: &ResolvedSkill,
    path: &str,
    scope: &str,
) -> Result<(PathBuf, String), Fail> {
    let Some(ref dirName) = resolved.dirName else {
        return Err(badRequest("该技能没有可编辑的附属文件"));
    };
    let parts = validateRelativeParts(path)?;
    let leaf = parts.last().copied().unwrap_or("");
    if leaf.eq_ignore_ascii_case("skill.md") || leaf.eq_ignore_ascii_case(orderFileName) {
        return Err(badRequest("不能创建或移动为该保留文件名"));
    }
    let rel = parts.join("/");
    let skillDir = data.join("skills").join(dirName);
    let scoped = ScopedFiles::openUnleasedScoped(&skillDir, scope)
        .map_err(|_| forbidden("技能路径不能包含符号链接、特殊文件或越界目录"))?;
    if let Some((parent, _)) = rel.rsplit_once('/') {
        let meta = scoped.stat(parent).map_err(|e| {
            if e.code() == "ENOENT" {
                fail(StatusCode::NOT_FOUND, "文件不存在")
            } else {
                forbidden("技能路径不能包含符号链接、特殊文件或越界目录")
            }
        })?;
        if meta.kind != FileKind::Directory {
            return Err(forbidden("技能路径不能包含符号链接、特殊文件或越界目录"));
        }
    }
    match scoped.stat(&rel) {
        Ok(_) => return Err(fail(StatusCode::CONFLICT, "已存在同名文件或目录")),
        Err(e) if e.code() == "ENOENT" => {}
        Err(_) => return Err(forbidden("技能路径不能包含符号链接、特殊文件或越界目录")),
    }
    Ok((skillDir, rel))
}

fn hasNestedSkillManifest(dir: &Path, isRoot: bool) -> Result<bool, Fail> {
    let entries = fs::read_dir(dir)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("读取技能目录失败：{e}")))?;
    for entry in entries {
        let entry = entry
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("读取技能目录失败：{e}")))?;
        let fileName = entry.file_name().to_string_lossy().into_owned();
        let entryPath = entry.path();
        let meta = fs::symlink_metadata(&entryPath)
            .map_err(|_| forbidden("技能路径不能包含符号链接、特殊文件或越界目录"))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if hasNestedSkillManifest(&entryPath, false)? {
                return Ok(true);
            }
        } else if !isRoot && fileName.eq_ignore_ascii_case("skill.md") {
            return Ok(true);
        }
    }
    Ok(false)
}

fn validateMainSkillContent(name: &str, content: &str) -> Result<(), Fail> {
    let invalid = || {
        badRequest(
            "SKILL.md 必须包含合法 YAML、与原技能相同的字符串 name，以及非空且不超过 1024 字符的 description",
        )
    };
    let normalized = content
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    if !normalized.starts_with("---\n") {
        return Err(invalid());
    }
    let Some(closeIdx) = normalized[3..].find("\n---").map(|i| i + 3) else {
        return Err(invalid());
    };
    let afterFence = &normalized[closeIdx + 4..];
    if !afterFence.is_empty() && !afterFence.starts_with('\n') {
        return Err(invalid());
    }
    let fm = frontmatter(content).map_err(|_| invalid())?;
    let parsedName = fm.get("name").and_then(Value::as_str);
    let parsedDesc = fm.get("description").and_then(Value::as_str);
    if parsedName != Some(name) {
        return Err(invalid());
    }
    let Some(desc) = parsedDesc else {
        return Err(invalid());
    };
    if desc.trim().is_empty() || desc.encode_utf16().count() > 1024 {
        return Err(invalid());
    }
    Ok(())
}

async fn handleGet(control: &Control) -> Reply {
    let data = control.data.clone();
    let settings = control.settings.clone();
    let service = skillService(control);
    let list = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, Fail> {
        let disabled: HashSet<String> = settings
            .read()
            .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?
            .get("disabledSkills")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        let Ok(files) = ScopedFiles::openUnleased(&data) else {
            return Ok(Vec::new());
        };
        let builtins = service.builtin();
        let mut items: Vec<(String, Value)> = Vec::new();
        for skill in service.scan(&files, Scope::Global) {
            let metaMap = files
                .read(&skill.fileRel, maxSkillBytes)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|text| frontmatter(&text).ok())
                .and_then(|fm| fm.get("metadata").and_then(Value::as_object).cloned())
                .unwrap_or_default();
            let repository = metaMap
                .get("repository")
                .and_then(Value::as_str)
                .and_then(|raw| Url::parse(raw).ok())
                .filter(|url| {
                    url.scheme() == "https"
                        && url.username().is_empty()
                        && url.password().is_none()
                })
                .map(|url| url.to_string())
                .unwrap_or_default();
            let version = metaMap
                .get("version")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            let displayName = metaMap
                .get("displayName")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&skill.name);
            let author = metaMap
                .get("author")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let license = metaMap
                .get("license")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let topSegment = skill
                .fileRel
                .strip_prefix("skills/")
                .unwrap_or(&skill.fileRel)
                .split('/')
                .next()
                .unwrap_or("");
            let isBuiltin = builtins.contains(topSegment);
            let enabled = !disabled.contains(&skill.name);
            let row = json!({
                "name": skill.name,
                "builtin": isBuiltin,
                "version": version,
                "displayName": displayName,
                "description": skill.description,
                "author": author,
                "repository": repository,
                "license": license,
                "enabled": enabled,
            });
            items.push((skill.name, row));
        }
        items.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(items.into_iter().map(|(_, v)| v).collect())
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "读取技能列表失败"))??;
    Ok((Value::Array(list), "成功"))
}

async fn handleList(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    let name = text(input, "name", 1, 1024)?.to_owned();
    requireLocal(caller, "请在桌面端或服务器本机查看技能文件")?;
    let data = control.data.clone();
    let service = skillService(control);
    let dataVal = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        withSkillsLock(&data, |scope| {
            let resolved = resolveSkillScoped(&data, &service, &name, scope)?;
            let (mainPath, files) = listSkillFilesScoped(&data, &resolved, scope)?;
            Ok(json!({ "mainPath": mainPath, "files": files }))
        })
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "列出技能文件失败"))??;
    Ok((dataVal, "成功"))
}

async fn handleRead(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    let name = text(input, "name", 1, 1024)?.to_owned();
    let path = if input.contains_key("path") {
        Some(text(input, "path", 1, 1024)?.to_owned())
    } else {
        None
    };
    requireLocal(caller, "请在桌面端或服务器本机读取技能")?;
    let data = control.data.clone();
    let service = skillService(control);
    let content = tokio::task::spawn_blocking(move || -> Result<String, Fail> {
        withSkillsLock(&data, |scope| {
            let resolved = resolveSkillScoped(&data, &service, &name, scope)?;
            let (rootDir, rel, _) = locateTargetScoped(&data, &resolved, path.as_deref(), scope)?;
            let scoped = ScopedFiles::openUnleasedScoped(&rootDir, scope)
                .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::FORBIDDEN), e.to_string()))?;
            let bytes = scoped.read(&rel, maxSkillBytes).map_err(|e| {
                if e.code() == "EFBIG" {
                    fail(StatusCode::PAYLOAD_TOO_LARGE, "技能文件不能超过 20 MB")
                } else if e.code() == "ENOENT" {
                    fail(StatusCode::NOT_FOUND, "文件不存在")
                } else {
                    fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.to_string())
                }
            })?;
            if bytes.len() > maxSkillBytes {
                return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "技能文件不能超过 20 MB"));
            }
            if bytes.contains(&0) {
                return Err(badRequest("该文件不是文本内容，无法在编辑器中打开"));
            }
            String::from_utf8(bytes)
                .map_err(|_| badRequest("该文件不是有效的 UTF-8 文本，无法在编辑器中打开"))
        })
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "读取技能文件失败"))??;
    Ok((json!({ "content": content }), "成功"))
}

async fn handleCreate(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name", "path"])?;
    let name = text(input, "name", 1, 1024)?.to_owned();
    let path = text(input, "path", 1, 1024)?.to_owned();
    requireLocal(caller, "请在桌面端或服务器本机新增技能文件")?;
    let service = skillService(control);
    assertAgentCanMutate(&service, caller, &name, "修改")?;
    let data = control.data.clone();
    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        withSkillsLock(&data, |scope| {
            let resolved = resolveSkillScoped(&data, &service, &name, scope)?;
            let (skillDir, rel) = resolveNewFileRel(&data, &resolved, &path, scope)?;
            let scoped = ScopedFiles::openUnleasedScoped(&skillDir, scope)
                .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::FORBIDDEN), e.to_string()))?;
            scoped
                .write(&rel, b"", WriteMode::Exclusive, None)
                .map_err(|e| {
                    if e.code() == "EEXIST" {
                        fail(StatusCode::CONFLICT, "已存在同名文件或目录")
                    } else {
                        fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.to_string())
                    }
                })?;
            Ok(())
        })
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "创建技能文件失败"))??;
    Ok((Value::Null, "文件已创建"))
}

async fn handleSave(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name", "path", "content"])?;
    let name = text(input, "name", 1, 1024)?.to_owned();
    let path = if input.get("path").is_some_and(|v| !v.is_null()) {
        Some(text(input, "path", 1, 1024)?.to_owned())
    } else {
        None
    };
    let Some(content) = input.get("content").and_then(Value::as_str).map(str::to_owned) else {
        return Err(invalidField("content"));
    };
    requireLocal(caller, "请在桌面端或服务器本机编辑技能")?;
    let service = skillService(control);
    assertAgentCanMutate(&service, caller, &name, "修改")?;
    if content.len() > maxSkillBytes {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "技能文件不能超过 20 MB"));
    }
    if content.contains('\0') {
        return Err(badRequest("内容不能包含空字符"));
    }
    let data = control.data.clone();
    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        withSkillsLock(&data, |scope| {
            let resolved = resolveSkillScoped(&data, &service, &name, scope)?;
            let (rootDir, rel, isMain) = locateTargetScoped(&data, &resolved, path.as_deref(), scope)?;
            if isMain {
                validateMainSkillContent(&name, &content)?;
            }
            let scoped = ScopedFiles::openUnleasedScoped(&rootDir, scope)
                .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::FORBIDDEN), e.to_string()))?;
            scoped
                .write(&rel, content.as_bytes(), WriteMode::Atomic, None)
                .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.to_string()))?;
            Ok(())
        })
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "保存技能文件失败"))??;
    Ok((Value::Null, "已保存"))
}

async fn handleMove(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name", "path", "target"])?;
    let name = text(input, "name", 1, 1024)?.to_owned();
    let sourcePath = text(input, "path", 1, 1024)?.to_owned();
    let targetPath = text(input, "target", 1, 1024)?.to_owned();
    requireLocal(caller, "请在桌面端或服务器本机移动技能文件")?;
    let service = skillService(control);
    assertAgentCanMutate(&service, caller, &name, "修改")?;
    let data = control.data.clone();
    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        withSkillsLock(&data, |scope| {
            let resolved = resolveSkillScoped(&data, &service, &name, scope)?;
            let (srcDir, srcRel, isMain) =
                locateTargetScoped(&data, &resolved, Some(&sourcePath), scope)?;
            if isMain {
                return Err(badRequest("不能移动主文件"));
            }
            let (_dstDir, dstRel) = resolveNewFileRel(&data, &resolved, &targetPath, scope)?;
            let scoped = ScopedFiles::openUnleasedScoped(&srcDir, scope)
                .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::FORBIDDEN), e.to_string()))?;
            scoped.moveEntry(&srcRel, &dstRel, true).map_err(|e| {
                if e.code() == "EEXIST" {
                    fail(StatusCode::CONFLICT, "已存在同名文件或目录")
                } else {
                    fail(
                        StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                        e.to_string(),
                    )
                }
            })?;
            Ok(())
        })
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "移动技能文件失败"))??;
    Ok((Value::Null, "文件已移动"))
}

async fn handleOrder(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name", "order"])?;
    let name = text(input, "name", 1, 1024)?.to_owned();
    let Some(orderArr) = input.get("order").and_then(Value::as_array) else {
        return Err(invalidField("order"));
    };
    if orderArr.len() > maxSkillFiles {
        return Err(invalidField("order"));
    }
    let mut order = Vec::with_capacity(orderArr.len());
    for item in orderArr {
        let Some(s) = item.as_str() else {
            return Err(invalidField("order"));
        };
        let len = s.encode_utf16().count();
        if len == 0 || len > 1024 {
            return Err(invalidField("order"));
        }
        order.push(s.to_owned());
    }
    requireLocal(caller, "请在桌面端或服务器本机调整技能文件顺序")?;
    let service = skillService(control);
    assertAgentCanMutate(&service, caller, &name, "修改")?;
    let data = control.data.clone();
    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        withSkillsLock(&data, |scope| {
            let resolved = resolveSkillScoped(&data, &service, &name, scope)?;
            let Some(ref dirName) = resolved.dirName else {
                return Err(badRequest("该技能没有可编辑的附属文件"));
            };
            let unique: HashSet<&str> = order.iter().map(String::as_str).collect();
            if unique.len() != order.len() {
                return Err(badRequest("顺序列表包含重复路径"));
            }
            let (_, files) = listSkillFilesScoped(&data, &resolved, scope)?;
            let known: HashSet<&str> = files.iter().map(String::as_str).collect();
            if order
                .iter()
                .any(|p| p == "SKILL.md" || !known.contains(p.as_str()))
            {
                return Err(badRequest("顺序列表包含无效或不存在的文件"));
            }
            let bytes = serde_json::to_vec(&order)
                .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "序列化顺序失败"))?;
            let scoped = ScopedFiles::openUnleasedScoped(&data.join("skills").join(dirName), scope)
                .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::FORBIDDEN), e.to_string()))?;
            scoped
                .write(orderFileName, &bytes, WriteMode::Atomic, None)
                .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.to_string()))?;
            Ok(())
        })
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "保存顺序失败"))??;
    Ok((Value::Null, "顺序已保存"))
}

async fn handleSetEnabled(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name", "enabled"])?;
    let name = text(input, "name", 1, 1024)?.to_owned();
    let Some(enabled) = input.get("enabled").and_then(Value::as_bool) else {
        return Err(invalidField("enabled"));
    };
    requireLocal(caller, "请在桌面端或服务器本机管理技能")?;
    let data = control.data.clone();
    let settings = control.settings.clone();
    let service = skillService(control);
    let skillName = name.clone();
    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        withSkillsLock(&data, |scope| {
            let _ = resolveSkillScoped(&data, &service, &skillName, scope)?;
            settings
                .update(|map| {
                    let mut disabled: Vec<String> = map
                        .get("disabledSkills")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect();
                    let mut seen = HashSet::new();
                    disabled.retain(|item| seen.insert(item.clone()));
                    if enabled {
                        disabled.retain(|item| item != &skillName);
                    } else if !disabled.iter().any(|item| item == &skillName) {
                        disabled.push(skillName.clone());
                    }
                    map.insert(
                        "disabledSkills".into(),
                        Value::Array(disabled.into_iter().map(Value::String).collect()),
                    );
                    Ok(())
                })
                .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?;
            Ok(())
        })
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "更新技能状态失败"))??;
    Ok((json!({ "name": name, "enabled": enabled }), "成功"))
}

async fn handleUninstall(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name"])?;
    let name = text(input, "name", 1, 1024)?.to_owned();
    requireLocal(caller, "请在桌面端或服务器本机卸载技能")?;
    let service = skillService(control);
    assertAgentCanMutate(&service, caller, &name, "卸载")?;
    let data = control.data.clone();
    let settings = control.settings.clone();
    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        withSkillsLock(&data, |scope| {
            let resolved = resolveSkillScoped(&data, &service, &name, scope)?;
            let dataFiles = ScopedFiles::openUnleasedScoped(&data, scope)
                .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::FORBIDDEN), e.to_string()))?;
            if let Some(ref dirName) = resolved.dirName {
                let skillDir = data.join("skills").join(dirName);
                if hasNestedSkillManifest(&skillDir, true)? {
                    return Err(fail(StatusCode::CONFLICT, "目录中包含其他技能，不能整体卸载"));
                }
                dataFiles
                    .remove(&format!("skills/{dirName}"), true)
                    .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.to_string()))?;
            } else {
                dataFiles
                    .remove(&resolved.mainRelFromData, false)
                    .map_err(|e| fail(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.to_string()))?;
            }
            settings
                .updateIf(|map| {
                    let Some(list) = map.get_mut("disabledSkills").and_then(Value::as_array_mut) else {
                        return Ok(((), false));
                    };
                    let before = list.len();
                    list.retain(|item| item.as_str() != Some(name.as_str()));
                    Ok(((), list.len() != before))
                })
                .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?;
            Ok(())
        })
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "卸载技能失败"))??;
    Ok((Value::Null, "技能已卸载"))
}

fn validSkillFileName(fileName: &str) -> bool {
    if fileName.is_empty() || fileName.len() > 128 || fileName.contains(['/', '\\']) {
        return false;
    }
    let lower = fileName.to_ascii_lowercase();
    lower.ends_with(".md")
        || lower.ends_with(".zip")
        || lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
}

fn extractFileNameFromUrl(url: &Url) -> Result<String, Fail> {
    let last = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .unwrap_or("");
    let decoded = percentDecode(last).ok_or_else(|| badRequest("下载地址中的文件名编码无效，请重新生成下载链接"))?;
    Ok(decoded)
}

fn percentDecode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = raw.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub(super) async fn downloadRemotePackage(rawUrl: &str, label: &str) -> Result<(Url, Vec<u8>), Fail> {
    let parsed = outbound::remoteAddress(rawUrl, false)?;
    let bytes = tokio::time::timeout(
        remoteTimeout,
        outbound::download(parsed.clone(), maxArtifactBytes, label, false, "*/*"),
    )
    .await
    .map_err(|_| {
        fail(
            StatusCode::GATEWAY_TIMEOUT,
            format!("{label}下载超时（30 秒），请检查网络或重新获取下载链接"),
        )
    })?
    .map_err(|err| match err {
        DownloadError::Rejected(f) => f,
        DownloadError::Network => fail(
            StatusCode::BAD_GATEWAY,
            format!("{label}下载连接失败，请检查网络、下载域名和 HTTPS 证书后重试"),
        ),
    })?;
    if bytes.is_empty() {
        return Err(fail(
            StatusCode::BAD_GATEWAY,
            format!("{label}下载失败：文件内容为空，请重新上传文件"),
        ));
    }
    Ok((parsed, bytes))
}

async fn handleInstall(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["fileName", "base64", "url", "force"])?;
    let fileNameInput = match input.get("fileName") {
        None | Some(Value::Null) => None,
        Some(_) => Some(text(input, "fileName", 0, 128)?.to_owned()),
    };
    let base64Input = match input.get("base64") {
        None | Some(Value::Null) => None,
        Some(_) => Some(text(input, "base64", 1, maxBase64Len)?.to_owned()),
    };
    let urlInput = match input.get("url") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let raw = text(input, "url", 1, 4096)?;
            Url::parse(raw).map_err(|_| invalidField("url"))?;
            Some(raw.to_owned())
        }
    };
    let force = match input.get("force") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(invalidField("force")),
    };
    requireLocal(caller, "请在桌面端或服务器本机安装技能")?;

    let validPair = if urlInput.is_some() {
        base64Input.is_none()
    } else {
        fileNameInput.is_some() && base64Input.is_some()
    };
    if !validPair {
        return Err(badRequest("请选择文件或填写远端地址"));
    }

    let (fileName, bytes) = if let Some(rawUrl) = urlInput {
        let parsed = outbound::remoteAddress(&rawUrl, false)?;
        let resolvedName = match fileNameInput {
            Some(name) => name,
            None => extractFileNameFromUrl(&parsed)?,
        };
        if resolvedName.is_empty() {
            return Err(badRequest(
                "下载地址缺少文件名，请使用指向文件的地址，例如 example.zip、SKILL.md、example.tar、example.tar.gz 或 example.tgz",
            ));
        }
        if resolvedName.len() > 128 || resolvedName.contains(['/', '\\']) {
            return Err(badRequest("插件文件名无效，不能包含目录路径或超过 128 字符"));
        }
        if !validSkillFileName(&resolvedName) {
            return Err(fail(
                StatusCode::BAD_REQUEST,
                format!(
                    "下载文件名“{resolvedName}”不符合 skill 类型规范，文件名示例：example.zip、SKILL.md、example.tar、example.tar.gz 或 example.tgz；改名后请重新生成下载链接"
                ),
            ));
        }
        let (_, downloaded) = downloadRemotePackage(&rawUrl, "技能").await?;
        (resolvedName, downloaded)
    } else {
        let rawB64 = base64Input.expect("checked");
        let decoded = STANDARD.decode(&rawB64).map_err(|_| invalidField("base64"))?;
        (fileNameInput.expect("checked"), decoded)
    };

    let data = control.data.clone();
    let service = skillService(control);
    let agentOperation = caller.agentOperation;
    let installedName = tokio::task::spawn_blocking(move || -> Result<String, Fail> {
        installSkillBytes(&data, &service, &fileName, &bytes, force, agentOperation)
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "安装技能失败"))??;

    Ok((json!({ "name": installedName }), "技能已安装"))
}

fn installSkillBytes(
    data: &Path,
    service: &SkillService,
    fileName: &str,
    bytes: &[u8],
    force: bool,
    agentOperation: bool,
) -> Result<String, Fail> {
    if !validSkillFileName(fileName) {
        return Err(badRequest("请选择 .zip、.md、.tar、.tar.gz 或 .tgz 技能文件"));
    }
    normalizeTeamFilePath(fileName)
        .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST), e.message))?;
    if bytes.is_empty() {
        return Err(badRequest("技能文件不能为空"));
    }
    if bytes.len() > maxSkillBytes {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "技能文件不能超过 20 MB"));
    }
    let lower = fileName.to_ascii_lowercase();
    let files: BTreeMap<String, Vec<u8>> = if lower.ends_with(".md") {
        BTreeMap::from([("SKILL.md".to_owned(), bytes.to_vec())])
    } else if lower.ends_with(".zip") {
        unpackZip(bytes, maxArtifactBytes, maxArchiveEntries).map_err(|e| {
            TurnError::new(
                StatusCode::from_u16(e.status as u16).unwrap_or(StatusCode::BAD_REQUEST),
                e.message,
            )
        })?
    } else {
        unpackTarArchive(bytes, maxArtifactBytes, maxArchiveEntries).map_err(|e| {
            TurnError::new(
                StatusCode::from_u16(e.status as u16).unwrap_or(StatusCode::BAD_REQUEST),
                e.message,
            )
        })?
    };

    let manifests: Vec<&String> = files
        .keys()
        .filter(|path| path.as_str() == "SKILL.md" || path.ends_with("/SKILL.md"))
        .collect();
    if manifests.len() != 1 {
        return Err(badRequest("技能包必须包含且仅包含一个 SKILL.md"));
    }
    let manifestPath = manifests[0].clone();
    let prefix = &manifestPath[..manifestPath.len() - "SKILL.md".len()];
    if files.keys().any(|path| !path.starts_with(prefix)) {
        return Err(badRequest("技能资源必须位于 SKILL.md 所在目录内"));
    }
    let mainText = std::str::from_utf8(&files[&manifestPath])
        .map_err(|_| badRequest("插件文本内容不是有效的 UTF-8 编码，请检查文件编码后重新上传"))?;
    let fm = frontmatter(mainText).map_err(|_| badRequest("SKILL.md 前言格式无效"))?;
    let Some(name) = fm.get("name").and_then(Value::as_str) else {
        return Err(badRequest("技能 name 必须为不超过 64 字符的小驼峰或短横线名称"));
    };
    if !validSkillName(name) {
        return Err(badRequest("技能 name 必须为不超过 64 字符的小驼峰或短横线名称"));
    }
    normalizeTeamFilePath(name)
        .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST), e.message))?;
    if agentOperation && service.isBuiltin(name) {
        return Err(fail(
            StatusCode::FORBIDDEN,
            format!(
                "禁止覆盖或改动系统内置技能“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
            ),
        ));
    }
    let Some(description) = fm.get("description").and_then(Value::as_str) else {
        return Err(badRequest("技能 description 必须为 1 至 1024 字符"));
    };
    if description.trim().is_empty() || description.encode_utf16().count() > 1024 {
        return Err(badRequest("技能 description 必须为 1 至 1024 字符"));
    }
    let incomingVersion = fm
        .get("metadata")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("version"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");

    let skillsDir = data.join("skills");
    withSkillsLock(data, |_scope| {
        fs::create_dir_all(&skillsDir)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法创建技能目录：{e}")))?;
        let dirMeta = fs::symlink_metadata(&skillsDir)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法检查技能目录：{e}")))?;
        if dirMeta.file_type().is_symlink() || !dirMeta.is_dir() {
            return Err(forbidden("技能目录不能是符号链接"));
        }
        let existing = fs::read_dir(&skillsDir)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法读取技能目录：{e}")))?
            .flatten()
            .find_map(|entry| {
                let entryName = entry.file_name().to_string_lossy().into_owned();
                entryName.eq_ignore_ascii_case(name).then_some(entryName)
            });
        if let Some(ref existingName) = existing
            && existingName != name
        {
            return Err(fail(
                StatusCode::CONFLICT,
                format!("技能目录“{existingName}”与“{name}”大小写冲突，请先统一名称"),
            ));
        }
        let target = skillsDir.join(name);
        if existing.is_some() {
            let targetMeta = fs::symlink_metadata(&target)
                .map_err(|_| forbidden("现有技能必须是独立的普通目录"))?;
            if targetMeta.file_type().is_symlink() || !targetMeta.is_dir() {
                return Err(forbidden("现有技能必须是独立的普通目录"));
            }
            let currentMain = target.join("SKILL.md");
            let mainMeta = fs::symlink_metadata(&currentMain)
                .map_err(|_| forbidden("现有技能主文件必须是普通文件"))?;
            if mainMeta.file_type().is_symlink() || !mainMeta.is_file() {
                return Err(forbidden("现有技能主文件必须是普通文件"));
            }
            if hasNestedSkillManifest(&target, true)? {
                return Err(fail(StatusCode::CONFLICT, "目录中包含其他技能，不能整体替换"));
            }
            if !force {
                let prevVer = if mainMeta.len() <= maxSkillBytes as u64 {
                    fs::read_to_string(&currentMain)
                        .ok()
                        .and_then(|s| frontmatter(&s).ok())
                        .and_then(|m| {
                            m.get("metadata")
                                .and_then(Value::as_object)
                                .and_then(|meta| meta.get("version"))
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        })
                } else {
                    None
                };
                requireNewerVersion(prevVer.as_deref(), incomingVersion, &format!("技能“{name}”"))
                    .map_err(|e| {
                        TurnError::new(
                            StatusCode::from_u16(e.status as u16).unwrap_or(StatusCode::CONFLICT),
                            e.message,
                        )
                    })?;
            }
        }

        let tempDir = data.join(format!(".skillInstall-{}", Uuid::new_v4()));
        let staged = tempDir.join("new");
        let backup = tempDir.join("previous");
        let mut preserveBackup = false;

        let outcome = (|| -> Result<(), Fail> {
            fs::create_dir_all(&staged)
                .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法创建技能暂存目录：{e}")))?;
            for (path, content) in &files {
                let rel = &path[prefix.len()..];
                let dest = staged.join(rel);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent).map_err(|e| {
                        fail(StatusCode::INTERNAL_SERVER_ERROR, format!("写入技能暂存文件失败：{e}"))
                    })?;
                }
                writeExclusivePrivate(&dest, content).map_err(|e| {
                    fail(StatusCode::INTERNAL_SERVER_ERROR, format!("写入技能暂存文件失败：{e}"))
                })?;
            }
            if existing.is_some() {
                fs::rename(&target, &backup).map_err(|e| {
                    fail(StatusCode::INTERNAL_SERVER_ERROR, format!("备份旧版技能失败：{e}"))
                })?;
            }
            if let Err(err) = fs::rename(&staged, &target) {
                if existing.is_some()
                    && let Err(restoreErr) = fs::rename(&backup, &target)
                {
                    preserveBackup = true;
                    return Err(fail(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!(
                            "技能更新失败，旧版保留在 {}，请恢复后重试（{err}; {restoreErr}）",
                            backup.display()
                        ),
                    ));
                }
                return Err(fail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("替换技能目录失败：{err}"),
                ));
            }
            Ok(())
        })();

        if !preserveBackup {
            let _ = fs::remove_dir_all(&tempDir);
        }
        outcome?;
        Ok(name.to_owned())
    })
}

fn writeExclusivePrivate(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
