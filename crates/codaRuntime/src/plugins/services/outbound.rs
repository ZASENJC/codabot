//! 宿主代插件发起的出站 HTTPS：系统证书库加 ring，禁止重定向，响应体有上限。
//! 固定的官方域名按名字信任；用户配置的域名先解析，所有地址必须是公网地址，
//! 并把已核对的地址钉进客户端，避免核对后再被改解析（DNS 重绑定）。
use super::common::{byStatus, failure};
use coda_contracts::HostFailure;
use coda_core::origin::ResolvePublicError;
use reqwest::{Client, Response, redirect::Policy};
use rustls_platform_verifier::BuilderVerifierExt;
use std::{sync::Arc, time::Duration};

const connectTimeout: Duration = Duration::from_secs(15);

fn builder() -> Result<reqwest::ClientBuilder, HostFailure> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .and_then(|builder| builder.with_platform_verifier())
    .map_err(|_| failure(503, "SERVICE_UNAVAILABLE", "无法初始化出站 TLS"))?
    .with_no_client_auth();
    Ok(Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(connectTimeout)
        .pool_max_idle_per_host(0)
        .redirect(Policy::none()))
}

/// 官方固定域名：不核对地址，但仍不跟随重定向。
pub(in crate::plugins) fn trusted() -> Result<Client, HostFailure> {
    builder()?
        .build()
        .map_err(|_| failure(503, "SERVICE_UNAVAILABLE", "无法创建出站客户端"))
}

/// 用户配置的域名：统一经 `coda_core::origin::resolvePublicAddresses` 解析（兼容 TUN fake-IP 经 DoH 核验真实公网 IP），
/// 只允许解析到公网地址，固定连接且不走系统 HTTP 代理。
pub(in crate::plugins) async fn checked(host: &str, port: u16) -> Result<Client, HostFailure> {
    let addrs = coda_core::origin::resolvePublicAddresses(host, port)
        .await
        .map_err(|err| match err {
            ResolvePublicError::Forbidden => failure(403, "FORBIDDEN", "目标地址不是公开地址"),
            ResolvePublicError::DohUnavailable(message)
            | ResolvePublicError::Unavailable(message) => {
                failure(503, "SERVICE_UNAVAILABLE", message)
            }
        })?;
    builder()?
        .no_proxy()
        .resolve_to_addrs(host, &addrs)
        .build()
        .map_err(|_| failure(503, "SERVICE_UNAVAILABLE", "无法创建出站客户端"))
}

/// 读完响应体；超过上限直接失败。
pub(in crate::plugins) async fn body(
    mut response: Response,
    limit: usize,
) -> Result<Vec<u8>, HostFailure> {
    let mut out = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| byStatus(502, format!("读取响应失败：{error}")))?
    {
        if out.len() + chunk.len() > limit {
            return Err(byStatus(502, "响应体超过上限"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
