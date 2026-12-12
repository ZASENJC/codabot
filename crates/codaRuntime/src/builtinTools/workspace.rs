//! 原生 Rust Workspace 协作空间内置工具插件（`id = "workspace"`，受 `#[cfg(feature = "work")]` 门控）：
//! - 对接 `crates/codaWork` 工具目录（`toolCatalog.rs`，设计 workWorkspaceToolkitDesign §2）与 `WorkspaceHub`；
//! - 电脑本机主人的 Coda 回合调用方为 `WorkspaceCaller::turn`（授权卡走本回合提问通道），配对、接力、群成员与受限回合
//!   没有授权通道与本机目录（强制授权卡一律拒绝）；本机 MCP 全局令牌会话为 `WorkspaceCaller::globalMcp`
//!   （授权卡走 Coda 桌面外部授权收件箱）；强制授权卡由执行器统一弹；
//! - 对 `workspaceCfPreflight` / `workspaceCfDeploy` 强制执行本机主人会话校验（`isLocalDevice && isOwner && !restricted`），
//!   受限、配对、接力及远端 MCP 一律返回 `403 FORBIDDEN`；
//! - `openInWorkspace` 仅在 Work 模块 `Enabled` 态且主人会话下可用。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, hostFailure,
};
use crate::{
    driver::{UpdateSink, toolResult},
    profile::Workbench,
    approval::Asker,
    workspaceCollab::{HostCfDeployCardBridge, HostWorkspaceOpener},
    workspaceToolkit::{WorkspaceCaller, toolPayload},
};
use coda_contracts::HostFailure;
use coda_host::BoxFuture;
use coda_work::{
    WorkspaceToolCatalogMode, WorkspaceToolContext, WorkspaceToolRisk, executeWorkspaceTool,
    workspaceToolDescriptors,
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

pub struct WorkspaceBuiltinToolPlugin;

fn cfProgressSink(update: &UpdateSink) -> Arc<dyn Fn(Value) + Send + Sync> {
    let update = update.clone();
    Arc::new(move |payload| {
        if let Ok(partial) = toolResult(toolPayload(payload)) {
            update(partial);
        }
    })
}

fn workspaceToolLabel(name: &str) -> &'static str {
    match name {
        "workspaceList" => "查看协作空间列表",
        "workspaceOverview" => "查看协作空间概览",
        "workspaceSearch" => "检索协作空间内容",
        "workspaceDocList" => "列出协作空间文档",
        "workspaceDocRead" => "读取协作空间文档",
        "workspaceDocRevisions" => "查看文档历史版本",
        "workspaceKbSearch" => "检索运维知识库",
        "workspaceKbProposals" => "查看知识库待审提案",
        "workspaceTodoList" => "查看协作空间待办",
        "workspaceSurveyList" => "列出调研",
        "workspaceSurveyRead" => "读取调研表单",
        "workspaceSurveySummary" => "查看调研统计摘要",
        "workspaceSurveyResponses" => "查看调研样本",
        "workspaceSurveyExportCsv" => "导出去标识调研样本",
        "workspaceAttachmentRead" => "读取协作空间附件",
        "workspaceMemberList" => "查看协作空间成员",
        "workspaceCacheSync" => "刷新离线只读缓存",
        "workspaceDocDraft" => "创建协作空间文档草稿",
        "workspaceDocSave" => "保存协作空间文档",
        "workspaceDocLock" => "设置文档编辑软锁",
        "workspaceDocVerify" => "标记文档已核验",
        "workspaceSpaceUpsert" => "保存协作空间分区",
        "workspaceKbPropose" => "提交运维知识库提案",
        "workspaceTodoUpsert" => "保存协作空间待办",
        "workspaceSurveyUpsert" => "保存调研表单",
        "workspaceSurveyValidity" => "标记调研样本有效性",
        "workspaceDocDelete" => "删除协作空间文档",
        "workspaceDocRestore" => "恢复文档历史版本",
        "workspaceDocShare" => "设置文档公开分享",
        "workspaceTodoDelete" => "删除协作空间待办",
        "workspaceSurveyImportCsv" => "导入调研样本 CSV",
        "workspaceAttachmentUpload" => "上传本机文件为附件",
        "workspaceCfPreflight" => "预检 Cloudflare 部署环境",
        "workspaceCfDeploy" => "部署协作空间 Worker",
        "openInWorkspace" => "打开协作空间",
        _ => "协作空间",
    }
}

impl BuiltinToolPlugin for WorkspaceBuiltinToolPlugin {
    fn id(&self) -> &'static str {
        "workspace"
    }

    fn displayName(&self) -> &'static str {
        "Workspace 协作空间"
    }

    fn description(&self) -> &'static str {
        "检索与编辑 Coda for Work 协作空间文档、运维知识库提案、TODO 便签、调研全流程与附件，高风险操作强制主人授权卡，并安全部署 Cloudflare Worker"
    }

    fn components(&self) -> &'static [&'static str] {
        &["workspaceCfPreflight", "workspaceCfDeploy", "openInWorkspace"]
    }

    fn prompt(&self) -> &'static str {
        "向运维知识库提交提案（workspaceKbPropose）前必须先调用 workspaceKbSearch 查重并阅读或遵循 `coda://workspace/ops-kb-skill` 规范；删除、历史覆盖恢复、公开分享、开启调研、CSV 导入与本机文件上传会弹主人授权卡，被拒绝时不要换方式重试；审稿发布、成员与邀请、Agent Token、原始 IP、空间增删与归档只给真人；绝不在对话消息中收集或输出 Cloudflare API Token、ADMIN_SECRET 或成员令牌。"
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        if merged.is_empty() {
            Ok(merged)
        } else {
            Err("Workspace 协作空间内置工具暂不接受自定义配置项".into())
        }
    }

    fn describeTools(&self, _config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        let guidelinesByTool: BTreeMap<&str, Vec<String>> = BTreeMap::from([
            (
                "workspaceKbPropose",
                vec![
                    "提交前必须先调用 workspaceKbSearch 检索已有 Runbook 避免重复；已存在时携带 targetDocId 与 baseRevision 提交修订。".into(),
                    "正文中严禁包含真实密钥、Token 或明文连接串；所有提案一律进入待审草稿箱（pending）。".into(),
                ],
            ),
            (
                "workspaceCfPreflight",
                vec![
                    "必须直接调用本工具唤起原生安全预检卡收集 Cloudflare API Token，严禁让用户在聊天框里发送 Token。".into(),
                    "本工具会等待用户在卡片中提交；一旦返回 ok: true 与 sessionId，说明用户已经填完并通过预检，必须紧接着调用 workspaceCfDeploy，切勿再让用户去填卡。".into(),
                ],
            ),
            (
                "workspaceCfDeploy",
                vec![
                    "仅在 workspaceCfPreflight 返回 ok: true 与 sessionId 后调用；workerName 须由 3-54 位小写字母、数字与连字符组成。".into(),
                ],
            ),
        ]);

        workspaceToolDescriptors()
            .into_iter()
            .map(|descriptor| {
                let name = descriptor.name.as_str();
                let guidelines = guidelinesByTool.get(name).cloned().unwrap_or_default();
                BuiltinToolSpec {
                    label: Some(workspaceToolLabel(name).to_owned()),
                    executionMode: None,
                    descriptor,
                    guidelines,
                }
            })
            .collect()
    }

    fn executionTimeout(&self, toolName: &str) -> Duration {
        match (toolName, coda_work::workspaceToolSpec(toolName).map(|spec| spec.risk)) {
            ("workspaceCfPreflight", _) => Duration::from_secs(930),
            ("workspaceCfDeploy", _) => Duration::from_secs(240),
            // 等主人授权卡（最长 15 分钟）再加执行余量。
            (_, Some(WorkspaceToolRisk::OwnerCard | WorkspaceToolRisk::Guarded)) => Duration::from_secs(960),
            _ => Duration::from_secs(120),
        }
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            let host = ctx.host.ok_or_else(|| {
                hostFailure(
                    503,
                    "SERVICE_UNAVAILABLE",
                    "当前运行环境未装配协作空间宿主服务",
                )
            })?;
            if host.isMobile() {
                return Err(hostFailure(
                    403,
                    "FORBIDDEN",
                    "移动端暂不支持本机 Workspace 协作空间工具",
                ));
            }
            let workbench = host
                .workbench()
                .map_err(|err| hostFailure(503, "SERVICE_UNAVAILABLE", err.to_string()))?;
            if workbench == Workbench::Missing {
                return Err(hostFailure(
                    409,
                    "CONFLICT",
                    "Coda for Work 模块尚未下载或已删除，请在「设置 → 模块」下载后使用",
                ));
            }
            if toolName == "openInWorkspace" && workbench != Workbench::Enabled {
                return Err(hostFailure(
                    409,
                    "CONFLICT",
                    "Coda for Work 界面已在设置中关闭，无法打开协作空间页面",
                ));
            }

            let isMcpCall = ctx.trusted.sessionId.starts_with("mcp:");
            if matches!(toolName, "workspaceCfPreflight" | "workspaceCfDeploy")
                && (isMcpCall
                    || !ctx.trusted.isLocalDevice
                    || !ctx.trusted.isOwner
                    || ctx.trusted.restricted)
            {
                return Err(hostFailure(
                    403,
                    "FORBIDDEN",
                    "Cloudflare 部署引导与执行仅允许电脑本机主人会话调用",
                ));
            }
            if toolName == "openInWorkspace"
                && (isMcpCall || !ctx.trusted.isOwner || ctx.trusted.restricted)
            {
                return Err(hostFailure(
                    403,
                    "FORBIDDEN",
                    "openInWorkspace 仅允许在启用 Work 模块的主人会话中调用",
                ));
            }

            let hub = host
                .workspaceHub()
                .map_err(|err| hostFailure(err.status as i64, err.code, &err.message))?;
            let catalogMode = if isMcpCall {
                WorkspaceToolCatalogMode::LocalMcp
            } else {
                WorkspaceToolCatalogMode::BotGroup
            };
            let localOwner = !isMcpCall
                && ctx.trusted.isLocalDevice
                && ctx.trusted.isOwner
                && !ctx.trusted.restricted;
            // 调用方：本机 MCP 全局令牌会话的授权卡进 Coda 桌面收件箱；电脑本机主人的 Coda 回合走本回合提问通道。
            // 配对设备、接力、群成员与受限回合的页面不代表本机主人：没有授权通道（强制授权卡一律拒绝），也不能读本机文件。
            let caller = if isMcpCall {
                WorkspaceCaller::globalMcp(hub.approvals().clone())
            } else if localOwner {
                let asker: Option<Arc<dyn Asker>> = ctx.pages.and_then(|pages| {
                    pages
                        .singleQuestion
                        .clone()
                        .or_else(|| pages.question.clone().map(|channel| channel as Arc<dyn Asker>))
                });
                WorkspaceCaller::turn(asker, ctx.toolCallId, ctx.trusted.workspace.clone())
            } else {
                WorkspaceCaller::turn(None, ctx.toolCallId, None)
            };
            let workCtx = WorkspaceToolContext {
                adapter: hub.adapter().clone(),
                deployer: hub.deployer().clone(),
                defaultWorkspaceId: None,
                allowLocalOwnerActions: localOwner,
                allowOwnerNavigation: !isMcpCall
                    && ctx.trusted.isOwner
                    && !ctx.trusted.restricted,
                workModuleEnabled: workbench == Workbench::Enabled,
                openWorkspaceHandler: Some(Arc::new(HostWorkspaceOpener {
                    adapter: hub.adapter().clone(),
                    pageControl: host.pageControl().cloned(),
                    mcpTrigger: isMcpCall,
                })),
                cfCardBridge: Some(Arc::new(HostCfDeployCardBridge {
                    cfCards: hub.cfCards().clone(),
                    update: ctx.update.map(cfProgressSink),
                })),
                caller: Some(Arc::new(caller)),
            };

            let argsVal = Value::Object(args);
            let mut val = executeWorkspaceTool(&workCtx, catalogMode, toolName, &argsVal, &ctx.cancel)
                .await
                .map_err(|err| hostFailure(i64::from(err.status), err.code, &err.message))?;

            if toolName == "openInWorkspace"
                && let Some(wsId) = val.get("workspaceId").and_then(Value::as_str).map(str::to_owned)
                && let Ok(overview) = hub.adapter().getOverview(&wsId, &ctx.cancel).await
                && let Some(obj) = val.as_object_mut()
            {
                obj.insert("name".into(), json!(overview.workspace.name));
                obj.insert("mode".into(), json!(overview.workspace.mode));
            }

            let result = toolResult(toolPayload(val))
                .map_err(|err| hostFailure(500, "INTERNAL_ERROR", err.to_string()))?;
            Ok(BuiltinToolOutput::fromResult(result))
        })
    }
}
