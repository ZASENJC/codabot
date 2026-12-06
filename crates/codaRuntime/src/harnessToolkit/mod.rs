//! Harness 远程工具包对外开放（设计 harnessRemoteToolkitDesign §3–§7，仅 `harness` feature）：
//! 同一份 `vps*` 执行器（`builtinTools::harnessRemote`）经三个出口使用——Coda 回合、ACP 会话（agy）与对外 MCP 授权。
//! - [`Toolkit`]：授权登记（[`grants`]）、`/mcp` 授权令牌认证（[`GrantAuthority`]）与 ACP 注入（[`McpInjector`]）；
//! - [`ToolkitAsker`]：外部来源的主人授权卡走 Coda 桌面的外部授权收件箱（`coda_harness::remote::toolkit`）；
//! - [`ToolkitMcpSource`]：授权会话的 MCP 工具来源，只列授权子集内的工具。
#![allow(non_snake_case, non_upper_case_globals)]

mod grants;
mod secrets;

pub(crate) use grants::{ClientGrantSpec, Grant, GrantBook, GrantView, Subset};
pub(crate) use secrets::secretHits;

use crate::{
    approval::Asker,
    builtinTools::{RemoteCaller, runExternal, toolkitInstructions, toolkitSpecs},
    desktop::DesktopHost,
    mcpServer::{
        CallContext, SourceFuture, ToolSource,
        access::{GrantAdmission, GrantAuthority},
    },
};
use async_trait::async_trait;
use coda_harness::{
    acp::{InjectedServer, McpInjector},
    remote::{RemoteHub, toolkit::ApprovalAsk},
};
use rmcp::{
    ErrorData,
    model::{CallToolResult, ContentBlock, JsonObject, ListResourcesResult, ListToolsResult, ReadResourceResult, Tool},
};
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};
use tokio_util::sync::CancellationToken;

/// 交给 stdio 桥的令牌环境变量名（ACP 注入与对外 MCP 接入片段共用）。
pub(crate) const tokenEnv: &str = "CODA_HARNESS_REMOTE_TOKEN";
/// 远程工具包的运行信息文件（`<data>/harness/` 下，0600）：只记本进程号与当前 `/mcp` 地址，不含令牌；
/// 对外 MCP 客户端的 stdio 桥据此找到每次启动都会变化的公开入口端口。
const runtimeFile: &str = "toolkitRuntime.json";
/// ACP 注入的 MCP 服务器名。
const serverName: &str = "coda-remote";

pub(crate) struct Toolkit {
    data: PathBuf,
    desktop: Arc<DesktopHost>,
    grants: GrantBook,
    me: Weak<Toolkit>,
}

impl Toolkit {
    pub(crate) fn new(data: PathBuf, desktop: Arc<DesktopHost>) -> Arc<Self> {
        let grants = GrantBook::open(data.join("harness"));
        Arc::new_cyclic(|me| Self { data, desktop, grants, me: me.clone() })
    }

    pub(crate) fn grants(&self) -> &GrantBook {
        &self.grants
    }

    /// Harness 模块启用且中枢已装配时返回与侧边栏同一个中枢。
    pub(crate) fn hub(&self) -> Option<Arc<RemoteHub>> {
        if !crate::routes::workbench::isHarnessEnabled(&self.data) {
            return None;
        }
        Some(self.desktop.operationRouter()?.control.control().harnessHub())
    }

    fn gatewayPort(&self) -> Option<u16> {
        let router = self.desktop.operationRouter()?;
        let port = router.control.control().remoteClient()?.localGatewayPort();
        (port != 0).then_some(port)
    }

    /// 当前 `/mcp` 地址（公开入口尚未启动时为 `None`）。
    pub(crate) fn endpointUrl(&self) -> Option<String> {
        self.gatewayPort().map(|port| format!("http://127.0.0.1:{port}/mcp"))
    }

    fn runtimePath(&self) -> PathBuf {
        self.data.join("harness").join(runtimeFile)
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
        let info = json!({ "pid": std::process::id(), "url": format!("http://127.0.0.1:{port}/mcp"), "token": "" });
        if let Ok(bytes) = serde_json::to_vec(&info) {
            let _ = crate::plugins::installer::writeAtomicFile(&self.runtimePath(), &bytes);
        }
    }

    /// 停服：吊销全部 ACP 授权（对外 MCP 授权保留在磁盘，下次启动仍可用）。
    pub(crate) fn shutdown(&self) {
        self.grants.revokeAllAcp();
        let _ = std::fs::remove_file(self.runtimePath());
    }
}

impl GrantAuthority for Toolkit {
    fn admit(&self, token: &str) -> Option<GrantAdmission> {
        self.hub()?;
        let grant = self.grants.resolve(token)?;
        let toolkit = self.me.upgrade()?;
        Some(GrantAdmission {
            grantId: grant.grantId.clone(),
            revoked: grant.revoked.clone(),
            source: Arc::new(ToolkitMcpSource { toolkit, grant }),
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

impl McpInjector for Toolkit {
    fn issue(&self, cwd: &str) -> Option<InjectedServer> {
        self.hub()?;
        let port = self.gatewayPort()?;
        let (command, mut args) = stdioCommand()?;
        let (grant, token) = self.grants.issueAcp(Path::new(cwd))?;
        args.extend(["--url".to_owned(), format!("http://127.0.0.1:{port}/mcp"), "--token-env".to_owned(), tokenEnv.to_owned()]);
        let entry = json!({
            "name": serverName,
            "command": command.to_string_lossy(),
            "args": args,
            "env": [{ "name": tokenEnv, "value": token.as_str() }],
        });
        Some(InjectedServer { grantId: grant.grantId.clone(), entry })
    }

    fn revoke(&self, grantId: &str) {
        let _ = self.grants.revoke(grantId);
    }

    fn tainted(&self, grantId: &str) -> bool {
        self.grants.get(grantId).is_some_and(|g| g.isTainted())
    }
}

/// 外部来源的主人授权通道：卡片推到 Coda 桌面的 Harness 页面，外部客户端自己的确认不算数。
pub(crate) struct ToolkitAsker {
    hub: Arc<RemoteHub>,
    source: String,
}

impl ToolkitAsker {
    pub(crate) fn new(hub: Arc<RemoteHub>, source: String) -> Self {
        Self { hub, source }
    }
}

#[async_trait]
impl Asker for ToolkitAsker {
    async fn ask(&self, _toolCallId: &str, request: Value, cancel: &CancellationToken) -> Result<Value, String> {
        let text = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        let options = request
            .get("options")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        let ask = ApprovalAsk {
            source: self.source.clone(),
            title: text("title"),
            question: text("question"),
            options,
            toolArgs: request.get("toolArgs").cloned().unwrap_or(Value::Null),
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err("调用已取消".to_owned()),
            result = self.hub.toolkitApprovals().ask(ask) => result.map(|choice| json!({ "answer": choice })).map_err(|e| e.message),
        }
    }
}

/// 一份授权的 MCP 工具来源：只列授权子集内的远程工具包工具，调用走同一执行器。
pub(crate) struct ToolkitMcpSource {
    toolkit: Arc<Toolkit>,
    grant: Arc<Grant>,
}

/// 丢弃调用 future 时取消在途工作（撤下待批卡片、放弃等待）。
struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl ToolkitMcpSource {
    fn listed(&self) -> Vec<(String, String, Value)> {
        toolkitSpecs()
            .into_iter()
            .filter(|spec| self.grant.allows(&spec.descriptor.name))
            .map(|spec| {
                let schema = serde_json::to_value(&spec.descriptor.parameters).unwrap_or_else(|_| json!({ "type": "object" }));
                let mut description = spec.descriptor.description.clone();
                for line in &spec.guidelines {
                    description.push(' ');
                    description.push_str(line);
                }
                (spec.descriptor.name.to_string(), description, schema)
            })
            .collect()
    }

    /// 租约键与结束令牌（§3.1）：ACP 授权随 agy 会话（授权吊销即结束）；对外 MCP 授权随 MCP 会话。
    fn lease(&self, context: &CallContext) -> (String, CancellationToken) {
        match self.grant.kind {
            grants::GrantKind::Acp => (format!("acp:{}", self.grant.grantId), self.grant.revoked.clone()),
            grants::GrantKind::Client => (format!("mcp:{}:{}", self.grant.grantId, context.sessionId), context.ended.clone()),
        }
    }
}

fn errorResult(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

impl ToolSource for ToolkitMcpSource {
    fn instructions(&self) -> Option<String> {
        Some(toolkitInstructions())
    }

    fn listTools(&self, _context: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            let tools = self
                .listed()
                .into_iter()
                .map(|(name, description, schema)| {
                    let mut schema = match schema {
                        Value::Object(map) => map,
                        _ => Map::new(),
                    };
                    schema.insert("type".into(), json!("object"));
                    Tool::new(name, description, Arc::new(schema))
                })
                .collect();
            Ok(ListToolsResult { tools, ..Default::default() })
        })
    }

    fn callTool(&self, name: String, arguments: JsonObject, context: CallContext) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            let Some((_, _, schema)) = self.listed().into_iter().find(|(n, _, _)| *n == name) else {
                return Err(ErrorData::invalid_params(format!("工具不存在或不在本次授权内：{name}"), None));
            };
            let args = Value::Object(arguments.clone());
            if let Ok(validator) = jsonschema::draft7::new(&schema)
                && let Err(error) = validator.validate(&args)
            {
                return Ok(errorResult(error.to_string()));
            }
            let Some(hub) = self.toolkit.hub() else {
                return Ok(errorResult("Harness 模块已关闭或尚未就绪"));
            };
            let (leaseKey, ended) = self.lease(&context);
            let cancel = ended.child_token();
            let _cancelOnDrop = CancelOnDrop(cancel.clone());
            let caller = RemoteCaller::external(hub, self.grant.clone(), leaseKey, ended, cancel, uuid::Uuid::new_v4().to_string());
            let output = match runExternal(&caller, &name, arguments).await {
                Ok(output) => output,
                Err(failure) => {
                    let code = format!(" ({})", failure.code.as_str());
                    return Ok(errorResult(format!("{}{code}", failure.message)));
                }
            };
            let value = serde_json::to_value(crate::approval::redactResult(output.result))
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
            Ok(crate::registry::mcpSource::toMcpCallToolResult(value))
        })
    }

    fn listResources(&self, _context: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async move { Ok(ListResourcesResult::default()) })
    }

    fn readResource(&self, uri: String, _context: CallContext) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async move { Err(ErrorData::resource_not_found(format!("资源不存在：{uri}"), None)) })
    }
}
