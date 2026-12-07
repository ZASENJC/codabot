//! Coda for Work 协作空间工具包对外开放（设计 workWorkspaceToolkitDesign §3–§7，仅 `work` feature）：
//! 同一个原生执行器（`coda_work::executeWorkspaceTool`）经三个出口使用——内嵌 codacli 回合（Coda Bot / Work 浮窗 / Harness 回合）、
//! 外部 ACP 内核（agy，`mcpServers` 按需注入）与对外 MCP（本机 `/mcp` 全局令牌或 `coda_wst_` 作用域授权 + stdio 桥）。
//! - [`WorkspaceToolkit`]：授权登记（[`grants`]）、`/mcp` 授权令牌认证（[`GrantAuthority`]）、ACP 注入条目与运行信息文件；
//! - [`inbox`]：外部来源的主人授权卡只在 Coda 桌面弹出；
//! - [`caller`]：执行器认的调用方；
//! - [`WorkspaceMcpSource`]：授权会话的 MCP 工具来源，只列授权子集内的工具。
#![allow(non_snake_case, non_upper_case_globals)]

pub(crate) mod caller;
pub(crate) mod grants;
pub(crate) mod inbox;

pub(crate) use caller::WorkspaceCaller;
pub(crate) use grants::{ClientGrantSpec, Grant, GrantBook, GrantKind, GrantView};

use crate::{
    desktop::DesktopHost,
    mcpServer::{
        CallContext, SourceFuture, ToolSource,
        access::{GrantAdmission, GrantAuthority},
    },
    profile::Workbench,
    workspaceCollab::WorkspaceHub,
};
use coda_work::{
    WorkspaceToolCatalogMode, WorkspaceToolContext, executeWorkspaceTool, workspaceToolSpecs,
};
use rmcp::{
    ErrorData,
    model::{CallToolResult, ContentBlock, JsonObject, ListResourcesResult, ListToolsResult, ReadResourceResult, Tool},
};
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicU16, Ordering},
    },
};
use tokio_util::sync::CancellationToken;

/// 交给 stdio 桥的令牌环境变量名（ACP 注入与对外 MCP 接入片段共用）。
pub(crate) const tokenEnv: &str = "CODA_WORKSPACE_TOKEN";
/// 运行信息文件（`<data>/workspace/` 下，0600）：只记进程号与当前 `/mcp` 地址，不含令牌。
const runtimeFile: &str = "toolkitRuntime.json";
/// ACP 注入的 MCP 服务器名。
const serverName: &str = "coda-workspace";
pub(crate) const opsKbSkillUri: &str = "coda://workspace/ops-kb-skill";

pub(crate) struct WorkspaceToolkit {
    data: PathBuf,
    desktop: Arc<DesktopHost>,
    grants: GrantBook,
    port: AtomicU16,
    me: Weak<WorkspaceToolkit>,
}

impl WorkspaceToolkit {
    pub(crate) fn new(data: PathBuf, desktop: Arc<DesktopHost>) -> Arc<Self> {
        let grants = GrantBook::open(data.join("workspace"));
        Arc::new_cyclic(|me| Self { data, desktop, grants, port: AtomicU16::new(0), me: me.clone() })
    }

    pub(crate) fn grants(&self) -> &GrantBook {
        &self.grants
    }

    /// Work 模块已下载、非移动端且协作空间枢纽可用时返回与 Work 界面同一个枢纽。
    pub(crate) fn hub(&self) -> Option<Arc<WorkspaceHub>> {
        if self.desktop.isMobile() || self.desktop.workbench().ok()? == Workbench::Missing {
            return None;
        }
        self.desktop.workspaceHub().ok()
    }

    pub(crate) fn endpointUrl(&self) -> Option<String> {
        let port = self.port.load(Ordering::Acquire);
        (port != 0).then(|| format!("http://127.0.0.1:{port}/mcp"))
    }

    fn runtimePath(&self) -> PathBuf {
        self.data.join("workspace").join(runtimeFile)
    }

    /// 对外 MCP 客户端的 stdio 接入：可执行文件与参数（经运行信息文件找当前端口，令牌从环境变量读）。
    pub(crate) fn stdioEntry(&self) -> Option<(String, Vec<String>)> {
        let (command, mut args) = stdioCommand()?;
        args.extend([
            "--runtime".to_owned(),
            self.runtimePath().to_string_lossy().into_owned(),
            "--token-env".to_owned(),
            tokenEnv.to_owned(),
        ]);
        Some((command.to_string_lossy().into_owned(), args))
    }

    /// 公开入口端口确定后写运行信息文件（只含进程号与地址）。
    pub(crate) fn publishEndpoint(&self, port: u16) {
        if port == 0 {
            return;
        }
        self.port.store(port, Ordering::Release);
        let info = json!({ "pid": std::process::id(), "url": format!("http://127.0.0.1:{port}/mcp"), "token": "" });
        if let Ok(bytes) = serde_json::to_vec(&info) {
            let _ = std::fs::create_dir_all(self.data.join("workspace"));
            let _ = crate::plugins::installer::writeAtomicFile(&self.runtimePath(), &bytes);
        }
    }

    /// 停服：吊销全部 ACP 授权（对外 MCP 授权保留在磁盘）。
    pub(crate) fn shutdown(&self) {
        self.grants.revokeAllAcp();
        let _ = std::fs::remove_file(self.runtimePath());
    }

    /// 为 agy 会话签发注入条目：返回 `(grantId, mcpServers 条目)`；Work 不可用或入口未就绪时为 `None`。
    #[cfg_attr(not(feature = "harness"), allow(dead_code))]
    pub(crate) fn issueAcp(&self, cwd: &str) -> Option<(String, Value)> {
        self.hub()?;
        let port = self.port.load(Ordering::Acquire);
        if port == 0 {
            return None;
        }
        let (command, mut args) = stdioCommand()?;
        let (grant, token) = self.grants.issueAcp(Path::new(cwd))?;
        args.extend(["--url".to_owned(), format!("http://127.0.0.1:{port}/mcp"), "--token-env".to_owned(), tokenEnv.to_owned()]);
        let entry = json!({
            "name": serverName,
            "command": command.to_string_lossy(),
            "args": args,
            "env": [{ "name": tokenEnv, "value": token.as_str() }],
        });
        Some((grant.grantId.clone(), entry))
    }

    #[cfg_attr(not(feature = "harness"), allow(dead_code))]
    pub(crate) fn revokeGrant(&self, grantId: &str) {
        let _ = self.grants.revoke(grantId);
    }

    #[cfg_attr(not(feature = "harness"), allow(dead_code))]
    pub(crate) fn grantTainted(&self, grantId: &str) -> bool {
        self.grants.get(grantId).is_some_and(|g| g.isTainted())
    }
}

impl GrantAuthority for WorkspaceToolkit {
    fn admit(&self, token: &str) -> Option<GrantAdmission> {
        self.hub()?;
        let grant = self.grants.resolve(token)?;
        let toolkit = self.me.upgrade()?;
        Some(GrantAdmission {
            grantId: grant.grantId.clone(),
            revoked: grant.revoked.clone(),
            source: Arc::new(WorkspaceMcpSource { toolkit, grant }),
        })
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
fn stdioCommand() -> Option<(PathBuf, Vec<String>)> {
    let entry = crate::mcpServer::StdioEntry::currentExe()?;
    Some((entry.command, entry.args))
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn stdioCommand() -> Option<(PathBuf, Vec<String>)> {
    None
}

/// 执行器结果 → 工具结果 JSON（`{content, details}`）：附件图片转成图片块，`details` 里不留 base64。
pub(crate) fn toolPayload(mut value: Value) -> Value {
    let image = value
        .as_object_mut()
        .filter(|obj| obj.get("kind").and_then(Value::as_str) == Some("image"))
        .and_then(|obj| obj.remove("imageBase64"));
    let text = serde_json::to_string(&value).unwrap_or_default();
    let mut content = vec![json!({ "type": "text", "text": text })];
    if let Some(Value::String(data)) = image {
        let mime = value.get("mime").and_then(Value::as_str).unwrap_or("image/png").to_owned();
        content.push(json!({ "type": "image", "data": data, "mimeType": mime }));
    }
    json!({ "content": content, "details": value })
}

/// 授权会话的说明（`initialize` 返回）。
fn toolkitInstructions() -> String {
    "Coda for Work 协作空间工具包（本机授权会话）。只列本次授权子集内的工具；删除文档/TODO、历史版本覆盖恢复、开启公开分享、\
开启或改动已开放调研、CSV 导入与本机文件上传会在 Coda 桌面弹主人授权卡，被拒绝或主人不在时请停止该操作，不要换方式重试。\
审稿发布驳回、成员与邀请、Agent Token、调研原始 IP、空间增删与归档、Cloudflare 凭据只给真人，没有对应工具。\
提交运维提案前先读 coda://workspace/ops-kb-skill 资源。"
        .to_owned()
}

/// 一份授权的 MCP 工具来源：只列授权子集内的协作空间工具，调用走同一执行器。
pub(crate) struct WorkspaceMcpSource {
    toolkit: Arc<WorkspaceToolkit>,
    grant: Arc<Grant>,
}

/// 丢弃调用 future 时取消在途工作（撤下待批卡片、放弃等待）。
struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn errorResult(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

impl WorkspaceMcpSource {
    /// 本次调用的结束令牌：ACP 授权随 agy 会话（授权吊销即结束）；对外 MCP 授权随 MCP 会话。
    fn ended(&self, context: &CallContext) -> CancellationToken {
        match self.grant.kind {
            GrantKind::Acp => self.grant.revoked.clone(),
            GrantKind::Client => context.ended.clone(),
        }
    }
}

impl ToolSource for WorkspaceMcpSource {
    fn instructions(&self) -> Option<String> {
        Some(toolkitInstructions())
    }

    fn listTools(&self, _context: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            if self.toolkit.hub().is_none() {
                return Ok(ListToolsResult::default());
            }
            let tools = workspaceToolSpecs()
                .iter()
                .filter(|spec| self.grant.allows(spec.name))
                .map(|spec| {
                    let descriptor = spec.descriptor();
                    let schema = match serde_json::to_value(&descriptor.parameters) {
                        Ok(Value::Object(map)) => map,
                        _ => Map::new(),
                    };
                    Tool::new(spec.name, descriptor.description.clone(), Arc::new(schema))
                })
                .collect();
            Ok(ListToolsResult { tools, ..Default::default() })
        })
    }

    fn callTool(&self, name: String, arguments: JsonObject, context: CallContext) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            if !self.grant.allows(&name) {
                return Err(ErrorData::invalid_params(format!("工具不存在或不在本次授权内：{name}"), None));
            }
            let Some(hub) = self.toolkit.hub() else {
                return Ok(errorResult("Coda for Work 模块尚未下载或协作空间尚未就绪"));
            };
            let cancel = self.ended(&context).child_token();
            let _cancelOnDrop = CancelOnDrop(cancel.clone());
            let caller = WorkspaceCaller::granted(hub.approvals().clone(), self.grant.clone());
            let workCtx = WorkspaceToolContext {
                adapter: hub.adapter().clone(),
                deployer: hub.deployer().clone(),
                defaultWorkspaceId: None,
                allowLocalOwnerActions: false,
                allowOwnerNavigation: false,
                workModuleEnabled: false,
                openWorkspaceHandler: None,
                cfCardBridge: None,
                caller: Some(Arc::new(caller)),
            };
            match executeWorkspaceTool(&workCtx, WorkspaceToolCatalogMode::LocalMcp, &name, &Value::Object(arguments), &cancel).await {
                Ok(value) => Ok(crate::registry::mcpSource::toMcpCallToolResult(toolPayload(value))),
                Err(err) => Ok(errorResult(format!("{} ({})", err.message, err.code))),
            }
        })
    }

    fn listResources(&self, _context: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async move {
            let mut result = ListResourcesResult::default();
            if self.toolkit.hub().is_some() {
                let mut res = rmcp::model::Resource::new(opsKbSkillUri, "workspace/ops-kb-skill");
                res.description = Some("Coda for Work 运维知识库提案规范、格式模板与脱敏红线".into());
                res.mime_type = Some("text/markdown".into());
                result.resources.push(res);
            }
            Ok(result)
        })
    }

    fn readResource(&self, uri: String, _context: CallContext) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async move {
            if uri != opsKbSkillUri || self.toolkit.hub().is_none() {
                return Err(ErrorData::resource_not_found(format!("资源不存在：{uri}"), None));
            }
            Ok(ReadResourceResult::new(vec![rmcp::model::ResourceContents::TextResourceContents {
                uri,
                mime_type: Some("text/markdown".into()),
                text: coda_work::opsKbSkillMarkdown().to_owned(),
                meta: None,
            }]))
        })
    }
}

/// 组合授权 ID → （Harness 远程工具包授权 ID，协作空间工具包授权 ID）。
#[cfg(feature = "harness")]
type IssuedPairs = std::collections::HashMap<String, (Option<String>, Option<String>)>;

/// ACP 注入的组合（Harness 远程工具包 + 协作空间工具包）：一个会话一个组合授权 ID，吊销与污点查询分派给两边。
#[cfg(feature = "harness")]
pub(crate) struct CombinedInjector {
    harness: Arc<crate::harnessToolkit::Toolkit>,
    workspace: Arc<WorkspaceToolkit>,
    issued: parking_lot::Mutex<IssuedPairs>,
}

#[cfg(feature = "harness")]
impl CombinedInjector {
    pub(crate) fn new(harness: Arc<crate::harnessToolkit::Toolkit>, workspace: Arc<WorkspaceToolkit>) -> Arc<Self> {
        Arc::new(Self { harness, workspace, issued: Default::default() })
    }
}

#[cfg(feature = "harness")]
impl coda_harness::acp::McpInjector for CombinedInjector {
    fn issue(&self, cwd: &str, options: coda_harness::acp::InjectOptions) -> Option<coda_harness::acp::InjectedServer> {
        let mut entries = Vec::new();
        let harnessGrant = if options.remoteToolkit {
            self.harness.issue(cwd, options).map(|server| {
                entries.extend(server.entries);
                server.grantId
            })
        } else {
            None
        };
        let workspaceGrant = if options.workspaceToolkit {
            self.workspace.issueAcp(cwd).map(|(grantId, entry)| {
                entries.push(entry);
                grantId
            })
        } else {
            None
        };
        if entries.is_empty() {
            return None;
        }
        let grantId = format!("acp_{}", uuid::Uuid::new_v4().simple());
        self.issued.lock().insert(grantId.clone(), (harnessGrant, workspaceGrant));
        Some(coda_harness::acp::InjectedServer { grantId, entries })
    }

    fn revoke(&self, grantId: &str) {
        let Some((harness, workspace)) = self.issued.lock().remove(grantId) else {
            return;
        };
        if let Some(id) = harness {
            coda_harness::acp::McpInjector::revoke(self.harness.as_ref(), &id);
        }
        if let Some(id) = workspace {
            self.workspace.revokeGrant(&id);
        }
    }

    fn tainted(&self, grantId: &str) -> bool {
        let Some((harness, workspace)) = self.issued.lock().get(grantId).cloned() else {
            return false;
        };
        harness.is_some_and(|id| coda_harness::acp::McpInjector::tainted(self.harness.as_ref(), &id))
            || workspace.is_some_and(|id| self.workspace.grantTainted(&id))
    }
}
