//! 原生内置工具 `permissionConnector`（权限连接器，`docs/imConnectorDesign.md` §4、§6.4）：
//! 所有 IM 平台与例行任务上的长期授权统一在这里管理。数据与判定在 `crate::permissionConnector`，
//! 设置面板经 `/api/tools/action` 走后台插件协调器；本文件只提供插件元数据与会话内授予工具。
//!
//! 工具只在 App 页面上主人的单聊回合可见（`Profile::grantControl()`）；`propose` 由 `reviewToolCall()`
//! 登记为必须逐次确认（完全访问也弹卡），`revoke` 只会收窄权限，`list` 只读。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec};
use crate::{
    driver::toolResult,
    permissionConnector as store,
    policy::{GrantScope, validReviewCode},
};
use coda_contracts::{HostFailure, HostId, KernelJson, KernelRecord, ToolDescriptor, ToolDescriptorName};
use coda_host::BoxFuture;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

pub(crate) struct PermissionConnectorPlugin;

pub(crate) static plugin: PermissionConnectorPlugin = PermissionConnectorPlugin;

const permissionConnectorPrompt: &str = "permissionConnector manages standing permissions for IM platforms (such as QQ) and routines, where the owner is not in the conversation to approve each step. Use list to show what is granted. When the owner says something like \"from now on QQ may use X\" or \"this routine may run git push\", call propose with the narrowest scope: kind=connector grants one tool on that IM platform for owner turns; kind=routine grants one tool with the given risk codes to one routine of this Coda (risk codes: bash uses shell.run plus any of shell.delete, shell.git, shell.elevate, shell.permission, shell.system, shell.remoteCode, shell.inlineCode, shell.remote, shell.send, shell.install, shell.secret, shell.outsideWrite, shell.disk, shell.container, shell.database; other tools use tool.action, for example qqOfficial.sendMessage). The owner confirms every proposal on a card. Use revoke to remove a grant when asked. Never propose permissions the owner did not ask for.";

fn fail(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

fn output(value: Value) -> Result<BuiltinToolOutput, HostFailure> {
    toolResult(json!({
        "content": [{ "type": "text", "text": value.to_string() }],
        "details": value,
    }))
    .map(Into::into)
    .map_err(|e| fail(500, "INTERNAL", e.to_string()))
}

fn text<'a>(args: &'a Map<String, Value>, key: &str, max: usize) -> Result<&'a str, HostFailure> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= max)
        .ok_or_else(|| fail(400, "INVALID_INPUT", format!("缺少有效的 {key}")))
}

impl BuiltinToolPlugin for PermissionConnectorPlugin {
    fn id(&self) -> &'static str {
        store::pluginId
    }

    fn displayName(&self) -> &'static str {
        "权限连接器"
    }

    fn description(&self) -> &'static str {
        "统一管理 QQ 等 IM 平台与例行任务上的长期授权：群聊里认出主人、被拒后到 App 批准并自动继续。"
    }

    fn prompt(&self) -> &'static str {
        permissionConnectorPrompt
    }

    fn configComponent(&self) -> bool {
        true
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        if !merged.is_empty() {
            return Err("权限连接器不接受额外配置字段，请在它的设置面板里管理".into());
        }
        Ok(merged)
    }

    fn describeTools(&self, _config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        let connectorIds: Vec<&str> = store::connectors.iter().map(|(id, _)| *id).collect();
        let params: HashMap<String, KernelJson> = json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list", "propose", "revoke"] },
                "kind": {
                    "type": "string",
                    "enum": ["connector", "routine"],
                    "description": "propose only: connector = one tool on an IM platform; routine = one tool with risk codes for one routine of this Coda."
                },
                "connector": { "type": "string", "enum": connectorIds, "description": "propose kind=connector only." },
                "routineId": { "type": "string", "maxLength": 64, "description": "propose kind=routine only: the routine ID (see the routine tool)." },
                "tool": { "type": "string", "maxLength": 128, "description": "propose only: the tool name to allow." },
                "codes": {
                    "type": "array",
                    "items": { "type": "string", "maxLength": 120 },
                    "maxItems": 16,
                    "description": "propose kind=routine only: the risk codes to allow."
                },
                "id": { "type": "string", "maxLength": 64, "description": "revoke only: grant ID from list." }
            },
            "required": ["action"],
            "additionalProperties": false
        })
        .as_object()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, KernelJson(v)))
        .collect();
        vec![BuiltinToolSpec {
            descriptor: ToolDescriptor {
                name: ToolDescriptorName::try_from("permissionConnector").expect("static tool name"),
                description: "List, propose (owner confirms on a card) or revoke standing permissions for IM platforms and routines.".into(),
                parameters: KernelRecord(params),
            },
            guidelines: vec![permissionConnectorPrompt.into()],
            label: Some("权限连接器".into()),
            executionMode: Some("sequential".into()),
        }]
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            if toolName != "permissionConnector" {
                return Err(fail(404, "NOT_FOUND", format!("未知工具：{toolName}")));
            }
            if ctx.trusted.restricted || !ctx.trusted.isOwner || ctx.pages.is_none() {
                return Err(fail(403, "FORBIDDEN", "权限连接器只在 Coda App 里主人的对话中使用"));
            }
            let Some(host) = ctx.host else {
                return Err(fail(503, "SERVICE_UNAVAILABLE", "Coda 宿主尚未就绪"));
            };
            let action = text(&args, "action", 16)?;
            let permissions = host.permissionContext();
            match action {
                "list" => {
                    let state = store::manage(&permissions, None, "state", &Map::new())
                        .await
                        .map_err(|e| fail(503, "SERVICE_UNAVAILABLE", e.to_string()))?;
                    output(json!({ "grants": state["grants"], "pendingCount": state["pending"].as_array().map_or(0, |items| items.iter().filter(|item| item["status"] == "pending").count()) }))
                }
                "revoke" => {
                    let id = text(&args, "id", 64)?;
                    let mut input = Map::new();
                    input.insert("id".into(), json!(id));
                    let result = store::manage(&permissions, None, "revoke", &input)
                        .await
                        .map_err(|e| fail(400, "INVALID_INPUT", e.to_string()))?;
                    output(result)
                }
                "propose" => {
                    let kind = text(&args, "kind", 16)?;
                    let tool = text(&args, "tool", 128)?;
                    let scope = match kind {
                        "connector" => {
                            let connector = text(&args, "connector", 64)?;
                            if !store::connectors.iter().any(|(id, _)| *id == connector) {
                                return Err(fail(400, "INVALID_INPUT", "未知的 IM 连接器"));
                            }
                            GrantScope::Connector { connector: connector.to_owned() }
                        }
                        "routine" => {
                            let routineId = text(&args, "routineId", 64)?;
                            let file = ctx
                                .trusted
                                .codaId
                                .as_deref()
                                .ok_or_else(|| fail(400, "INVALID_INPUT", "当前对话不属于某个 Coda"))?;
                            GrantScope::Routine {
                                coda: crate::botIdentity::storeId(file),
                                routineId: routineId.to_owned(),
                            }
                        }
                        _ => return Err(fail(400, "INVALID_INPUT", "kind 只能是 connector 或 routine")),
                    };
                    let codes: Vec<String> = match (&scope, args.get("codes")) {
                        (GrantScope::Connector { .. }, None) => vec!["*".into()],
                        (GrantScope::Routine { .. }, Some(Value::Array(items))) if !items.is_empty() => items
                            .iter()
                            .map(|item| {
                                item.as_str()
                                    .map(str::trim)
                                    .filter(|code| validReviewCode(code) && !crate::permissionConnector::onceOnlyCode(code))
                                    .map(str::to_owned)
                                    .ok_or_else(|| fail(400, "INVALID_INPUT", "风险编码无效"))
                            })
                            .collect::<Result<_, _>>()?,
                        (GrantScope::Connector { .. }, Some(_)) => {
                            return Err(fail(400, "INVALID_INPUT", "IM 平台的工具授权不带风险编码"));
                        }
                        _ => return Err(fail(400, "INVALID_INPUT", "例行任务授权必须列出风险编码")),
                    };
                    let grant = store::grantFromConversation(&permissions, scope, tool, codes)
                        .await
                        .map_err(|e| fail(400, "INVALID_INPUT", e.to_string()))?;
                    output(json!({ "granted": grant }))
                }
                _ => Err(fail(400, "INVALID_INPUT", "action 只能是 list、propose 或 revoke")),
            }
        })
    }
}
