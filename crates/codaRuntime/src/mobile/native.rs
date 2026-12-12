//! UIKit 直接调用进程内业务入口。执行位置按已生成的 C4 方法和路径判定，未登记的操作一律拒绝。
use super::MobileHost;
use crate::{request::RequestSource, turn::TurnError};
use axum::{extract::Request, response::Response};
use coda_contracts::clientRoutes::{Channel, channel};

impl MobileHost {
    pub async fn requestNative(&self, req: Request, target: Option<&str>) -> Response {
        let path = req.uri().path();
        if !self.activityHost.native
            || path.contains(['%', '\\'])
            || path.contains("//")
            || path.split('/').any(|segment| matches!(segment, "." | ".."))
        {
            return TurnError::bad("无效的客户端请求").response();
        }
        let allowed = channel(req.method().as_str(), path);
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
                    return self.companionRequest(req, device).await.unwrap_or_else(TurnError::response);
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
