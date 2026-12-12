//! 单次 QQ 网关连接。订阅降级和重连等待由外层 gatewayLoop 处理。
use super::{
    QqMeta, QqOfficialBackground, QqTokenFailure, SessionOutcome, apiOriginFor, botStateTimeout,
    intentCandidates, intentGroupAndC2c,
};
use coda_core::credentials::{
    CredentialHandle, PluginFetchResult, PluginHttpMethod, SocketAuthExchange, Vault, VaultError,
};
use futures_util::{SinkExt, StreamExt};
use rustls_platform_verifier::BuilderVerifierExt;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::time::{Instant, Interval, MissedTickBehavior, interval_at, sleep, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

const wsSendTimeout: Duration = Duration::from_secs(15);
const wsReadyTimeout: Duration = Duration::from_secs(20);
const closeTimeout: Duration = Duration::from_secs(2);

impl QqOfficialBackground {
    pub(super) async fn runOneGatewaySession(
        self: &Arc<Self>,
        meta: &mut QqMeta,
        accountScope: Option<&str>,
        intentIndex: usize,
        cancel: &CancellationToken,
    ) -> SessionOutcome {
        let mut session = match GatewaySession::new(self, meta, accountScope, intentIndex).await {
            Ok(session) => session,
            Err(outcome) => return outcome,
        };
        let (url, tls) = match session.endpoint().await {
            Ok(endpoint) => endpoint,
            Err(outcome) => return outcome,
        };
        let mut ws = tokio::select! {
            _ = cancel.cancelled() => return SessionOutcome::Cancelled,
            conn = coda_host::connectTlsWss(&url, tls, 2 * 1024 * 1024) => match conn {
                Ok(ws) => ws,
                Err(err) => return SessionOutcome::unavailable(err.message),
            },
        };
        let mut nextBeat = heartbeat(None);
        let readySleep = sleep(wsReadyTimeout);
        tokio::pin!(readySleep);
        let mut identified = false;
        let mut awaitingAck = false;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = timeout(closeTimeout, ws.close(None)).await;
                    return SessionOutcome::Cancelled;
                }
                _ = &mut readySleep, if !session.ready => {
                    let _ = timeout(closeTimeout, ws.close(None)).await;
                    return session.timedOut("等待 QQ 网关就绪超时，正在重新连接");
                }
                _ = nextBeat.tick(), if identified => {
                    if awaitingAck {
                        let _ = timeout(closeTimeout, ws.close(None)).await;
                        return session.timedOut("QQ 网关长时间未响应心跳，正在重新连接");
                    }
                    let beat = json!({"op": 1, "d": session.meta.lastSeq});
                    let sent = timeout(wsSendTimeout, ws.send(Message::Text(beat.to_string().into()))).await;
                    if !matches!(sent, Ok(Ok(()))) {
                        return session.disconnected(Some("QQ 心跳发送失败，正在重新连接".into()));
                    }
                    awaitingAck = true;
                }
                incoming = ws.next() => {
                    let text = match incoming {
                        None => return session.disconnected(
                            (!session.ready).then(|| "QQ 网关连接已断开，正在重连".into())
                        ),
                        Some(Err(_)) => return session.disconnected(Some("读取 QQ 网关帧失败，正在重连".into())),
                        Some(Ok(Message::Close(frame))) => return session.closed(frame.map(|f|u16::from(f.code))),
                        Some(Ok(Message::Ping(data))) => {
                            let _ = timeout(wsSendTimeout, ws.send(Message::Pong(data))).await;
                            continue;
                        }
                        Some(Ok(Message::Text(text))) => text,
                        _ => continue,
                    };
                    let Ok(packet) = serde_json::from_str::<Value>(&text) else { continue };
                    if let Some(seq) = packet["s"].as_u64() {
                        session.meta.lastSeq = Some(seq);
                    }
                    match packet["op"].as_u64() {
                        Some(10) => {
                            nextBeat = heartbeat(packet["d"]["heartbeat_interval"].as_u64());
                            let auth = match session.authMessage().await {
                                Ok(message) => message,
                                Err(outcome) => return outcome,
                            };
                            if !matches!(timeout(wsSendTimeout, ws.send(auth)).await, Ok(Ok(()))) {
                                return session.authFailed("QQ 网关鉴权发送失败");
                            }
                            identified = true;
                            awaitingAck = false;
                            readySleep.as_mut().reset(Instant::now() + wsReadyTimeout);
                        }
                        Some(11) => awaitingAck = false,
                        Some(7) => {
                            let _ = timeout(closeTimeout, ws.close(None)).await;
                            return SessionOutcome::Reconnect {
                                hadReady: session.ready, immediate: true, clearSession: false,
                                tryNextIntent: false, lastError: None,
                            };
                        }
                        Some(9) => return session.invalidSession(),
                        Some(0) => match packet["t"].as_str() {
                            Some("READY") => {
                                awaitingAck = false;
                                session.markReady(Some(&packet["d"])).await;
                            }
                            Some("RESUMED") => {
                                awaitingAck = false;
                                session.markReady(None).await;
                            }
                            _ => session.dispatch(packet),
                        },
                        _ => {}
                    }
                }
            }
        }
    }
}

fn heartbeat(millis: Option<u64>) -> Interval {
    let period = Duration::from_millis(millis.unwrap_or(30_000).clamp(5_000, 120_000));
    let mut timer = interval_at(Instant::now() + period, period);
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    timer
}

fn isAllowedQqGatewayHost(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower.ends_with(".qq.com")
        && lower.len() > ".qq.com".len()
        && !lower.starts_with('.')
        && !lower.contains("..")
}

struct GatewaySession<'a> {
    bot: &'a Arc<QqOfficialBackground>,
    meta: &'a mut QqMeta,
    accountScope: Option<&'a str>,
    intentIndex: usize,
    apiOrigin: &'static str,
    vault: Vault,
    access: CredentialHandle,
    ready: bool,
    usedResume: bool,
}

impl<'a> GatewaySession<'a> {
    async fn new(
        bot: &'a Arc<QqOfficialBackground>,
        meta: &'a mut QqMeta,
        accountScope: Option<&'a str>,
        intentIndex: usize,
    ) -> Result<Self, SessionOutcome> {
        let apiOrigin = apiOriginFor(meta.sandbox);
        let vault = bot
            .openVault(accountScope)
            .map_err(|e| SessionOutcome::unavailable(e.message))?;
        let (access, _) = bot
            .ensureAccessToken(meta, accountScope, false, None)
            .await
            .map_err(SessionOutcome::tokenError)?;
        Ok(Self {
            bot,
            meta,
            accountScope,
            intentIndex,
            apiOrigin,
            vault,
            access,
            ready: false,
            usedResume: false,
        })
    }

    // 网关地址和就绪后的资料补取都只允许刷新一次，更新后的句柄留给同一连接。
    async fn get(&mut self, path: &str) -> Result<PluginFetchResult, SessionOutcome> {
        let url = format!("{}{path}", self.apiOrigin);
        let headers = HashMap::from([("accept".to_owned(), "application/json".to_owned())]);
        let mut refreshed = false;
        loop {
            let result = self
                .vault
                .fetchPlugin(
                    &self.access,
                    self.apiOrigin,
                    &url,
                    PluginHttpMethod::Get,
                    &headers,
                    None,
                    64 * 1024,
                )
                .await;
            let stale = match &result {
                Ok(resp) => resp.status == 401,
                Err(e) => matches!(e, VaultError::Missing),
            };
            if refreshed || !stale {
                return result.map_err(|e| {
                    SessionOutcome::unavailable(format!("获取 QQ 网关地址失败（{}）", e.code()))
                });
            }
            let previous = self.access.toWire();
            let (access, _) = self
                .bot
                .ensureAccessToken(self.meta, self.accountScope, true, Some(&previous))
                .await
                .map_err(SessionOutcome::tokenError)?;
            self.access = access;
            refreshed = true;
        }
    }

    async fn endpoint(&mut self) -> Result<(String, Arc<rustls::ClientConfig>), SessionOutcome> {
        let response = self.get("/gateway").await?;
        let status = response.status;
        if matches!(status, 401 | 403) {
            return Err(SessionOutcome::Fatal(format!(
                "获取 QQ 网关地址被拒（HTTP {status}），请检查机器人 AppID / AppSecret、沙箱设置或 IP 白名单"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(SessionOutcome::unavailable(format!(
                "获取 QQ 网关地址失败（HTTP {status}）"
            )));
        }
        let body = serde_json::from_slice::<Value>(&response.body)
            .map_err(|_| SessionOutcome::unavailable("QQ 网关响应无效"))?;
        let url = body["url"]
            .as_str()
            .filter(|s| s.starts_with("wss://"))
            .ok_or_else(|| SessionOutcome::unavailable("QQ 网关未返回有效 WSS 地址"))?;
        let parsed = url::Url::parse(url)
            .map_err(|_| SessionOutcome::unavailable("QQ 网关 WSS 地址格式无效"))?;
        if parsed.scheme() != "wss"
            || parsed
                .host_str()
                .is_none_or(|host| !isAllowedQqGatewayHost(host))
        {
            return Err(SessionOutcome::Fatal(
                "QQ 网关地址不在 *.qq.com 白名单内".into(),
            ));
        }
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .and_then(|b| b.with_platform_verifier())
        .map_err(|_| SessionOutcome::unavailable("无法初始化 WSS TLS"))?
        .with_no_client_auth();
        Ok((url.to_owned(), Arc::new(tls)))
    }

    async fn authMessage(&mut self) -> Result<Message, SessionOutcome> {
        let mut params = HashMap::new();
        let exchange =
            if let (Some(sid), Some(seq)) = (self.meta.sessionId.as_ref(), self.meta.lastSeq) {
                self.usedResume = true;
                params.insert("session_id".into(), json!(sid));
                params.insert("seq".into(), json!(seq));
                SocketAuthExchange::Resume
            } else {
                self.usedResume = false;
                let intents = intentCandidates
                    .get(self.intentIndex)
                    .copied()
                    .unwrap_or(intentGroupAndC2c);
                params.insert("intents".into(), json!(intents));
                params.insert("shard".into(), json!([0, 1]));
                SocketAuthExchange::Identify
            };
        let frame = self
            .vault
            .buildSocketAuthFrame(&self.access, self.apiOrigin, exchange, &params)
            .await
            .map_err(|err| self.authFailed(format!("QQ 网关鉴权帧构造失败（{}）", err.code())))?;
        let wire = frame.intoWireText();
        Ok(Message::Text((*wire).clone().into()))
    }

    async fn markReady(&mut self, ready: Option<&Value>) {
        self.ready = true;
        let mut changed = false;
        if let Some(id) = ready.and_then(|d| d["session_id"].as_str()) {
            self.meta.sessionId = Some(id.to_owned());
            changed = true;
        }
        let user = ready.map(|d| &d["user"]).unwrap_or(&Value::Null);
        changed |= updateProfile(self.meta, user);
        if self.meta.selfId.is_none() || self.meta.selfNickname.is_none() {
            changed |= self.ensureSelfProfile().await;
        }
        if changed {
            let _ = self.bot.saveMetaForScope(self.meta);
        }
        {
            let mut status = self.bot.status.lock();
            status.accountScope = self.accountScope.map(str::to_owned);
            status.connected = true;
            status.phase = "ready".into();
            // READY 显式报告的值优先于补查资料。RESUMED 没有资料，沿用元数据或原状态。
            let display = |key: &str, saved: &Option<String>, current: &mut Option<String>| {
                if let Some(value) = profileField(user, key).or(saved.as_deref()) {
                    *current = Some(value.to_owned());
                }
            };
            display("id", &self.meta.selfId, &mut status.selfId);
            display(
                "union_openid",
                &self.meta.selfUnionOpenid,
                &mut status.selfUnionOpenid,
            );
            display(
                "username",
                &self.meta.selfNickname,
                &mut status.selfNickname,
            );
            status.lastError = None;
        }
        self.bot
            .syncKvState(self.meta, true, "ready", self.accountScope)
            .await;
    }

    async fn ensureSelfProfile(&mut self) -> bool {
        let Ok(Ok(response)) = timeout(botStateTimeout, self.get("/users/@me")).await else {
            return false;
        };
        if !(200..300).contains(&response.status) {
            return false;
        }
        let Ok(user) = serde_json::from_slice::<Value>(&response.body) else {
            return false;
        };
        updateProfile(self.meta, &user)
    }

    fn dispatch(&self, mut packet: Value) {
        let bot = Arc::clone(self.bot);
        let event = packet["t"].as_str().unwrap_or_default().to_owned();
        let data = packet.get_mut("d").map(Value::take).unwrap_or_default();
        let scope = self.accountScope.map(str::to_owned);
        let owner = self.meta.ownerOpenid.clone();
        tokio::spawn(async move {
            bot.handleDispatchEvent(&event, &data, scope.as_deref(), &owner)
                .await;
        });
    }

    fn authFailed(&self, message: impl Into<String>) -> SessionOutcome {
        SessionOutcome::Reconnect {
            hadReady: false,
            immediate: false,
            clearSession: self.usedResume,
            tryNextIntent: false,
            lastError: Some(message.into()),
        }
    }

    fn timedOut(&self, message: &str) -> SessionOutcome {
        SessionOutcome::Reconnect {
            hadReady: self.ready,
            immediate: true,
            clearSession: !self.ready && self.usedResume,
            tryNextIntent: false,
            lastError: Some(message.into()),
        }
    }

    fn disconnected(&self, lastError: Option<String>) -> SessionOutcome {
        SessionOutcome::Reconnect {
            hadReady: self.ready,
            immediate: self.ready,
            clearSession: !self.ready && self.usedResume,
            tryNextIntent: false,
            lastError,
        }
    }

    fn invalidSession(&self) -> SessionOutcome {
        SessionOutcome::Reconnect {
            hadReady: self.ready,
            immediate: true,
            clearSession: true,
            tryNextIntent: !self.ready
                && !self.usedResume
                && self.intentIndex + 1 < intentCandidates.len(),
            lastError: (!self.ready)
                .then(|| "QQ 网关会话无效或权限不匹配，正在重新鉴权连接".into()),
        }
    }

    fn closed(&self, code: Option<u16>) -> SessionOutcome {
        match code {
            Some(4004) => SessionOutcome::Fatal(
                "QQ 官方网关鉴权失败（code=4004），请检查 AppID、AppSecret 与沙箱设置".into(),
            ),
            Some(4914) => {
                SessionOutcome::Fatal("该 QQ 机器人已下架（code=4914），无法连接正式环境".into())
            }
            Some(4915) => {
                SessionOutcome::Fatal("该 QQ 机器人已被封禁（code=4915），无法连接".into())
            }
            Some(code @ (4013 | 4014)) if !self.ready => SessionOutcome::Reconnect {
                hadReady: false,
                immediate: true,
                clearSession: true,
                tryNextIntent: true,
                lastError: Some(format!(
                    "QQ 官方网关拒绝当前事件权限（code={code}），请检查机器人权限配置"
                )),
            },
            Some(code @ (4009 | 4900..=4913)) => SessionOutcome::Reconnect {
                hadReady: self.ready,
                immediate: true,
                clearSession: true,
                tryNextIntent: false,
                lastError: (!self.ready)
                    .then(|| format!("QQ 网关会话已失效（code={code}），正在重新鉴权连接")),
            },
            _ => self.disconnected((!self.ready).then(|| match code {
                Some(c) => format!("QQ 网关主动关闭（code={c}），正在重连"),
                None => "QQ 网关主动关闭，正在重连".into(),
            })),
        }
    }
}

fn profileField<'a>(user: &'a Value, key: &str) -> Option<&'a str> {
    user[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn updateProfile(meta: &mut QqMeta, user: &Value) -> bool {
    let mut changed = false;
    for (key, field) in [
        ("id", &mut meta.selfId),
        ("union_openid", &mut meta.selfUnionOpenid),
        ("username", &mut meta.selfNickname),
    ] {
        if let Some(text) = profileField(user, key)
            && field.as_deref() != Some(text)
        {
            *field = Some(text.to_owned());
            changed = true;
        }
    }
    changed
}

impl SessionOutcome {
    fn unavailable(message: impl Into<String>) -> Self {
        Self::Reconnect {
            hadReady: false,
            immediate: false,
            clearSession: false,
            tryNextIntent: false,
            lastError: Some(message.into()),
        }
    }

    fn tokenError(error: QqTokenFailure) -> Self {
        if error.permanent {
            Self::Fatal(error.failure.message)
        } else {
            Self::unavailable(error.failure.message)
        }
    }
}
