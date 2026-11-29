//! 受限公网下载，对照 `utils/workspace/download.ts`：只接受无账号密码的 HTTP/HTTPS 公网地址，
//! 每一跳（至多 5 次重定向）重新校验，连接固定到校验过的 IP，不走系统代理。
use super::{
    super::Fail,
    fsPath::{badRequest, fail, forbidden},
};
use axum::http::StatusCode;
use coda_host::{publicIp, publicName};
use reqwest::{Client, header, redirect};
use rustls_platform_verifier::BuilderVerifierExt;
use serde_json::Value;
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use url::{Host, Url};

const redirectLimit: usize = 5;

pub(in crate::routes) enum DownloadError {
    /// 带明确状态码与提示的拒绝。
    Rejected(Fail),
    /// 连接、TLS 或传输中断。
    Network,
}

impl From<Fail> for DownloadError {
    fn from(fail: Fail) -> Self {
        Self::Rejected(fail)
    }
}

fn blocked() -> Fail {
    forbidden("不能下载本机、内网或特殊网络地址的文件")
}

fn blockedDns() -> Fail {
    forbidden("不能下载解析到本机、内网或特殊网络地址的文件")
}

/// TUN 代理的 fake-IP 网段（198.18.0.0/15），只在 DNS 结果里识别。
fn fakeIp(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if matches!(v4.octets(), [198, 18..=19, _, _]))
}

fn canonicalIp(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

pub(in crate::routes) fn remoteAddress(value: &str, httpsOnly: bool) -> Result<Url, Fail> {
    let invalid = || badRequest("下载地址无效，请使用完整的 HTTP/HTTPS 地址");
    let mut url = Url::parse(value).map_err(|_| invalid())?;
    let allowed = url.scheme() == "https" || (!httpsOnly && url.scheme() == "http");
    if !allowed || !url.username().is_empty() || url.password().is_some() {
        return Err(badRequest(if httpsOnly {
            "项目下载仅支持不含账号密码的 HTTPS 地址"
        } else {
            "仅支持不含账号密码的 HTTP/HTTPS 地址"
        }));
    }
    match url.host().ok_or_else(invalid)? {
        Host::Ipv4(ip) if !publicIp(ip.into()) => return Err(blocked()),
        Host::Ipv6(ip) if !publicIp(canonicalIp(ip.into())) => return Err(blocked()),
        Host::Domain(domain) => {
            let name = domain.trim_end_matches('.').to_ascii_lowercase();
            if !publicName(&name) {
                return Err(blocked());
            }
            url.set_host(Some(&name)).map_err(|_| invalid())?;
        }
        _ => {}
    }
    url.set_fragment(None);
    Ok(url)
}

pub(in crate::routes) fn client(resolved: Option<(&str, &[SocketAddr])>) -> Result<Client, DownloadError> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| DownloadError::Network)?
    .with_platform_verifier()
    .map_err(|_| DownloadError::Network)?
    .with_no_client_auth();
    let mut builder = Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(15))
        .pool_max_idle_per_host(0);
    if let Some((host, addresses)) = resolved {
        builder = builder.resolve_to_addrs(host, addresses);
    }
    builder.build().map_err(|_| DownloadError::Network)
}

/// ACT: 仅兼容 TUN 的 fake-IP 答案；固定 DoH 查回真实公网地址，不允许将特殊网段直接作为下载目标。
async fn overHttps(host: &str) -> Result<Vec<IpAddr>, DownloadError> {
    let failed = || {
        fail(
            StatusCode::BAD_GATEWAY,
            "无法解析下载文件的真实公网地址，请稍后重试",
        )
    };
    let mut url = Url::parse("https://dns.alidns.com/resolve").map_err(|_| failed())?;
    url.query_pairs_mut()
        .append_pair("name", host)
        .append_pair("type", "A");
    let response = client(None)?
        .get(url)
        .send()
        .await
        .map_err(|_| DownloadError::Network)?;
    if !response.status().is_success() {
        return Err(failed().into());
    }
    let bytes = response.bytes().await.map_err(|_| DownloadError::Network)?;
    let answer: Value = serde_json::from_slice(&bytes).map_err(|_| failed())?;
    Ok(answer["Answer"]
        .as_array()
        .filter(|_| answer["Status"] == 0)
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == 1)
        .filter_map(|item| item["data"].as_str()?.parse().ok())
        .collect())
}

pub(in crate::routes) async fn addresses(host: &str, port: u16) -> Result<Vec<SocketAddr>, DownloadError> {
    let mut found: Vec<IpAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| DownloadError::Network)?
        .map(|address| canonicalIp(address.ip()))
        .collect();
    if found.iter().any(|&ip| !publicIp(ip) && !fakeIp(ip)) {
        return Err(blockedDns().into());
    }
    if found.iter().any(|&ip| fakeIp(ip)) {
        found = overHttps(host).await?;
    }
    if found.is_empty() || !found.iter().all(|&ip| publicIp(ip)) {
        return Err(blockedDns().into());
    }
    Ok(found
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect())
}

/// `label` 用于面向用户的提示；整体期限由调用方控制。
pub(in crate::routes) async fn download(
    mut url: Url,
    maxBytes: usize,
    label: &str,
    httpsOnly: bool,
    accept: &str,
) -> Result<Vec<u8>, DownloadError> {
    let upstream = |message: String| fail(StatusCode::BAD_GATEWAY, message);
    for hop in 0..=redirectLimit {
        let pinned = match url.host() {
            Some(Host::Domain(domain)) => {
                let port = url.port_or_known_default().unwrap_or(443);
                Some((domain.to_owned(), addresses(domain, port).await?))
            }
            _ => None,
        };
        let mut response = client(
            pinned
                .as_ref()
                .map(|(host, list)| (host.as_str(), list.as_slice())),
        )?
        .get(url.clone())
        .header(header::ACCEPT, accept)
        .send()
        .await
        .map_err(|_| DownloadError::Network)?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let next = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .filter(|_| hop < redirectLimit)
                .and_then(|location| url.join(location).ok())
                .ok_or_else(|| upstream("下载重定向无效或超过 5 次，请使用文件直接地址".into()))?;
            url = remoteAddress(next.as_str(), httpsOnly)?;
            continue;
        }
        if !response.status().is_success() {
            return Err(upstream(format!(
                "下载{label}失败（HTTP {status}），链接可能失效或需要登录"
            ))
            .into());
        }
        let tooLarge = || {
            fail(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("{label}不能超过 {} MB", maxBytes / 1024 / 1024),
            )
        };
        if response
            .content_length()
            .is_some_and(|size| size > maxBytes as u64)
        {
            return Err(tooLarge().into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| DownloadError::Network)? {
            if bytes.len() + chunk.len() > maxBytes {
                return Err(tooLarge().into());
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(bytes);
    }
    Err(upstream("下载重定向无效".into()).into())
}
