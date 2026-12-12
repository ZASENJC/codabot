//! 原生 Rust 工作区文件内置工具（R3a：`id = "files"`，原 `"workspace"` 改名迁移）：
//! - 导出 `read`、`write`、`edit`、`ls`、`glob`、`grep`、`downloadImage` 七个工具；
//! - 复用宿主 `WorkspaceFiles`（`ScopedFiles`、`Leases`、`WriteQueue`、受保护路径守卫与打开文档保护）；
//! - `downloadImage` 使用 `coda_core::origin::resolvePublicAddresses` 校验公网地址并钉住远端 IP 防 DNS 重绑定，
//!   拒绝重定向与非光栅图片，以 `WriteMode::Exclusive` 落盘至 `assets/chatImages/`；
//! - `migrateLegacyWorkspaceToolToFiles` 在挂载新 `"workspace"` 协作空间工具前执行一次性幂等迁移。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, hostFailure,
    makeSpec,
};
use crate::{
    driver::toolResult,
    files::{FilePolicy, ImageOptions, OwnedFilePolicy, WorkspaceMode},
    plugins::installer::{matchesBundledHash, sha256Hex, writeAtomicFile},
};
use coda_contracts::HostFailure;
use coda_core::origin::resolvePublicAddresses;
use coda_core::storage::{LockKind, PathKey, ScopedFiles, WriteMode, WriteQueue};
use coda_host::BoxFuture;
use coda_kernel::embedded::CancellationToken;
use reqwest::{Client, header::ACCEPT, redirect::Policy};
use rustls_platform_verifier::BuilderVerifierExt;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    net::IpAddr,
    path::Path,
    sync::{Arc, LazyLock},
    time::Duration,
};
use url::{Host, Url};
use uuid::Uuid;

const maxDownloadImageBytes: usize = 20 * 1024 * 1024;
const maxLegacyToolBytes: usize = 20 * 1024 * 1024;
const maxMigrationJsonBytes: usize = 16 * 1024 * 1024;
const downloadImageTimeout: Duration = Duration::from_secs(20);
const downloadConnectTimeout: Duration = Duration::from_secs(15);

pub struct FilesBuiltinToolPlugin;

const filesPrompt: &str = "\
Paths resolve against the current workspace. Never change files outside the workspace; global skill folders are read-only (skills and their bundled files).
Read the relevant part of an existing file before changing it so you do not overwrite the user's edits.
When an available skill matches the task, read its SKILL.md first and then only the local references it points to as needed; never load every skill at once or guess a skill's content from its name.";

const filesReadme: &str = "\
# 工作区文件（files）

## 功能职责

提供当前工作区内的文件读取、目录列表、文件写入、局部编辑、按路径/正则搜索以及公开远程图片下载能力，并支持只读访问全局技能目录（工具插件标识 `\"files\"`）。

## 接口与能力

- 始终提供只读工具：`read`（支持纯文本/代码、图片及桌面端 Office/OpenDocument/RTF/EPUB/PDF 文本层抽取并按行分页）、`ls`、`glob`、`grep`。
- 非只读模式（`readOnly: false`）额外提供：`write`、`edit`、`downloadImage`（顺序执行，最大 20 MB，校验公网 HTTPS 与图片魔数，拒绝 SVG 与私网/本机地址）。

## 配置规则

- `readOnly`（布尔值，默认 `false`）：开启后仅注册只读工具，拒绝写入、编辑和下载图片。";

static baseFileCatalog: LazyLock<Vec<Value>> = LazyLock::new(|| {
    let mut items: Vec<Value> =
        serde_json::from_str(include_str!("../files/catalog.json")).expect("内置文件工具声明无效");
    items.push(json!({
        "name": "downloadImage",
        "label": "下载图片",
        "description": "Download a public HTTPS image into the current workspace and return its workspace-relative path and MIME type. Supports PNG, JPEG, WebP, GIF, AVIF and BMP up to 20 MB each; rejects images behind a login, SVG, or local and private-network addresses.",
        "promptGuidelines": [
            "Only download public HTTPS image URLs directly into assets/chatImages; do not use curl or wget for images."
        ],
        "parameters": {
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 8192,
                    "description": "Public HTTPS direct image URL."
                }
            },
            "required": ["url"],
            "additionalProperties": false
        }
    }));
    items
});

impl BuiltinToolPlugin for FilesBuiltinToolPlugin {
    fn id(&self) -> &'static str {
        "files"
    }

    fn displayName(&self) -> &'static str {
        "工作区文件"
    }

    fn description(&self) -> &'static str {
        "读取、写入、编辑、列目录、搜索当前工作区文件，以及下载公开 HTTPS 图片"
    }

    fn readme(&self) -> &'static str {
        filesReadme
    }

    fn prompt(&self) -> &'static str {
        filesPrompt
    }

    fn configRules(&self) -> Vec<Value> {
        vec![json!({
            "type": "switch",
            "field": "readOnly",
            "title": "只读模式",
            "value": false,
            "info": "开启后仅允许读取与检索，禁止写入、编辑或下载图片"
        })]
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        for key in merged.keys() {
            if key != "readOnly" {
                return Err("工作区文件配置包含未知字段".into());
            }
        }
        let readOnly = match merged.get("readOnly") {
            None => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return Err("readOnly 必须是布尔值".into()),
        };
        let mut out = Map::new();
        out.insert("readOnly".into(), Value::Bool(readOnly));
        Ok(out)
    }

    fn describeTools(&self, config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        let readOnly = config
            .get("readOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut specs = Vec::new();
        for raw in baseFileCatalog.iter() {
            let name = raw["name"].as_str().expect("内置文件工具缺少 name");
            if readOnly && matches!(name, "write" | "edit" | "downloadImage") {
                continue;
            }
            let description = raw["description"]
                .as_str()
                .expect("内置文件工具缺少 description");
            let parameters = raw
                .get("parameters")
                .cloned()
                .unwrap_or_else(|| json!({ "type": "object" }));
            let mut guidelines: Vec<String> = raw
                .get("promptGuidelines")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if readOnly {
                guidelines.push(
                    "The file tools are read-only in this session; they cannot write or edit files. Other tools keep their own capabilities."
                        .into(),
                );
            }
            specs.push(makeSpec(
                name,
                raw.get("label").and_then(Value::as_str),
                description,
                parameters,
                guidelines,
                raw.get("executionMode").and_then(Value::as_str),
            ));
        }
        specs
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            let access = ctx.workspaceAccess.ok_or_else(|| {
                hostFailure(
                    400,
                    "INVALID_INPUT",
                    "此对话未提供工作目录，无法使用工作区文件工具",
                )
            })?;
            let configReadOnly = ctx
                .config
                .get("readOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let policySnapshot = (access.policy)().map_err(|err| {
                hostFailure(403, "FORBIDDEN", format!("读取工作区文件策略失败：{err}"))
            })?;
            let effectiveMode = if configReadOnly || policySnapshot.mode == WorkspaceMode::ReadOnly
            {
                WorkspaceMode::ReadOnly
            } else {
                policySnapshot.mode
            };
            if effectiveMode == WorkspaceMode::Unavailable {
                return Err(hostFailure(
                    403,
                    "FORBIDDEN",
                    "工作区文件工具未启用或当前对话不可用",
                ));
            }
            if effectiveMode == WorkspaceMode::ReadOnly
                && matches!(toolName, "write" | "edit" | "downloadImage")
            {
                return Err(hostFailure(403, "FORBIDDEN", "工作区已只读"));
            }

            if toolName == "downloadImage" {
                return executeDownloadImage(
                    access.files.clone(),
                    policySnapshot,
                    args,
                    ctx.cancel.clone(),
                )
                .await;
            }

            let files = access.files.clone();
            let vision = access.vision;
            let nameOwned = toolName.to_owned();
            let cancel = ctx.cancel.clone();
            let argsValue = Value::Object(args);
            let ownedPolicy = OwnedFilePolicy {
                mode: effectiveMode,
                protectedPaths: policySnapshot.protectedPaths,
                openDocuments: policySnapshot.openDocuments,
                builtinSkills: policySnapshot.builtinSkills,
            };
            let value = files
                .executeAsync(
                    nameOwned,
                    argsValue,
                    ownedPolicy,
                    ImageOptions {
                        vision,
                        ..Default::default()
                    },
                    cancel,
                )
                .await
                .map_err(|msg| {
                    if msg == "Operation aborted" {
                        hostFailure(499, "CANCELLED", "操作已取消")
                    } else if msg == "服务暂时不可用，请稍后再试" {
                        hostFailure(503, "SERVICE_UNAVAILABLE", &msg)
                    } else {
                        hostFailure(400, "INVALID_INPUT", &msg)
                    }
                })?;

            let result = toolResult(value)
                .map_err(|err| hostFailure(500, "INTERNAL_ERROR", err.to_string()))?;
            Ok(BuiltinToolOutput::fromResult(result))
        })
    }
}

fn detectRasterImage(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("image/png", "png"));
    }
    if bytes.len() >= 3 && bytes[0] == 0xff && bytes[1] == 0xd8 && bytes[2] == 0xff {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(("image/gif", "gif"));
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some(("image/bmp", "bmp"));
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if matches!(brand, b"avif" | b"avis" | b"mif1") {
            return Some(("image/avif", "avif"));
        }
    }
    None
}

fn buildPinnedImageClient(host: &str, addrs: &[std::net::SocketAddr]) -> Result<Client, HostFailure> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .and_then(|builder| builder.with_platform_verifier())
    .map_err(|_| hostFailure(503, "SERVICE_UNAVAILABLE", "无法初始化出站 TLS"))?
    .with_no_client_auth();
    Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(downloadConnectTimeout)
        .timeout(downloadImageTimeout)
        .pool_max_idle_per_host(0)
        .no_proxy()
        .redirect(Policy::none())
        .resolve_to_addrs(host, addrs)
        .build()
        .map_err(|_| hostFailure(503, "SERVICE_UNAVAILABLE", "无法创建出站图片客户端"))
}

fn validatePublicHttpsImageUrl(raw: &str) -> Result<(Url, String, u16), HostFailure> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 8192 {
        return Err(hostFailure(400, "INVALID_INPUT", "图片地址无效"));
    }
    let url = Url::parse(trimmed)
        .map_err(|_| hostFailure(400, "INVALID_INPUT", "图片地址格式无效"))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(hostFailure(
            403,
            "FORBIDDEN",
            "图片地址须为不含凭据与内网地址的公开 HTTPS 链接",
        ));
    }
    let host = match url.host() {
        Some(Host::Domain(domain)) => {
            let lower = domain.to_ascii_lowercase();
            if !lower.contains('.')
                || lower.ends_with('.')
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
            {
                return Err(hostFailure(
                    403,
                    "FORBIDDEN",
                    "图片地址须为不含凭据与内网地址的公开 HTTPS 链接",
                ));
            }
            domain.to_owned()
        }
        Some(Host::Ipv4(ip)) if coda_core::origin::publicIp(IpAddr::V4(ip)) => ip.to_string(),
        Some(Host::Ipv6(ip)) if coda_core::origin::publicIp(IpAddr::V6(ip)) => ip.to_string(),
        _ => {
            return Err(hostFailure(
                403,
                "FORBIDDEN",
                "图片地址须为不含凭据与内网地址的公开 HTTPS 链接",
            ));
        }
    };
    let port = url.port_or_known_default().unwrap_or(443);
    Ok((url, host, port))
}

async fn executeDownloadImage(
    files: Arc<crate::files::WorkspaceFiles>,
    policySnapshot: crate::driver::DriverFilePolicy,
    args: Map<String, Value>,
    cancel: CancellationToken,
) -> Result<BuiltinToolOutput, HostFailure> {
    for key in args.keys() {
        if key != "url" {
            return Err(hostFailure(
                400,
                "INVALID_INPUT",
                format!("downloadImage 不接受字段 {key}"),
            ));
        }
    }
    let rawUrl = args
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| hostFailure(400, "INVALID_INPUT", "图片地址无效"))?;
    let (url, host, port) = validatePublicHttpsImageUrl(rawUrl)?;

    let addrs = resolvePublicAddresses(&host, port)
        .await
        .map_err(|err| match err {
            coda_core::origin::ResolvePublicError::Forbidden => {
                hostFailure(403, "FORBIDDEN", "目标地址不是合法公网地址")
            }
            coda_core::origin::ResolvePublicError::DohUnavailable(msg)
            | coda_core::origin::ResolvePublicError::Unavailable(msg) => {
                hostFailure(503, "SERVICE_UNAVAILABLE", &msg)
            }
        })?;
    let client = buildPinnedImageClient(&host, &addrs)?;
    let req = client.get(url).header(
        ACCEPT,
        "image/png, image/jpeg, image/webp, image/gif, image/avif, image/bmp, */*;q=0.1",
    );

    let mut response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(hostFailure(499, "CANCELLED", "操作已取消")),
        res = req.send() => res.map_err(|err| hostFailure(502, "BAD_GATEWAY", format!("下载图片失败：{err}")))?,
    };
    if response.status().is_redirection()
        || response
            .remote_addr()
            .is_some_and(|peer| !addrs.contains(&peer))
    {
        return Err(hostFailure(
            403,
            "FORBIDDEN",
            "下载图片遇到重定向或连接校验失败，已拦截",
        ));
    }
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(hostFailure(
            502,
            "BAD_GATEWAY",
            format!("下载图片失败（HTTP {status}）"),
        ));
    }

    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(hostFailure(499, "CANCELLED", "操作已取消")),
            res = response.chunk() => res.map_err(|err| hostFailure(502, "BAD_GATEWAY", format!("读取图片响应失败：{err}")))?,
        };
        let Some(chunk) = chunk else {
            break;
        };
        if bytes.len() + chunk.len() > maxDownloadImageBytes {
            return Err(hostFailure(400, "INVALID_INPUT", "图片超过 20 MB 上限"));
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(hostFailure(400, "INVALID_INPUT", "下载的图片内容为空"));
    }
    let (mimeType, ext) = detectRasterImage(&bytes).ok_or_else(|| {
        hostFailure(
            400,
            "INVALID_INPUT",
            "仅支持下载 PNG、JPEG、WebP、GIF、AVIF 或 BMP 图片，不支持 SVG 或其他格式",
        )
    })?;

    let cancelWrite = cancel.clone();
    let savedPath = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let policy = FilePolicy {
            mode: policySnapshot.mode,
            protectedPaths: &policySnapshot.protectedPaths,
            openDocuments: &policySnapshot.openDocuments,
            builtinSkills: &policySnapshot.builtinSkills,
        };
        let ts = chrono::Utc::now().timestamp_millis();
        for attempt in 0..5 {
            let randPart = Uuid::new_v4().simple().to_string();
            let candidate = format!("assets/chatImages/img_{ts}_{}.{ext}", &randPart[..8]);
            match files.createExclusive(&candidate, &bytes, &policy, &cancelWrite) {
                Ok(_) => return Ok(candidate),
                Err(err) if attempt < 4 && err.contains("EEXIST") => continue,
                Err(err) => return Err(err),
            }
        }
        Err("无法分配唯一的图片保存路径".into())
    })
    .await
    .map_err(|err| hostFailure(500, "INTERNAL_ERROR", err.to_string()))?
    .map_err(|msg| hostFailure(400, "INVALID_INPUT", &msg))?;

    let result = toolResult(json!({
        "content": [{
            "type": "text",
            "text": format!("图片已保存到工作区：{savedPath}\nMIME 类型：{mimeType}\n![下载图片](<{savedPath}>)")
        }],
        "details": {
            "path": savedPath,
            "mimeType": mimeType,
        }
    }))
    .map_err(|err| hostFailure(500, "INTERNAL_ERROR", err.to_string()))?;
    Ok(BuiltinToolOutput::fromResult(result))
}

fn pathExistsOrSymlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn readBundledHashes(path: &Path) -> BTreeMap<String, String> {
    let Ok(bytes) = fs::read(path) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            let hash = v.get("hash").and_then(Value::as_str)?.to_owned();
            Some((k, hash))
        })
        .collect()
}

fn isLegacyFilesConfigValue(val: &Value) -> bool {
    let Some(map) = val.as_object() else {
        return false;
    };
    if map.keys().any(|k| {
        matches!(
            k.as_str(),
            "workspaces" | "defaultWorkspaceId" | "workerOrigin" | "workspaceId" | "collab"
        )
    }) {
        return false;
    }
    map.is_empty() || map.contains_key("readOnly")
}

fn migrateToolConfigInSettings(dataRoot: &Path) -> bool {
    let settingsPath = dataRoot.join("settings.json");
    let Ok(meta) = fs::symlink_metadata(&settingsPath) else {
        return true;
    };
    if !meta.is_file() {
        return true;
    }
    let Ok(key) = PathKey::resolve(&settingsPath) else {
        return false;
    };
    let scopeId = format!("migrate-settings-{}", Uuid::new_v4().simple());
    let Ok(_guard) = WriteQueue::global().acquireLocal(
        &[key],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    ) else {
        return false;
    };
    let Ok(scoped) = ScopedFiles::openUnleasedScoped(dataRoot, &scopeId) else {
        return false;
    };
    let Ok(bytes) = scoped.read("settings.json", maxMigrationJsonBytes) else {
        return false;
    };
    let Ok(mut root) = serde_json::from_slice::<Value>(&bytes) else {
        return true;
    };
    let Some(toolConfigs) = root.get_mut("toolConfigs").and_then(Value::as_object_mut) else {
        return true;
    };
    let Some(legacyVal) = toolConfigs.get("workspace").cloned() else {
        return true;
    };
    if toolConfigs.contains_key("files") || !isLegacyFilesConfigValue(&legacyVal) {
        return true;
    }
    toolConfigs.insert("files".into(), legacyVal);
    toolConfigs.remove("workspace");
    let Ok(nextBytes) = serde_json::to_vec_pretty(&root) else {
        return false;
    };
    scoped
        .write("settings.json", &nextBytes, WriteMode::Atomic, None)
        .is_ok()
}

fn migrateMarkerPair(dataRoot: &Path, suffix: &str) -> bool {
    let toolsDir = dataRoot.join("tools");
    let toolsV2Dir = dataRoot.join("toolsV2");
    if pathExistsOrSymlink(&toolsDir.join(format!("files.{suffix}")))
        || pathExistsOrSymlink(&toolsV2Dir.join(format!("files.{suffix}")))
    {
        return true;
    }
    for dir in [&toolsDir, &toolsV2Dir] {
        let oldPath = dir.join(format!("workspace.{suffix}"));
        let Ok(meta) = fs::symlink_metadata(&oldPath) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let target = dir.join(format!("files.{suffix}"));
        if fs::rename(&oldPath, &target).is_ok() {
            return true;
        }
        let Ok(bytes) = fs::read(&oldPath) else {
            return false;
        };
        if writeAtomicFile(&target, &bytes).is_err() {
            return false;
        }
        return fs::remove_file(&oldPath).is_ok();
    }
    true
}

fn replaceWorkspaceInArray(arr: &mut Vec<Value>) -> bool {
    let mut changed = false;
    let mut seen = HashSet::new();
    let mut next = Vec::with_capacity(arr.len());
    for item in arr.drain(..) {
        let mapped = match item {
            Value::String(ref s) if s == "workspace" => {
                changed = true;
                Value::String("files".into())
            }
            other => other,
        };
        if let Value::String(ref s) = mapped {
            if seen.insert(s.clone()) {
                next.push(mapped);
            } else {
                changed = true;
            }
        } else {
            next.push(mapped);
        }
    }
    *arr = next;
    changed
}

fn migrateBotsJson(botsRoot: &Path) -> bool {
    let botsJsonPath = botsRoot.join("bots.json");
    let Ok(meta) = fs::symlink_metadata(&botsJsonPath) else {
        return true;
    };
    if !meta.is_file() {
        return true;
    }
    let Ok(key) = PathKey::resolve(&botsJsonPath) else {
        return false;
    };
    let scopeId = format!("migrate-bots-{}", Uuid::new_v4().simple());
    let Ok(_guard) = WriteQueue::global().acquireLocal(
        &[key],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    ) else {
        return false;
    };
    let Ok(scoped) = ScopedFiles::openUnleasedScoped(botsRoot, &scopeId) else {
        return false;
    };
    let Ok(bytes) = scoped.read("bots.json", maxMigrationJsonBytes) else {
        return false;
    };
    let Ok(mut root) = serde_json::from_slice::<Value>(&bytes) else {
        return true;
    };
    let Some(botsObj) = root.get_mut("bots").and_then(Value::as_object_mut) else {
        return true;
    };
    let mut changed = false;
    for bot in botsObj.values_mut() {
        let Some(botMap) = bot.as_object_mut() else {
            continue;
        };
        if let Some(toolsArr) = botMap
            .get_mut("plugins")
            .and_then(|p| p.get_mut("tools"))
            .and_then(Value::as_array_mut)
        {
            changed |= replaceWorkspaceInArray(toolsArr);
        } else if let Some(pluginsArr) = botMap.get_mut("plugins").and_then(Value::as_array_mut) {
            changed |= replaceWorkspaceInArray(pluginsArr);
        }
        if let Some(toolsArr) = botMap.get_mut("tools").and_then(Value::as_array_mut) {
            changed |= replaceWorkspaceInArray(toolsArr);
        }
    }
    if !changed {
        return true;
    }
    let Ok(nextBytes) = serde_json::to_vec_pretty(&root) else {
        return false;
    };
    scoped
        .write("bots.json", &nextBytes, WriteMode::Atomic, None)
        .is_ok()
}

fn backupCustomLegacyWorkspaceTool(
    toolsV2Dir: &Path,
    legacyJs: &Path,
    bytes: &[u8],
    sha256: &str,
) -> bool {
    let primaryBackup = toolsV2Dir.join("workspace.userBackup.tool.js");
    if !pathExistsOrSymlink(&primaryBackup) {
        if fs::rename(legacyJs, &primaryBackup).is_ok() {
            return true;
        }
        if writeAtomicFile(&primaryBackup, bytes).is_ok() {
            return fs::remove_file(legacyJs).is_ok();
        }
        return false;
    }

    if let Ok(existing) = fs::read(&primaryBackup)
        && sha256Hex(&existing) == sha256
    {
        return fs::remove_file(legacyJs).is_ok();
    }

    for index in 1..=99 {
        let numberedBackup = toolsV2Dir.join(format!("workspace.userBackup.{index}.tool.js"));
        if pathExistsOrSymlink(&numberedBackup) {
            if let Ok(existing) = fs::read(&numberedBackup)
                && sha256Hex(&existing) == sha256
            {
                return fs::remove_file(legacyJs).is_ok();
            }
            continue;
        }
        if fs::rename(legacyJs, &numberedBackup).is_ok() {
            return true;
        }
        if writeAtomicFile(&numberedBackup, bytes).is_ok() {
            return fs::remove_file(legacyJs).is_ok();
        }
        return false;
    }

    false
}

/// R3a 一次性幂等启动迁移：必须在挂载新 `"workspace"` 协作空间工具之前执行。
/// 将遗留文件工具插件 ID `"workspace"` 的数据目录、配置、停用/卸载标记、`.tool.js` 产物及 `bots.json` 引用迁至 `"files"`，
/// 并写入 `<dataRoot>/tools/.migratedWorkspaceToFiles` 标记，防止后续误迁新 `"workspace"` 协作空间状态。
pub fn migrateLegacyWorkspaceToolToFiles(dataRoot: &Path, botsRoot: &Path) {
    let toolsDir = dataRoot.join("tools");
    let marker = toolsDir.join(".migratedWorkspaceToFiles");
    if pathExistsOrSymlink(&marker) {
        return;
    }

    let mut allSucceeded = true;

    // 1. 迁移 <dataRoot>/toolData/workspace -> <dataRoot>/toolData/files（仅当符合旧文件工具特征且 files 不存在）。
    let oldToolData = dataRoot.join("toolData").join("workspace");
    let newToolData = dataRoot.join("toolData").join("files");
    if pathExistsOrSymlink(&oldToolData) && !pathExistsOrSymlink(&newToolData) {
        let cfgPath = oldToolData.join("config.json");
        if let Ok(cfgMeta) = fs::symlink_metadata(&cfgPath)
            && cfgMeta.is_file()
        {
            match fs::read(&cfgPath) {
                Ok(bytes) => {
                    if let Ok(val) = serde_json::from_slice::<Value>(&bytes)
                        && isLegacyFilesConfigValue(&val)
                        && fs::rename(&oldToolData, &newToolData).is_err()
                    {
                        allSucceeded = false;
                    }
                }
                Err(_) => {
                    allSucceeded = false;
                }
            }
        }
    }

    // 2. 迁移 settings.json 中遗留的 /toolConfigs/workspace（例如 readOnly）至 /toolConfigs/files。
    allSucceeded &= migrateToolConfigInSettings(dataRoot);

    // 3. 迁移 workspace.disabled / .removed -> files.disabled / .removed。
    allSucceeded &= migrateMarkerPair(dataRoot, "disabled");
    allSucceeded &= migrateMarkerPair(dataRoot, "removed");

    // 4. 清理遗留内置 <dataRoot>/toolsV2/workspace.tool.js（复用 matchesBundledHash 安全检查）。
    let toolsV2Dir = dataRoot.join("toolsV2");
    let legacyJs = toolsV2Dir.join("workspace.tool.js");
    if let Ok(meta) = fs::symlink_metadata(&legacyJs)
        && meta.is_file()
    {
        match fs::read(&legacyJs) {
            Ok(bytes) if bytes.len() <= maxLegacyToolBytes => {
                let bundledV2 = readBundledHashes(&toolsV2Dir.join("bundled.json"));
                let bundledV1 = readBundledHashes(&toolsDir.join("bundled.json"));
                let sha256 = sha256Hex(&bytes);
                let matchesOfficial = bundledV2
                    .get("workspace")
                    .is_some_and(|hash| matchesBundledHash(hash, &bytes, &sha256))
                    || bundledV1
                        .get("workspace")
                        .is_some_and(|hash| matchesBundledHash(hash, &bytes, &sha256))
                    || super::isCodaBotToolHeader(&bytes);
                if matchesOfficial {
                    if fs::remove_file(&legacyJs).is_err() {
                        allSucceeded = false;
                    }
                } else if !backupCustomLegacyWorkspaceTool(&toolsV2Dir, &legacyJs, &bytes, &sha256) {
                    allSucceeded = false;
                }
            }
            Ok(_) => {}
            Err(_) => {
                allSucceeded = false;
            }
        }
    }

    // 5. 原子更新 <botsRoot>/bots.json 中的 "workspace" -> "files"。
    allSucceeded &= migrateBotsJson(botsRoot);

    // 6. 仅当全部关键迁移步骤均无 I/O 失败时写入迁移完成标记。
    if allSucceeded {
        let _ = writeAtomicFile(&marker, b"1\n");
    }
}
