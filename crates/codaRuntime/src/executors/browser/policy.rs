//! 页面网络策略，沿用 `packages/serverKit/src/net.ts` 的分类。
use super::super::{forbidden, invalid};
use coda_contracts::HostFailure;
use coda_host::{publicIp, publicName};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
    sync::Mutex,
    time::{Duration, Instant},
};
use url::{Host, Url};

pub(super) const privateNetworkMessage: &str = "已拦截浏览器访问本机、内网或保留网络地址；如需访问局域网服务，请在「网页浏览器」插件设置中开启「允许访问局域网与本机地址」（allowPrivateNetwork）";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Public,
    Private,
    /// TUN 代理的 198.18.0.0/15。只在 DNS 结果里放行，字面地址一律拦截。
    FakeIp,
}

fn fakeIp(ip: Ipv4Addr) -> bool {
    matches!(ip.octets(), [198, 18..=19, _, _])
}

fn classifyIp(ip: IpAddr) -> Kind {
    let mapped = match ip {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped(),
    };
    match mapped {
        Some(v4) if fakeIp(v4) => Kind::FakeIp,
        Some(v4) if publicIp(v4.into()) => Kind::Public,
        Some(_) => Kind::Private,
        None if publicIp(ip) => Kind::Public,
        None => Kind::Private,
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
    cache: Mutex<HashMap<String, (bool, Instant)>>,
}

impl Policy {
    // ACT: DNS 预检与浏览器实际连接之间仍有重绑定窗口；WebSocket 与独立 Worker
    // 不一定经过请求拦截。要收紧须改为经本机过滤代理出网。
    async fn publicDomain(&self, host: &str) -> bool {
        if let Some((allowed, until)) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(host)
            && *until > Instant::now()
        {
            return *allowed;
        }
        let lookup = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::lookup_host((host.to_owned(), 443)),
        )
        .await;
        let allowed = match lookup {
            Ok(Ok(addresses)) => {
                let kinds: Vec<Kind> = addresses.map(|a| classifyIp(a.ip())).collect();
                !kinds.is_empty() && !kinds.contains(&Kind::Private)
            }
            _ => false,
        };
        if allowed {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= 256 {
                cache.clear();
            }
            cache.insert(
                host.to_owned(),
                (true, Instant::now() + Duration::from_secs(10)),
            );
        }
        allowed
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
        {
            return false;
        }
        let (kind, domain) = match url.host() {
            Some(Host::Ipv4(ip)) => (classifyIp(ip.into()), None),
            Some(Host::Ipv6(ip)) => (classifyIp(ip.into()), None),
            Some(Host::Domain(host)) => {
                let host = host.trim_end_matches('.').to_ascii_lowercase();
                let kind = match publicName(&host) {
                    true => Kind::Public,
                    false => Kind::Private,
                };
                (kind, Some(host))
            }
            None => return false,
        };
        if kind == Kind::FakeIp {
            return false;
        }
        if allowPrivate {
            return true;
        }
        match domain {
            _ if kind != Kind::Public => false,
            Some(host) => self.publicDomain(&host).await,
            None => true,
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
