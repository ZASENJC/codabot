//! UIKit 直接调用进程内业务入口。执行位置按已生成的 C4 方法和路径判定，未登记的操作一律拒绝。
use super::MobileHost;
use crate::{request::RequestSource, turn::TurnError};
use axum::{body::Body, extract::Request, response::Response};
use coda_contracts::clientRoutes::{Channel, channel};
use futures_util::{StreamExt, stream};
use std::{sync::Arc, time::Instant};

impl MobileHost {
    pub async fn requestNative(self: &Arc<Self>, req: Request, target: Option<&str>) -> Response {
        let Some(route) = target.and_then(|_| botRoute(req.method().as_str(), req.uri().path()))
        else {
            return self.dispatchNative(req, target).await;
        };
        let started = Instant::now();
        let response = self.dispatchNative(req, target).await;
        let transport = self.remoteClient.statusPayload()["transport"]
            .as_str()
            .unwrap_or("none")
            .to_owned();
        timed(response, route, transport, started)
    }

    async fn dispatchNative(self: &Arc<Self>, req: Request, target: Option<&str>) -> Response {
        let path = req.uri().path();
        if !self.activityHost.native
            || path.contains(['%', '\\'])
            || path.contains("//")
            || path.split('/').any(|segment| matches!(segment, "." | ".."))
        {
            return TurnError::bad("无效的客户端请求").response();
        }
        let allowed = channel(req.method().as_str(), path);
        // 会话一览在手机宿主里合并两端列表，不经接力，也不进入通用路由。
        if target.is_none() && allowed == Some(Channel::Local) && super::sessions::handles(path) {
            return self.sessionsRequest(req).await;
        }
        if let Some(device) = target {
            if !matches!(
                allowed,
                Some(Channel::Bot | Channel::Relay | Channel::Trusted)
            ) {
                return TurnError::forbidden("此功能无法通过接力使用").response();
            }
            let req = if allowed == Some(Channel::Trusted) {
                if !self.lifecycle.acceptingWork() {
                    return TurnError::forbidden("请在前台使用可信设备接力").response();
                }
                if path.starts_with("/api/bot/relay/") {
                    // 不经过路由总入口，失败在这里记下，否则手机的诊断日志里查不到原因。
                    let (method, path) = (req.method().clone(), path.to_owned());
                    let started = Instant::now();
                    let response = self
                        .companionRequest(req, device)
                        .await
                        .unwrap_or_else(TurnError::response);
                    return crate::routes::observe(&method, &path, started, response);
                }
                match self.signer.prepare(&self.remoteClient, device, req).await {
                    Ok(request) => request,
                    Err(err) => return err.response(),
                }
            } else {
                req
            };
            return self
                .remoteClient
                .requestForDevice(req, "http://127.0.0.1", Some(device))
                .await;
        }
        if !matches!(allowed, Some(Channel::Local | Channel::Bot)) {
            return TurnError::forbidden("此操作需要连接电脑").response();
        }
        self.controlRoutes
            .handleVerified(req, RequestSource::Local, true)
            .await
    }
}

/// 只记录 Bot 接力的固定路径，这些路径不含会话或用户内容。
fn botRoute(method: &str, path: &str) -> Option<String> {
    let bot = match channel(method, path)? {
        Channel::Bot => true,
        Channel::Trusted => path.starts_with("/api/bot/"),
        _ => false,
    };
    bot.then(|| format!("{method} {path}"))
}

/// 接力耗时只记阶段时长、字节数和通道，用于建立打开、首包与观看的基线。
struct Timing {
    route: String,
    transport: String,
    status: u16,
    started: Instant,
    head: u64,
    first: Option<u64>,
    bytes: u64,
    complete: bool,
}

impl Timing {
    fn elapsed(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn finish(&mut self) {
        self.complete = true;
    }
}

impl Drop for Timing {
    fn drop(&mut self) {
        tracing::info!(
            target: "coda_runtime::relayTiming",
            route = %self.route,
            transport = %self.transport,
            status = self.status,
            headMs = self.head,
            firstMs = self.first,
            totalMs = self.elapsed(),
            bytes = self.bytes,
            complete = self.complete,
            "接力请求耗时"
        );
    }
}

fn timed(response: Response, route: String, transport: String, started: Instant) -> Response {
    let (parts, body) = response.into_parts();
    let mut timing = Timing {
        route,
        transport,
        status: parts.status.as_u16(),
        started,
        head: 0,
        first: None,
        bytes: 0,
        complete: false,
    };
    timing.head = timing.elapsed();
    // 调用方提前取消时，流和计时一起释放，记录为未完成。
    let frames = stream::unfold(
        (body.into_data_stream(), timing),
        |(mut body, mut timing)| async move {
            match body.next().await {
                Some(Ok(chunk)) => {
                    if timing.first.is_none() {
                        timing.first = Some(timing.elapsed());
                    }
                    timing.bytes = timing.bytes.saturating_add(chunk.len() as u64);
                    Some((Ok(chunk), (body, timing)))
                }
                Some(Err(err)) => Some((Err(err), (body, timing))),
                None => {
                    timing.finish();
                    None
                }
            }
        },
    );
    Response::from_parts(parts, Body::from_stream(frames))
}
