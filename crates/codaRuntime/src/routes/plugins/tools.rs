//! 工具插件管理原生路由（8 条）：
//! - `GET /api/tools/get`
//! - `GET /api/tools/client`
//! - `GET /api/tools/renderers`
//! - `POST /api/tools/action`
//! - `POST /api/tools/install`
//! - `PUT /api/tools/save`
//! - `PUT /api/tools/setEnabled`
//! - `DELETE /api/tools/uninstall`
//!
//! 统一复用 N2-D 安装器（`installOfflineToolV2`/`installRemoteToolV2`/`uninstallToolV2`/`setToolEnabled`）
//! 与 N2-A `PluginRuntime`（`validateToolConfig`/`ensureLoaded`/`unload`/`manage`），闭合 `Installed::V2Only`
//! 在设置页与管理路由不可见的限制，且配置读写一律经 N4-D `SettingsStore` 单一写者。
use super::{
    badRequest, forbidden,
    manifest::{
        ToolClientBundle, commonJson, ensureWithinLimit, isRetiredTool, mapInstallerError,
        parseToolClient, parseV1ToolMetadata, validCamelName, validSha256Hex,
    },
    notFound, requireLocal,
};
use crate::{
    dispatch::RequestSource,
    plugins::{
        OwnerApproval, PluginRuntime, ToolInstallation, TrustedContext,
        builtin::{isRemoved, mergeRuleDefaults},
        installer::{self, InstallToolOutcome, containsRedactedPlaceholder, maxArtifactBytes},
        manifest as v2Manifest,
    },
    routes::{
        Caller, Control, Fail, Out,
        files::fsPath::fail,
        invalidField, strictObject, text, trimmed,
    },
    turn::TurnError,
};
#[cfg(feature = "bot")]
use crate::plugins::BackgroundPlugins;
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::Response,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_contracts::HostCapabilities;
use coda_core::storage::{FileKind, ScopedFiles};
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

const maxBase64SourceBytes: usize = maxArtifactBytes.div_ceil(3) * 4 + 16;
const v1RetiredHint: &str = "此插件使用 v1，已停用；请用插件构建器重建为 v2";

fn pluginRuntime(control: &Control) -> Result<&Arc<PluginRuntime>, Fail> {
    control
        .pluginRuntime()
        .ok_or_else(|| fail(StatusCode::SERVICE_UNAVAILABLE, "原生插件宿主未启用"))
}

fn liveInstallation<'a>(
    control: &'a Control,
    runtime: &'a Arc<PluginRuntime>,
) -> ToolInstallation<'a> {
    ToolInstallation::attached(
        &control.data,
        control.pluginProductBundle(),
        control.pluginV2BuiltinDir(),
        runtime,
    )
}

/// 列表和恢复内置工具不要求启动运行时。其他写操作仍先调用 pluginRuntime。
fn toolInstallation(control: &Control) -> ToolInstallation<'_> {
    match control.pluginRuntime() {
        Some(runtime) => liveInstallation(control, runtime),
        None => ToolInstallation::offline(
            &control.data,
            control.pluginProductBundle(),
            control.pluginV2BuiltinDir(),
            crate::builtinTools::catalog,
        ),
    }
}

fn sha256Hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn requireToolName(input: &Map<String, Value>) -> Result<String, Fail> {
    let name = text(input, "name", 1, 96)?;
    if !validCamelName(name) {
        return Err(invalidField("name"));
    }
    Ok(name.to_owned())
}

fn toolIsDisabled(dataRoot: &Path, name: &str) -> Result<bool, Fail> {
    for folder in ["tools", "toolsV2"] {
        let path = dataRoot.join(folder).join(format!("{name}.disabled"));
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.is_file() {
                return Err(fail(StatusCode::CONFLICT, "工具状态文件无效"));
            }
            return Ok(true);
        }
    }
    Ok(false)
}

fn readRegularFileBytes(path: &Path, label: &str) -> Result<Option<Vec<u8>>, Fail> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
    };
    if !meta.is_file() {
        return Err(badRequest(format!("{label}文件无效")));
    }
    ensureWithinLimit(usize::try_from(meta.len()).unwrap_or(usize::MAX), label)?;
    let bytes = fs::read(path).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    ensureWithinLimit(bytes.len(), label)?;
    Ok(Some(bytes))
}

enum ToolSourceKind {
    V2(Vec<u8>),
    V1(Vec<u8>),
}

/// 解析磁盘上某个已安装工具的实际源字节：
/// 桌面缺省以 `<data>/toolsV2/<name>.tool.js` 为主事实源（内置与用户 v2 统一从此处读取）；
/// 若无 v2 产物才回退 `<data>/tools/<name>.tool.js` 作为已停用的旧 v1 条目（仅供设置页提示、导出与卸载）。
fn resolveInstalledToolBytes(dataRoot: &Path, name: &str) -> Result<Option<ToolSourceKind>, Fail> {
    let v2Path = dataRoot.join("toolsV2").join(format!("{name}.tool.js"));
    if let Some(v2) = readRegularFileBytes(&v2Path, "工具")? {
        return Ok(Some(ToolSourceKind::V2(v2)));
    }
    let legacyPath = dataRoot.join("tools").join(format!("{name}.tool.js"));
    if let Some(leg) = readRegularFileBytes(&legacyPath, "工具")? {
        return Ok(Some(ToolSourceKind::V1(leg)));
    }
    Ok(None)
}

#[derive(Clone)]
struct ListedTool {
    name: String,
    json: Map<String, Value>,
    enabled: bool,
    loadError: String,
    components: Vec<String>,
    configComponent: bool,
    revision: String,
}

fn scanInstalledToolNames(dataRoot: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for folder in ["tools", "toolsV2"] {
        let dir = dataRoot.join(folder);
        let Ok(files) = ScopedFiles::openUnleased(&dir) else {
            continue;
        };
        let Ok(entries) = files.list("") else {
            continue;
        };
        for entry in entries {
            if entry.kind == FileKind::File
                && let Some(stem) = entry.name.strip_suffix(".tool.js")
                && validCamelName(stem)
                && !isRetiredTool(stem)
            {
                names.insert(stem.to_owned());
            }
        }
    }
    names
}

fn fallbackToolJson(name: &str, loadError: &str, enabled: bool, builtin: bool) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("name".into(), json!(name));
    map.insert("version".into(), json!(""));
    map.insert("displayName".into(), json!(name));
    map.insert("description".into(), json!(loadError));
    map.insert("author".into(), json!(""));
    map.insert("repository".into(), json!(""));
    map.insert("license".into(), json!(""));
    map.insert("components".into(), json!([]));
    map.insert("configComponent".into(), json!(false));
    map.insert("configRules".into(), json!([]));
    map.insert("installed".into(), json!(true));
    map.insert("enabled".into(), json!(enabled));
    map.insert("config".into(), json!({}));
    map.insert("revision".into(), json!(""));
    map.insert("loadError".into(), json!(loadError));
    map.insert("builtin".into(), json!(builtin));
    map.insert("optional".into(), json!(false));
    map
}

fn collectInstalledTools(
    control: &Control,
    savedConfigs: &Map<String, Value>,
    canManage: bool,
) -> Result<Vec<ListedTool>, Fail> {
    let dataRoot = &control.data;
    let mut list = Vec::new();
    let installation = toolInstallation(control);
    for &plugin in installation.builtins.all() {
        let name = plugin.id().to_owned();
        if matches!(name.as_str(), "workspace" | "notionImport")
            && control
                .desktopHost
                .workbench()
                .unwrap_or(crate::profile::Workbench::Missing)
                == crate::profile::Workbench::Missing
        {
            continue;
        }
        match isRemoved(dataRoot, &name) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(msg) => {
                list.push(ListedTool {
                    name: name.clone(),
                    json: fallbackToolJson(&name, &msg, false, true),
                    enabled: false,
                    loadError: msg,
                    components: Vec::new(),
                    configComponent: false,
                    revision: String::new(),
                });
                continue;
            }
        }
        let enabledFlag = toolIsDisabled(dataRoot, &name).map(|d| !d).unwrap_or(false);
        let configRules = plugin.configRules();
        let saved = savedConfigs.get(&name);
        let config = if canManage {
            Value::Object(mergeRuleDefaults(&configRules, saved))
        } else {
            json!({})
        };
        let components: Vec<String> = plugin
            .components()
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        let configComponent = plugin.configComponent();
        let revision = format!("builtin:{}:{}", plugin.id(), plugin.version());
        let mut obj = Map::new();
        obj.insert("schemaVersion".into(), json!(2));
        obj.insert("apiVersion".into(), json!(2));
        obj.insert("type".into(), json!("tool"));
        obj.insert("name".into(), json!(plugin.id()));
        obj.insert("displayName".into(), json!(plugin.displayName()));
        obj.insert("description".into(), json!(plugin.description()));
        obj.insert("version".into(), json!(plugin.version()));
        obj.insert("author".into(), json!(plugin.author()));
        obj.insert("repository".into(), json!(plugin.repository()));
        obj.insert("license".into(), json!(plugin.license()));
        obj.insert("readme".into(), json!(plugin.readme()));
        obj.insert("environments".into(), json!(["desktop"]));
        obj.insert("prompt".into(), json!(plugin.prompt()));
        obj.insert("components".into(), json!(components));
        obj.insert("configComponent".into(), json!(configComponent));
        obj.insert("configRules".into(), Value::Array(configRules));
        obj.insert("installed".into(), json!(true));
        obj.insert("enabled".into(), json!(enabledFlag));
        obj.insert("config".into(), config);
        obj.insert("revision".into(), json!(revision));
        obj.insert("loadError".into(), json!(""));
        obj.insert("builtin".into(), json!(true));
        obj.insert("optional".into(), json!(false));
        list.push(ListedTool {
            name,
            json: obj,
            enabled: enabledFlag,
            loadError: String::new(),
            components,
            configComponent,
            revision,
        });
    }

    let names = scanInstalledToolNames(dataRoot);
    // 只在本次列举首次遇到磁盘插件时扫描发行目录。安装和卸载会重新核对。
    let distributed = std::cell::LazyCell::new(|| installation.distributedToolNames());
    for name in names {
        if installation.builtins.contains(&name) {
            continue;
        }
        let enabledFlag = toolIsDisabled(dataRoot, &name).map(|d| !d).unwrap_or(false);
        let builtin = distributed.contains(&name.to_ascii_lowercase());
        let kind = match resolveInstalledToolBytes(dataRoot, &name) {
            Ok(Some(item)) => item,
            Ok(None) => continue,
            Err(err) => {
                let msg = err.turnError().message.clone();
                list.push(ListedTool {
                    name: name.clone(),
                    json: fallbackToolJson(&name, &msg, enabledFlag, builtin),
                    enabled: enabledFlag,
                    loadError: msg,
                    components: Vec::new(),
                    configComponent: false,
                    revision: String::new(),
                });
                continue;
            }
        };

        let saved = savedConfigs.get(&name);
        match kind {
            ToolSourceKind::V2(bytes) => {
                let revision = sha256Hex(&bytes);
                match v2Manifest::parse(&name, &bytes) {
                    Ok(parsed) => {
                        let m = &parsed.manifest;
                        let components: Vec<String> =
                            m.components.iter().map(|c| c.as_str().to_owned()).collect();
                        let configComponent = m.config_component == Some(true);
                        let sourceText = std::str::from_utf8(&bytes).unwrap_or("");
                        let clientCheck = if !components.is_empty() || configComponent {
                            parseToolClient(sourceText).and_then(|c| {
                                c.ok_or_else(|| badRequest("工具声明了组件但缺少客户端界面"))
                            })
                        } else {
                            Ok(ToolClientBundle {
                                code: String::new(),
                                css: String::new(),
                            })
                        };
                        if let Err(err) = clientCheck {
                            let msg = err.turnError().message.clone();
                            list.push(ListedTool {
                                name: name.clone(),
                                json: fallbackToolJson(&name, &msg, enabledFlag, builtin),
                                enabled: enabledFlag,
                                loadError: msg,
                                components: Vec::new(),
                                configComponent: false,
                                revision: String::new(),
                            });
                            continue;
                        }
                        let config = if canManage {
                            Value::Object(v2Manifest::config(m, saved))
                        } else {
                            json!({})
                        };
                        let configRules: Vec<Value> = m
                            .config_rules
                            .iter()
                            .map(|entry| {
                                Value::Object(
                                    entry
                                        .iter()
                                        .map(|(k, v)| (k.clone(), v.0.clone()))
                                        .collect(),
                                )
                            })
                            .collect();
                        let mut obj = Map::new();
                        obj.insert("schemaVersion".into(), json!(m.schema_version));
                        obj.insert("apiVersion".into(), json!(m.api_version));
                        obj.insert("type".into(), json!("tool"));
                        obj.insert("name".into(), json!(m.name.as_str()));
                        obj.insert("displayName".into(), json!(m.display_name.as_str()));
                        obj.insert("description".into(), json!(m.description.as_str()));
                        obj.insert("version".into(), json!(m.version.as_str()));
                        obj.insert(
                            "author".into(),
                            json!(m.author.as_ref().map_or("", |v| v.as_str())),
                        );
                        obj.insert(
                            "repository".into(),
                            json!(m.repository.as_ref().map_or("", |v| v.as_str())),
                        );
                        obj.insert(
                            "license".into(),
                            json!(m.license.as_ref().map_or("", |v| v.as_str())),
                        );
                        obj.insert(
                            "readme".into(),
                            json!(m.readme.as_ref().map_or("", |v| v.as_str())),
                        );
                        obj.insert("environments".into(), json!(["desktop"]));
                        obj.insert(
                            "prompt".into(),
                            json!(m.prompt.as_ref().map_or("", |v| v.as_str())),
                        );
                        obj.insert("components".into(), json!(components));
                        obj.insert("configComponent".into(), json!(configComponent));
                        obj.insert("configRules".into(), Value::Array(configRules));
                        obj.insert("installed".into(), json!(true));
                        obj.insert("enabled".into(), json!(enabledFlag));
                        obj.insert("config".into(), config);
                        obj.insert("revision".into(), json!(revision));
                        obj.insert("loadError".into(), json!(""));
                        obj.insert("builtin".into(), json!(builtin));
                        obj.insert("optional".into(), json!(false));
                        list.push(ListedTool {
                            name,
                            json: obj,
                            enabled: enabledFlag,
                            loadError: String::new(),
                            components,
                            configComponent,
                            revision,
                        });
                    }
                    Err(msg) => {
                        list.push(ListedTool {
                            name: name.clone(),
                            json: fallbackToolJson(&name, &msg, enabledFlag, builtin),
                            enabled: enabledFlag,
                            loadError: msg,
                            components: Vec::new(),
                            configComponent: false,
                            revision: String::new(),
                        });
                    }
                }
            }
            ToolSourceKind::V1(bytes) => {
                let revision = sha256Hex(&bytes);
                let text = match std::str::from_utf8(&bytes) {
                    Ok(t) => t,
                    Err(_) => {
                        let msg = "工具文件不是有效的 UTF-8 编码".to_owned();
                        list.push(ListedTool {
                            name: name.clone(),
                            json: fallbackToolJson(&name, &msg, enabledFlag, builtin),
                            enabled: enabledFlag,
                            loadError: msg,
                            components: Vec::new(),
                            configComponent: false,
                            revision: String::new(),
                        });
                        continue;
                    }
                };
                match parseV1ToolMetadata(text, &name) {
                    Ok(meta) => {
                        // 桌面端已停用 v1 工具插件，一律展示退役提示且不可启用。
                        let loadError = v1RetiredHint.to_owned();
                        let effectiveEnabled = false;
                        let mut configMap = Map::new();
                        for rule in &meta.configRules {
                            if let (Some(field), Some(val)) =
                                (rule.get("field").and_then(Value::as_str), rule.get("value"))
                            {
                                configMap.insert(field.to_owned(), val.clone());
                            }
                        }
                        if let Some(Value::Object(existing)) = saved {
                            configMap.extend(existing.clone());
                        }
                        let mut obj = commonJson(&meta.common);
                        obj.insert("name".into(), json!(meta.name));
                        obj.insert("prompt".into(), json!(meta.prompt));
                        obj.insert("components".into(), json!(meta.components));
                        obj.insert("configComponent".into(), json!(meta.configComponent));
                        obj.insert(
                            "configRules".into(),
                            Value::Array(
                                meta.configRules.into_iter().map(Value::Object).collect(),
                            ),
                        );
                        obj.insert("installed".into(), json!(true));
                        obj.insert("enabled".into(), json!(effectiveEnabled));
                        obj.insert(
                            "config".into(),
                            if canManage {
                                Value::Object(configMap)
                            } else {
                                json!({})
                            },
                        );
                        obj.insert("revision".into(), json!(revision));
                        obj.insert("loadError".into(), json!(loadError));
                        obj.insert("builtin".into(), json!(builtin));
                        obj.insert("optional".into(), json!(false));
                        list.push(ListedTool {
                            name,
                            json: obj,
                            enabled: effectiveEnabled,
                            loadError,
                            components: meta.components,
                            configComponent: meta.configComponent,
                            revision,
                        });
                    }
                    Err(err) => {
                        let msg = err.turnError().message.clone();
                        list.push(ListedTool {
                            name: name.clone(),
                            json: fallbackToolJson(&name, &msg, false, builtin),
                            enabled: false,
                            loadError: msg,
                            components: Vec::new(),
                            configComponent: false,
                            revision: String::new(),
                        });
                    }
                }
            }
        }
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

pub(super) async fn handleGet(control: &Control, caller: &Caller) -> Result<Out, Fail> {
    let canManage = caller.localOwner;
    let settingsMap = control
        .settings
        .read()
        .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?;
    let savedConfigs = settingsMap
        .get("toolConfigs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let tools: Vec<Value> = collectInstalledTools(control, &savedConfigs, canManage)?
        .into_iter()
        .map(|item| Value::Object(item.json))
        .collect();
    Ok(Out::Data(json!({
        "tools": tools,
        "canManage": canManage,
    })))
}

pub(super) async fn handleRenderers(control: &Control) -> Result<Out, Fail> {
    let empty = Map::new();
    let builtins = toolInstallation(control).builtins;
    let renderers: Vec<Value> = collectInstalledTools(control, &empty, false)?
        .into_iter()
        .filter(|tool| {
            !builtins.contains(&tool.name)
                && tool.enabled
                && tool.loadError.is_empty()
                && (!tool.components.is_empty() || tool.configComponent)
                && !tool.revision.is_empty()
        })
        .map(|tool| {
            json!({
                "name": tool.name,
                "tools": tool.components,
                "configComponent": tool.configComponent,
                "url": format!("/api/tools/client?name={}&version={}", tool.name, tool.revision),
            })
        })
        .collect();
    let mut http = axum::response::IntoResponse::into_response(axum::Json(json!({
        "code": 200,
        "data": renderers,
        "message": "成功",
    })));
    http.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(Out::Raw(http))
}

pub(super) async fn handleClient(
    control: &Control,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "version"])?;
    let name = requireToolName(input)?;
    let version = text(input, "version", 64, 64)?;
    if !validSha256Hex(version) {
        return Err(invalidField("version"));
    }
    if toolIsDisabled(&control.data, &name)? {
        return Err(notFound("工具已禁用"));
    }
    let Some(kind) = resolveInstalledToolBytes(&control.data, &name)? else {
        return Err(notFound("工具不存在"));
    };
    let bytes = match kind {
        ToolSourceKind::V2(b) => b,
        ToolSourceKind::V1(_) => return Err(notFound("工具已停用")),
    };
    let revision = sha256Hex(&bytes);
    if revision != version {
        return Err(notFound("工具界面不存在或版本已更新"));
    }
    let source = std::str::from_utf8(&bytes).map_err(|_| badRequest("工具文件不是有效 UTF-8"))?;
    let hasUi = match v2Manifest::parse(&name, &bytes) {
        Ok(p) => !p.manifest.components.is_empty() || p.manifest.config_component == Some(true),
        Err(_) => parseV1ToolMetadata(source, &name)
            .map(|m| !m.components.is_empty() || m.configComponent)
            .unwrap_or(false),
    };
    let Some(client) = parseToolClient(source)? else {
        return Err(notFound("工具界面不存在或版本已更新"));
    };
    if !hasUi {
        return Err(notFound("工具界面不存在或版本已更新"));
    }
    let styleId = serde_json::to_string(&format!("codaToolStyle:{name}"))
        .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "序列化样式标识失败"))?;
    let cssJson = serde_json::to_string(&client.css)
        .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "序列化样式失败"))?;
    let script = format!(
        "{}\n;(() => {{ const id = {styleId}; let style = document.getElementById(id); if (!style) {{ style = document.createElement(\"style\"); style.id = id; document.head.append(style); }} style.textContent = {cssJson}; }})();\n",
        client.code
    );
    let mut response = Response::new(Body::from(script));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/javascript; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(Out::Raw(response))
}

pub(super) async fn handleAction(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "action", "input"])?;
    let name = requireToolName(input)?;
    let action = trimmed(input, "action", 1, 100)?;
    let actionInput = match input.get("input") {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err(invalidField("input")),
    };
    requireLocal(caller, "请在桌面端或服务器本机管理工具")?;

    let mut forceNoStore = false;
    if name == "permissionConnector" {
        // 授权只由主人在设置面板或待批卡上操作：Coda 经 appOperation 发来的请求一律拒绝（§4.3）。
        if caller.agentOperation {
            return Err(forbidden("权限连接器只能在 Coda App 的设置或授权卡上由主人操作"));
        }
        forceNoStore = true;
    }
    if name == "mailbox" {
        if !matches!(caller.source, RequestSource::Local) {
            return Err(forbidden("请在本机桌面插件设置中管理邮箱"));
        }
        let valid = if action == "connect" {
            actionInput.len() == 1
                && matches!(
                    actionInput.get("provider").and_then(Value::as_str),
                    Some("outlook" | "gmail")
                )
        } else {
            matches!(action, "status" | "cancel" | "disconnect") && actionInput.is_empty()
        };
        if !valid {
            return Err(badRequest("邮箱管理操作或参数无效"));
        }
        forceNoStore = true;
    }

    // N2-B2：三个后台插件的管理动作只交给原生后台实例（单一 owner）。放在来源限权与邮箱参数校验之后、
    // 通用的停用检查与 fishPet 自动启用之前：后台实例自己处理这两项，且不能落到无账号作用域的 `runtime.manage`。
    #[cfg(feature = "bot")]
    if let Some(bg) = backgroundPlugin(control, &name) {
        // QQ 会话记忆的列表与删除只给设置面板（docs/imConnectorDesign.md §7.5），Coda 代为操作一律拒绝。
        if name == "qqOfficial" && action.starts_with("chatMemory") && caller.agentOperation {
            return Err(forbidden("QQ 会话记忆只能由主人在 QQ 插件设置里管理"));
        }
        let mut actionInput = actionInput;
        if name == "qqOfficial"
            && caller.agentOperation
            && let Some(Value::Object(config)) = actionInput.get_mut("config")
        {
            // 连接动作（扫码等）会整体保存配置：Coda 代为操作时不能顺带改记忆白名单与开关。
            config.remove("chatMemory");
        }
        let result = bg.manage(&name, action, actionInput).await.map_err(hostFail)?;
        return Ok(actionOut(result, forceNoStore));
    }

    let runtime = pluginRuntime(control)?;

    if toolIsDisabled(&control.data, &name)? {
        if name == "fishPet" && action == "status" {
            return Ok(Out::Data(json!({ "running": false, "enabled": false })));
        }
        if name == "fishPet" && matches!(action, "open" | "openOverlay" | "toggle") {
            installer::setToolEnabled(liveInstallation(control, runtime), &name, true, false)
                .await
                .map_err(mapInstallerError)?;
        } else {
            return Err(forbidden("工具已禁用"));
        }
    }

    let revBytes = if let Some(plugin) = runtime.config().builtins.get(&name) {
        if isRemoved(&control.data, &name)
            .map_err(|msg| fail(StatusCode::CONFLICT, msg))?
        {
            return Err(notFound("工具不存在"));
        }
        format!("builtin:{}:{}", plugin.id(), plugin.version()).into_bytes()
    } else {
        let Some(kind) = resolveInstalledToolBytes(&control.data, &name)? else {
            return Err(notFound("工具不存在"));
        };
        match kind {
            ToolSourceKind::V2(bytes) => bytes,
            ToolSourceKind::V1(_) => return Err(badRequest(v1RetiredHint)),
        }
    };

    let settingsMap = control
        .settings
        .read()
        .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?;
    let confValue = Value::Object(settingsMap);
    let configSlice = confValue
        .pointer(&format!("/toolConfigs/{name}"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut revHasher = Sha256::new();
    revHasher.update(&revBytes);
    revHasher.update(b":");
    revHasher.update(serde_json::to_vec(&configSlice).unwrap_or_default());
    let configRevision = format!("{:x}", revHasher.finalize());

    let context = TrustedContext {
        sessionId: format!("manage:{name}:{}", Uuid::new_v4()),
        workspace: None,
        workspaceId: None,
        codaId: None,
        leaseClient: None,
        isOwner: true,
        isLocalDevice: matches!(caller.source, RequestSource::Local),
        restricted: false,
        mobile: false,
        accountScope: None,
    };
    let cancel = CancellationToken::new();
    let result = runtime
        .manage(
            &name,
            &confValue,
            configRevision,
            action,
            actionInput,
            context,
            cancel,
        )
        .await
        .map_err(|(status, msg)| {
            fail(
                StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                msg,
            )
        })?;

    Ok(actionOut(result, forceNoStore))
}

fn actionOut(result: Value, forceNoStore: bool) -> Out {
    if !forceNoStore {
        return Out::Data(result);
    }
    let mut http = axum::response::IntoResponse::into_response(axum::Json(json!({
        "code": 200,
        "data": result,
        "message": "成功",
    })));
    http.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Out::Raw(http)
}

/// N2-B2 原生后台实例托管的插件：开关打开时管理、保存与启停都交给 `BackgroundPlugins`，保证单一 owner。
#[cfg(feature = "bot")]
fn backgroundPlugin<'a>(control: &'a Control, name: &str) -> Option<&'a Arc<BackgroundPlugins>> {
    if matches!(name, "mailbox" | "qqOfficial" | "fishPet" | "permissionConnector") {
        control.backgroundPlugins()
    } else {
        None
    }
}

#[cfg(feature = "bot")]
fn hostFail(err: coda_contracts::HostFailure) -> Fail {
    let status = u16::try_from(err.status)
        .ok()
        .and_then(|s| StatusCode::from_u16(s).ok())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    // 5xx 统一对外文案，钥匙串与存储错误的内部细节不回传页面；保留错误码供前端区分。
    let message = if status.is_server_error() {
        "服务暂时不可用，请稍后再试".to_owned()
    } else {
        err.message
    };
    crate::routes::files::fsPath::coded(status, message, err.code.as_str())
}

/// 覆盖安装三个后台插件后撤销旧后台实例（与 Bun `utils/plugins/install.ts` 一致），下次启用或应用配置时按新代码重建。
async fn unloadBackgroundAfterInstall(control: &Control, outcome: &InstallToolOutcome) -> Result<(), Fail> {
    #[cfg(feature = "bot")]
    if let Some(bg) = backgroundPlugin(control, &outcome.name) {
        bg.manage(&outcome.name, "unload", Map::new())
            .await
            .map_err(hostFail)?;
    }
    #[cfg(not(feature = "bot"))]
    let _ = (control, outcome);
    Ok(())
}

fn storeToolConfig(control: &Control, name: &str, validated: &Map<String, Value>) -> Result<(), Fail> {
    let name = name.to_owned();
    let validated = validated.clone();
    control
        .settings
        .update(|map| {
            let entry = map
                .entry("toolConfigs".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if !entry.is_object() {
                *entry = Value::Object(Map::new());
            }
            if let Some(configs) = entry.as_object_mut() {
                configs.insert(name, Value::Object(validated));
            }
            Ok(())
        })
        .map_err(|e| {
            fail(
                StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                e.message,
            )
        })
}

/// 与 Bun `routes/tools/save.ts` 的原生分支同一流程：QQ 新密钥先经后台实例存入钥匙串（失败即报错、不保存），
/// `settings.json` 只保存空密钥，最后由后台实例应用新配置。
#[cfg(feature = "bot")]
async fn saveBackground(
    control: &Control,
    bg: &Arc<BackgroundPlugins>,
    name: &str,
    rawConfig: &Map<String, Value>,
) -> Result<Out, Fail> {
    let runtime = pluginRuntime(control)?;
    if runtime.config().builtins.contains(name) {
        if isRemoved(&control.data, name)
            .map_err(|msg| fail(StatusCode::CONFLICT, msg))?
        {
            return Err(notFound("工具不存在"));
        }
    } else {
        let Some(kind) = resolveInstalledToolBytes(&control.data, name)? else {
            return Err(notFound("工具不存在"));
        };
        if matches!(kind, ToolSourceKind::V1(_)) {
            return Err(badRequest(v1RetiredHint));
        }
    }
    let mut input = rawConfig.clone();
    let mut newSecret = String::new();
    if name == "qqOfficial" {
        newSecret = input
            .get("appSecret")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        input.insert("appSecret".into(), Value::String(String::new()));
    }
    let mut validated = runtime
        .validateToolConfig(name, input)
        .await
        .map_err(|(status, msg)| {
            fail(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), msg)
        })?;
    if name == "qqOfficial" {
        if !newSecret.is_empty() {
            let text = |key: &str| {
                validated
                    .get(key)
                    .filter(|v| v.is_string())
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()))
            };
            let mut bind = Map::new();
            bind.insert("appId".into(), text("appId"));
            bind.insert("appSecret".into(), Value::String(newSecret));
            bind.insert(
                "sandbox".into(),
                Value::Bool(validated.get("sandbox") == Some(&Value::Bool(true))),
            );
            bind.insert("ownerOpenid".into(), text("ownerOpenid"));
            bg.manage(name, "bindSecret", bind).await.map_err(hostFail)?;
        }
        validated.insert("appSecret".into(), Value::String(String::new()));
    }
    storeToolConfig(control, name, &validated)?;
    bg.manage(name, "applyConfig", Map::new()).await.map_err(hostFail)?;
    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": Value::Object(validated),
            "message": "工具配置已保存",
        })),
    )))
}

fn outcomeToJson(outcome: InstallToolOutcome) -> Value {
    json!({
        "name": outcome.name,
        "version": outcome.version,
        "sha256": outcome.sha256,
        "exportedTools": outcome.exportedTools,
    })
}

pub(super) async fn installRemote(
    control: &Control,
    url: &str,
    fileName: Option<&str>,
    force: bool,
    guardBuiltin: bool,
) -> Result<Value, Fail> {
    let runtime = pluginRuntime(control)?;
    let cancel = CancellationToken::new();
    let outcome = installer::installRemoteToolV2(
        liveInstallation(control, runtime),
        url,
        fileName,
        force,
        guardBuiltin,
        None,
        HostCapabilities::default(),
        OwnerApproval::zeroCapabilitiesOnly(),
        &cancel,
    )
    .await
    .map_err(mapInstallerError)?;
    unloadBackgroundAfterInstall(control, &outcome).await?;
    Ok(outcomeToJson(outcome))
}

pub(super) async fn handleInstall(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "fileName", "source", "url", "force"])?;
    let name = match input.get("name") {
        None => None,
        Some(Value::String(s)) if validCamelName(s) => Some(s.as_str()),
        Some(_) => return Err(invalidField("name")),
    };
    let fileName = match input.get("fileName") {
        None => None,
        Some(Value::String(s))
            if !s.is_empty()
                && s.len() <= 128
                && !s.contains(['/', '\\'])
                && (s
                    .strip_suffix(".tool.js")
                    .is_some_and(validCamelName)
                    || s.ends_with(".zip")) =>
        {
            Some(s.as_str())
        }
        Some(_) => return Err(invalidField("fileName")),
    };
    let source = match input.get("source") {
        None => None,
        Some(Value::String(s)) if !s.is_empty() && s.len() <= maxBase64SourceBytes => {
            Some(s.as_str())
        }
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
    requireLocal(caller, "请在桌面端或服务器本机管理工具")?;

    let validSource = if name.is_some() {
        url.is_none() && fileName.is_none() && source.is_none()
    } else if url.is_some() {
        source.is_none()
    } else {
        fileName.is_some() && source.is_some()
    };
    if !validSource {
        return Err(badRequest("请选择内置工具名称、本地文件或填写远端地址（三者互斥）"));
    }

    let data = if let Some(builtinName) = name {
        let installation = toolInstallation(control);
        if installation.builtins.contains(builtinName) {
            let outcome =
                installer::reinstallBuiltinTool(installation, builtinName, caller.agentOperation)
                    .await
                    .map_err(mapInstallerError)?;
            unloadBackgroundAfterInstall(control, &outcome).await?;
            outcomeToJson(outcome)
        } else {
            return Err(badRequest("仅支持安装插件列表中提供的内置可选工具"));
        }
    } else if let Some(remoteUrl) = url {
        installRemote(control, remoteUrl, fileName, force, caller.agentOperation).await?
    } else {
        let fname = fileName.unwrap();
        let rawSource = source.unwrap();
        let bytes: Vec<u8> = if fname.ends_with(".zip") {
            let decoded = STANDARD
                .decode(rawSource.trim())
                .map_err(|_| badRequest("离线 ZIP 工具包 Base64 内容无效"))?;
            ensureWithinLimit(decoded.len(), "工具文件")?;
            decoded
        } else {
            ensureWithinLimit(rawSource.len(), "工具文件")?;
            rawSource.as_bytes().to_vec()
        };
        let runtime = pluginRuntime(control)?;
        let cancel = CancellationToken::new();
        let outcome = installer::installOfflineToolV2(
            liveInstallation(control, runtime),
            fname,
            &bytes,
            force,
            caller.agentOperation,
            None,
            HostCapabilities::default(),
            OwnerApproval::zeroCapabilitiesOnly(),
            &cancel,
        )
        .await
        .map_err(mapInstallerError)?;
        unloadBackgroundAfterInstall(control, &outcome).await?;
        outcomeToJson(outcome)
    };

    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": data,
            "message": "工具已安装",
        })),
    )))
}

const qqConnectionKeys: &[&str] = &["authMode", "appId", "appSecret", "sandbox"];

/// QQ 会话记忆的白名单与开关只能在设置面板里改（docs/imConnectorDesign.md §7.3）：保存 QQ 配置时没带
/// `chatMemory` 就沿用原值（免得被缺省值清空）；Coda 代为保存时带了且与原值不同即拒绝。
#[cfg(feature = "bot")]
fn guardQqChatMemory(
    control: &Control,
    caller: &Caller,
    name: &str,
    rawConfig: &Map<String, Value>,
) -> Result<Map<String, Value>, Fail> {
    let mut config = rawConfig.clone();
    if name != "qqOfficial" || (!caller.agentOperation && config.contains_key("chatMemory")) {
        return Ok(config);
    }
    let settings = control
        .settings
        .read()
        .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?;
    let previous = settings
        .get("toolConfigs")
        .and_then(|c| c.get("qqOfficial"))
        .and_then(|c| c.get("chatMemory"))
        .cloned();
    let normalized = |value: Option<&Value>| crate::qqChatMemory::validateConfig(value).ok();
    match config.get("chatMemory") {
        None => {
            if let Some(previous) = previous {
                config.insert("chatMemory".into(), previous);
            }
        }
        Some(next) if normalized(Some(next)) == normalized(previous.as_ref()) => {}
        Some(_) => {
            return Err(fail(
                StatusCode::FORBIDDEN,
                "QQ 会话记忆的白名单与开关只能由主人在 QQ 插件设置里改",
            ));
        }
    }
    Ok(config)
}

pub(super) async fn handleSave(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "config"])?;
    let name = requireToolName(input)?;
    let Some(Value::Object(rawConfig)) = input.get("config") else {
        return Err(invalidField("config"));
    };
    requireLocal(caller, "请在桌面端或服务器本机管理工具")?;
    #[cfg(feature = "bot")]
    let guarded = guardQqChatMemory(control, caller, &name, rawConfig)?;
    #[cfg(feature = "bot")]
    let rawConfig = &guarded;

    if containsRedactedPlaceholder(&Value::Object(rawConfig.clone())) {
        return Err(badRequest("配置不能包含 [REDACTED] 占位符，请填写真实值"));
    }

    let _toolLock = installer::lockTool(&name).await;

    #[cfg(feature = "bot")]
    if name != "mailbox"
        && let Some(bg) = backgroundPlugin(control, &name)
    {
        return saveBackground(control, bg, &name, rawConfig).await;
    }

    let runtime = pluginRuntime(control)?;

    let revBytes = if let Some(plugin) = runtime.config().builtins.get(&name) {
        if isRemoved(&control.data, &name)
            .map_err(|msg| fail(StatusCode::CONFLICT, msg))?
        {
            return Err(notFound("工具不存在"));
        }
        format!("builtin:{}:{}", plugin.id(), plugin.version()).into_bytes()
    } else {
        let Some(kind) = resolveInstalledToolBytes(&control.data, &name)? else {
            return Err(notFound("工具不存在"));
        };
        match kind {
            ToolSourceKind::V2(bytes) => bytes,
            ToolSourceKind::V1(_) => return Err(badRequest(v1RetiredHint)),
        }
    };

    let settingsMap = control
        .settings
        .read()
        .map_err(|e| fail(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.message))?;
    let prevConfig = settingsMap
        .get("toolConfigs")
        .and_then(Value::as_object)
        .and_then(|m| m.get(&name))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut mergedInput = rawConfig.clone();
    if name == "qqOfficial" {
        let emptySecret = mergedInput
            .get("appSecret")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty);
        if emptySecret
            && let Some(Value::String(prevSecret)) = prevConfig.get("appSecret")
            && !prevSecret.is_empty()
        {
            mergedInput.insert("appSecret".into(), Value::String(prevSecret.clone()));
        }
    }

    let parsed = runtime
        .validateToolConfig(&name, mergedInput)
        .await
        .map_err(|(status, msg)| {
            fail(
                StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
                msg,
            )
        })?;

    if name == "mailbox" {
        return Ok(Out::Raw(axum::response::IntoResponse::into_response(
            axum::Json(json!({
                "code": 200,
                "data": Value::Object(parsed),
                "message": "邮箱连接设置已生效",
            })),
        )));
    }

    // 检查 QQ 插件连接凭据是否未变：未变且已启用时可尝试热更新。
    let hotApplyQq = if name == "qqOfficial" && !toolIsDisabled(&control.data, &name).unwrap_or(true)
    {
        match runtime.validateToolConfig(&name, prevConfig.clone()).await {
            Ok(prevParsed) => qqConnectionKeys
                .iter()
                .all(|k| prevParsed.get(*k) == parsed.get(*k)),
            Err(_) => false,
        }
    } else {
        false
    };

    let saveToStore = |validated: &Map<String, Value>| storeToolConfig(control, &name, validated);

    if hotApplyQq {
        saveToStore(&parsed)?;
        let confValue = control
            .settings
            .read()
            .map(Value::Object)
            .unwrap_or_else(|_| json!({}));
        let mut revHasher = Sha256::new();
        revHasher.update(&revBytes);
        revHasher.update(b":");
        revHasher.update(serde_json::to_vec(&parsed).unwrap_or_default());
        let configRevision = format!("{:x}", revHasher.finalize());
        let context = TrustedContext {
            sessionId: format!("manage:{name}:{}", Uuid::new_v4()),
            workspace: None,
            workspaceId: None,
            codaId: None,
            leaseClient: None,
            isOwner: true,
            isLocalDevice: matches!(caller.source, RequestSource::Local),
            restricted: false,
            mobile: false,
            accountScope: None,
        };
        let _ = runtime
            .manage(
                &name,
                &confValue,
                configRevision,
                "applyConfig",
                Map::new(),
                context,
                CancellationToken::new(),
            )
            .await;
    } else {
        runtime.unload(&name).await;
        saveToStore(&parsed)?;
    }

    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": Value::Object(parsed),
            "message": "工具配置已保存",
        })),
    )))
}

pub(super) async fn handleSetEnabled(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name", "enabled"])?;
    let name = requireToolName(input)?;
    let Some(Value::Bool(enabled)) = input.get("enabled") else {
        return Err(invalidField("enabled"));
    };
    requireLocal(caller, "请在桌面端或服务器本机管理工具")?;

    let runtime = pluginRuntime(control)?;
    let _toolLock = installer::lockTool(&name).await;

    // 旧 v1 插件拒绝启用（桌面已停用 v1）。
    if *enabled
        && !runtime.config().builtins.contains(&name)
        && let Some(ToolSourceKind::V1(_)) = resolveInstalledToolBytes(&control.data, &name)?
    {
        return Err(badRequest(v1RetiredHint));
    }

    installer::setToolEnabledLocked(
        liveInstallation(control, runtime),
        &name,
        *enabled,
        caller.agentOperation,
    )
    .await
    .map_err(mapInstallerError)?;
    // N2-B2：后台实例按新状态启动或撤销；失败照实报给页面（磁盘上的停用标记已写好）。
    #[cfg(feature = "bot")]
    if let Some(bg) = backgroundPlugin(control, &name) {
        let action = if *enabled { "applyConfig" } else { "unload" };
        bg.manage(&name, action, Map::new()).await.map_err(hostFail)?;
    }
    #[cfg(feature = "work")]
    if name == "notionImport" && !*enabled
        && let Ok(hub) = control.desktopHost.workspaceHub()
    {
        hub.notion().clearAllSessions();
    }

    Ok(Out::Data(json!({ "name": name, "enabled": enabled })))
}

pub(super) async fn handleUninstall(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["name"])?;
    let name = requireToolName(input)?;
    requireLocal(caller, "请在桌面端或服务器本机管理工具")?;

    let runtime = pluginRuntime(control)?;
    let _toolLock = installer::lockTool(&name).await;
    installer::uninstallToolV2Locked(
        liveInstallation(control, runtime),
        &name,
        caller.agentOperation,
    )
    .await
    .map_err(mapInstallerError)?;

    #[cfg(feature = "bot")]
    if let Some(bg) = backgroundPlugin(control, &name) {
        bg.manage(&name, "unload", Map::new()).await.map_err(hostFail)?;
    }
    #[cfg(feature = "work")]
    if name == "notionImport"
        && let Ok(hub) = control.desktopHost.workspaceHub()
    {
        hub.notion().clearAllSessions();
    }

    Ok(Out::Raw(axum::response::IntoResponse::into_response(
        axum::Json(json!({
            "code": 200,
            "data": Value::Null,
            "message": "工具已卸载",
        })),
    )))
}

/// 供 `GET /api/plugins/export` 查找工具插件实际路径（兼容 `toolsV2` 纯原生包与 `tools` 既有包）。
pub(super) fn resolveExportToolPath(dataRoot: &Path, name: &str) -> Option<(PathBuf, PathBuf)> {
    for folder in ["toolsV2", "tools"] {
        let dir = dataRoot.join(folder);
        let file = dir.join(format!("{name}.tool.js"));
        if fs::symlink_metadata(&file).is_ok() {
            return Some((dir, file));
        }
    }
    None
}

pub(super) fn mapDownloadFailure(
    err: crate::routes::files::outbound::DownloadError,
    label: &str,
) -> Fail {
    match err {
        crate::routes::files::outbound::DownloadError::Rejected(fail) => fail,
        crate::routes::files::outbound::DownloadError::Network => TurnError::new(
            StatusCode::BAD_GATEWAY,
            format!("{label}下载连接失败，请检查网络、下载域名和 HTTPS 证书后重试"),
        )
        .into(),
    }
}

pub(super) fn extractUrlFileName(url: &str) -> Result<String, Fail> {
    let parsed = url::Url::parse(url)
        .map_err(|_| badRequest("下载地址格式无效，请提供完整的 HTTP / HTTPS 文件地址"))?;
    let raw = parsed
        .path_segments()
        .and_then(|mut segs| segs.next_back())
        .unwrap_or("");
    let decoded = percentDecodeStrict(raw)
        .ok_or_else(|| badRequest("下载地址中的文件名编码无效，请重新生成下载链接"))?;
    Ok(decoded)
}

fn percentDecodeStrict(raw: &str) -> Option<String> {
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

pub(super) async fn downloadRemoteBytes(
    url: &str,
    label: &str,
) -> Result<Vec<u8>, Fail> {
    let parsed = crate::routes::files::outbound::remoteAddress(url, false)?;
    let bytes = tokio::time::timeout(
        Duration::from_secs(30),
        crate::routes::files::outbound::download(
            parsed,
            maxArtifactBytes,
            label,
            false,
            "*/*",
        ),
    )
    .await
    .map_err(|_| {
        fail(
            StatusCode::GATEWAY_TIMEOUT,
            format!("{label}下载超时（30 秒），请检查网络或重新获取下载链接"),
        )
    })?
    .map_err(|e| mapDownloadFailure(e, label))?;
    if bytes.is_empty() {
        return Err(fail(
            StatusCode::BAD_GATEWAY,
            format!("{label}下载失败：文件内容为空，请重新上传文件"),
        ));
    }
    Ok(bytes)
}

#[cfg_attr(not(feature = "work"), allow(dead_code))]
pub(super) fn readToolSourceUtf8(bytes: &[u8]) -> Result<String, Fail> {
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| badRequest("插件文本内容不是有效的 UTF-8 编码，请检查文件编码后重新上传"))
}
