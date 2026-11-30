//! 原生远端 A2A 团队调用客户端（接替 `agent/teams/remote.ts` 与 `bridge.team` `action="remote"`）。
//!
//! 安全不变量：
//! - 远端团队令牌仅在 Rust 进程内从 OS 钥匙串短时解封进 `Zeroizing<String>`，绝不进入 Bun 或日志；
//! - 强制公网 HTTPS（禁内嵌账号密码与 fragment）、DNS 钉 IP 禁私网/loopback SSRF、禁重定向；
//! - 若带有令牌，严格校验 Agent Card 声明接口与 cardUrl 同源；
//! - 断流只查询原任务状态不重发消息；取消时向远端确认取消，防止副作用重复执行。
#![allow(non_snake_case, non_upper_case_globals)]

use super::a2a::{fetchRemoteAgentCard, remoteMigrateLock, validatePublicHttpsUrl};
use crate::{
    delegation::remote::RemoteTask,
    routes::{
        SettingsStore,
        files::outbound::{self, DownloadError},
    },
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use coda_core::credentials::{CredentialHandle, Vault};
use reqwest::header::{self, HeaderValue};
use serde_json::{Map, Value, json};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use url::{Host, Url};
use uuid::Uuid;
use zeroize::Zeroizing;

const rpcTimeout: Duration = Duration::from_secs(120);
const recoveryTimeout: Duration = Duration::from_secs(15);
const sseIdleTimeout: Duration = Duration::from_secs(120);
const maxResponseBytes: usize = 4 * 1024 * 1024;
const maxSseLineBytes: usize = 4 * 1024 * 1024;
const maxSseEventBytes: usize = 4 * 1024 * 1024;
const maxResultChars: usize = 16_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransportKind {
    JsonRpc,
    Rest,
}

struct RemoteRecord {
    cardUrl: String,
    enabled: bool,
    tokenHandle: Option<String>,
    legacyToken: Option<Zeroizing<String>>,
}

fn readRemoteRecord(settings: &SettingsStore, name: &str) -> Result<Option<RemoteRecord>> {
    let map = settings.read().map_err(|e| anyhow!(e.message))?;
    let Some(obj) = map
        .get("remoteConnections")
        .and_then(Value::as_object)
        .and_then(|remotes| remotes.get(name))
        .and_then(Value::as_object)
    else {
        return Ok(None);
    };
    let cardUrl = obj
        .get("cardUrl")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let tokenHandle = obj
        .get("tokenHandle")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let legacyToken = obj
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_owned()));
    Ok(Some(RemoteRecord {
        cardUrl,
        enabled,
        tokenHandle,
        legacyToken,
    }))
}

fn loadOrMigrateRemoteSecret(
    settings: &SettingsStore,
    vaultProfile: &str,
    name: &str,
    cardOrigin: &str,
    record: &RemoteRecord,
) -> Result<Option<Zeroizing<String>>> {
    if let Some(ref wire) = record.tokenHandle {
        let handle =
            CredentialHandle::fromWire(wire).map_err(|_| anyhow!("远端团队凭证句柄无效"))?;
        let vault = Vault::a2a(vaultProfile, name).map_err(|_| anyhow!("系统安全存储不可用"))?;
        let secret = vault
            .loadA2aSecret(&handle, cardOrigin)
            .map_err(|_| anyhow!("无法从系统安全存储读取远端团队凭证"))?;
        return Ok(Some(secret));
    }
    if record.legacyToken.is_none() {
        return Ok(None);
    }
    let _migrateGuard = remoteMigrateLock.lock();
    let Some(fresh) = readRemoteRecord(settings, name)? else {
        return Ok(None);
    };
    if let Some(ref wire) = fresh.tokenHandle {
        let handle =
            CredentialHandle::fromWire(wire).map_err(|_| anyhow!("远端团队凭证句柄无效"))?;
        let vault = Vault::a2a(vaultProfile, name).map_err(|_| anyhow!("系统安全存储不可用"))?;
        let secret = vault
            .loadA2aSecret(&handle, cardOrigin)
            .map_err(|_| anyhow!("无法从系统安全存储读取远端团队凭证"))?;
        return Ok(Some(secret));
    }
    let Some(ref legacy) = fresh.legacyToken else {
        return Ok(None);
    };
    let vault = Vault::a2a(vaultProfile, name).map_err(|_| anyhow!("系统安全存储不可用"))?;
    let handle = vault
        .bindA2aSecret(cardOrigin, legacy.as_str())
        .map_err(|_| anyhow!("无法将远端团队凭证迁入系统安全存储"))?;
    let wire = handle.toWire();
    let mut written = false;
    let updateRes = settings.update(|map| {
        if let Some(obj) = map
            .get_mut("remoteConnections")
            .and_then(Value::as_object_mut)
            .and_then(|remotes| remotes.get_mut(name))
            .and_then(Value::as_object_mut)
            && obj
                .get("tokenHandle")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        {
            obj.remove("token");
            obj.insert("tokenHandle".into(), Value::String(wire.clone()));
            obj.insert("hasToken".into(), Value::Bool(true));
            written = true;
        }
        Ok(())
    });
    if let Err(err) = updateRes {
        let _ = vault.removeA2aSecret(&handle);
        bail!("保存迁移后的远端团队凭证失败：{}", err.message);
    }
    if !written {
        let _ = vault.removeA2aSecret(&handle);
        if let Some(latest) = readRemoteRecord(settings, name)?
            && let Some(ref latestWire) = latest.tokenHandle
        {
            let latestHandle = CredentialHandle::fromWire(latestWire)
                .map_err(|_| anyhow!("远端团队凭证句柄无效"))?;
            let secret = vault
                .loadA2aSecret(&latestHandle, cardOrigin)
                .map_err(|_| anyhow!("无法从系统安全存储读取远端团队凭证"))?;
            return Ok(Some(secret));
        }
    }
    Ok(Some(legacy.clone()))
}

fn pickInterface(card: &Value, cardOrigin: &str, hasToken: bool) -> Result<(Url, TransportKind)> {
    let mut chosen: Option<(String, TransportKind)> = None;
    if let Some(arr) = card.get("supportedInterfaces").and_then(Value::as_array) {
        for item in arr {
            let Some(url) = item.get("url").and_then(Value::as_str) else {
                continue;
            };
            let binding = item
                .get("protocolBinding")
                .and_then(Value::as_str)
                .unwrap_or("JSONRPC");
            if binding.eq_ignore_ascii_case("JSONRPC") {
                chosen = Some((url.to_owned(), TransportKind::JsonRpc));
                break;
            }
            if chosen.is_none() && binding.eq_ignore_ascii_case("HTTP+JSON") {
                chosen = Some((url.to_owned(), TransportKind::Rest));
            }
        }
    }
    if chosen.is_none()
        && let Some(url) = card.get("url").and_then(Value::as_str)
    {
        chosen = Some((url.to_owned(), TransportKind::JsonRpc));
    }
    let Some((rawUrl, kind)) = chosen else {
        bail!("远端 Agent Card 缺少受支持的接口（JSONRPC / HTTP+JSON）");
    };
    let parsed = validatePublicHttpsUrl(
        &rawUrl,
        "Agent Card 中的接口地址必须是无内嵌凭据的公网 HTTPS 地址",
    )
    .map_err(|f| anyhow!(f.turnError().message.clone()))?;
    if hasToken && parsed.origin().ascii_serialization() != cardOrigin {
        bail!("不能将 A2A 密钥转发给 Agent Card 中的其他来源");
    }
    Ok((parsed, kind))
}

async fn buildPinnedClient(url: &Url) -> Result<reqwest::Client> {
    let pinned = match url.host() {
        Some(Host::Domain(domain)) => {
            let port = url.port_or_known_default().unwrap_or(443);
            let addrs = outbound::addresses(domain, port)
                .await
                .map_err(|err| match err {
                    DownloadError::Rejected(f) => anyhow!(f.turnError().message.clone()),
                    DownloadError::Network => anyhow!("无法解析远端团队域名"),
                })?;
            Some((domain.to_owned(), addrs))
        }
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => None,
        None => bail!("远端团队接口地址无效"),
    };
    outbound::client(
        pinned
            .as_ref()
            .map(|(host, list)| (host.as_str(), list.as_slice())),
    )
    .map_err(|_| anyhow!("无法初始化出站 HTTPS 客户端"))
}

fn limitText(text: &str, truncated: &mut bool) -> String {
    if text.chars().nth(maxResultChars).is_some() {
        *truncated = true;
        text.chars().take(maxResultChars).collect()
    } else {
        text.to_owned()
    }
}

fn partsText(parts: Option<&Value>, truncated: &mut bool) -> String {
    let Some(arr) = parts.and_then(Value::as_array) else {
        return String::new();
    };
    let mut lines = Vec::new();
    for part in arr {
        let Some(obj) = part.as_object() else {
            continue;
        };
        let filename = obj
            .get("filename")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if let Some(t) = obj.get("text").and_then(Value::as_str) {
            if !t.is_empty() {
                lines.push(t.to_owned());
            }
        } else if let Some(d) = obj.get("data") {
            if let Ok(s) = serde_json::to_string(d) {
                lines.push(s);
            }
        } else if let Some(u) = obj.get("url").and_then(Value::as_str) {
            let label = filename.map(|f| format!(" {f}")).unwrap_or_default();
            lines.push(format!("远端文件{label}：{u}"));
        } else if let Some(raw) = obj.get("raw").and_then(Value::as_str) {
            let label = filename.map(|f| format!(" {f}")).unwrap_or_default();
            let byteLen = raw.len() * 3 / 4;
            lines.push(format!(
                "远端附件{label}（{byteLen} 字节，未保存到工作区）"
            ));
        } else if let Some(fileObj) = obj.get("file").and_then(Value::as_object) {
            let fname = fileObj
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or(filename);
            let label = fname.map(|f| format!(" {f}")).unwrap_or_default();
            if let Some(uri) = fileObj.get("uri").and_then(Value::as_str) {
                lines.push(format!("远端文件{label}：{uri}"));
            } else if let Some(b64) = fileObj.get("bytes").and_then(Value::as_str) {
                let byteLen = b64.len() * 3 / 4;
                lines.push(format!(
                    "远端附件{label}（{byteLen} 字节，未保存到工作区）"
                ));
            }
        }
    }
    limitText(&lines.join("\n"), truncated)
}

fn normalizeState(raw: Option<&str>) -> Option<&'static str> {
    match raw? {
        "TASK_STATE_SUBMITTED" | "submitted" => Some("submitted"),
        "TASK_STATE_WORKING" | "working" => Some("working"),
        "TASK_STATE_COMPLETED" | "completed" => Some("completed"),
        "TASK_STATE_CANCELED" | "canceled" => Some("canceled"),
        "TASK_STATE_INPUT_REQUIRED" | "input-required" => Some("input-required"),
        "TASK_STATE_AUTH_REQUIRED" | "auth-required" => Some("auth-required"),
        "TASK_STATE_FAILED" | "failed" => Some("failed"),
        "TASK_STATE_REJECTED" | "rejected" => Some("rejected"),
        _ => None,
    }
}

struct RemoteAccumulator {
    remote: RemoteTask,
    state: Option<&'static str>,
    text: String,
    directReply: bool,
    truncated: bool,
}

impl RemoteAccumulator {
    fn new(taskId: Option<String>, contextId: Option<String>) -> Self {
        Self {
            remote: RemoteTask::new(taskId, contextId),
            state: None,
            text: String::new(),
            directReply: false,
            truncated: false,
        }
    }

    fn applyStatus(&mut self, statusObj: Option<&Value>) {
        let Some(obj) = statusObj.and_then(Value::as_object) else {
            return;
        };
        self.state = normalizeState(obj.get("state").and_then(Value::as_str));
        let update = partsText(obj.get("message").and_then(|m| m.get("parts")), &mut self.truncated);
        if !update.is_empty() {
            self.text = update;
        }
    }

    fn applyArtifact(&mut self, artifactVal: &Value, append: bool) {
        let Some(obj) = artifactVal.as_object() else {
            return;
        };
        let id = obj
            .get("artifactId")
            .and_then(Value::as_str)
            .unwrap_or("artifact");
        let body = partsText(obj.get("parts"), &mut self.truncated);
        self.remote.artifact(id, &body, append);
    }

    fn applyTask(&mut self, taskVal: &Value) -> Result<()> {
        let taskId = taskVal.get("id").and_then(Value::as_str);
        let contextId = taskVal.get("contextId").and_then(Value::as_str);
        self.remote.identify(taskId, contextId)?;
        self.remote.snapshot();
        if let Some(arts) = taskVal.get("artifacts").and_then(Value::as_array) {
            for art in arts {
                self.applyArtifact(art, false);
            }
        }
        self.text.clear();
        if let Some(history) = taskVal.get("history").and_then(Value::as_array)
            && let Some(reply) = history.iter().rev().find(|item| {
                matches!(
                    item.get("role").and_then(Value::as_str),
                    Some("ROLE_AGENT" | "agent")
                )
            })
        {
            self.text = partsText(reply.get("parts"), &mut self.truncated);
        }
        self.applyStatus(taskVal.get("status"));
        Ok(())
    }

    fn applyMessage(&mut self, msgVal: &Value) -> Result<()> {
        let taskId = msgVal.get("taskId").and_then(Value::as_str);
        let contextId = msgVal.get("contextId").and_then(Value::as_str);
        self.remote.identify(taskId, contextId)?;
        self.text = partsText(msgVal.get("parts"), &mut self.truncated);
        self.directReply = true;
        Ok(())
    }

    fn applyEvent(&mut self, payload: &Value) -> Result<()> {
        if let Some(task) = payload.get("task") {
            return self.applyTask(task);
        }
        if let Some(msg) = payload.get("message") {
            return self.applyMessage(msg);
        }
        if let Some(su) = payload.get("statusUpdate") {
            self.remote.identify(
                su.get("taskId").and_then(Value::as_str),
                su.get("contextId").and_then(Value::as_str),
            )?;
            self.applyStatus(su.get("status"));
            return Ok(());
        }
        if let Some(au) = payload.get("artifactUpdate") {
            self.remote.identify(
                au.get("taskId").and_then(Value::as_str),
                au.get("contextId").and_then(Value::as_str),
            )?;
            let append = au.get("append").and_then(Value::as_bool).unwrap_or(false);
            if let Some(art) = au.get("artifact") {
                self.applyArtifact(art, append);
            }
            return Ok(());
        }
        // 兼容直接返回 Task / Message / status-update / artifact-update 的实现。
        match payload.get("kind").and_then(Value::as_str) {
            Some("task") => self.applyTask(payload),
            Some("message") => self.applyMessage(payload),
            Some("status-update") => {
                self.remote.identify(
                    payload.get("taskId").and_then(Value::as_str),
                    payload.get("contextId").and_then(Value::as_str),
                )?;
                self.applyStatus(payload.get("status"));
                Ok(())
            }
            Some("artifact-update") => {
                self.remote.identify(
                    payload.get("taskId").and_then(Value::as_str),
                    payload.get("contextId").and_then(Value::as_str),
                )?;
                let append = payload
                    .get("append")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(art) = payload.get("artifact") {
                    self.applyArtifact(art, append);
                }
                Ok(())
            }
            _ => {
                if payload.get("id").and_then(Value::as_str).is_some()
                    && payload.get("status").is_some()
                {
                    self.applyTask(payload)
                } else if payload.get("parts").is_some() {
                    self.applyMessage(payload)
                } else {
                    Ok(())
                }
            }
        }
    }

    fn finish(&self, name: &str) -> Option<Value> {
        let state = match self.state {
            Some(s @ ("completed" | "canceled" | "input-required" | "auth-required" | "failed" | "rejected")) => s,
            None if self.directReply => "completed",
            _ => return None,
        };
        let mut out = self.remote.result(name, state, &self.text).ok()?;
        let emptyResult = out["result"].as_str().unwrap_or_default().is_empty();
        if emptyResult {
            let fallback = match state {
                "completed" => "远端任务已完成，未返回文本产物",
                "canceled" => "远端任务已确认取消",
                "auth-required" => "远端任务需要额外认证，请由用户处理后继续",
                "input-required" => "远端任务需要补充信息",
                _ => "远端任务失败或被拒绝",
            };
            out["result"] = Value::String(fallback.to_owned());
        }
        if self.truncated && out["status"] == "completed" {
            out["status"] = Value::String("limited".to_owned());
            if let Some(cur) = out["result"].as_str()
                && !cur.contains("已截断")
            {
                out["result"] = Value::String(format!(
                    "{cur}\n[远端结果过长，已截断；可使用 taskId 查询完整产物]"
                ));
            }
        }
        Some(out)
    }
}

fn encodePathSegment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

fn attachAuth(
    mut req: reqwest::RequestBuilder,
    token: Option<&str>,
) -> Result<reqwest::RequestBuilder> {
    req = req.header("A2A-Version", "1.0");
    if let Some(secret) = token.filter(|s| !s.is_empty()) {
        let val = HeaderValue::from_str(&format!("Bearer {secret}"))
            .map_err(|_| anyhow!("远端团队访问令牌格式无效"))?;
        req = req.header(header::AUTHORIZATION, val);
    }
    Ok(req)
}

async fn readBoundedBody(
    mut resp: reqwest::Response,
    timeoutDur: Duration,
    cancel: Option<&CancellationToken>,
) -> Result<Vec<u8>> {
    if resp.status().is_redirection() {
        bail!("远端团队请求不允许重定向");
    }
    if !resp.status().is_success() {
        bail!("远端团队返回 HTTP {}", resp.status().as_u16());
    }
    if resp
        .content_length()
        .is_some_and(|len| len > maxResponseBytes as u64)
    {
        bail!("远端团队响应超过 4 MB 上限");
    }
    tokio::time::timeout(timeoutDur, async {
        let mut out = Vec::new();
        loop {
            let chunk = if let Some(tok) = cancel {
                tokio::select! {
                    biased;
                    _ = tok.cancelled() => bail!("任务已取消"),
                    c = resp.chunk() => c.map_err(|_| anyhow!("读取远端团队响应失败"))?,
                }
            } else {
                resp.chunk()
                    .await
                    .map_err(|_| anyhow!("读取远端团队响应失败"))?
            };
            let Some(chunk) = chunk else {
                break;
            };
            if out.len() + chunk.len() > maxResponseBytes {
                bail!("远端团队响应超过 4 MB 上限");
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    })
    .await
    .map_err(|_| anyhow!("读取远端团队响应超时"))?
}

fn unwrapRpcResult(jsonVal: Value) -> Result<Value> {
    if let Some(errObj) = jsonVal.get("error") {
        let msg = errObj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("远端 JSON-RPC 调用失败");
        bail!("{msg}");
    }
    jsonVal
        .get("result")
        .cloned()
        .ok_or_else(|| anyhow!("远端 JSON-RPC 响应缺少 result"))
}

#[allow(clippy::too_many_arguments)]
async fn sendJsonCall(
    client: &reqwest::Client,
    endpoint: &Url,
    kind: TransportKind,
    token: Option<&str>,
    method: &str,
    restMethod: reqwest::Method,
    restSuffix: &str,
    params: Value,
    timeoutDur: Duration,
    cancel: Option<&CancellationToken>,
) -> Result<Value> {
    let builder = match kind {
        TransportKind::JsonRpc => {
            let rpc = json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
                "id": 1,
            });
            let body = serde_json::to_vec(&rpc).context("序列化 JSON-RPC 请求失败")?;
            attachAuth(
                client
                    .post(endpoint.as_str())
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ACCEPT, "application/json")
                    .body(body),
                token,
            )?
        }
        TransportKind::Rest => {
            let base = endpoint.as_str().trim_end_matches('/');
            let fullUrl = format!("{base}{restSuffix}");
            let mut b = client
                .request(restMethod.clone(), fullUrl)
                .header(header::ACCEPT, "application/json");
            if restMethod != reqwest::Method::GET {
                let body = serde_json::to_vec(&params).context("序列化 REST 请求失败")?;
                b = b
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(body);
            }
            attachAuth(b, token)?
        }
    };

    let resp = if let Some(tok) = cancel {
        tokio::select! {
            biased;
            _ = tok.cancelled() => bail!("任务已取消"),
            r = tokio::time::timeout(timeoutDur, builder.send()) => {
                r.map_err(|_| anyhow!("远端团队调用超时"))?
                    .map_err(|_| anyhow!("连接远端团队失败"))?
            }
        }
    } else {
        tokio::time::timeout(timeoutDur, builder.send())
            .await
            .map_err(|_| anyhow!("远端团队调用超时"))?
            .map_err(|_| anyhow!("连接远端团队失败"))?
    };

    let bytes = readBoundedBody(resp, timeoutDur, cancel).await?;
    let parsed: Value =
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("远端团队响应不是有效 JSON"))?;
    match kind {
        TransportKind::JsonRpc => unwrapRpcResult(parsed),
        TransportKind::Rest => Ok(parsed),
    }
}

async fn sendStreamCall(
    client: &reqwest::Client,
    endpoint: &Url,
    kind: TransportKind,
    token: Option<&str>,
    params: Value,
    acc: &mut RemoteAccumulator,
    cancel: &CancellationToken,
) -> Result<()> {
    let builder = match kind {
        TransportKind::JsonRpc => {
            let rpc = json!({
                "jsonrpc": "2.0",
                "method": "SendStreamingMessage",
                "params": params,
                "id": 1,
            });
            let body = serde_json::to_vec(&rpc).context("序列化 JSON-RPC 流式请求失败")?;
            attachAuth(
                client
                    .post(endpoint.as_str())
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ACCEPT, "text/event-stream")
                    .body(body),
                token,
            )?
        }
        TransportKind::Rest => {
            let base = endpoint.as_str().trim_end_matches('/');
            let body = serde_json::to_vec(&params).context("序列化 REST 流式请求失败")?;
            attachAuth(
                client
                    .post(format!("{base}/message:stream"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ACCEPT, "text/event-stream")
                    .body(body),
                token,
            )?
        }
    };

    let mut resp = tokio::select! {
        biased;
        _ = cancel.cancelled() => bail!("任务已取消"),
        r = tokio::time::timeout(rpcTimeout, builder.send()) => {
            r.map_err(|_| anyhow!("远端团队流式调用超时"))?
                .map_err(|_| anyhow!("连接远端团队失败"))?
        }
    };

    if resp.status().is_redirection() {
        bail!("远端团队请求不允许重定向");
    }
    if !resp.status().is_success() {
        bail!("远端团队返回 HTTP {}", resp.status().as_u16());
    }

    let isSse = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));
    if !isSse {
        let bytes = readBoundedBody(resp, rpcTimeout, Some(cancel)).await?;
        let parsed: Value =
            serde_json::from_slice(&bytes).map_err(|_| anyhow!("远端团队响应不是有效 JSON"))?;
        let payload = match kind {
            TransportKind::JsonRpc => unwrapRpcResult(parsed)?,
            TransportKind::Rest => parsed,
        };
        acc.applyEvent(&payload)?;
        return Ok(());
    }

    let mut pending = Vec::<u8>::new();
    let mut dataLines = Vec::<String>::new();
    let mut eventBytes: usize = 0;

    let flushEvent = |lines: &mut Vec<String>,
                      bytesCounter: &mut usize,
                      acc: &mut RemoteAccumulator|
     -> Result<()> {
        if lines.is_empty() {
            *bytesCounter = 0;
            return Ok(());
        }
        let joined = lines.join("\n");
        lines.clear();
        *bytesCounter = 0;
        let trimmed = joined.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let parsed: Value = serde_json::from_str(trimmed)
            .map_err(|_| anyhow!("远端 SSE 事件不是有效 JSON"))?;
        let payload = match kind {
            TransportKind::JsonRpc => unwrapRpcResult(parsed)?,
            TransportKind::Rest => parsed,
        };
        acc.applyEvent(&payload)
    };

    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => bail!("任务已取消"),
            next = tokio::time::timeout(sseIdleTimeout, resp.chunk()) => {
                next.map_err(|_| anyhow!("远端流式响应空闲超时"))?
                    .map_err(|_| anyhow!("远端流式连接中断"))?
            }
        };
        let Some(chunk) = chunk else {
            break;
        };
        if pending.len() + chunk.len() > maxSseLineBytes {
            bail!("远端 SSE 单行体积超过 4 MB 上限");
        }
        pending.extend_from_slice(&chunk);
        while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
            let mut lineBytes = pending.drain(..=pos).collect::<Vec<u8>>();
            while matches!(lineBytes.last(), Some(b'\n' | b'\r')) {
                lineBytes.pop();
            }
            let line = String::from_utf8(lineBytes)
                .map_err(|_| anyhow!("远端 SSE 包含无效 UTF-8"))?;
            if line.is_empty() {
                flushEvent(&mut dataLines, &mut eventBytes, acc)?;
            } else if let Some(rest) = line.strip_prefix("data:") {
                let data = rest.trim_start();
                eventBytes = eventBytes.saturating_add(data.len().saturating_add(1));
                if eventBytes > maxSseEventBytes {
                    bail!("远端 SSE 单事件体积超过 4 MB 上限");
                }
                dataLines.push(data.to_owned());
            }
        }
    }
    if !pending.is_empty() {
        let line = String::from_utf8(std::mem::take(&mut pending))
            .map_err(|_| anyhow!("远端 SSE 包含无效 UTF-8"))?;
        if let Some(rest) = line.strip_prefix("data:") {
            let data = rest.trim_start();
            eventBytes = eventBytes.saturating_add(data.len().saturating_add(1));
            if eventBytes > maxSseEventBytes {
                bail!("远端 SSE 单事件体积超过 4 MB 上限");
            }
            dataLines.push(data.to_owned());
        }
    }
    flushEvent(&mut dataLines, &mut eventBytes, acc)?;
    Ok(())
}

/// 执行一次原生远端 A2A 团队调用；返回与 `delegation/tools.rs` 契约一致的结果对象。
pub(crate) async fn runRemoteTeam(
    settings: &std::sync::Arc<SettingsStore>,
    vaultProfile: &str,
    name: &str,
    task: &str,
    initialTaskId: Option<&str>,
    initialContextId: Option<&str>,
    cancel: CancellationToken,
) -> Result<Value> {
    let mut acc = RemoteAccumulator::new(
        initialTaskId.map(str::to_owned),
        initialContextId.map(str::to_owned),
    );
    let mut sent = false;
    let mut endpointClient: Option<(reqwest::Client, Url, TransportKind)> = None;
    let mut secretHolder: Option<Zeroizing<String>> = None;

    let runOutcome: Result<Value> = async {
        ensure!(!cancel.is_cancelled(), "任务已取消");

        let settingsClone = settings.clone();
        let teamName = name.to_owned();
        let profile = vaultProfile.to_owned();
        let (cardUrl, secret) = tokio::task::spawn_blocking(move || -> Result<(Url, Option<Zeroizing<String>>)> {
            let Some(record) = readRemoteRecord(&settingsClone, &teamName)? else {
                bail!("远端团队 {teamName} 不存在");
            };
            if !record.enabled {
                bail!("远端团队 {teamName} 已禁用");
            }
            let cardUrl = validatePublicHttpsUrl(
                &record.cardUrl,
                "Agent Card 地址必须是无内嵌凭据、无锚点的公网 HTTPS 地址",
            )
            .map_err(|f| anyhow!(f.turnError().message.clone()))?;
            let cardOrigin = cardUrl.origin().ascii_serialization();
            let secret = loadOrMigrateRemoteSecret(
                &settingsClone,
                &profile,
                &teamName,
                &cardOrigin,
                &record,
            )?;
            Ok((cardUrl, secret))
        })
        .await
        .context("读取远端团队配置失败")??;

        let cardOrigin = cardUrl.origin().ascii_serialization();
        let card = tokio::select! {
            biased;
            _ = cancel.cancelled() => bail!("任务已取消"),
            r = fetchRemoteAgentCard(&cardUrl, secret.as_deref().map(String::as_str)) => {
                r.map_err(|f| anyhow!(f.turnError().message.clone()))?
            }
        };
        ensure!(!cancel.is_cancelled(), "任务已取消");

        // 发送前复核远端团队仍处于启用状态。
        let settingsRecheck = settings.clone();
        let teamRecheck = name.to_owned();
        let stillEnabled = tokio::task::spawn_blocking(move || {
            readRemoteRecord(&settingsRecheck, &teamRecheck).map(|r| r.is_some_and(|v| v.enabled))
        })
        .await
        .context("复核远端团队状态失败")??;
        ensure!(stillEnabled, "远端团队 {name} 已禁用");

        let (endpoint, kind) = pickInterface(&card, &cardOrigin, secret.is_some())?;
        let client = buildPinnedClient(&endpoint).await?;
        secretHolder = secret;
        endpointClient = Some((client, endpoint, kind));
        let (client, endpoint, kind) = endpointClient.as_ref().expect("set above");

        let mut msgObj = Map::new();
        msgObj.insert("messageId".into(), Value::String(Uuid::new_v4().to_string()));
        msgObj.insert("role".into(), Value::String("ROLE_USER".into()));
        msgObj.insert("parts".into(), json!([{ "text": task }]));
        if let Some(ref tid) = acc.remote.taskId {
            msgObj.insert("taskId".into(), Value::String(tid.clone()));
        }
        if let Some(ref cid) = acc.remote.contextId {
            msgObj.insert("contextId".into(), Value::String(cid.clone()));
        }
        let params = json!({ "message": Value::Object(msgObj) });
        let streaming = card
            .pointer("/capabilities/streaming")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        sent = true;
        if streaming {
            sendStreamCall(
                client,
                endpoint,
                *kind,
                secretHolder.as_deref().map(String::as_str),
                params,
                &mut acc,
                &cancel,
            )
            .await?;
        } else {
            let reply = sendJsonCall(
                client,
                endpoint,
                *kind,
                secretHolder.as_deref().map(String::as_str),
                "SendMessage",
                reqwest::Method::POST,
                "/message:send",
                params,
                rpcTimeout,
                Some(&cancel),
            )
            .await?;
            acc.applyEvent(&reply)?;
        }

        ensure!(!cancel.is_cancelled(), "任务已取消");
        acc.finish(name)
            .ok_or_else(|| anyhow!("远端响应结束，但没有返回完成、失败或等待输入状态"))
    }
    .await;

    match runOutcome {
        Ok(value) => Ok(value),
        Err(err) => {
            let description = if cancel.is_cancelled() {
                "任务已取消".to_owned()
            } else {
                err.to_string()
            };
            let mut status = "error";
            let mut resultText = description.clone();

            if let (Some((client, endpoint, kind)), Some(tid)) =
                (endpointClient.as_ref(), acc.remote.taskId.clone())
                && (sent || initialTaskId.is_some())
            {
                let tokenRef = secretHolder.as_deref().map(String::as_str);
                if cancel.is_cancelled() {
                    let cancelRes = sendJsonCall(
                        client,
                        endpoint,
                        *kind,
                        tokenRef,
                        "CancelTask",
                        reqwest::Method::POST,
                        &format!("/tasks/{}:cancel", encodePathSegment(&tid)),
                        json!({ "id": tid }),
                        recoveryTimeout,
                        None,
                    )
                    .await;
                    match cancelRes.and_then(|v| acc.applyTask(&v)) {
                        Ok(()) if acc.state == Some("canceled") => {
                            status = "cancelled";
                            resultText = format!("{description}；远端已确认取消");
                        }
                        Ok(()) => {
                            resultText = format!("{description}；无法确认远端已取消：远端没有确认取消");
                        }
                        Err(checkErr) => {
                            resultText = format!("{description}；无法确认远端已取消：{checkErr}");
                        }
                    }
                } else {
                    // 断流只核对任务，不重发消息，避免重复执行有副作用的工作。
                    let getRes = sendJsonCall(
                        client,
                        endpoint,
                        *kind,
                        tokenRef,
                        "GetTask",
                        reqwest::Method::GET,
                        &format!("/tasks/{}", encodePathSegment(&tid)),
                        json!({ "id": tid }),
                        recoveryTimeout,
                        None,
                    )
                    .await;
                    match getRes.and_then(|v| acc.applyTask(&v)) {
                        Ok(()) => {
                            if let Some(finished) = acc.finish(name) {
                                return Ok(finished);
                            }
                            resultText = format!("{description}；远端任务仍未结束，未自动重试或取消");
                        }
                        Err(checkErr) => {
                            resultText = format!("{description}；无法确认远端任务状态：{checkErr}");
                        }
                    }
                }
            } else if cancel.is_cancelled() && !sent {
                if acc.remote.taskId.is_some() {
                    resultText.push_str("；本次请求尚未提交，原远端任务未执行取消");
                } else {
                    status = "cancelled";
                }
            } else if sent {
                resultText.push_str("；尚未获得任务标识，远端状态未知，未自动重试");
            }

            let mut out = json!({
                "name": name,
                "status": status,
                "result": resultText,
            });
            if let Some(ref tid) = acc.remote.taskId {
                out["taskId"] = Value::String(tid.clone());
            }
            if let Some(ref cid) = acc.remote.contextId {
                out["contextId"] = Value::String(cid.clone());
            }
            Ok(out)
        }
    }
}
