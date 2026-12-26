//! 文件扩展管理原生路由（6 条）：
//! - `GET /api/ext/list`
//! - `GET /api/ext/read`
//! - `POST /api/ext/install`
//! - `PUT /api/ext/save`
//! - `PUT /api/ext/setEnabled`
//! - `DELETE /api/ext/uninstall`
//!
//! 扩展配置读写一律经 N4-D `SettingsStore` 单一写者，安装语法检查经独立编译子进程执行。
use super::{
    badRequest, forbidden,
    manifest::{
        ExtMetadata, commonJson, ensureWithinLimit, isBuiltinExt, mapInstallerError,
        parseExtMetadata, validateExtConfig, validExtName,
    },
    notFound, requireLocal, tools,
};
use crate::{
    plugins::{
        compiler,
        installer::{maxArtifactBytes, requireNewerVersion},
    },
    routes::{
        Caller, Control, Fail, Out,
        files::{fsPath::fail, sendFile},
        invalidField, strictObject, text,
    },
};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts};
use coda_core::storage::{FileKind, LockKind, PathKey, ScopedFiles, WriteGuard, WriteMode, WriteQueue};
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Duration};
use uuid::Uuid;

const lockWait: Duration = Duration::from_secs(10);

fn requireExtName(input: &Map<String, Value>) -> Result<String, Fail> {
    let name = text(input, "name", 1, 96)?;
    if !validExtName(name) {
        return Err(invalidField("name"));
    }
    Ok(name.to_owned())
}

fn lockExtFile(
    dataRoot: &Path,
    name: &str,
) -> Result<(WriteGuard, String, std::path::PathBuf), Fail> {
    let dir = dataRoot.join("ext");
    fs::create_dir_all(&dir)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法创建文件扩展目录：{e}")))?;
    if fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(forbidden("文件扩展目录不能是符号链接"));
    }
    let canon = dunce::canonicalize(&dir)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法解析文件扩展目录：{e}")))?;
    #[cfg(target_os = "linux")]
    let keys = {
        let baseKey = PathKey::resolve(&canon)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let lowerName = name.to_ascii_lowercase();
        let mut keys = vec![baseKey.joinParts(&[&format!("{name}.umd.js")])];
        if lowerName != name {
            // Linux 路径键区分大小写，同时锁定小写规范键以串行化仅大小写不同的并发安装与冲突校验。
            keys.push(baseKey.joinParts(&[&format!("{lowerName}.umd.js")]));
        }
        keys
    };
    #[cfg(not(target_os = "linux"))]
    let keys = [PathKey::resolve(&canon)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .joinParts(&[&format!("{name}.umd.js")])];
    let scope = Uuid::new_v4().to_string();
    let guard = WriteQueue::global()
        .acquireLocal(
            &keys,
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )
        .map_err(|e| fail(StatusCode::CONFLICT, format!("文件扩展正被占用：{e}")))?;
    Ok((guard, scope, canon))
}

fn readExtFile(dataRoot: &Path, name: &str) -> Result<(ExtMetadata, String), Fail> {
    let path = dataRoot.join("ext").join(format!("{name}.umd.js"));
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(notFound("文件扩展不存在"));
        }
        Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
    };
    if !meta.is_file() {
        return Err(badRequest("文件扩展必须是普通文件"));
    }
    ensureWithinLimit(usize::try_from(meta.len()).unwrap_or(usize::MAX), "文件扩展")?;
    let bytes = fs::read(&path).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    ensureWithinLimit(bytes.len(), "文件扩展")?;
    let source =
        std::str::from_utf8(&bytes).map_err(|_| badRequest("文件扩展不是有效的 UTF-8 编码"))?;
    let metadata = parseExtMetadata(source, name)?;
    let revision = format!("{:x}", Sha256::digest(&bytes));
    Ok((metadata, revision))
}

/// 匹配 `codaExts["ext-foo"]` 或 `codaExts['ext-foo']`（允许空白）。
fn hasExtExport(source: &str, name: &str) -> bool {
    let mut rest = source;
    while let Some(pos) = rest.find("codaExts") {
        let after = rest[pos + "codaExts".len()..].trim_start();
        if let Some(afterBracket) = after.strip_prefix('[') {
            let afterWs = afterBracket.trim_start();
            for quote in ['"', '\''] {
                if let Some(afterQuote) = afterWs.strip_prefix(quote)
                    && let Some(afterName) = afterQuote.strip_prefix(name)
                    && let Some(afterEndQuote) = afterName.strip_prefix(quote)
                    && afterEndQuote.trim_start().starts_with(']')
                {
                    return true;
                }
            }
        }
        rest = &rest[pos + "codaExts".len()..];
    }
    false
}

pub(super) async fn handleList(control: &Control, caller: &Caller) -> Result<Out, Fail> {
    let canManage = caller.localOwner;
    let settingsMap = control
        .settings
        .read()
        .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?;
    let savedConfigs = settingsMap
        .get("extConfigs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let dataRoot = control.data.clone();
    let bundleDir = control.pluginExtBundle().map(Path::to_path_buf);

    let extensions = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, Fail> {
        let dir = dataRoot.join("ext");
        let Ok(files) = ScopedFiles::openUnleased(&dir) else {
            return Ok(Vec::new());
        };
        let Ok(entries) = files.list("") else {
            return Ok(Vec::new());
        };
        let disabledSet: std::collections::HashSet<String> = entries
            .iter()
            .filter_map(|e| e.name.strip_suffix(".disabled").map(str::to_owned))
            .collect();
        let mut names: Vec<String> = entries
            .iter()
            .filter(|e| e.kind == FileKind::File)
            .filter_map(|e| e.name.strip_suffix(".umd.js"))
            .filter(|stem| validExtName(stem))
            .map(str::to_owned)
            .collect();
        names.sort();

        let mut out = Vec::with_capacity(names.len());
        for name in names {
            let builtin = isBuiltinExt(&dataRoot, bundleDir.as_deref(), &name);
            let enabled = !disabledSet.contains(&name);
            let url = format!("/api/ext/read?name={name}");
            match readExtFile(&dataRoot, &name) {
                Ok((meta, revision)) => {
                    let mut config = Map::new();
                    let mut configError = String::new();
                    if canManage {
                        let rawCfg = savedConfigs
                            .get(&name)
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        match validateExtConfig(&meta.configRules, &rawCfg) {
                            Ok(parsed) => config = parsed,
                            Err(err) => configError = err.turnError().message.clone(),
                        }
                    }
                    let mut obj = commonJson(&meta.common);
                    obj.insert("name".into(), json!(meta.name));
                    obj.insert("id".into(), json!(meta.id));
                    obj.insert("extensions".into(), json!(meta.extensions));
                    obj.insert("resourceKind".into(), json!(meta.resourceKind));
                    if let Some(t) = meta.text {
                        obj.insert("text".into(), json!(t));
                    }
                    if let Some(icon) = meta.icon {
                        obj.insert("icon".into(), json!(icon));
                    }
                    obj.insert(
                        "configRules".into(),
                        Value::Array(meta.configRules.into_iter().map(Value::Object).collect()),
                    );
                    obj.insert("revision".into(), json!(revision));
                    obj.insert("loadError".into(), json!(configError));
                    obj.insert("canManage".into(), json!(canManage));
                    obj.insert("canConfigure".into(), json!(canManage));
                    obj.insert("config".into(), Value::Object(config));
                    obj.insert("builtin".into(), json!(builtin));
                    obj.insert("enabled".into(), json!(enabled));
                    obj.insert("url".into(), json!(url));
                    out.push(Value::Object(obj));
                }
                Err(err) => {
                    if err.turnError().status == StatusCode::NOT_FOUND {
                        continue;
                    }
                    let loadError = err.turnError().message.clone();
                    out.push(json!({
                        "name": name,
                        "id": name,
                        "displayName": name,
                        "description": "",
                        "extensions": [],
                        "resourceKind": "file",
                        "version": "",
                        "readme": "",
                        "author": "",
                        "repository": "",
                        "license": "",
                        "configRules": [],
                        "loadError": loadError,
                        "canManage": canManage,
                        "canConfigure": canManage,
                        "config": {},
                        "builtin": builtin,
                        "enabled": enabled,
                        "url": url,
                    }));
                }
            }
        }
        Ok(out)
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "读取文件扩展列表中断"))??;

    Ok(Out::Data(Value::Array(extensions)))
}

pub(super) async fn handleRead(
    control: &Control,
    parts: &Parts,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "revision"])?;
    if let Some(rev) = input.get("revision")
        && rev.as_str().is_none_or(|s| s.len() > 160)
    {
        return Err(invalidField("revision"));
    }
    let name = requireExtName(input)?;
    let extDir = control.data.join("ext");
    let filePath = extDir.join(format!("{name}.umd.js"));
    let meta = match fs::symlink_metadata(&filePath) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(notFound("文件扩展不存在"));
        }
        Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
    };
    if !meta.is_file() {
        return Err(notFound("文件扩展不存在"));
    }
    if fs::symlink_metadata(extDir.join(format!("{name}.disabled"))).is_ok() {
        return Err(notFound("文件扩展已禁用"));
    }
    let mut extra = HeaderMap::new();
    extra.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    let response = sendFile::send(filePath, &parts.method, &parts.headers, extra).await?;
    Ok(Out::Raw(response))
}

async fn installExtSource(
    control: &Control,
    fileName: &str,
    source: &str,
    force: bool,
    guardBuiltin: bool,
) -> Result<Value, Fail> {
    let Some(name) = fileName
        .strip_suffix(".umd.js")
        .filter(|stem| validExtName(stem))
    else {
        return Err(badRequest("文件名需为 ext-小驼峰格式，例如 ext-image.umd.js"));
    };
    if source.trim().is_empty() {
        return Err(badRequest("文件扩展内容为空，请重新上传扩展脚本"));
    }
    ensureWithinLimit(source.len(), "文件扩展")?;
    if guardBuiltin && isBuiltinExt(&control.data, control.pluginExtBundle(), name) {
        return Err(forbidden(format!(
            "禁止覆盖或改动系统内置文件扩展“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
        )));
    }
    let metadata = parseExtMetadata(source, name)?;
    if !source.contains("codaExtHost") || !hasExtExport(source, name) {
        return Err(badRequest(
            "文件不是兼容的 Coda Bot 文件扩展，请使用扩展脚手架构建并保留原文件名",
        ));
    }
    compiler::verifyJsSyntax(source, fileName, &CancellationToken::new())
        .await
        .map_err(|_| badRequest("文件扩展脚本语法无效，请重新构建完整的 .umd.js 文件"))?;

    let dataRoot = control.data.clone();
    let nameOwned = name.to_owned();
    let fileNameOwned = fileName.to_owned();
    let versionOwned = metadata.common.version.clone();
    let sourceOwned = source.to_owned();

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let (_guard, scope, canonDir) = lockExtFile(&dataRoot, &nameOwned)?;
        #[cfg(target_os = "linux")]
        if let Some(conflict) = fs::read_dir(&canonDir)
            .map_err(|e| {
                fail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("无法读取文件扩展目录：{e}"),
                )
            })?
            .flatten()
            .find_map(|entry| {
                let entryName = entry.file_name().to_string_lossy().into_owned();
                (entryName.eq_ignore_ascii_case(&fileNameOwned) && entryName != fileNameOwned)
                    .then_some(entryName)
            })
        {
            return Err(fail(
                StatusCode::CONFLICT,
                format!("文件扩展“{conflict}”与“{fileNameOwned}”大小写冲突，请先统一名称"),
            ));
        }
        let targetPath = canonDir.join(&fileNameOwned);
        let current = match fs::symlink_metadata(&targetPath) {
            Ok(m) => Some(m),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
        };
        if let Some(ref meta) = current {
            if !meta.is_file() {
                return Err(forbidden("现有文件扩展必须是普通文件"));
            }
            if !force {
                let currentVer = if meta.len() <= maxArtifactBytes as u64 {
                    fs::read_to_string(&targetPath)
                        .ok()
                        .and_then(|raw| parseExtMetadata(&raw, &nameOwned).ok())
                        .map(|m| m.common.version)
                } else {
                    None
                };
                requireNewerVersion(
                    currentVer.as_deref(),
                    &versionOwned,
                    &format!("文件扩展“{nameOwned}”"),
                )
                .map_err(mapInstallerError)?;
            }
        }
        let files = ScopedFiles::openUnleasedScoped(&canonDir, &scope)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let mode = if current.is_some() {
            WriteMode::Atomic
        } else {
            WriteMode::Exclusive
        };
        files
            .write(&fileNameOwned, sourceOwned.as_bytes(), mode, None)
            .map_err(|e| {
                fail(
                    StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    e.to_string(),
                )
            })?;
        let _ = fs::remove_file(canonDir.join(format!("{nameOwned}.removed")));
        Ok(json!({ "name": nameOwned }))
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "文件扩展安装任务中断"))?
}

pub(super) async fn installRemote(
    control: &Control,
    url: &str,
    fileName: Option<&str>,
    force: bool,
    guardBuiltin: bool,
) -> Result<Value, Fail> {
    let resolved = match fileName {
        Some(f) => f.to_owned(),
        None => tools::extractUrlFileName(url)?,
    };
    if resolved.is_empty() {
        return Err(badRequest(
            "下载地址缺少文件名，请使用指向文件的地址，例如 ext-image.umd.js",
        ));
    }
    if resolved.len() > 128 || resolved.contains(['/', '\\']) {
        return Err(badRequest("插件文件名无效，不能包含目录路径或超过 128 字符"));
    }
    if !resolved
        .strip_suffix(".umd.js")
        .is_some_and(validExtName)
    {
        return Err(badRequest(format!(
            "下载文件名“{resolved}”不符合 ext 类型规范，文件名示例：ext-image.umd.js；改名后请重新生成下载链接"
        )));
    }
    let bytes = tools::downloadRemoteBytes(url, "文件扩展").await?;
    let source = tools::readToolSourceUtf8(&bytes)?;
    installExtSource(control, &resolved, &source, force, guardBuiltin).await
}

pub(super) async fn handleInstall(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["fileName", "source", "url", "force"])?;
    let fileName = match input.get("fileName") {
        None => None,
        Some(Value::String(s)) if s.len() <= 128 => Some(s.as_str()),
        Some(_) => return Err(invalidField("fileName")),
    };
    let source = match input.get("source") {
        None => None,
        Some(Value::String(s)) if s.len() <= maxArtifactBytes => Some(s.as_str()),
        Some(_) => return Err(invalidField("source")),
    };
    let url = match input.get("url") {
        None => None,
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 4096 => {
            if url::Url::parse(s).is_err() {
                return Err(invalidField("url"));
            }
            Some(s.as_str())
        }
        Some(_) => return Err(invalidField("url")),
    };
    let force = match input.get("force") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(invalidField("force")),
    };
    requireLocal(caller, "请在桌面端或服务器本机安装文件扩展")?;

    let invalidCombo = if url.is_some() {
        source.is_some()
    } else {
        fileName.is_none() || source.is_none()
    };
    if invalidCombo {
        return Err(badRequest("请选择文件或填写远端地址"));
    }

    let result = if let Some(remoteUrl) = url {
        installRemote(control, remoteUrl, fileName, force, caller.agentOperation).await?
    } else {
        installExtSource(
            control,
            fileName.unwrap(),
            source.unwrap(),
            force,
            caller.agentOperation,
        )
        .await?
    };

    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": result,
            "message": "文件扩展已安装",
        })),
    )))
}

pub(super) async fn handleSave(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "config"])?;
    let name = requireExtName(input)?;
    let Some(Value::Object(config)) = input.get("config") else {
        return Err(invalidField("config"));
    };
    requireLocal(caller, "请在桌面端或服务器本机管理文件扩展配置")?;

    let dataRoot = control.data.clone();
    let settings = control.settings.clone();
    let configOwned = config.clone();
    let nameOwned = name.clone();

    let parsed = tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, Fail> {
        let (_guard, _scope, _dir) = lockExtFile(&dataRoot, &nameOwned)?;
        let (meta, _) = readExtFile(&dataRoot, &nameOwned)?;
        let parsed = validateExtConfig(&meta.configRules, &configOwned)?;
        let valClone = parsed.clone();
        let keyName = nameOwned.clone();
        settings
            .update(|map| {
                let entry = map
                    .entry("extConfigs".to_owned())
                    .or_insert_with(|| Value::Object(Map::new()));
                if !entry.is_object() {
                    *entry = Value::Object(Map::new());
                }
                if let Some(configs) = entry.as_object_mut() {
                    configs.insert(keyName, Value::Object(valClone));
                }
                Ok(())
            })
            .map_err(|e| {
                fail(
                    StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    e.message,
                )
            })?;
        Ok(parsed)
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "保存文件扩展配置中断"))??;

    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": Value::Object(parsed),
            "message": "文件扩展配置已保存",
        })),
    )))
}

pub(super) async fn handleSetEnabled(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "enabled"])?;
    let name = requireExtName(input)?;
    let Some(Value::Bool(enabled)) = input.get("enabled") else {
        return Err(invalidField("enabled"));
    };
    requireLocal(caller, "请在桌面端或服务器本机管理文件扩展")?;

    let dataRoot = control.data.clone();
    let nameOwned = name.clone();
    let enabledVal = *enabled;

    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        let (_guard, scope, canonDir) = lockExtFile(&dataRoot, &nameOwned)?;
        let filePath = canonDir.join(format!("{nameOwned}.umd.js"));
        let fileMeta = match fs::symlink_metadata(&filePath) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(notFound("文件扩展不存在"));
            }
            Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
        };
        if !fileMeta.is_file() {
            return Err(notFound("文件扩展不存在"));
        }
        let markerName = format!("{nameOwned}.disabled");
        let markerPath = canonDir.join(&markerName);
        let markerMeta = match fs::symlink_metadata(&markerPath) {
            Ok(m) => Some(m),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
        };
        if markerMeta.as_ref().is_some_and(|m| !m.is_file()) {
            return Err(fail(StatusCode::CONFLICT, "文件扩展状态文件无效"));
        }
        if enabledVal {
            if markerMeta.is_some() {
                fs::remove_file(&markerPath)
                    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            }
        } else if markerMeta.is_none() {
            let files = ScopedFiles::openUnleasedScoped(&canonDir, &scope)
                .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            files
                .write(&markerName, b"", WriteMode::Exclusive, None)
                .map_err(|e| {
                    fail(
                        StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                        e.to_string(),
                    )
                })?;
        }
        Ok(())
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "切换文件扩展状态中断"))??;

    Ok(Out::Data(json!({ "name": name, "enabled": enabledVal })))
}

pub(super) async fn handleUninstall(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name"])?;
    let name = requireExtName(input)?;
    requireLocal(caller, "请在桌面端或服务器本机卸载文件扩展")?;

    if caller.agentOperation && isBuiltinExt(&control.data, control.pluginExtBundle(), &name) {
        return Err(forbidden(format!(
            "禁止卸载系统内置文件扩展“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
        )));
    }

    let dataRoot = control.data.clone();
    let settings = control.settings.clone();
    let nameOwned = name.clone();

    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        let (_guard, scope, canonDir) = lockExtFile(&dataRoot, &nameOwned)?;
        let filePath = canonDir.join(format!("{nameOwned}.umd.js"));
        let fileMeta = match fs::symlink_metadata(&filePath) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(notFound("文件扩展不存在"));
            }
            Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
        };
        if !fileMeta.is_file() {
            return Err(notFound("文件扩展不存在"));
        }
        let markerPath = canonDir.join(format!("{nameOwned}.disabled"));
        if let Ok(m) = fs::symlink_metadata(&markerPath)
            && !m.is_file()
        {
            return Err(fail(StatusCode::CONFLICT, "文件扩展状态文件无效"));
        }
        let files = ScopedFiles::openUnleasedScoped(&canonDir, &scope)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let removedName = format!("{nameOwned}.removed");
        let removedPath = canonDir.join(&removedName);
        let recorded = files
            .write(&removedName, b"", WriteMode::Exclusive, None)
            .is_ok();
        if let Err(err) = fs::remove_file(&filePath) {
            if recorded {
                let _ = fs::remove_file(&removedPath);
            }
            if err.kind() == std::io::ErrorKind::NotFound {
                return Err(notFound("文件扩展不存在"));
            }
            return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()));
        }
        let _ = fs::remove_file(&markerPath);

        let keyName = nameOwned.clone();
        settings
            .updateIf(|map| {
                let changed = map
                    .get_mut("extConfigs")
                    .and_then(Value::as_object_mut)
                    .is_some_and(|configs| configs.remove(&keyName).is_some());
                Ok(((), changed))
            })
            .map_err(|e| {
                fail(
                    StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    e.message,
                )
            })?;
        Ok(())
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "卸载文件扩展中断"))??;

    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": Value::Null,
            "message": "文件扩展已卸载",
        })),
    )))
}
