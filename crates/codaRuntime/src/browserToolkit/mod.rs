//! Harness 受控浏览器工具包（`coda-browser`，仅桌面 + `harness` feature）：
//! 复用宿主原生 `NativeBrowserBridge` 与 `builtinTools::browser` 参数校验/结果规范化，
//! 在外部 ACP（`agy acp`）建会话与载入会话时经公开字段 `mcpServers` 注入随会话签发的 stdio MCP 条目（令牌前缀 `coda_brt_`），
//! 会话结束、重装或断连时吊销授权并关闭该会话启动的受控浏览器进程；
//! 网页内容即污点：调用浏览器读取/交互后自动标记该会话污点，使 `agy` 后续本机工具权限卡带 `tainted` 提示并去除「总是允许」。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    builtinTools::{
        browserParameters, browserPrompt, browserToolDescription, isDisabled, isRemoved,
        normalizeBrowserHostResult, parseBrowserArgs,
    },
    desktop::DesktopHost,
    executors::browser::{BrowserOwner, NativeBrowserBridge},
    mcpServer::{
        CallContext, SourceFuture, ToolSource,
        access::{GrantAdmission, GrantAuthority},
    },
    plugins::installer::sha256Hex,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use coda_contracts::HostBrowserInputAction;
use coda_harness::acp::BrowserActivitySink;
use coda_host::{BrowserBridge, BrowserContext};
use parking_lot::Mutex;
use ring::rand::{SecureRandom, SystemRandom};
use rmcp::{
    ErrorData,
    model::{
        CallToolResult, ContentBlock, JsonObject, ListResourcesResult, ListToolsResult,
        ReadResourceResult, Tool,
    },
};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

/// 作用域授权令牌前缀（`/mcp` 认证按前缀分派给 `BrowserToolkit`，与 `coda_hrt_` / `coda_wst_` 互不重叠）。
pub(crate) const tokenPrefix: &str = "coda_brt_";
/// 交给 stdio 桥的令牌环境变量名。
const tokenEnv: &str = "CODA_BROWSER_TOKEN";
/// ACP 注入的 MCP 服务器名。
const serverName: &str = "coda-browser";
/// 内存态 ACP 授权上限，避免异常重试导致无限增长。
const maxGrants: usize = 64;

struct BrowserGrant {
    grantId: String,
    owner: BrowserOwner,
    tokenHash: String,
    revoked: CancellationToken,
    tainted: AtomicBool,
}

impl BrowserGrant {
    fn markTainted(&self) {
        self.tainted.store(true, Ordering::Relaxed);
    }

    fn isTainted(&self) -> bool {
        self.tainted.load(Ordering::Relaxed)
    }
}

pub(crate) struct BrowserToolkit {
    data: PathBuf,
    desktop: Arc<DesktopHost>,
    grants: Mutex<HashMap<String, Arc<BrowserGrant>>>,
    activitySinks: Mutex<Vec<BrowserActivitySink>>,
    me: Weak<BrowserToolkit>,
}

impl BrowserToolkit {
    pub(crate) fn new(data: PathBuf, desktop: Arc<DesktopHost>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            data,
            desktop,
            grants: Mutex::new(HashMap::new()),
            activitySinks: Mutex::new(Vec::new()),
            me: me.clone(),
        })
    }

    /// 追加浏览器会话活动回调（供 `AcpHub` 在主代理或子代理调用 `coda-browser` 时实时同步浏览器会话 ID）。
    /// agy 与 dsh 各有一个中枢共用本单例，每个中枢的回调只认自己签发的授权，所以要全部保留、逐个通知。
    pub(crate) fn addActivitySink(&self, sink: BrowserActivitySink) {
        self.activitySinks.lock().push(sink);
    }

    fn emitActivity(&self, grantId: &str, browserSessionId: Option<String>) {
        let sinks = self.activitySinks.lock().clone();
        for sink in sinks {
            sink(grantId, browserSessionId.clone());
        }
    }

    fn browserBridge(&self) -> Option<Arc<NativeBrowserBridge>> {
        self.desktop
            .operationRouter()?
            .control()
            .control()
            .browserBridge()
    }

    fn gatewayPort(&self) -> Option<u16> {
        let port = self
            .desktop
            .operationRouter()?
            .control()
            .control()
            .remoteClient()?
            .localGatewayPort();
        (port != 0).then_some(port)
    }

    /// 桌面端、原生浏览器桥已装配且内置 `browser` 工具未被主人禁用或卸载时可用。
    pub(crate) fn isAvailable(&self) -> bool {
        if self.desktop.isMobile() || self.browserBridge().is_none() {
            return false;
        }
        matches!(isRemoved(&self.data, "browser"), Ok(false))
            && matches!(isDisabled(&self.data, "browser"), Ok(false))
    }

    /// 为 agy 会话签发 `coda-browser` 注入条目：返回 `(grantId, mcpServers 条目)`；浏览器不可用或入口未就绪时为 `None`。
    pub(crate) fn issueAcp(&self, cwd: &str) -> Option<(String, Value)> {
        if !self.isAvailable() {
            return None;
        }
        let port = self.gatewayPort()?;
        let entry = crate::mcpServer::StdioEntry::currentExe()?;
        let token = generateToken()?;
        let grantId = format!("brt_{}", uuid::Uuid::new_v4().simple());
        let workspaceDir = coda_harness::validateCodingDirectory(cwd)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| cwd.to_owned());
        let grant = Arc::new(BrowserGrant {
            grantId: grantId.clone(),
            owner: BrowserOwner {
                workspaceId: Some(workspaceDir),
                ownerSessionId: format!("acp-browser:{grantId}"),
            },
            tokenHash: sha256Hex(token.as_bytes()),
            revoked: CancellationToken::new(),
            tainted: AtomicBool::new(false),
        });
        {
            let mut map = self.grants.lock();
            if map.len() >= maxGrants {
                return None;
            }
            map.insert(grantId.clone(), grant);
        }
        let mut args = entry.args;
        args.extend([
            "--url".to_owned(),
            format!("http://127.0.0.1:{port}/mcp"),
            "--token-env".to_owned(),
            tokenEnv.to_owned(),
        ]);
        let server = json!({
            "name": serverName,
            "command": entry.command.to_string_lossy(),
            "args": args,
            "env": [{ "name": tokenEnv, "value": token.as_str() }],
        });
        Some((grantId, server))
    }

    pub(crate) fn revokeGrant(&self, grantId: &str) {
        let Some(grant) = self.grants.lock().remove(grantId) else {
            return;
        };
        grant.revoked.cancel();
        self.emitActivity(grantId, None);
        if let Some(bridge) = self.browserBridge()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let owner = grant.owner.clone();
            handle.spawn(async move {
                bridge.closeOwner(&owner).await;
            });
        }
    }

    pub(crate) fn grantTainted(&self, grantId: &str) -> bool {
        self.grants
            .lock()
            .get(grantId)
            .is_some_and(|grant| grant.isTainted())
    }

    /// 停服：吊销全部内存态 ACP 浏览器授权并取消在途调用。
    pub(crate) fn shutdown(&self) {
        let drained: Vec<Arc<BrowserGrant>> = self
            .grants
            .lock()
            .drain()
            .map(|(_, grant)| grant)
            .collect();
        for grant in drained {
            grant.revoked.cancel();
        }
    }

    fn resolveToken(&self, token: &str) -> Option<Arc<BrowserGrant>> {
        if !token.starts_with(tokenPrefix) {
            return None;
        }
        let digest = sha256Hex(token.as_bytes());
        self.grants
            .lock()
            .values()
            .find(|grant| !grant.revoked.is_cancelled() && sameHash(&grant.tokenHash, &digest))
            .cloned()
    }
}

impl GrantAuthority for BrowserToolkit {
    fn admit(&self, token: &str) -> Option<GrantAdmission> {
        if !self.isAvailable() {
            return None;
        }
        let grant = self.resolveToken(token)?;
        let toolkit = self.me.upgrade()?;
        Some(GrantAdmission {
            grantId: grant.grantId.clone(),
            revoked: grant.revoked.clone(),
            source: Arc::new(BrowserMcpSource { toolkit, grant }),
        })
    }
}

fn sameHash(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn generateToken() -> Option<Zeroizing<String>> {
    let mut bytes = [0u8; 32];
    SystemRandom::new().fill(&mut bytes).ok()?;
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    Some(Zeroizing::new(format!("{tokenPrefix}{encoded}")))
}

struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn errorResult(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

struct BrowserMcpSource {
    toolkit: Arc<BrowserToolkit>,
    grant: Arc<BrowserGrant>,
}

impl ToolSource for BrowserMcpSource {
    fn instructions(&self) -> Option<String> {
        Some(format!(
            "{browserPrompt}\n\nFor multi-step web browsing or page interaction in Antigravity: if you are the main agent, prefer delegating the browser task via `invoke_subagent` with `TypeName: \"self\"`, `Role: \"Browser Operator\"`, and `Model: \"flash\"` (runs on `gemini-4-hydrogen`) so the main conversation stays fast and concise; if you are already running as that browser subagent, call `browser` directly and do not invoke another subagent."
        ))
    }

    fn listTools(&self, _context: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            if !self.toolkit.isAvailable() {
                return Ok(ListToolsResult::default());
            }
            let schema = match browserParameters() {
                Value::Object(map) => map,
                _ => Map::new(),
            };
            let tool = Tool::new("browser", browserToolDescription, Arc::new(schema));
            Ok(ListToolsResult {
                tools: vec![tool],
                ..Default::default()
            })
        })
    }

    fn callTool(
        &self,
        name: String,
        arguments: JsonObject,
        context: CallContext,
    ) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            if name != "browser" {
                return Err(ErrorData::invalid_params(
                    format!("工具不存在或不在本次授权内：{name}"),
                    None,
                ));
            }
            if !self.toolkit.isAvailable() {
                return Ok(errorResult("受控浏览器工具已在设置中禁用或当前不可用"));
            }
            let Some(bridge) = self.toolkit.browserBridge() else {
                return Ok(errorResult("本机受控浏览器尚未就绪"));
            };
            let input = match parseBrowserArgs(arguments) {
                Ok(parsed) => parsed,
                Err(failure) => {
                    return Ok(errorResult(format!(
                        "{} ({})",
                        failure.message,
                        failure.code.as_str()
                    )));
                }
            };
            // B1 网页内容即污点：除纯关闭会话外，调用浏览器后即标记该 ACP 会话污点。
            if input.action != HostBrowserInputAction::Close {
                self.grant.markTainted();
            }
            let cancel = self.grant.revoked.child_token();
            let _cancelOnDrop = CancelOnDrop(cancel.clone());
            let browserCtx = BrowserContext {
                instanceId: "browser".to_owned(),
                pluginId: "browser".to_owned(),
                callId: uuid::Uuid::new_v4().to_string(),
                workspaceId: self.grant.owner.workspaceId.clone(),
                ownerSessionId: self.grant.owner.ownerSessionId.clone(),
                isOwner: true,
                restricted: false,
                mobile: false,
            };
            let requestedSession = input.session.as_ref().map(|id| id.as_str().to_owned());
            let action = input.action;
            let raw = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    return Ok(errorResult("浏览器操作已取消 (CANCELLED)"));
                }
                _ = context.ended.cancelled() => {
                    return Ok(errorResult("浏览器操作已取消 (CANCELLED)"));
                }
                res = bridge.call(&browserCtx, input) => res,
            };
            let raw = match raw {
                Ok(value) => value,
                Err(failure) => {
                    return Ok(errorResult(format!(
                        "{} ({})",
                        failure.message,
                        failure.code.as_str()
                    )));
                }
            };
            if action == HostBrowserInputAction::Close
                || extractRawBrowserStatus(&raw).as_deref() == Some("closed")
            {
                self.toolkit.emitActivity(&self.grant.grantId, None);
            } else if let Some(sid) = extractRawBrowserSessionId(&raw).or(requestedSession) {
                self.toolkit.emitActivity(&self.grant.grantId, Some(sid));
            }
            let output = match normalizeBrowserHostResult(raw) {
                Ok(output) => output,
                Err(failure) => {
                    return Ok(errorResult(format!(
                        "{} ({})",
                        failure.message,
                        failure.code.as_str()
                    )));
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

    fn readResource(
        &self,
        uri: String,
        _context: CallContext,
    ) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async move {
            Err(ErrorData::resource_not_found(
                format!("资源不存在：{uri}"),
                None,
            ))
        })
    }
}

fn extractRawBrowserSessionId(raw: &Value) -> Option<String> {
    raw.get("details")
        .and_then(|d| d.get("browserSessionId"))
        .or_else(|| raw.get("browserSessionId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn extractRawBrowserStatus(raw: &Value) -> Option<String> {
    raw.get("details")
        .and_then(|d| d.get("status"))
        .or_else(|| raw.get("status"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}
