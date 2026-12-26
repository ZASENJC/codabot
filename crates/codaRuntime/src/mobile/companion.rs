//! iOS 主工作机。Swift 只选择设备与发起业务请求；绑定、签名、短期票据和合并均留在 Rust。
use super::MobileHost;
use crate::{
    continuity::{self, Files, Link},
    turn::TurnError,
};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_core::desktopAccount::DesktopAccountSnapshot;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::Instant,
};

#[derive(Default)]
pub(super) struct Companion {
    session: Mutex<Option<(DesktopAccountSnapshot, String, String)>>,
    pairing: tokio::sync::Mutex<()>,
    pub(super) syncing: tokio::sync::Mutex<()>,
    pub(super) cache: super::sessions::Cache,
    uploads: Mutex<Uploads>,
}

#[derive(Default)]
struct Uploads {
    running: bool,
    next: Option<Files>,
}
impl Companion {
    pub(super) fn clear(&self) {
        self.session.lock().take();
    }
}

fn changed() -> TurnError {
    TurnError::busy("主工作机或账号已变化，请重新连接")
}
fn unbound() -> TurnError {
    TurnError::forbidden("请先绑定这台电脑并在电脑上批准 Bot 接力")
}
fn reply(value: Value) -> Response {
    Json(json!({"code":200,"data":value})).into_response()
}

pub(super) struct Connection<'a> {
    host: &'a MobileHost,
    target: String,
    pub(super) account: DesktopAccountSnapshot,
    ticket: String,
    trips: AtomicU32,
    received: AtomicU64,
}

impl Connection<'_> {
    async fn check(&self) -> Result<(), TurnError> {
        self.checkAccount().await?;
        if self.host.remoteClient.statusPayload()["deviceId"] != self.target.as_str() {
            return Err(changed());
        }
        Ok(())
    }

    async fn checkAccount(&self) -> Result<(), TurnError> {
        let client = &self.host.remoteClient;
        if !self.host.lifecycle.acceptingWork() || client.isSwitching() {
            return Err(changed());
        }
        client
            .account
            .as_ref()
            .ok_or_else(unbound)?
            .assertAccountSnapshot(&self.account)
            .await
            .map_err(|_| changed())
    }

    pub(super) fn device(&self) -> &str {
        &self.target
    }

    pub(super) async fn send(&self, path: &str, mut value: Value) -> Result<Response, TurnError> {
        self.check().await?;
        let obj = value.as_object_mut().ok_or_else(changed)?;
        obj.insert("ticket".into(), json!(self.ticket));
        let bytes = serde_json::to_vec(&value).map_err(|_| changed())?;
        let req = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header("x-coda-workspace", "1")
            .header("x-coda-desktop", "1")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, bytes.len())
            .body(Body::from(bytes))
            .map_err(|_| changed())?;
        let client = &self.host.remoteClient;
        let signed = self.host.signer.prepare(client, &self.target, req).await?;
        self.check().await?;
        let response = client
            .requestForDevice(signed, "http://127.0.0.1", Some(&self.target))
            .await;
        self.check().await?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        if matches!(status.as_u16(), 401 | 403) {
            self.host.companion.clear();
        }
        let message = to_bytes(response.into_body(), 128 * 1024)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|e| e["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "主工作机暂时无法连接".into());
        Err(TurnError::new(status, message))
    }
}

#[async_trait::async_trait]
impl Link for Connection<'_> {
    async fn verify(&self) -> Result<(), TurnError> {
        self.check().await?;
        if self
            .host
            .companion
            .session
            .lock()
            .as_ref()
            .is_none_or(|(a, d, t)| a != &self.account || d != &self.target || t != &self.ticket)
        {
            return Err(changed());
        }
        Ok(())
    }
    async fn fetch(&self, request: Value) -> Result<Vec<u8>, TurnError> {
        let response = self.send("/api/bot/relay/sync", request).await?;
        if !response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("application/octet-stream"))
        {
            return Err(TurnError::bad("主工作机返回了无法识别的同步内容"));
        }
        let bytes = to_bytes(response.into_body(), 128 * 1024 * 1024)
            .await
            .map_err(|_| changed())?;
        self.trips.fetch_add(1, Ordering::Relaxed);
        self.received
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        Ok(bytes.to_vec())
    }
}

/// 会话一览所见的主工作机状态。
pub(super) enum Remote<'a> {
    /// 未登录或当前账号未绑定。
    Unbound,
    /// 已绑定，本次运行还没取得票据（刚启动或刚回到前台）。
    Waiting { peer: String },
    Ready {
        peer: String,
        connection: Connection<'a>,
    },
}

impl MobileHost {
    pub(super) async fn companionState(&self) -> Remote<'_> {
        let Some(authority) = self.remoteClient.account.as_ref() else {
            return Remote::Unbound;
        };
        let Some(account) = authority
            .currentAccount()
            .await
            .ok()
            .and_then(|a| a.snapshot)
        else {
            return Remote::Unbound;
        };
        let control = self.controlRoutes.control();
        let Ok(Some(device)) = continuity::Binding::open(control.dataDir(), &account)
            .and_then(|binding| binding.device())
        else {
            return Remote::Unbound;
        };
        let peer = continuity::home::peer(&account, &device);
        let ticket = self
            .companion
            .session
            .lock()
            .as_ref()
            .filter(|(a, d, _)| a == &account && d == &device)
            .map(|(_, _, t)| t.clone());
        match ticket {
            None => Remote::Waiting { peer },
            Some(ticket) => Remote::Ready {
                peer,
                connection: Connection {
                    host: self,
                    target: device,
                    account,
                    ticket,
                    trips: AtomicU32::new(0),
                    received: AtomicU64::new(0),
                },
            },
        }
    }

    /// 后台补传手机生成的文件。对话同步不等它，正在传时把新的一批排在后面。
    pub(super) fn uploadFiles(self: &Arc<Self>, files: Option<Files>) {
        let Some(files) = files else {
            return;
        };
        {
            let mut uploads = self.companion.uploads.lock();
            match &mut uploads.next {
                Some(next) => next.merge(files),
                next => *next = Some(files),
            }
            if std::mem::replace(&mut uploads.running, true) {
                return;
            }
        }
        let host = Arc::clone(self);
        let stop = self.shutdownToken.clone();
        tokio::spawn(async move {
            loop {
                let batch = {
                    let mut uploads = host.companion.uploads.lock();
                    let batch = uploads.next.take().filter(|_| !stop.is_cancelled());
                    uploads.running = batch.is_some();
                    batch
                };
                let Some(batch) = batch else {
                    return;
                };
                let Remote::Ready { connection, .. } = host.companionState().await else {
                    continue;
                };
                let result = tokio::select! {
                    () = stop.cancelled() => continue,
                    result = continuity::sendFiles(
                        host.controlRoutes.control().botHost(),
                        &connection.account,
                        connection.device(),
                        &connection,
                        batch,
                    ) => result,
                };
                if let Err(error) = result {
                    tracing::warn!(reason = %error.message, "手机生成的文件留待下次同步");
                }
            }
        });
    }

    pub(super) async fn companionRequest(
        self: &Arc<Self>,
        req: Request,
        target: &str,
    ) -> Result<Response, TurnError> {
        let (parts, body) = req.into_parts();
        if parts.method != Method::POST
            || parts.uri.query().is_some()
            || target.is_empty()
            || target.len() > 256
        {
            return Err(changed());
        }
        let path = parts.uri.path();
        let bytes = to_bytes(body, 2 * 1024 * 1024)
            .await
            .map_err(|_| TurnError::bad("请求过大"))?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| TurnError::bad("请求格式错误"))?;
        let account = self
            .remoteClient
            .account
            .as_ref()
            .ok_or_else(unbound)?
            .currentAccount()
            .await
            .ok()
            .and_then(|a| a.snapshot)
            .ok_or_else(|| TurnError::new(StatusCode::UNAUTHORIZED, "请先登录 Coda"))?;
        let control = self.controlRoutes.control();
        let binding = continuity::Binding::open(control.dataDir(), &account)?;
        let mut connection = Connection {
            host: self,
            target: target.to_owned(),
            account,
            ticket: String::new(),
            trips: AtomicU32::new(0),
            received: AtomicU64::new(0),
        };
        let _pairGuard = if path == "/api/bot/relay/pair" {
            Some(self.companion.pairing.lock().await)
        } else {
            None
        };
        // 仅原生手机可在离线时解除自己的既有绑定。不能在此路径切换目标、批准设备或请求电脑。
        let forget = path == "/api/bot/relay/pair" && value["forget"] == true;
        if forget {
            if value.as_object().is_none_or(|obj| obj.len() != 1) {
                return Err(TurnError::bad("解除绑定参数无效"));
            }
            connection.checkAccount().await?;
        } else {
            connection.check().await?;
        }
        let bound = binding.device()?.as_deref() == Some(target);
        if path == "/api/bot/relay/pair" {
            if forget {
                if !bound {
                    return Err(changed());
                }
                binding.forget()?;
                self.companion.clear();
                self.companion.cache.clear();
                continuity::home::forget(
                    control.dataDir(),
                    &continuity::home::peer(&connection.account, target),
                )?;
                super::sessions::forgetList(
                    control.dataDir(),
                    &continuity::home::peer(&connection.account, target),
                )?;
                return Ok(reply(json!({"status":"unbound"})));
            }
            if !bound && value["bind"] != true {
                return Ok(reply(json!({"status":"unbound"})));
            }
            let name = value["name"].as_str().unwrap_or("Coda iOS");
            let response = connection
                .send(path, json!({"name":name,"bind":value["bind"]==true}))
                .await?;
            let data = to_bytes(response.into_body(), 32768)
                .await
                .map_err(|_| changed())?;
            let mut result =
                serde_json::from_slice::<Value>(&data).map_err(|_| changed())?["data"].take();
            if result["status"] == "ready" {
                let ticket = result
                    .as_object_mut()
                    .and_then(|o| o.remove("ticket"))
                    .and_then(|t| t.as_str().map(str::to_owned))
                    .filter(|s| !s.is_empty())
                    .ok_or_else(unbound)?;
                connection.check().await?;
                if !bound {
                    binding.save(target)?;
                }
                *self.companion.session.lock() =
                    Some((connection.account, target.to_owned(), ticket));
            } else {
                self.companion.clear();
            }
            return Ok(reply(result));
        }
        if !bound {
            return Err(unbound());
        }
        connection.ticket = self
            .companion
            .session
            .lock()
            .as_ref()
            .filter(|(a, d, _)| a == &connection.account && d == target)
            .map(|(_, _, t)| t.clone())
            .ok_or_else(unbound)?;
        match path {
            "/api/bot/relay/sync" => {
                // 改执行端时的单会话同步也持有这把锁。后台同步稍等它结束，不报错打断签名通道。
                let _guard = tokio::time::timeout(
                    std::time::Duration::from_secs(40),
                    self.companion.syncing.lock(),
                )
                .await
                .map_err(|_| TurnError::busy("正在同步对话"))?;
                let started = Instant::now();
                let result = continuity::synchronize(
                    control.botHost(),
                    &connection.account,
                    target,
                    &connection,
                    None,
                )
                .await;
                // 一次同步内部的往返次数与下行字节，和接力请求耗时一起作为切换延迟的基线。
                tracing::info!(
                    target: "coda_runtime::relayTiming",
                    trips = connection.trips.load(Ordering::Relaxed),
                    bytes = connection.received.load(Ordering::Relaxed),
                    totalMs = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    ok = result.is_ok(),
                    "对话同步往返"
                );
                let (summary, files) = result?;
                self.uploadFiles(files);
                Ok(reply(summary))
            }
            // 打开会话取最新尾部时顺带存进缓存，下次点开先显示缓存再校验。
            "/api/bot/relay/snapshot"
                if value.get("tail").is_some() && value.get("before").is_none() =>
            {
                let file = value["sessionFile"].as_str().unwrap_or_default().to_owned();
                let response = connection.send(path, value).await?;
                let peer = continuity::home::peer(&connection.account, target);
                self.keepTail(&peer, &file, response).await
            }
            "/api/bot/relay/turn"
            | "/api/bot/relay/snapshot"
            | "/api/bot/relay/answer"
            | "/api/bot/relay/kernelCatalog"
            | "/api/bot/relay/list"
            | "/api/bot/relay/kernel"
            | "/api/bot/relay/events" => connection.send(path, value).await,
            _ => Err(unbound()),
        }
    }
}
