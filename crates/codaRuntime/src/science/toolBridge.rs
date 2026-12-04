//! Science 工具的宿主执行桥接：供 Coda Bot 回合、Work/Science 回合及对外 `/mcp` 共用。
#![allow(non_snake_case, non_upper_case_globals)]

use super::modelBridge::{
    AuthorityScienceChatClient, AuthorityScienceVisionClient, resolveScienceEmbedder,
};
use crate::{
    approval::{ApprovedCall, redactResult},
    driver::{ApprovedExecutor, UpdateSink, toolResult},
    memory::MemoryStore,
    model::ModelAuthority,
    profile::ScienceState,
    registry::{control::PageControl, tools::ResolveDirectory},
};
use anyhow::{Result, ensure};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_core::{lease::Leases, oidc::Tenant};
use coda_kernel::embedded::CancellationToken;
use coda_science::{
    error::{ScienceError, ScienceResult},
    outbound::ScienceOutbound,
    tools::{
        DirectoryAuthorizer, ScienceToolContext, ScienceWorkspaceOpener, ToolCatalogMode,
        executeScienceTool,
    },
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

/// 供 `NativeMcpSource` 调用 `openScienceProject` 时触发已连接页面的 `/science` 视图打开操作。
pub struct McpScienceWorkspaceOpener {
    pub pageControl: Arc<PageControl>,
    pub connectionId: String,
    pub instanceId: uuid::Uuid,
}

#[async_trait]
impl ScienceWorkspaceOpener for McpScienceWorkspaceOpener {
    async fn openWorkspace(
        &self,
        directory: &Path,
        projectId: &str,
        cancel: &CancellationToken,
    ) -> ScienceResult<()> {
        let dirStr = directory.to_string_lossy().into_owned();
        self.pageControl
            .callControl(
                &self.connectionId,
                Some(self.instanceId),
                "openScienceProject",
                json!({
                    "directory": dirStr,
                    "projectId": projectId,
                }),
                None,
                None,
                cancel,
            )
            .await
            .map(|_| ())
            .map_err(|msg| ScienceError::conflict("PAGE_CONTROL_ERROR", msg))
    }
}

pub fn wrapScienceDirectoryAuthorizer(resolve: ResolveDirectory) -> DirectoryAuthorizer {
    Arc::new(move |raw: &str| resolve(raw).map_err(ScienceError::forbidden))
}

pub struct ScienceContextParams<'a> {
    pub dataRoot: PathBuf,
    pub workspace: Option<PathBuf>,
    pub clientId: Option<String>,
    pub outbound: Option<Arc<ScienceOutbound>>,
    pub model: Option<&'a ModelAuthority>,
    pub memory: Option<&'a MemoryStore>,
    pub localOwner: bool,
    pub relayIdentity: Option<(Tenant, String)>,
    pub visionModelId: Option<String>,
    pub resolveDirectory: Option<DirectoryAuthorizer>,
    pub openWorkspaceHandler: Option<Arc<dyn ScienceWorkspaceOpener>>,
}

pub async fn buildScienceToolContext(params: ScienceContextParams<'_>) -> ScienceResult<ScienceToolContext> {
    let mut ctx = ScienceToolContext::new(params.dataRoot)?;
    if let Some(outbound) = params.outbound {
        ctx.outbound = outbound;
    }
    ctx.clientId = params.clientId;
    ctx.systemOcrBin = coda_science::systemOcr::resolveSystemOcrBinary(None);
    ctx.resolveDirectory = params.resolveDirectory;
    ctx.openWorkspaceHandler = params.openWorkspaceHandler;
    ctx.visionModelId = params.visionModelId;

    if let Some(ws) = params.workspace {
        if let Some(authority) = params.model {
            ctx.visionClient = Some(Arc::new(AuthorityScienceVisionClient::new(
                authority.clone(),
                ws.clone(),
                params.localOwner,
                params.relayIdentity.clone(),
            )));
            ctx.chatClient = Some(Arc::new(AuthorityScienceChatClient::new(
                authority.clone(),
                ws.clone(),
                params.localOwner,
                params.relayIdentity.clone(),
            )));
        }
        ctx.workspace = Some(ws);
    }

    if let Some(memory) = params.memory {
        ctx.embedder = resolveScienceEmbedder(params.model, memory, params.localOwner).await;
    }

    Ok(ctx)
}

pub fn toScienceErrorResult(approved: &ApprovedCall, msg: impl std::fmt::Display) -> Result<KernelToolResult> {
    Ok(approved.finish(
        toolResult(json!({
            "content": [{ "type": "text", "text": msg.to_string() }],
            "isError": true
        }))?,
        false,
    ))
}

pub fn toScienceOkResult(approved: &ApprovedCall, value: Value) -> Result<KernelToolResult> {
    let text = serde_json::to_string(&value)?;
    Ok(approved.finish(
        toolResult(json!({
            "content": [{ "type": "text", "text": text }],
            "details": value
        }))?,
        false,
    ))
}

pub fn isScienceToolName(name: &str) -> bool {
    matches!(
        name,
        "literatureSearch"
            | "literatureFeed"
            | "zoteroLibrary"
            | "listScienceProjects"
            | "createScienceProject"
            | "scienceKnowledge"
            | "scienceManuscript"
            | "runScienceFigure"
            | "scienceOcrWorkflow"
            | "openInScience"
            | "openScienceProject"
    )
}

fn hasNonEmptyArg(args: &Value, key: &str) -> bool {
    args.get(key)
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

/// 统一约束非桌面本机连接（含同账号接力 `Relay` 与受限配对设备）对本机 Zotero / 本地脚本 / 本机磁盘 PDF 的访问边界。
pub(crate) fn validateLocalOwnerScienceTool(
    localOwner: bool,
    name: &str,
    args: &Value,
) -> std::result::Result<(), &'static str> {
    if localOwner {
        return Ok(());
    }
    match name {
        "zoteroLibrary" => Err("仅限桌面客户端本机访问 Zotero 题录库，接力或配对连接不可使用"),
        "runScienceFigure" => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("run");
            let isScriptExec = action == "run"
                || (action == "rollback"
                    && args.get("mode").and_then(Value::as_str) == Some("rerun"));
            if isScriptExec {
                Err("科研绘图脚本执行与重跑仅限桌面客户端本机操作")
            } else {
                Ok(())
            }
        }
        "scienceKnowledge" => {
            if args.get("action").and_then(Value::as_str) == Some("importPaper") {
                if hasNonEmptyArg(args, "zoteroItemKey")
                    || hasNonEmptyArg(args, "zoteroAttachmentKey")
                    || hasNonEmptyArg(args, "zoteroDataDir")
                {
                    return Err("仅限桌面客户端本机从 Zotero 导入文献");
                }
                if hasNonEmptyArg(args, "localPdfPath") {
                    return Err("仅限桌面客户端本机从本地磁盘 PDF 路径导入文献");
                }
            }
            Ok(())
        }
        "scienceOcrWorkflow" => {
            if hasNonEmptyArg(args, "localPdfPath") {
                return Err("仅限桌面客户端本机从本地磁盘 PDF 路径运行 OCR 工作流");
            }
            let usesCustomProvider = hasNonEmptyArg(args, "visionCustomProviderId")
                || args
                    .get("visionModelId")
                    .and_then(Value::as_str)
                    .is_some_and(|m| m.trim().starts_with("custom:"))
                || args
                    .get("threePassSeats")
                    .and_then(Value::as_array)
                    .is_some_and(|seats| {
                        seats.iter().any(|seat| {
                            hasNonEmptyArg(seat, "customProviderId")
                                || seat
                                    .get("modelId")
                                    .and_then(Value::as_str)
                                    .is_some_and(|m| m.trim().starts_with("custom:"))
                        })
                    });
            if usesCustomProvider {
                return Err("接力或配对连接不可使用本机离线自定义供应商");
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Coda / Work 原生回合共用的一组科研宿主工具执行器。
pub struct ScienceHostExecutor {
    pub dataRoot: PathBuf,
    pub mode: ToolCatalogMode,
    pub workspace: Option<PathBuf>,
    pub clientId: Option<String>,
    pub model: Option<ModelAuthority>,
    pub memory: Option<Arc<MemoryStore>>,
    pub outbound: Arc<ScienceOutbound>,
    pub restricted: bool,
    pub localOwner: bool,
    pub relayIdentity: Option<(Tenant, String)>,
    pub resolveDirectory: ResolveDirectory,
    pub checkScience: Arc<dyn Fn() -> Result<ScienceState> + Send + Sync>,
    pub fallbackVisionModelId: Option<String>,
}

impl ScienceHostExecutor {
    fn effectiveClientForDir(&self, targetDir: &Path) -> Option<String> {
        let sameWorkspace = self.workspace.as_deref().is_some_and(|ws| {
            coda_core::path::canonicalizePath(ws)
                .ok()
                .zip(coda_core::path::canonicalizePath(targetDir).ok())
                .is_some_and(|(a, b)| {
                    coda_core::path::isSameOrWithinPath(&a, &b)
                        && coda_core::path::isSameOrWithinPath(&b, &a)
                })
        });
        if sameWorkspace {
            self.clientId
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        } else {
            None
        }
    }

    fn resolveTargetDirAndLease(
        &self,
        name: &str,
        params: &Value,
    ) -> std::result::Result<(Option<PathBuf>, Option<String>), String> {
        let rawDir = params
            .get("directory")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mutating = matches!(name, "createScienceProject")
            || (name == "literatureFeed"
                && rawDir.is_some()
                && params.get("markSeen").and_then(Value::as_bool).unwrap_or(true))
            || (name == "scienceKnowledge"
                && matches!(
                    params.get("action").and_then(Value::as_str),
                    Some("saveCard" | "importPaper")
                ))
            || (name == "scienceManuscript"
                && matches!(
                    params.get("action").and_then(Value::as_str),
                    Some("proposeEdit" | "create")
                ))
            || (name == "runScienceFigure"
                && matches!(
                    params.get("action").and_then(Value::as_str),
                    None | Some("run" | "rollback")
                ))
            || (name == "scienceOcrWorkflow"
                && matches!(
                    params.get("action").and_then(Value::as_str),
                    Some("run" | "export")
                ));
        let targetDir = if let Some(raw) = rawDir {
            if !Path::new(raw).exists() {
                return Ok((None, None));
            }
            Some((self.resolveDirectory)(raw)?)
        } else {
            self.workspace.clone()
        };
        let Some(dir) = targetDir.filter(|d| d.exists()) else {
            return Ok((None, None));
        };
        let effectiveClient = self.effectiveClientForDir(&dir);
        if mutating {
            Leases::assertWrite(&dir, effectiveClient.as_deref())
                .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))?;
        }
        Ok((Some(dir), effectiveClient))
    }
}

#[async_trait]
impl ApprovedExecutor for ScienceHostExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        if cancel.is_cancelled() {
            return toScienceErrorResult(&approved, "操作已取消");
        }
        let name = approved.name();
        ensure!(isScienceToolName(name), "TOOL_NOT_ACTIVE");

        let state = (self.checkScience)()?;
        if state == ScienceState::Missing {
            return toScienceErrorResult(&approved, "Coda for Science 模块尚未下载或已删除");
        }
        if matches!(name, "openInScience" | "openScienceProject") && state != ScienceState::Enabled {
            return toScienceErrorResult(&approved, "Coda for Science 模块已在设置中关闭，无法打开界面");
        }
        let params = approved.params();
        if let Err(msg) = validateLocalOwnerScienceTool(self.localOwner && !self.restricted, name, params) {
            return toScienceErrorResult(&approved, msg);
        }
        let (resolvedTargetDir, effectiveClient) = match self.resolveTargetDirAndLease(name, params)
        {
            Ok(v) => v,
            Err(err) => return toScienceErrorResult(&approved, err),
        };

        //若参数带 directory 且为 scienceKnowledge / importPaper 或 scienceOcrWorkflow，为其绑定对应工作区的模型客户端。
        let targetWorkspace = if name == "scienceOcrWorkflow"
            || (name == "scienceKnowledge"
                && params.get("action").and_then(Value::as_str) == Some("importPaper"))
        {
            resolvedTargetDir.clone().or_else(|| self.workspace.clone())
        } else {
            self.workspace.clone()
        };

        let visionClient = targetWorkspace.clone().and_then(|ws| {
            self.model.as_ref().map(|auth| {
                Arc::new(AuthorityScienceVisionClient::new(
                    auth.clone(),
                    ws,
                    self.localOwner,
                    self.relayIdentity.clone(),
                )) as Arc<dyn coda_science::ocr::ScienceVisionClient>
            })
        });
        let embedder = if let Some(mem) = self.memory.as_deref() {
            resolveScienceEmbedder(self.model.as_ref(), mem, self.localOwner).await
        } else {
            None
        };
        let resolvedDirAuthorizer = wrapScienceDirectoryAuthorizer(self.resolveDirectory.clone());

        let chatClient: Option<Arc<dyn coda_science::roundtable::ScienceChatClient>> =
            self.model.as_ref().and_then(|authority| {
                targetWorkspace.as_ref().map(|ws| {
                    Arc::new(AuthorityScienceChatClient::new(
                        authority.clone(),
                        ws.clone(),
                        self.localOwner,
                        self.relayIdentity.clone(),
                    )) as Arc<dyn coda_science::roundtable::ScienceChatClient>
                })
            });

        let ctx = ScienceToolContext {
            dataRoot: self.dataRoot.clone(),
            workspace: self.workspace.clone(),
            clientId: effectiveClient,
            outbound: self.outbound.clone(),
            embedder,
            visionClient,
            chatClient,
            systemOcrBin: coda_science::systemOcr::resolveSystemOcrBinary(None),
            visionModelId: params
                .get("visionModelId")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| self.fallbackVisionModelId.clone()),
            visionCustomProviderId: None,
            zoteroDirOverride: None,
            resolveDirectory: Some(resolvedDirAuthorizer),
            openWorkspaceHandler: None,
        };

        match executeScienceTool(&ctx, self.mode, name, params, &cancel).await {
            Ok(val) => toScienceOkResult(&approved, val),
            Err(err) => toScienceErrorResult(&approved, err.message),
        }
    }
}

/// 将外部 MCP 工具执行结果包装为统一脱敏的 `CallToolResult` JSON（与 `registry::mcpSource` 一致）。
pub fn wrapScienceMcpResult(val: Value) -> Result<Value, String> {
    let text = serde_json::to_string(&val).map_err(|e| e.to_string())?;
    let wrapped = toolResult(json!({
        "content": [{ "type": "text", "text": text }],
        "details": val
    }))
    .map_err(|e| e.to_string())?;
    serde_json::to_value(redactResult(wrapped)).map_err(|e| e.to_string())
}

pub fn makeMcpLeaseClient(existing: Option<String>) -> String {
    existing.unwrap_or_else(|| format!("mcp-{}", Uuid::new_v4()))
}
