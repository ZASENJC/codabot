use crate::{routes::RemoteClient, turn::TurnError};
use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode, header},
};
use coda_core::{credentials::harnessDevice::DeviceKey, desktopAccount::DesktopAccountSnapshot};
use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Signer {
    key: Mutex<Option<(DesktopAccountSnapshot, String, Arc<DeviceKey>)>>,
    opening: tokio::sync::Mutex<()>,
}

impl Signer {
    pub(super) fn clear(&self) {
        self.key.lock().take();
    }

    pub(super) async fn prepare(
        &self,
        client: &RemoteClient,
        device: &str,
        req: Request,
    ) -> Result<Request, TurnError> {
        let invalid = || TurnError::bad("无效的设备接力请求");
        let (mut parts, body) = req.into_parts();
        let action = match parts.uri.path() {
            "/api/bot/relay/pair" => "botPair",
            "/api/bot/relay/turn" => "botTurn",
            "/api/bot/relay/snapshot" => "botSnapshot",
            "/api/bot/relay/kernelCatalog" => "botKernelCatalog",
            "/api/bot/relay/answer" => "botAnswer",
            "/api/bot/relay/sync" => "botSync",
            "/api/bot/relay/list" => "botList",
            "/api/bot/relay/kernel" => "botKernel",
            "/api/bot/relay/events" => "botEvents",
            "/api/harness/relay/pair" => "pair",
            "/api/harness/relay/command" => "command",
            "/api/harness/relay/events" => "events",
            _ => return Err(invalid()),
        };
        if parts.method != Method::POST || parts.uri.query().is_some() {
            return Err(invalid());
        }
        let body = to_bytes(body, 2 * 1024 * 1024)
            .await
            .map_err(|_| invalid())?;
        let mut params: serde_json::Value = serde_json::from_slice(&body).map_err(|_| invalid())?;
        let obj = params.as_object_mut().ok_or_else(invalid)?;
        let ticket = obj
            .remove("ticket")
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        let account = client
            .account
            .as_ref()
            .ok_or_else(|| TurnError::forbidden("请先登录"))?;
        let snapshot = account
            .currentAccount()
            .await
            .ok()
            .and_then(|view| view.snapshot)
            .ok_or_else(|| TurnError::forbidden("请先登录"))?;
        let unavailable = || {
            TurnError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "设备密钥不可用，请解锁后重试",
            )
        };
        let guard = self.opening.lock().await;
        let existing = self
            .key
            .lock()
            .as_ref()
            .filter(|(stored, host, _)| stored == &snapshot && host == device)
            .map(|x| x.2.clone());
        let key = if let Some(key) = existing {
            key
        } else {
            let key = Arc::new(
                DeviceKey::open(&client.localDeviceId, &snapshot, device)
                    .await
                    .map_err(|_| unavailable())?,
            );
            *self.key.lock() = Some((snapshot.clone(), device.to_owned(), key.clone()));
            key
        };
        drop(guard);
        let proof = key
            .sign(&snapshot, device, action, ticket, params.to_string())
            .map_err(|_| invalid())?;
        let bytes = serde_json::to_vec(&proof).map_err(|_| invalid())?;
        parts
            .headers
            .insert(header::CONTENT_LENGTH, bytes.len().into());
        Ok(Request::from_parts(parts, Body::from(bytes)))
    }
}
