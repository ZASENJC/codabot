//! 节点插件管理原生路由（6 条）：
//! - `GET /api/nodes/files`
//! - `GET /api/nodes/get`
//! - `POST /api/nodes/install`
//! - `PUT /api/nodes/save`
//! - `PUT /api/nodes/setEnabled`
//! - `DELETE /api/nodes/uninstall`
//!
//! 节点删除时经 `SettingsStore::removeNodeSettings` 在同一事务中清理节点菜单及配置，
//! 节点配置读写经 `SettingsStore` 单一写者，不另写 `settings.json`。
use super::{
    badRequest, forbidden,
    manifest::{
        commonJson, ensureWithinLimit, isBuiltinNode, mapInstallerError, parseNodeMetadata,
        validateNodeConfig, validCamelName,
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
use std::{fs, path::Path, time::Duration};
use uuid::Uuid;

const lockWait: Duration = Duration::from_secs(10);

fn requireNodeName(input: &Map<String, Value>) -> Result<String, Fail> {
    let name = text(input, "name", 1, 96)?;
    if !validCamelName(name) {
        return Err(invalidField("name"));
    }
    Ok(name.to_owned())
}

fn lockNodeFile(
    dataRoot: &Path,
    name: &str,
) -> Result<(WriteGuard, String, std::path::PathBuf), Fail> {
    let dir = dataRoot.join("nodes");
    fs::create_dir_all(&dir)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法创建节点目录：{e}")))?;
    if fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(forbidden("节点目录不能是符号链接"));
    }
    let canon = dunce::canonicalize(&dir)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法解析节点目录：{e}")))?;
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
        .map_err(|e| fail(StatusCode::CONFLICT, format!("节点正被占用：{e}")))?;
    Ok((guard, scope, canon))
}

fn readNodeFile(dataRoot: &Path, name: &str) -> Result<super::manifest::NodeMetadata, Fail> {
    let path = dataRoot.join("nodes").join(format!("{name}.umd.js"));
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err(notFound("节点不存在")),
        Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
    };
    if !meta.is_file() {
        return Err(badRequest("节点文件无效"));
    }
    ensureWithinLimit(usize::try_from(meta.len()).unwrap_or(usize::MAX), "节点文件")?;
    let bytes = fs::read(&path).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    ensureWithinLimit(bytes.len(), "节点文件")?;
    let source = std::str::from_utf8(&bytes).map_err(|_| badRequest("节点文件不是有效 UTF-8"))?;
    parseNodeMetadata(source, name)
}

pub(super) async fn handleFiles(
    control: &Control,
    parts: &Parts,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name"])?;
    let name = requireNodeName(input)?;
    let nodesDir = control.data.join("nodes");
    let filePath = nodesDir.join(format!("{name}.umd.js"));
    let meta = match fs::symlink_metadata(&filePath) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err(notFound("节点不存在")),
        Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
    };
    if !meta.is_file() {
        return Err(notFound("节点不存在"));
    }
    if fs::symlink_metadata(nodesDir.join(format!("{name}.disabled"))).is_ok() {
        return Err(notFound("节点已禁用"));
    }
    let mut extra = HeaderMap::new();
    extra.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    let response = sendFile::send(filePath, &parts.method, &parts.headers, extra).await?;
    Ok(Out::Raw(response))
}

pub(super) async fn handleGet(control: &Control, caller: &Caller) -> Result<Out, Fail> {
    let canConfigure = caller.localOwner;
    let settingsMap = control
        .settings
        .read()
        .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?;
    let savedConfigs = settingsMap
        .get("nodeConfigs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let dataRoot = control.data.clone();
    let bundleDir = control.pluginNodesBundle().map(Path::to_path_buf);

    let nodes = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, Fail> {
        let dir = dataRoot.join("nodes");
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
            .filter(|stem| validCamelName(stem))
            .map(str::to_owned)
            .collect();
        names.sort();

        let mut out = Vec::with_capacity(names.len());
        for name in names {
            let builtin = isBuiltinNode(&dataRoot, bundleDir.as_deref(), &name);
            let enabled = !disabledSet.contains(&name);
            let url = format!("/api/nodes/files?name={name}");
            match readNodeFile(&dataRoot, &name) {
                Ok(meta) => {
                    let mut config = Map::new();
                    let mut configError = String::new();
                    if canConfigure {
                        let rawCfg = savedConfigs
                            .get(&name)
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        match validateNodeConfig(&meta.configRules, &rawCfg) {
                            Ok(parsed) => config = parsed,
                            Err(err) => configError = err.turnError().message.clone(),
                        }
                    }
                    let mut obj = commonJson(&meta.common);
                    obj.insert("name".into(), json!(meta.name));
                    obj.insert(
                        "configRules".into(),
                        Value::Array(meta.configRules.into_iter().map(Value::Object).collect()),
                    );
                    obj.insert("loadError".into(), json!(configError));
                    obj.insert("builtin".into(), json!(builtin));
                    obj.insert("url".into(), json!(url));
                    obj.insert("enabled".into(), json!(enabled));
                    obj.insert("config".into(), Value::Object(config));
                    obj.insert("canConfigure".into(), json!(canConfigure));
                    out.push(Value::Object(obj));
                }
                Err(err) => {
                    if err.turnError().status == StatusCode::NOT_FOUND {
                        continue;
                    }
                    let loadError = err.turnError().message.clone();
                    out.push(json!({
                        "name": name,
                        "displayName": name,
                        "description": "",
                        "version": "",
                        "author": "",
                        "readme": "",
                        "repository": "",
                        "license": "",
                        "environments": [],
                        "configRules": [],
                        "loadError": loadError,
                        "builtin": builtin,
                        "url": url,
                        "enabled": enabled,
                        "config": {},
                        "canConfigure": canConfigure,
                    }));
                }
            }
        }
        Ok(out)
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "读取节点列表中断"))??;

    Ok(Out::Data(Value::Array(nodes)))
}

async fn installNodeSource(
    control: &Control,
    fileName: &str,
    source: &str,
    force: bool,
    guardBuiltin: bool,
) -> Result<Value, Fail> {
    let Some(name) = fileName
        .strip_suffix(".umd.js")
        .filter(|stem| validCamelName(stem))
    else {
        return Err(badRequest("文件名需为小驼峰格式，例如 imageNode.umd.js"));
    };
    if source.trim().is_empty() {
        return Err(badRequest("节点文件内容为空，请重新上传节点脚本"));
    }
    ensureWithinLimit(source.len(), "节点文件")?;
    if guardBuiltin && isBuiltinNode(&control.data, control.pluginNodesBundle(), name) {
        return Err(forbidden(format!(
            "禁止覆盖或改动系统内置节点插件“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
        )));
    }
    let trimmedStart = source.trim_start();
    let lowerHead: String = trimmedStart.chars().take(16).collect::<String>().to_ascii_lowercase();
    if lowerHead.starts_with("<!doctype html") || lowerHead.starts_with("<html") {
        return Err(badRequest(
            "节点文件实际是 HTML 网页，不是节点脚本，请重新上传构建生成的 .umd.js 文件",
        ));
    }
    // ACT: 仅静态检查脚手架约定与语法，确认安装后由工作台加载执行。
    if !source.contains("codaNodeHost") {
        return Err(badRequest(
            "文件不是兼容的 Coda Bot 节点，请使用节点脚手架构建生成的 .umd.js 文件",
        ));
    }
    if !source.contains(&format!("codaNodes.{name}")) {
        return Err(badRequest(format!(
            "文件名与节点导出名不一致：{fileName} 需要导出 codaNodes.{name}，请按实际节点名修改文件名"
        )));
    }
    let metadata = parseNodeMetadata(source, name)?;
    compiler::verifyJsSyntax(source, fileName, &CancellationToken::new())
        .await
        .map_err(|_| badRequest("节点脚本语法无效，请重新构建并上传完整的 .umd.js 文件"))?;

    let dataRoot = control.data.clone();
    let nameOwned = name.to_owned();
    let fileNameOwned = fileName.to_owned();
    let versionOwned = metadata.common.version.clone();
    let sourceOwned = source.to_owned();

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let (_guard, scope, canonDir) = lockNodeFile(&dataRoot, &nameOwned)?;
        #[cfg(target_os = "linux")]
        if let Some(conflict) = fs::read_dir(&canonDir)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("无法读取节点目录：{e}")))?
            .flatten()
            .find_map(|entry| {
                let entryName = entry.file_name().to_string_lossy().into_owned();
                (entryName.eq_ignore_ascii_case(&fileNameOwned) && entryName != fileNameOwned)
                    .then_some(entryName)
            })
        {
            return Err(fail(
                StatusCode::CONFLICT,
                format!("节点文件“{conflict}”与“{fileNameOwned}”大小写冲突，请先统一名称"),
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
                return Err(forbidden("现有节点必须是普通文件"));
            }
            if !force {
                let currentVer = if meta.len() <= maxArtifactBytes as u64 {
                    fs::read_to_string(&targetPath)
                        .ok()
                        .and_then(|raw| parseNodeMetadata(&raw, &nameOwned).ok())
                        .map(|m| m.common.version)
                } else {
                    None
                };
                requireNewerVersion(
                    currentVer.as_deref(),
                    &versionOwned,
                    &format!("节点“{nameOwned}”"),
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
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "节点安装任务中断"))?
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
            "下载地址缺少文件名，请使用指向文件的地址，例如 audioNode.umd.js",
        ));
    }
    if resolved.len() > 128 || resolved.contains(['/', '\\']) {
        return Err(badRequest("插件文件名无效，不能包含目录路径或超过 128 字符"));
    }
    if !resolved
        .strip_suffix(".umd.js")
        .is_some_and(validCamelName)
    {
        return Err(badRequest(format!(
            "下载文件名“{resolved}”不符合 node 类型规范，文件名示例：audioNode.umd.js；改名后请重新生成下载链接"
        )));
    }
    let bytes = tools::downloadRemoteBytes(url, "节点").await?;
    let source = tools::readToolSourceUtf8(&bytes)?;
    installNodeSource(control, &resolved, &source, force, guardBuiltin).await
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
    requireLocal(caller, "请在桌面端或服务器本机安装节点")?;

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
        installNodeSource(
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
            "message": "节点已安装",
        })),
    )))
}

pub(super) async fn handleSave(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "config"])?;
    let name = requireNodeName(input)?;
    let Some(Value::Object(config)) = input.get("config") else {
        return Err(invalidField("config"));
    };
    requireLocal(caller, "请在桌面端或服务器本机管理节点配置")?;

    let dataRoot = control.data.clone();
    let settings = control.settings.clone();
    let configOwned = config.clone();
    let nameOwned = name.clone();

    let parsed = tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, Fail> {
        let (_guard, _scope, _dir) = lockNodeFile(&dataRoot, &nameOwned)?;
        let meta = readNodeFile(&dataRoot, &nameOwned)?;
        let parsed = validateNodeConfig(&meta.configRules, &configOwned)?;
        let valClone = parsed.clone();
        let keyName = nameOwned.clone();
        settings
            .update(|map| {
                let entry = map
                    .entry("nodeConfigs".to_owned())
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
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "保存节点配置中断"))??;

    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": Value::Object(parsed),
            "message": "节点配置已保存",
        })),
    )))
}

pub(super) async fn handleSetEnabled(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "enabled"])?;
    let name = requireNodeName(input)?;
    let Some(Value::Bool(enabled)) = input.get("enabled") else {
        return Err(invalidField("enabled"));
    };
    requireLocal(caller, "请在桌面端或服务器本机管理节点")?;

    let dataRoot = control.data.clone();
    let nameOwned = name.clone();
    let enabledVal = *enabled;

    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        let (_guard, scope, canonDir) = lockNodeFile(&dataRoot, &nameOwned)?;
        let filePath = canonDir.join(format!("{nameOwned}.umd.js"));
        let fileMeta = match fs::symlink_metadata(&filePath) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(notFound("节点不存在"));
            }
            Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
        };
        if !fileMeta.is_file() {
            return Err(notFound("节点不存在"));
        }
        let markerName = format!("{nameOwned}.disabled");
        let markerPath = canonDir.join(&markerName);
        let markerMeta = match fs::symlink_metadata(&markerPath) {
            Ok(m) => Some(m),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
        };
        if markerMeta.as_ref().is_some_and(|m| !m.is_file()) {
            return Err(fail(StatusCode::CONFLICT, "节点状态文件无效"));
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
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "切换节点状态中断"))??;

    Ok(Out::Data(json!({ "name": name, "enabled": enabledVal })))
}

pub(super) async fn handleUninstall(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name"])?;
    let name = requireNodeName(input)?;
    requireLocal(caller, "请在桌面端或服务器本机管理节点")?;

    if caller.agentOperation && isBuiltinNode(&control.data, control.pluginNodesBundle(), &name) {
        return Err(forbidden(format!(
            "禁止卸载系统内置节点插件“{name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件"
        )));
    }

    let dataRoot = control.data.clone();
    let settings = control.settings.clone();
    let nameOwned = name.clone();

    tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        let (guard, scope, canonDir) = lockNodeFile(&dataRoot, &nameOwned)?;
        let filePath = canonDir.join(format!("{nameOwned}.umd.js"));
        let fileMeta = match fs::symlink_metadata(&filePath) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(notFound("节点不存在"));
            }
            Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
        };
        if !fileMeta.is_file() {
            return Err(notFound("节点不存在"));
        }
        let markerPath = canonDir.join(format!("{nameOwned}.disabled"));
        if let Ok(m) = fs::symlink_metadata(&markerPath)
            && !m.is_file()
        {
            return Err(fail(StatusCode::CONFLICT, "节点状态文件无效"));
        }
        let files = ScopedFiles::openUnleasedScoped(&canonDir, &scope)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let removedName = format!("{nameOwned}.removed");
        let _ = files.write(&removedName, b"", WriteMode::Exclusive, None);
        if let Err(err) = fs::remove_file(&filePath) {
            if err.kind() == std::io::ErrorKind::NotFound {
                return Err(notFound("节点不存在"));
            }
            return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()));
        }
        let _ = fs::remove_file(&markerPath);
        // 释放节点文件写锁后再清理节点菜单（其内部经独立 scope 列出 nodes 目录）。
        drop(guard);

        // 菜单和节点配置基于同一份锁内快照，只提交一次。
        settings.removeNodeSettings(&nameOwned).map_err(|e| {
            fail(
                StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                e.message,
            )
        })?;
        Ok(())
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "卸载节点中断"))??;

    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": Value::Null,
            "message": "节点已卸载",
        })),
    )))
}
