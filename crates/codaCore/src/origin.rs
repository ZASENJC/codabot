//! Fixed HTTPS origin, public DNS candidates (with fake-ip DoH verification), and a fresh pinned TLS client.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::credentials::VaultError;
use reqwest::{Client, redirect};
use serde_json::Value;
use std::{
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    time::Duration,
};
use tokio::sync::{Semaphore, SemaphorePermit};
use url::{Host, Url};

static slots: Semaphore = Semaphore::const_new(8);
const maxDnsCandidates: usize = 64;
const maxDohResponseBytes: usize = 64 * 1024;
const dohConnectTimeout: Duration = Duration::from_secs(4);
const dohRequestTimeout: Duration = Duration::from_secs(6);
const dohEndpoints: [&str; 2] = [
    "https://1.1.1.1/dns-query",
    "https://223.5.5.5/resolve",
];

/// 将 IPv4-mapped IPv6（`::ffff:x.x.x.x`）归一为 IPv4，防止绕过 IPv4 私网拦截。
pub fn canonicalIp(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// TUN 代理的合成 fake-IP 网段（198.18.0.0/15），仅在系统 DNS 回答中识别；IP 字面量一律拒绝。
pub fn isFakeIp(ip: IpAddr) -> bool {
    matches!(canonicalIp(ip), IpAddr::V4(v4) if matches!(v4.octets(), [198, 18..=19, _, _]))
}

/// 严格判断 IP 是否为可直连的公网地址：对私网、环回、链路本地、保留、fake-IP 与过渡网段默认拒绝。
pub fn publicIp(ip: IpAddr) -> bool {
    match canonicalIp(ip) {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !matches!(a, 0 | 10 | 127 | 224..=255)
                && !matches!(
                    (a, b),
                    (100, 64..=127) | (169, 254) | (172, 16..=31) | (192, 168) | (198, 18..=19)
                )
                && !matches!(
                    (a, b, c),
                    (192, 0, 0 | 2)
                        | (192, 31, 196)
                        | (192, 52, 193)
                        | (192, 88, 99)
                        | (192, 175, 48)
                        | (198, 51, 100)
                        | (203, 0, 113)
                )
        }
        IpAddr::V6(ip) => {
            let [a, b, c, _, e, f, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && !(a == 0x2001 && (b <= 0x1ff || b == 0xdb8))
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
                && (a, b, c) != (0x2620, 0x4f, 0x8000)
                && !(matches!(e, 0 | 0x0200) && f == 0x5efe)
        }
    }
}

/// 严格校验公网主机名或 IP 字面量（IP 字面量即使是 fake-IP 也拒绝；与原 `fetch.rs` 一致，允许主机名含 `_`）。
pub fn publicName(host: &str) -> bool {
    let trimmed = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return publicIp(ip);
    }
    let lower = host.to_ascii_lowercase();
    lower.contains('.')
        && !lower.ends_with('.')
        && !lower.contains("..")
        && lower.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        && ![
            "localhost",
            "local",
            "internal",
            "localdomain",
            "lan",
            "metadata.goog",
            "metadata.tencentyun.com",
            "home.arpa",
            "onion",
            "invalid",
            "test",
        ]
        .iter()
        .any(|suffix| {
            lower == *suffix || lower.strip_suffix(suffix).is_some_and(|p| p.ends_with('.'))
        })
}

fn publicHost(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => publicIp(ip.into()),
        Some(Host::Ipv6(ip)) => publicIp(ip.into()),
        Some(Host::Domain(host)) => publicName(host),
        None => false,
    }
}

/// 公共公网地址解析错误。
#[derive(Debug, Clone)]
pub enum ResolvePublicError {
    /// 主机名、字面量 IP 或 DNS 解析结果落入本机、内网、保留或非公网地址。
    Forbidden,
    /// 系统 DNS 不可用或解析失败。
    Unavailable(String),
    /// 命中 TUN fake-IP 后通过 DoH 核验真实公网地址失败，拒绝静默放行。
    DohUnavailable(String),
}

async fn queryDohRecord(
    client: &Client,
    endpoint: &str,
    host: &str,
    recordType: &str,
    code: u64,
) -> Result<Vec<IpAddr>, ResolvePublicError> {
    let dohErr = || {
        ResolvePublicError::DohUnavailable("无法通过 DoH 解析真实公网地址，请检查网络或代理设置".into())
    };
    let mut url = Url::parse(endpoint).map_err(|_| dohErr())?;
    url.query_pairs_mut()
        .append_pair("name", host)
        .append_pair("type", recordType);
    let mut response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/dns-json")
        .send()
        .await
        .map_err(|_| dohErr())?;
    if !response.status().is_success() {
        return Err(dohErr());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| dohErr())? {
        if bytes.len().saturating_add(chunk.len()) > maxDohResponseBytes {
            return Err(dohErr());
        }
        bytes.extend_from_slice(&chunk);
    }
    let answer: Value = serde_json::from_slice(&bytes).map_err(|_| dohErr())?;
    let status = answer["Status"].as_u64().ok_or_else(dohErr)?;
    if matches!(status, 2 | 5) {
        return Err(dohErr());
    }
    if status != 0 {
        return Ok(Vec::new());
    }
    Ok(answer["Answer"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"].as_u64() == Some(code))
        .filter_map(|item| item["data"].as_str()?.parse::<IpAddr>().ok())
        .map(canonicalIp)
        .collect())
}

/// ACT: 仅在系统 DNS 返回 TUN fake-IP（198.18.0.0/15）时，通过 IP 字面量 HTTPS DoH 查询真实 A/AAAA 记录：
/// 优先使用 `1.1.1.1`（零二次 DNS 依赖，避免 `*.workers.dev` 等境外域名在境内递归 DNS 上遭遇 UDP 抢答污染），
/// 不可达时自动回退阿里 `223.5.5.5`；所有返回 IP 仍须经外层 `publicIp` 全量核验，绝不静默放行私网或保留地址。
async fn resolveOverHttps(host: &str) -> Result<Vec<IpAddr>, ResolvePublicError> {
    let dohErr = || {
        ResolvePublicError::DohUnavailable("无法通过 DoH 解析真实公网地址，请检查网络或代理设置".into())
    };
    let client = Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(dohConnectTimeout)
        .timeout(dohRequestTimeout)
        .pool_max_idle_per_host(0)
        .build()
        .map_err(|_| dohErr())?;

    let mut lastErr = None;
    for endpoint in dohEndpoints {
        match queryDohRecord(&client, endpoint, host, "A", 1).await {
            Ok(ips) if !ips.is_empty() => return Ok(ips),
            Ok(_) => match queryDohRecord(&client, endpoint, host, "AAAA", 28).await {
                Ok(ips) => return Ok(ips),
                Err(err) => lastErr = Some(err),
            },
            Err(err) => lastErr = Some(err),
        }
    }
    Err(lastErr.unwrap_or_else(dohErr))
}

/// 统一的公网域名/地址解析入口，并在系统 DNS 阻塞解析期间持有调用方传入的并发名额 `guard`，
/// 防止外层取消后阻塞线程堆积耗尽解析池；解析完成后归还 `guard`。
pub async fn resolvePublicAddressesHolding<T: Send + 'static>(
    host: &str,
    port: u16,
    guard: T,
) -> Result<(T, Vec<SocketAddr>), ResolvePublicError> {
    if port == 0 {
        return Err(ResolvePublicError::Forbidden);
    }
    let trimmed = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        let ip = canonicalIp(ip);
        if !publicIp(ip) {
            return Err(ResolvePublicError::Forbidden);
        }
        return Ok((guard, vec![SocketAddr::new(ip, port)]));
    }
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if !publicName(&normalized) {
        return Err(ResolvePublicError::Forbidden);
    }
    // 绝对域名查询，避免附加本机 DNS 搜索后缀；将 guard 移入阻塞闭包持有直至系统 DNS 返回。
    let queryName = format!("{normalized}.");
    let (guard, raw) = tokio::task::spawn_blocking(move || {
        (queryName.as_str(), port)
            .to_socket_addrs()
            .map(|iter| (guard, iter.take(maxDnsCandidates + 1).collect::<Vec<_>>()))
    })
    .await
    .map_err(|_| ResolvePublicError::Unavailable("域名解析任务中断".into()))?
    .map_err(|_| ResolvePublicError::Unavailable("无法解析目标域名".into()))?;

    if raw.len() > maxDnsCandidates {
        return Err(ResolvePublicError::Forbidden);
    }
    let mut ips: Vec<IpAddr> = raw.into_iter().map(|addr| canonicalIp(addr.ip())).collect();
    if ips.iter().any(|&ip| !publicIp(ip) && !isFakeIp(ip)) {
        return Err(ResolvePublicError::Forbidden);
    }
    if ips.iter().any(|&ip| isFakeIp(ip)) {
        ips = resolveOverHttps(&normalized).await?;
    }
    if ips.is_empty() || ips.len() > maxDnsCandidates || !ips.iter().all(|&ip| publicIp(ip)) {
        return Err(ResolvePublicError::Forbidden);
    }
    Ok((
        guard,
        ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect(),
    ))
}

/// 统一的公网域名/地址解析入口：
/// 1. IP 字面量（含 fake-IP）仅允许公网地址；
/// 2. 域名先核对 `publicName`，再经系统 DNS 解析：
///    - 只要出现任意非公网且非 fake-IP 的地址，立即拒绝；
///    - 若包含 fake-IP（198.18.0.0/15），改走 DoH 查询真实地址；
/// 3. 最终只返回全部为公网的地址供调用方固定连接（防 DNS 重绑定）。
pub async fn resolvePublicAddresses(
    host: &str,
    port: u16,
) -> Result<Vec<SocketAddr>, ResolvePublicError> {
    resolvePublicAddressesHolding(host, port, ())
        .await
        .map(|((), addresses)| addresses)
}

pub(crate) fn publicOrigin(origin: &str) -> bool {
    origin.len() <= 2048
        && Url::parse(origin).is_ok_and(|url| {
            url.scheme() == "https"
                && url.port() != Some(0)
                && url.origin().ascii_serialization() == origin
                && publicHost(&url)
        })
}

pub(crate) struct Destination {
    pub client: Client,
    pub addresses: Vec<SocketAddr>,
    _slot: SemaphorePermit<'static>,
}

#[cfg(any(feature = "model", feature = "desktopAccount"))]
pub(crate) fn localAddresses(url: &Url) -> Option<Vec<SocketAddr>> {
    // Only owner-configured offline providers call this. No DNS, localhost
    // suffixes, LAN, proxy, arbitrary 127/8 or HTTP online gateway.
    let port = url.port_or_known_default()?;
    if !matches!(url.scheme(), "https" | "http") || port == 0 {
        return None;
    }
    let local4 = SocketAddr::new(std::net::Ipv4Addr::LOCALHOST.into(), port);
    let local6 = SocketAddr::new(std::net::Ipv6Addr::LOCALHOST.into(), port);
    Some(match url.host()? {
        Host::Ipv4(ip) if ip == std::net::Ipv4Addr::LOCALHOST => vec![local4],
        Host::Ipv6(ip) if ip == std::net::Ipv6Addr::LOCALHOST => vec![local6],
        Host::Domain("localhost") => vec![local4, local6],
        _ => return None,
    })
}

#[cfg(any(feature = "model", feature = "desktopAccount"))]
pub(crate) fn local(url: &Url) -> Result<Destination, VaultError> {
    let addresses = localAddresses(url).ok_or(VaultError::Forbidden)?;
    let slot = slots.try_acquire().map_err(|_| VaultError::Busy)?;
    destination(url, addresses, slot, false)
}

#[cfg(all(feature = "oidc", debug_assertions))]
pub(crate) fn loopbackV4(url: &Url) -> Result<Destination, VaultError> {
    let port = url
        .port()
        .filter(|&p| p >= 1024)
        .ok_or(VaultError::Forbidden)?;
    if url.scheme() != "http"
        || url.host() != Some(Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(VaultError::Forbidden);
    }
    let slot = slots.try_acquire().map_err(|_| VaultError::Busy)?;
    destination(
        url,
        vec![SocketAddr::new(std::net::Ipv4Addr::LOCALHOST.into(), port)],
        slot,
        false,
    )
}

pub(crate) async fn connect(url: &Url) -> Result<Destination, VaultError> {
    if !publicOrigin(&url.origin().ascii_serialization())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(VaultError::Forbidden);
    }
    let slot = slots.try_acquire().map_err(|_| VaultError::Busy)?;
    let port = url.port_or_known_default().ok_or(VaultError::Forbidden)?;
    let host = url.host_str().ok_or(VaultError::Forbidden)?;
    let (slot, addresses) = resolvePublicAddressesHolding(host, port, slot)
        .await
        .map_err(|err| match err {
            ResolvePublicError::Forbidden => VaultError::Forbidden,
            ResolvePublicError::Unavailable(_) | ResolvePublicError::DohUnavailable(_) => {
                VaultError::Unavailable
            }
        })?;
    destination(url, addresses, slot, true)
}

fn destination(
    url: &Url,
    addresses: Vec<SocketAddr>,
    slot: SemaphorePermit<'static>,
    https: bool,
) -> Result<Destination, VaultError> {
    let host = url.host_str().ok_or(VaultError::Forbidden)?;
    let client = Client::builder()
        .no_proxy()
        .https_only(https)
        .redirect(redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .http1_only()
        .resolve_to_addrs(host, &addresses)
        .build()
        .map_err(|_| VaultError::Unavailable)?;
    Ok(Destination {
        client,
        addresses,
        _slot: slot,
    })
}
