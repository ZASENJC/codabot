//! N4-I：配对、同账号接力与 LAN TLS 数据面（6 条 `/api/mobileLink/*` 原生路由与三路入站转发）。
//!
//! 开关 `CODA_N4_NATIVE_LINK=1`（仅 `cfg!(debug_assertions)` 生效，正式版忽略）开启时，
//! 6 条路由、三路终结转发与 `/api/desktop/relay/{status,config}` 整体归 Rust 单一 owner；
//! 关闭时整体保持现行路径，不出现一半在 Rust、一半在 Bun 的状态。
#![allow(non_snake_case, non_upper_case_globals)]

mod forward;
mod identity;
mod pairing;
mod runtime;
mod store;

pub use runtime::{NativeLink, NativeLinkConfig};

use super::{Caller, Control, Fail, Reply, invalidField, text, unavailable};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::http::{HeaderMap, Method, StatusCode};
use serde_json::{Map, Value};
use url::Url;

/// 开发构建开关环境变量名；正式版（`!cfg!(debug_assertions)`）忽略该变量。
pub const switchVariable: &str = "CODA_N4_NATIVE_LINK";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Status,
    Config,
    Pairing,
    Pair,
    Revoke,
    Heartbeat,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        Some(match path {
            "/api/mobilelink/status" if get => Self::Status,
            "/api/mobilelink/config" if put => Self::Config,
            "/api/mobilelink/pairing" if post => Self::Pairing,
            "/api/mobilelink/pair" if post => Self::Pair,
            "/api/mobilelink/revoke" if post => Self::Revoke,
            "/api/mobilelink/heartbeat" if get => Self::Heartbeat,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        !matches!(self, Self::Revoke)
    }
}

/// 对照 `apps/desktop/server/src/utils/mobileLink/index.ts` 的 `assertMobileLinkControl`：
/// 只允许本机 Coda Bot 页面携带 `x-coda-mobile-link: 1` 或 `x-coda-workspace: 1` 管理设备互联。
fn assertMobileLinkControl(
    link: &NativeLink,
    caller: &Caller,
    headers: &HeaderMap,
) -> Result<(), Fail> {
    let mobileHeader = headers
        .get("x-coda-mobile-link")
        .and_then(|v| v.to_str().ok())
        == Some("1");
    if !matches!(caller.source, RequestSource::Local)
        || !caller.appPage
        || !caller.localClient
        || (!mobileHeader && !caller.workspacePage)
    {
        return Err(TurnError::forbidden("只允许本机 Coda Bot 页面管理设备互联").into());
    }
    if !link.isSupported() {
        return Err(TurnError::forbidden("当前运行环境不支持共享后端").into());
    }
    Ok(())
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    headers: &HeaderMap,
    input: &Map<String, Value>,
) -> Reply {
    let link = control.mobileLink.as_ref().ok_or_else(unavailable)?;
    match op {
        Op::Status => {
            assertMobileLinkControl(link, caller, headers)?;
            Ok((link.mobileLinkStatus().await?, "成功"))
        }
        Op::Config => {
            assertMobileLinkControl(link, caller, headers)?;
            let enabled = input
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| invalidField("enabled"))?;
            let port = input
                .get("port")
                .and_then(Value::as_u64)
                .and_then(|p| u16::try_from(p).ok())
                .filter(|&p| p >= 1)
                .ok_or_else(|| invalidField("port"))?;
            let publicUrl = text(input, "publicUrl", 0, 2048)?;
            let rawDirs = input
                .get("directories")
                .and_then(Value::as_array)
                .filter(|arr| arr.len() <= 1000)
                .ok_or_else(|| invalidField("directories"))?;
            let mut directories = Vec::with_capacity(rawDirs.len());
            for item in rawDirs {
                let Some(s) = item.as_str() else {
                    return Err(invalidField("directories"));
                };
                let units = s.encode_utf16().count();
                if !(1..=4096).contains(&units) {
                    return Err(invalidField("directories"));
                }
                directories.push(s.to_owned());
            }
            let status = link
                .configureMobileLink(enabled, port, publicUrl, directories)
                .await?;
            Ok((status, "成功"))
        }
        Op::Pairing => {
            assertMobileLinkControl(link, caller, headers)?;
            let url = text(input, "url", 1, 2048)?;
            if Url::parse(url).is_err() {
                return Err(invalidField("url"));
            }
            Ok((link.createMobilePairing(url).await?, "成功"))
        }
        Op::Pair => {
            // 来自 Direct TLS 共享端口的配对请求已在 `handleDirectInbound` 中直接终结处理；
            // 经公开回环网关或其他入口访问 `/api/mobileLink/pair` 一律拒绝。
            Err(TurnError::new(
                StatusCode::FORBIDDEN,
                "请连接设备互联共享端口进行配对",
            )
            .into())
        }
        Op::Revoke => {
            assertMobileLinkControl(link, caller, headers)?;
            let id = text(input, "id", 1, 100)?;
            link.revokeMobileDevice(id).await?;
            Ok((Value::Null, "成功"))
        }
        Op::Heartbeat => {
            if matches!(caller.source, RequestSource::Local) {
                return Err(TurnError::forbidden("心跳仅允许已配对的共享连接访问").into());
            }
            Ok((link.heartbeatPayload(), "成功"))
        }
    }
}
