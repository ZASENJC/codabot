//! 一份原生宿主工具注册与执行器，同时供 Coda/Work 原生回合与对外 `/mcp` 复用。
//!
//! 迁移自：
//! - `apps/desktop/server/src/agent/tools/index.ts`（`runtimeInfo`、`workspaceFiles`、文档四件套、应用操作声明）
//! - `apps/desktop/server/src/utils/bot/harness.ts`（`listProjects`、`openInHarness`）
//! - `apps/desktop/server/src/utils/bot/workbench.ts`（`workbench`）
//! - `apps/desktop/server/src/utils/mcp/tools.ts`（`getAppState`、`openProject`、`getSettings`、`updateSettings`、`runAgent` 声明）
use super::control::PageControl;
use crate::{
    approval::ApprovedCall,
    bridge::{AuthorizeDirectory, UpdateSink},
    driver::{ApprovedExecutor, DriverFilePolicy, toolResult},
    files::{FilePolicy, WorkspaceFiles},
    interactions::{PageChannel, pageCallTimeout},
    profile::Workbench,
    tools::{Registration, Source},
};
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use chrono::{DateTime, Local, SecondsFormat, Utc};
use coda_contracts::KernelToolResult;
use coda_core::lease::Leases;
use coda_kernel::embedded::CancellationToken;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};
use uuid::Uuid;

#[derive(Clone, Deserialize)]
pub(crate) struct CanvasOperationSpec {
    pub name: String,
    pub label: String,
    pub description: String,
    pub parameters: Value,
}

pub(crate) fn canvasOperations() -> &'static [CanvasOperationSpec] {
    static ops: LazyLock<Vec<CanvasOperationSpec>> = LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/canvasOperations.json")))
            .expect("内置工作台操作声明无效")
    });
    &ops
}

fn canvasValidators() -> &'static HashMap<String, jsonschema::Validator> {
    static validators: LazyLock<HashMap<String, jsonschema::Validator>> = LazyLock::new(|| {
        let mut map = HashMap::new();
        for op in canvasOperations() {
            if let Ok(validator) = jsonschema::draft7::new(&op.parameters) {
                map.insert(op.name.clone(), validator);
            }
        }
        map
    });
    &validators
}

/// 这些宿主工具在 `CODA_N3_NATIVE_REGISTRY=1` 时由 Rust 原生注册并执行，不再经 Bun 桥接。
pub fn isNativeOwnedHostTool(name: &str) -> bool {
    matches!(
        name,
        "runtimeInfo"
            | "workspaceFiles"
            | "switchPanel"
            | "getDocument"
            | "openDocument"
            | "writeDocument"
            | "listProjects"
            | "openInHarness"
            | "workbench"
            | "listAppOperations"
            | "appOperation"
            | "otherAgentMemory"
    )
}

pub fn registrationFromRaw(source: Source, raw: &Value) -> Result<Registration> {
    Ok(Registration {
        source,
        descriptor: serde_json::from_value(json!({
            "name": raw["name"],
            "description": raw["description"],
            "parameters": raw["parameters"]
        }))?,
        guidelines: raw
            .get("promptGuidelines")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?
            .unwrap_or_default(),
    })
}

pub fn runtimeInfoDescriptor() -> Value {
    json!({
        "name": "runtimeInfo",
        "label": "当前时间与运行环境",
        "description": "Return the current local date and time, weekday, time zone, UTC offset and operating system. Call it whenever an answer depends on today's date, the current time or the platform.",
        "parameters": {
            "type": "object",
            "properties": {},
            "additionalProperties": false
        },
        "executionMode": "parallel"
    })
}

pub fn executeRuntimeInfo() -> Value {
    let nowLocal = Local::now();
    let nowUtc = Utc::now();
    let tz = iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into());
    let platform = if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else {
        "linux"
    };
    json!({
        "localTime": nowLocal.format("%Y-%m-%d %H:%M:%S").to_string(),
        "weekday": nowLocal.format("%A").to_string(),
        "timeZone": tz,
        "utcOffset": nowLocal.format("%:z").to_string(),
        "utc": nowUtc.to_rfc3339_opts(SecondsFormat::Millis, true),
        "platform": platform
    })
}

pub fn workspaceFilesDescriptor() -> Value {
    json!({
        "name": "workspaceFiles",
        "label": "工作区文件与二进制传输",
        "description": "List, create directories in, rename or delete workspace files. readBinary/writeBinary transfer media up to 20 MB as base64; writes do not overwrite by default. Use the enabled file tools for text reads and writes; change open workbenches or documents only through their dedicated tools.",
        "parameters": {
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "mkdir", "rename", "remove", "readBinary", "writeBinary"]
                },
                "path": {
                    "type": "string",
                    "maxLength": 4096,
                    "default": ""
                },
                "target": {
                    "type": "string",
                    "maxLength": 4096
                },
                "recursive": {
                    "type": "boolean",
                    "default": false
                },
                "base64": {
                    "type": "string",
                    "maxLength": 28000000,
                    "contentEncoding": "base64"
                },
                "exclusive": {
                    "type": "boolean",
                    "default": true
                }
            },
            "required": ["action"],
            "additionalProperties": false
        },
        "executionMode": "sequential"
    })
}

pub fn documentSchema(name: &str, withDirectory: bool) -> Value {
    let mut props = match name {
        "switchPanel" => json!({
            "panel": { "type": "string", "enum": ["canvas", "document"] }
        }),
        "getDocument" => json!({}),
        "openDocument" => json!({
            "path": { "type": "string", "maxLength": 4096 },
            "canvasPath": { "type": "string", "maxLength": 4096 },
            "nodeId": { "type": "string", "maxLength": 256 },
            "handleId": { "type": "string", "maxLength": 256 }
        }),
        "writeDocument" => json!({
            "text": { "type": "string", "maxLength": 10000000 },
            "expectedText": { "type": "string", "maxLength": 10000000 }
        }),
        _ => json!({}),
    };
    let mut required: Vec<&str> = match name {
        "switchPanel" => vec!["panel"],
        "writeDocument" => vec!["text", "expectedText"],
        _ => vec![],
    };
    if withDirectory {
        if let Some(obj) = props.as_object_mut() {
            obj.insert(
                "directory".into(),
                json!({
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 4096,
                    "description": "Absolute path of the target project, from listProjects directory"
                }),
            );
        }
        required.push("directory");
    }
    let mut schema = json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": props,
        "additionalProperties": false
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

pub fn documentDescriptors(withDirectory: bool) -> Vec<Value> {
    let items = [
        (
            "switchPanel",
            "切换工作区面板",
            "Switch the workspace between the canvas workbench and the document panel, saving current edits first.",
        ),
        (
            "getDocument",
            "读取当前文档",
            "Read the current document text and selection. Pass the text returned here as expectedText to writeDocument.",
        ),
        (
            "openDocument",
            "打开文档",
            "Open a document file in the workspace (path), or a text node in a workbench (canvasPath, nodeId, optional handleId).",
        ),
        (
            "writeDocument",
            "保存当前文档",
            "Save the current document through the document editor. expectedText must match the current content so new user input is not overwritten.",
        ),
    ];
    items
        .into_iter()
        .map(|(name, label, description)| {
            json!({
                "name": name,
                "label": label,
                "description": description,
                "parameters": documentSchema(name, withDirectory),
                "executionMode": "sequential"
            })
        })
        .collect()
}

pub fn validateDocumentArgs(name: &str, args: &Value) -> Result<Value> {
    let Some(obj) = args.as_object() else {
        bail!("文档工具参数须为对象");
    };
    let schema = documentSchema(name, false);
    let validator = jsonschema::draft7::new(&schema).context("文档参数校验器构建失败")?;
    if let Err(err) = validator.validate(args) {
        bail!("文档参数无效：{err}");
    }
    Ok(Value::Object(obj.clone()))
}

pub fn harnessDescriptors(openInWork: bool) -> Vec<Value> {
    let mut tools = vec![json!({
        "name": "listProjects",
        "label": "最近工程",
        "description": "List projects recently opened in Work that this device can access, most recent first. Use it to find the target project before operating its workbench or opening it in Work.",
        "promptSnippet": "List recent Work projects.",
        "parameters": {
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }
    })];
    if openInWork {
        tools.push(json!({
            "name": "openInHarness",
            "label": "打开 Work",
            "description": "Switch the UI to Work mode and open the target project, optionally a specific Work session. Use only when the owner explicitly asks to open it in Work.",
            "promptSnippet": "Open a project in Work at the owner's request.",
            "parameters": {
                "$schema": "http://json-schema.org/draft-07/schema#",
                "type": "object",
                "properties": {
                    "directory": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 4096,
                        "description": "Absolute path of the target project, from listProjects directory"
                    },
                    "sessionFile": {
                        "type": "string",
                        "pattern": "^[\\w-]+\\.jsonl$",
                        "description": "Work session file name to open; pass only when the owner specifies one"
                    }
                },
                "required": ["directory"],
                "additionalProperties": false
            }
        }));
    }
    tools
}

pub fn workbenchDescriptor() -> Value {
    let ops = canvasOperations();
    let names: Vec<&str> = ops.iter().map(|op| op.name.as_str()).collect();
    let summary = ops
        .iter()
        .map(|op| {
            format!(
                "- {} ({}): {}\n  args schema: {}",
                op.name, op.label, op.description, op.parameters
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    json!({
        "name": "workbench",
        "label": "Work 工作台",
        "description": format!("Open a recent Work project in the background and operate its active workbench. Operations:\n{summary}"),
        "promptSnippet": "Create in a Work project's workbench.",
        "parameters": {
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "directory": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 4096,
                    "description": "Absolute path of the target project, from listProjects directory"
                },
                "operation": {
                    "type": "string",
                    "enum": names,
                    "description": "Workbench operation name"
                },
                "args": {
                    "type": "object",
                    "default": {},
                    "description": "Arguments for the operation, per the schemas below"
                }
            },
            "required": ["directory", "operation"],
            "additionalProperties": false
        }
    })
}

pub fn appOperationDescriptors() -> Vec<Value> {
    vec![
        json!({
            "name": "listAppOperations",
            "label": "查询应用操作",
            "description": "Look up app operations and their parameters for nodes, tools, skills, teams, the asset library, Agent history and daily model usage. Query the schema before calling appOperation.",
            "parameters": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "appOperation",
            "label": "执行应用操作",
            "description": "Run an app management operation published by listAppOperations; parameters must match its schema. Use the dedicated tools for file and node work. Install sources, overwrites and uninstalls must match what the user asked for.",
            "parameters": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "parameters": {
                        "type": "object",
                        "default": {}
                    }
                },
                "required": ["name"],
                "additionalProperties": false
            },
            "executionMode": "sequential"
        }),
    ]
}

/// 对应 `utils/mcp/operations.ts` 中带 `refresh` 声明的应用操作。
pub fn appOperationRefresh(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    match name {
        "setNodeEnabled" | "uninstallNode" => Some(("node", Some("name"))),
        "installNode" => Some(("node", None)),
        "setToolEnabled" | "saveToolConfig" | "uninstallTool" => Some(("tool", Some("name"))),
        "installTool" => Some(("tool", None)),
        "createSkillFile" | "saveSkillFile" | "moveSkillFile" | "uninstallSkill" => {
            Some(("skill", Some("name")))
        }
        "installSkill" => Some(("skill", None)),
        _ => None,
    }
}

/// 对外 `/mcp` 专属的独立工具声明（`Source::Mcp`）。
pub fn mcpIndependentDescriptors(workbench: Workbench) -> Vec<Value> {
    let mut items = vec![json!({
        "name": "getAppState",
        "description": "List connected Coda Bot pages with connectionId, working directory, workbench, project list and node capabilities. With several pages, set target.connectionId explicitly; with no page connected, only server-side tools with an explicit target.directory work.",
        "parameters": {
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }
    })];
    if workbench == Workbench::Enabled {
        items.push(json!({
            "name": "openProject",
            "description": "Open an existing working directory in the target Coda Bot page and wait until the workspace is ready. Get the connectionId from getAppState first.",
            "parameters": {
                "type": "object",
                "properties": {
                    "directory": { "type": "string", "minLength": 1, "maxLength": 4096 }
                },
                "required": ["directory"],
                "additionalProperties": false
            }
        }));
    }
    if workbench != Workbench::Missing {
        items.extend(documentDescriptors(false));
    }
    items.push(json!({
        "name": "getSettings",
        "description": "Read the page's current settings with credentials redacted.",
        "parameters": {
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }
    }));
    items.push(json!({
        "name": "updateSettings",
        "description": "Merge and save the given top-level settings and update the page. Cannot change mcp credentials or the stores project list; read nested settings first, then merge.",
        "parameters": {
            "type": "object",
            "properties": {
                "patch": {
                    "type": "object",
                    "additionalProperties": true
                }
            },
            "required": ["patch"],
            "additionalProperties": false
        }
    }));
    items.extend(appOperationDescriptors());
    items.push(json!({
        "name": "runAgent",
        "description": "Run the Coda Bot built-in Agent on the user's request, wait for the turn to finish, and return the session file and reply. Uses the configured model. External agents can call the other tools directly; call this only to delegate to the built-in Agent. Supports MCP cancellation; history is saved to the workspace.",
        "parameters": {
            "type": "object",
            "properties": {
                "prompt": { "type": "string", "minLength": 1 },
                "modelId": { "type": "string", "minLength": 1 },
                "sessionFile": { "type": "string", "pattern": "^[\\w-]+\\.jsonl$" },
                "thinkingLevel": {
                    "type": "string",
                    "enum": ["off", "minimal", "low", "medium", "high", "xhigh", "ultra"]
                }
            },
            "required": ["prompt", "modelId"],
            "additionalProperties": false
        }
    }));
    items
}

fn jsonOkResult(approved: &ApprovedCall, details: Value) -> Result<KernelToolResult> {
    let text = serde_json::to_string(&details)?;
    Ok(approved.finish(
        toolResult(json!({
            "content": [{ "type": "text", "text": text }],
            "details": details
        }))?,
        false,
    ))
}

fn jsonErrResult(approved: &ApprovedCall, err: impl std::fmt::Display) -> Result<KernelToolResult> {
    Ok(approved.finish(
        toolResult(json!({
            "content": [{ "type": "text", "text": err.to_string() }],
            "isError": true
        }))?,
        false,
    ))
}

/// `runtimeInfo` 原生执行器。
pub struct RuntimeInfoExecutor;

#[async_trait]
impl ApprovedExecutor for RuntimeInfoExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        _cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        ensure!(approved.name() == "runtimeInfo", "TOOL_NOT_ACTIVE");
        jsonOkResult(&approved, executeRuntimeInfo())
    }
}

/// `workspaceFiles` 原生执行器（与 `FileExecutor` 共用同一份 `WorkspaceFiles` 与动态策略）。
pub struct WorkspaceFilesExecutor {
    pub files: Arc<WorkspaceFiles>,
    pub policy: Arc<dyn Fn() -> Result<DriverFilePolicy> + Send + Sync>,
}

#[async_trait]
impl ApprovedExecutor for WorkspaceFilesExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        let files = self.files.clone();
        let policy = self.policy.clone();
        tokio::task::spawn_blocking(move || {
            let current = policy()?;
            approved.checkActive()?;
            ensure!(approved.name() == "workspaceFiles", "TOOL_NOT_ACTIVE");
            let outcome = files.executeWorkspaceFiles(
                approved.params(),
                &FilePolicy {
                    mode: current.mode,
                    protectedPaths: &current.protectedPaths,
                    openDocuments: &current.openDocuments,
                    builtinSkills: &current.builtinSkills,
                },
                &cancel,
            );
            match outcome {
                Ok(details) => jsonOkResult(&approved, details),
                Err(msg) => jsonErrResult(&approved, msg),
            }
        })
        .await?
    }
}

/// 按当前请求的工作区授权规则解析并规范化目录。
pub type ResolveDirectory = Arc<dyn Fn(&str) -> Result<PathBuf, String> + Send + Sync>;

/// Coda 的 `listProjects` 与 `openInHarness` 原生执行器。
pub struct HarnessExecutor {
    pub data: PathBuf,
    pub resolveDirectory: ResolveDirectory,
    pub checkWorkbench: Arc<dyn Fn() -> Result<Workbench> + Send + Sync>,
}

#[async_trait]
impl ApprovedExecutor for HarnessExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        if cancel.is_cancelled() {
            return jsonErrResult(&approved, "操作已取消");
        }
        let workbench = (self.checkWorkbench)()?;
        let conf = crate::desktop::readJson(&self.data, "settings.json")?;
        let known: Vec<&Value> = conf["knownProjects"]
            .as_array()
            .into_iter()
            .flatten()
            .collect();
        match approved.name() {
            "listProjects" => {
                if workbench == Workbench::Missing {
                    return jsonErrResult(&approved, "工作台尚未下载或已删除");
                }
                let mut projects = Vec::new();
                for item in known {
                    if cancel.is_cancelled() || projects.len() >= 50 {
                        break;
                    }
                    let Some(rawDir) = item["directory"].as_str() else {
                        continue;
                    };
                    let Ok(resolved) = (self.resolveDirectory)(rawDir) else {
                        continue;
                    };
                    let name = item["name"].as_str().unwrap_or_default();
                    let lastOpenedAt = item["lastOpenedAt"]
                        .as_i64()
                        .or_else(|| item["lastOpenedAt"].as_f64().map(|f| f as i64))
                        .and_then(DateTime::<Utc>::from_timestamp_millis)
                        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
                        .unwrap_or_default();
                    projects.push(json!({
                        "name": name,
                        "directory": resolved.to_string_lossy(),
                        "lastOpenedAt": lastOpenedAt
                    }));
                }
                jsonOkResult(&approved, json!({ "projects": projects }))
            }
            "openInHarness" => {
                if workbench != Workbench::Enabled {
                    return jsonErrResult(&approved, "工作台已关闭或尚未下载，不能打开工程");
                }
                let params = approved.params();
                let Some(dirArg) = params["directory"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 4096)
                else {
                    return jsonErrResult(&approved, "缺少有效的 directory 参数");
                };
                let sessionFile = match params.get("sessionFile") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if validSessionFile(s) => Some(s.clone()),
                    _ => return jsonErrResult(&approved, "sessionFile 参数无效"),
                };
                let resolved = match (self.resolveDirectory)(dirArg) {
                    Ok(p) => p,
                    Err(e) => return jsonErrResult(&approved, e),
                };
                let matched = known.iter().any(|p| {
                    p["directory"]
                        .as_str()
                        .and_then(|d| dunce::canonicalize(d).ok())
                        .as_ref()
                        == Some(&resolved)
                });
                if !matched {
                    return jsonErrResult(
                        &approved,
                        "只能打开最近打开过的工程，请先用 listProjects 确认目录",
                    );
                }
                let mut details = Map::new();
                details.insert(
                    "directory".into(),
                    json!(resolved.to_string_lossy().into_owned()),
                );
                if let Some(sf) = sessionFile {
                    details.insert("sessionFile".into(), json!(sf));
                }
                jsonOkResult(&approved, Value::Object(details))
            }
            _ => bail!("TOOL_NOT_ACTIVE"),
        }
    }
}

fn validSessionFile(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".jsonl") else {
        return false;
    };
    !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Coda 的 `workbench` 工具原生执行器（经 `PageChannel` 发给发起本轮对话的页面在后台执行）。
pub struct WorkbenchExecutor {
    pub channel: Arc<PageChannel>,
    pub authorize: AuthorizeDirectory,
    pub checkWorkbench: Arc<dyn Fn() -> Result<Workbench> + Send + Sync>,
}

#[async_trait]
impl ApprovedExecutor for WorkbenchExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        ensure!(approved.name() == "workbench", "TOOL_NOT_ACTIVE");
        if (self.checkWorkbench)()? == Workbench::Missing {
            return jsonErrResult(&approved, "工作台尚未下载或已删除");
        }
        let params = approved.params();
        let Some(directoryArg) = params["directory"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 4096)
        else {
            return jsonErrResult(&approved, "缺少有效的 directory 参数");
        };
        let Some(operation) = params["operation"].as_str() else {
            return jsonErrResult(&approved, "缺少有效的 operation 参数");
        };
        let args = params
            .get("args")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let Some(validator) = canvasValidators().get(operation) else {
            return jsonErrResult(&approved, format!("未知的工作台操作：{operation}"));
        };
        if let Err(err) = validator.validate(&args) {
            return jsonErrResult(&approved, format!("工作台操作参数无效：{err}"));
        }
        let directory = match (self.authorize)(directoryArg) {
            Ok(dir) => dir,
            Err(err) => return jsonErrResult(&approved, err),
        };
        let mut fields = Map::new();
        fields.insert("directory".into(), json!(directory));
        fields.insert("name".into(), json!(operation));
        fields.insert("args".into(), args);
        match self.channel.call(fields, Some(pageCallTimeout), &cancel).await {
            Ok(result) => jsonOkResult(&approved, result),
            Err(err) => jsonErrResult(&approved, err),
        }
    }
}

/// Coda / Work 文档四件套原生执行器。
pub enum DocumentTarget {
    /// Coda 模式：参数带 `directory`，走发起页面的 `workbench` 通道。
    Coda {
        channel: Arc<PageChannel>,
        authorize: AuthorizeDirectory,
    },
    /// Work 模式：参数无 `directory`，走原生 `PageControl`（绑定发起连接或当前目录页面）。
    Work {
        pageControl: Arc<PageControl>,
        cwd: PathBuf,
        leaseClient: Option<String>,
        pinned: Option<(String, Uuid)>,
    },
}

pub struct DocumentExecutor {
    pub target: DocumentTarget,
    pub checkWorkbench: Arc<dyn Fn() -> Result<Workbench> + Send + Sync>,
}

#[async_trait]
impl ApprovedExecutor for DocumentExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        let name = approved.name().to_owned();
        ensure!(
            matches!(
                name.as_str(),
                "switchPanel" | "getDocument" | "openDocument" | "writeDocument"
            ),
            "TOOL_NOT_ACTIVE"
        );
        if (self.checkWorkbench)()? == Workbench::Missing {
            return jsonErrResult(&approved, "工作台尚未下载或已删除");
        }
        match &self.target {
            DocumentTarget::Coda { channel, authorize } => {
                let mut params = approved.params().clone();
                let Some(obj) = params.as_object_mut() else {
                    return jsonErrResult(&approved, "文档工具参数须为对象");
                };
                let Some(dirArg) = obj
                    .remove("directory")
                    .and_then(|v| v.as_str().map(str::to_owned))
                else {
                    return jsonErrResult(&approved, "缺少有效的 directory 参数");
                };
                let args = match validateDocumentArgs(&name, &Value::Object(obj.clone())) {
                    Ok(v) => v,
                    Err(e) => return jsonErrResult(&approved, e),
                };
                let directory = match (authorize)(&dirArg) {
                    Ok(d) => d,
                    Err(e) => return jsonErrResult(&approved, e),
                };
                let mut fields = Map::new();
                fields.insert("directory".into(), json!(directory));
                fields.insert("name".into(), json!(name));
                fields.insert("args".into(), args);
                match channel.call(fields, Some(pageCallTimeout), &cancel).await {
                    Ok(result) => jsonOkResult(&approved, result),
                    Err(err) => jsonErrResult(&approved, err),
                }
            }
            DocumentTarget::Work {
                pageControl,
                cwd,
                leaseClient,
                pinned,
            } => {
                let args = match validateDocumentArgs(&name, approved.params()) {
                    Ok(v) => v,
                    Err(e) => return jsonErrResult(&approved, e),
                };
                let cwdStr = cwd.to_string_lossy().into_owned();
                if name == "writeDocument"
                    && let Err(e) = Leases::assertWrite(cwd, leaseClient.as_deref())
                {
                    return jsonErrResult(&approved, format!("工作区已被其他客户端占用（{}）", e.code()));
                }
                let (connId, expectedInstance) = if let Some((id, inst)) = pinned {
                    if let Err(err) = pageControl.verifyPinned(id, *inst, &cwdStr) {
                        return jsonErrResult(&approved, err);
                    }
                    (id.clone(), Some(*inst))
                } else {
                    match pageControl.getConnection(None, Some(&cwdStr)) {
                        Ok(Some(conn)) => (conn.id, Some(conn.instanceId)),
                        Ok(None) => return jsonErrResult(&approved, "请先打开 Coda Bot 桌面或网页"),
                        Err(err) => return jsonErrResult(&approved, err),
                    }
                };
                match pageControl
                    .callControl(
                        &connId,
                        expectedInstance,
                        &name,
                        args,
                        Some(&cwdStr),
                        None,
                        &cancel,
                    )
                    .await
                {
                    Ok(result) => jsonOkResult(&approved, result),
                    Err(err) => jsonErrResult(&approved, err),
                }
            }
        }
    }
}

/// N3-D 过渡包装：应用操作执行仍经工具桥到 Bun，成功后由 Rust `PageControl` 通知所有已连接页面刷新资源。
pub struct AppOperationBridgeExecutor {
    pub inner: Arc<dyn ApprovedExecutor>,
    pub pageControl: Arc<PageControl>,
}

#[async_trait]
impl ApprovedExecutor for AppOperationBridgeExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        let isAppOp = approved.name() == "appOperation";
        let opName = approved
            .params()
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let opParams = approved
            .params()
            .get("parameters")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut result = self.inner.execute(approved, cancel.clone(), update).await?;
        if isAppOp
            && result.is_error != Some(true)
            && let Some(opName) = opName.as_deref()
            && let Some((kind, nameField)) = appOperationRefresh(opName)
        {
            let resourceName = nameField
                .and_then(|field| opParams.get(field).and_then(Value::as_str).map(str::to_owned))
                .or_else(|| {
                    result
                        .details
                        .0
                        .get("result")
                        .and_then(|r| r.get("name"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                });
            let refreshErrors =
                broadcastResourceRefresh(&self.pageControl, kind, resourceName.as_deref(), &cancel)
                    .await;
            if !refreshErrors.is_empty()
                && let Some(obj) = result.details.0.as_object_mut()
            {
                let mut existing: Vec<Value> = obj
                    .get("refreshErrors")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                existing.extend(refreshErrors.into_iter().map(Value::String));
                obj.insert("refreshErrors".into(), Value::Array(existing));
                if let Ok(text) = serde_json::to_string(&result.details.0) {
                    result.content = vec![coda_contracts::KernelContent::Text { text }];
                }
            }
        }
        Ok(result)
    }
}

pub async fn broadcastResourceRefresh(
    pageControl: &PageControl,
    kind: &str,
    name: Option<&str>,
    cancel: &CancellationToken,
) -> Vec<String> {
    let mut errors = Vec::new();
    let args = match name {
        Some(n) => json!({ "type": kind, "name": n }),
        None => json!({ "type": kind }),
    };
    for conn in pageControl.listConnections() {
        let Some(id) = conn["id"].as_str() else {
            continue;
        };
        if let Err(err) = pageControl
            .callControl(id, None, "refreshResources", args.clone(), None, None, cancel)
            .await
        {
            errors.push(err);
        }
    }
    errors
}

/// 包装对外 MCP 参数：将原工具 schema 放入 `{ target?, args }` 并把根 `$ref` 重写到 `#/properties/args`。
pub fn wrapMcpSchema(raw: &Value) -> Value {
    let rewritten = rewriteRootRefs(raw);
    json!({
        "type": "object",
        "properties": {
            "target": {
                "type": "object",
                "properties": {
                    "connectionId": {
                        "type": "string",
                        "format": "uuid"
                    },
                    "directory": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 4096
                    },
                    "canvasId": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 256
                    }
                },
                "additionalProperties": false
            },
            "args": rewritten
        },
        "required": ["args"],
        "additionalProperties": false
    })
}

fn rewriteRootRefs(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if k == "$ref"
                    && let Some(s) = v.as_str()
                    && (s == "#" || s.starts_with("#/"))
                {
                    let suffix = &s[1..];
                    out.insert(k.clone(), Value::String(format!("#/properties/args{suffix}")));
                } else {
                    out.insert(k.clone(), rewriteRootRefs(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(rewriteRootRefs).collect()),
        other => other.clone(),
    }
}

/// 校验目录为存在的绝对文件夹并返回规范路径。
pub fn resolveCanonicalDirectory(directory: Option<&str>) -> Result<PathBuf, String> {
    let Some(dir) = directory.filter(|d| !d.is_empty()) else {
        return Err("请在 target.directory 指定绝对工作目录，或先打开项目".into());
    };
    let path = Path::new(dir);
    if !path.is_absolute() {
        return Err("请在 target.directory 指定绝对工作目录，或先打开项目".into());
    }
    let canonical = dunce::canonicalize(path)
        .map_err(|_| "工作目录不存在或无法访问".to_owned())?;
    if !canonical.is_dir() {
        return Err("工作目录不是文件夹".into());
    }
    Ok(canonical)
}
