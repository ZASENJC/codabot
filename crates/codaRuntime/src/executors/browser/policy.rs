//! 页面网络策略，沿用 `packages/serverKit/src/net.ts` 的分类。
use super::super::{failure, forbidden, invalid};
use coda_contracts::HostFailure;
use coda_host::{publicIp, publicName};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Mutex,
    time::{Duration, Instant},
};
use url::{Host, Url};

pub(super) const privateNetworkMessage: &str = "已拦截浏览器访问本机、内网或保留网络地址；默认拦截本机、内网与保留地址，在「网页浏览器」插件设置中开启 allowPrivateNetwork 后仅放行局域网，回环地址始终拦截";

const dnsTimeout: Duration = Duration::from_secs(3);
const cacheTtl: Duration = Duration::from_secs(10);
const maxDnsCandidates: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Public,
    Private,
    Loopback,
    /// TUN 代理的 198.18.0.0/15。只在 DNS 结果里放行，字面地址一律拦截。
    FakeIp,
}

#[derive(Clone, Copy)]
struct CachedDomain {
    allowsPublic: bool,
    allowsPrivate: bool,
    until: Instant,
}

fn canonicalIp(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

fn fakeIp(ip: Ipv4Addr) -> bool {
    matches!(ip.octets(), [198, 18..=19, _, _])
}

fn isLoopbackIp(ip: IpAddr) -> bool {
    match canonicalIp(ip) {
        IpAddr::V4(v4) => v4.is_loopback() || v4.octets()[0] == 0,
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || matches!(v6.segments(), [0, 0, 0, 0, 0, 0, hi, _] if matches!(hi >> 8, 0 | 127))
        }
    }
}

fn stripBrackets(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host)
}

fn isLoopbackName(host: &str) -> bool {
    let trimmed = stripBrackets(host.trim()).trim_end_matches('.');
    if trimmed.is_empty() {
        return false;
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return isLoopbackIp(ip);
    }
    if let Ok(Host::Ipv4(ip)) = Host::parse(trimmed) {
        return isLoopbackIp(ip.into());
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "localhost" | "localhost.localdomain" | "ip6-localhost" | "ip6-loopback"
    ) || lower.ends_with(".localhost")
        || lower.ends_with(".localhost.localdomain")
}

fn classifyIp(ip: IpAddr) -> Kind {
    let ip = canonicalIp(ip);
    if isLoopbackIp(ip) {
        return Kind::Loopback;
    }
    match ip {
        IpAddr::V4(v4) if fakeIp(v4) => Kind::FakeIp,
        other if publicIp(other) => Kind::Public,
        _ => Kind::Private,
    }
}

pub(super) fn isWebUrl(value: &str) -> bool {
    value == "about:blank"
        || Url::parse(value).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
        })
}

#[derive(Default)]
pub(super) struct Policy {
    cache: Mutex<HashMap<String, CachedDomain>>,
}

impl Policy {
    async fn checkDomain(&self, host: &str, allowPrivate: bool) -> bool {
        let now = Instant::now();
        if let Some(cached) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(host)
            .copied()
            && cached.until > now
        {
            return if allowPrivate {
                cached.allowsPrivate
            } else {
                cached.allowsPublic
            };
        }
        let lookup = tokio::time::timeout(
            dnsTimeout,
            tokio::net::lookup_host((host.to_owned(), 443)),
        )
        .await;
        let (allowsPublic, allowsPrivate) = match lookup {
            Ok(Ok(addresses)) => {
                let mut count = 0usize;
                let mut hasLoopback = false;
                let mut hasPrivate = false;
                for addr in addresses {
                    count += 1;
                    if count > maxDnsCandidates {
                        hasLoopback = true;
                        break;
                    }
                    match classifyIp(addr.ip()) {
                        Kind::Loopback => {
                            hasLoopback = true;
                            break;
                        }
                        Kind::Private => hasPrivate = true,
                        Kind::Public | Kind::FakeIp => {}
                    }
                }
                if count == 0 || hasLoopback {
                    (false, false)
                } else {
                    (!hasPrivate, true)
                }
            }
            _ => (false, false),
        };
        if allowsPrivate {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= 256 {
                cache.clear();
            }
            cache.insert(
                host.to_owned(),
                CachedDomain {
                    allowsPublic,
                    allowsPrivate,
                    until: Instant::now() + cacheTtl,
                },
            );
        }
        if allowPrivate {
            allowsPrivate
        } else {
            allowsPublic
        }
    }

    /// 页面发出的任一请求（含每一跳重定向与子请求）是否放行。
    pub async fn allows(&self, value: &str, allowPrivate: bool, mainNavigation: bool) -> bool {
        if mainNavigation && !isWebUrl(value) {
            return false;
        }
        if value == "about:blank" || value.starts_with("data:") || value.starts_with("blob:") {
            return true;
        }
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        if !matches!(url.scheme(), "http" | "https" | "ws" | "wss")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port() == Some(0)
        {
            return false;
        }
        match url.host() {
            Some(Host::Ipv4(ip)) => match classifyIp(ip.into()) {
                Kind::Public => true,
                Kind::Private => allowPrivate,
                Kind::Loopback | Kind::FakeIp => false,
            },
            Some(Host::Ipv6(ip)) => match classifyIp(ip.into()) {
                Kind::Public => true,
                Kind::Private => allowPrivate,
                Kind::Loopback | Kind::FakeIp => false,
            },
            Some(Host::Domain(host)) => {
                let lower = host.trim_end_matches('.').to_ascii_lowercase();
                if lower.is_empty()
                    || lower.starts_with('.')
                    || lower.contains("..")
                    || isLoopbackName(&lower)
                {
                    return false;
                }
                if !allowPrivate && !publicName(&lower) {
                    return false;
                }
                self.checkDomain(&lower, allowPrivate).await
            }
            None => false,
        }
    }

    /// 供本机过滤代理实时解析并核验连接目标；不复用缓存，直接返回可连的 `SocketAddr` 消除重绑定窗口。
    pub(super) async fn resolveAllowed(
        &self,
        host: &str,
        port: u16,
        allowPrivate: bool,
    ) -> Result<Vec<SocketAddr>, HostFailure> {
        if port == 0 {
            return Err(forbidden(privateNetworkMessage));
        }
        let raw = host.trim();
        if raw.is_empty()
            || raw.bytes().any(|b| {
                b.is_ascii_control()
                    || b.is_ascii_whitespace()
                    || matches!(b, b'/' | b'\\' | b'@' | b'%' | b'?' | b'#')
            })
        {
            return Err(forbidden(privateNetworkMessage));
        }
        let bracketed = raw.starts_with('[') || raw.ends_with(']');
        let trimmed = if bracketed {
            let Some(inside) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
                return Err(forbidden(privateNetworkMessage));
            };
            if inside.parse::<Ipv6Addr>().is_err() {
                return Err(forbidden(privateNetworkMessage));
            }
            inside
        } else {
            raw.trim_end_matches('.')
        };
        if trimmed.is_empty() || isLoopbackName(raw) {
            return Err(forbidden(privateNetworkMessage));
        }
        let parsed = if let Ok(ip) = trimmed.parse::<IpAddr>() {
            match ip {
                IpAddr::V4(v4) => Host::Ipv4(v4),
                IpAddr::V6(v6) => Host::Ipv6(v6),
            }
        } else {
            Host::parse(trimmed).map_err(|_| forbidden(privateNetworkMessage))?
        };
        match parsed {
            Host::Ipv4(ip) => {
                let ip = IpAddr::V4(ip);
                match classifyIp(ip) {
                    Kind::Public => Ok(vec![SocketAddr::new(ip, port)]),
                    Kind::Private if allowPrivate => Ok(vec![SocketAddr::new(ip, port)]),
                    Kind::Private | Kind::Loopback | Kind::FakeIp => {
                        Err(forbidden(privateNetworkMessage))
                    }
                }
            }
            Host::Ipv6(ip) => {
                let ip = canonicalIp(IpAddr::V6(ip));
                match classifyIp(ip) {
                    Kind::Public => Ok(vec![SocketAddr::new(ip, port)]),
                    Kind::Private if allowPrivate => Ok(vec![SocketAddr::new(ip, port)]),
                    Kind::Private | Kind::Loopback | Kind::FakeIp => {
                        Err(forbidden(privateNetworkMessage))
                    }
                }
            }
            Host::Domain(domain) => {
                let lower = domain.trim_end_matches('.').to_ascii_lowercase();
                if lower.is_empty()
                    || lower.starts_with('.')
                    || lower.contains("..")
                    || isLoopbackName(&lower)
                {
                    return Err(forbidden(privateNetworkMessage));
                }
                if !allowPrivate && !publicName(&lower) {
                    return Err(forbidden(privateNetworkMessage));
                }
                let addresses = tokio::time::timeout(
                    dnsTimeout,
                    tokio::net::lookup_host((lower.as_str(), port)),
                )
                .await
                .map_err(|_| failure(502, "UPSTREAM_UNAVAILABLE", "域名解析超时"))?
                .map_err(|_| failure(502, "UPSTREAM_UNAVAILABLE", "无法解析目标域名"))?;
                let mut resolved = Vec::new();
                let mut count = 0usize;
                for addr in addresses {
                    count += 1;
                    if count > maxDnsCandidates {
                        return Err(forbidden(privateNetworkMessage));
                    }
                    let ip = canonicalIp(addr.ip());
                    match classifyIp(ip) {
                        Kind::Loopback => return Err(forbidden(privateNetworkMessage)),
                        Kind::Private if !allowPrivate => {
                            return Err(forbidden(privateNetworkMessage));
                        }
                        Kind::Public | Kind::FakeIp | Kind::Private => {
                            let target = SocketAddr::new(ip, port);
                            if !resolved.contains(&target) {
                                resolved.push(target);
                            }
                        }
                    }
                }
                if resolved.is_empty() {
                    return Err(forbidden(privateNetworkMessage));
                }
                Ok(resolved)
            }
        }
    }

    /// 导航与链接点击前的显式检查，给出可读的错误。
    pub async fn assertNavigable(
        &self,
        value: &str,
        allowPrivate: bool,
    ) -> Result<(), HostFailure> {
        if !isWebUrl(value) {
            return Err(invalid("仅支持不含账号密码的 HTTP/HTTPS 网页地址"));
        }
        match self.allows(value, allowPrivate, true).await {
            true => Ok(()),
            false => Err(forbidden(privateNetworkMessage)),
        }
    }
}
