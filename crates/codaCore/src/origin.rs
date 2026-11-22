//! Fixed HTTPS origin, public DNS candidates, and a fresh pinned TLS client.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::credentials::VaultError;
use reqwest::{Client, redirect};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use tokio::sync::{Semaphore, SemaphorePermit};
use url::{Host, Url};

static slots: Semaphore = Semaphore::const_new(8);

fn publicIp(ip: IpAddr) -> bool {
    match ip {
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

fn publicHost(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => publicIp(ip.into()),
        Some(Host::Ipv6(ip)) => publicIp(ip.into()),
        Some(Host::Domain(host)) => {
            host.contains('.')
                && host.split('.').all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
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
                    host == *suffix || host.strip_suffix(suffix).is_some_and(|p| p.ends_with('.'))
                })
        }
        None => false,
    }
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
    let (slot, mut addresses) = match url.host().ok_or(VaultError::Forbidden)? {
        Host::Ipv4(ip) => (slot, vec![SocketAddr::new(ip.into(), port)]),
        Host::Ipv6(ip) => (slot, vec![SocketAddr::new(ip.into(), port)]),
        Host::Domain(host) => {
            let name = format!("{host}.");
            tokio::task::spawn_blocking(move || {
                (name.as_str(), port)
                    .to_socket_addrs()
                    .map(|iter| (slot, iter.take(65).collect::<Vec<_>>()))
            })
            .await
            .map_err(|_| VaultError::Unavailable)?
            .map_err(|_| VaultError::Unavailable)?
        }
    };
    if addresses.len() > 64 {
        return Err(VaultError::Forbidden);
    }
    // Fake-IP is not evidence of a public peer. Drop only those DNS candidates;
    // any other private answer denies the whole request. Literals fail publicOrigin.
    addresses
        .retain(|a| !matches!(a.ip(), IpAddr::V4(ip) if matches!(ip.octets(), [198,18..=19,_,_])));
    if addresses.is_empty() || !addresses.iter().all(|a| publicIp(a.ip())) {
        return Err(VaultError::Forbidden);
    }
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
