use super::{failure, forbidden, secret};
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{
    HostCapabilitiesNetworkCredentialsItem, HostFailure, HttpMethod, HttpRequest,
    HttpRequestCredential,
};
use coda_core::credentials::{CredentialHandle, ReadMethod, Vault};
use reqwest::{Client, Method, Url, redirect};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    time::Duration,
};
use tokio::{sync::Semaphore, task::spawn_blocking, time::timeout};

const maxBody: usize = 2 * 1024 * 1024;
static fetchSlots: Semaphore = Semaphore::const_new(8);

// Fail closed on special-purpose, deprecated transition, mapped and non-global networks.
fn publicIp(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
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
        IpAddr::V6(v6) => {
            let [a, b, c, _, e, f, ..] = v6.segments();
            (0x2000..=0x3fff).contains(&a)
                && !(a == 0x2001 && (b <= 0x1ff || b == 0xdb8))
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
                && !matches!((a, b, c), (0x2620, 0x4f, 0x8000))
                && !(matches!(e, 0 | 0x0200) && f == 0x5efe)
        }
    }
}

fn publicName(host: &str) -> bool {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return publicIp(ip);
    }
    host.contains('.')
        && !host.ends_with('.')
        && !host.contains("..")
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

fn publicCandidates(mut answers: Vec<SocketAddr>) -> Result<Vec<SocketAddr>, HostFailure> {
    if answers.len() > 64 {
        return Err(forbidden());
    }
    // ACT: a TUN's synthetic address cannot prove the final upstream peer is public.
    // Discard that mapping; do not discard real private answers from a mixed DNS set.
    answers.retain(
        |addr| !matches!(addr.ip(), IpAddr::V4(v4) if matches!(v4.octets(), [198, 18..=19, _, _])),
    );
    if answers.is_empty() || !answers.iter().all(|addr| publicIp(addr.ip())) {
        return Err(forbidden());
    }
    Ok(answers)
}

pub(super) fn validOrigin(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.origin().ascii_serialization() == value
            && url.port() != Some(0)
            && url.host_str().is_some_and(publicName)
    })
}

fn upstream() -> HostFailure {
    failure(
        503,
        "UPSTREAM_UNAVAILABLE",
        "Service temporarily unavailable",
    )
}

pub(super) async fn read(
    input: HttpRequest,
    origins: &HashSet<String>,
    extra: Option<&String>,
    allowedCredentials: &HashSet<HostCapabilitiesNetworkCredentialsItem>,
    vault: Option<&Vault>,
) -> Result<Value, HostFailure> {
    if let Some(credential) = input.credential {
        return match credential {
            HttpRequestCredential::Gateway => Err(forbidden()),
            HttpRequestCredential::PluginAccount(handleWire) => {
                if !allowedCredentials
                    .contains(&HostCapabilitiesNetworkCredentialsItem::PluginAccount)
                {
                    return Err(forbidden());
                }
                let Some(vault) = vault else {
                    return Err(forbidden());
                };
                let url = Url::parse(&input.url).map_err(|_| forbidden())?;
                let origin = url.origin().ascii_serialization();
                if !origins.contains(&origin)
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.fragment().is_some()
                    || input.url.encode_utf16().count() > 8192
                    || input.body.is_some()
                {
                    return Err(forbidden());
                }
                let readMethod = match input.method {
                    HttpMethod::Get => ReadMethod::Get,
                    HttpMethod::Head => ReadMethod::Head,
                    _ => return Err(forbidden()),
                };
                let handle = CredentialHandle::fromWire(handleWire.as_str())
                    .map_err(|_| failure(400, "INVALID_INPUT", "Invalid credential handle"))?;
                let result = vault
                    .fetch(&handle, &origin, input.url.as_str(), readMethod)
                    .await
                    .map_err(secret::vaultFailure)?;
                if result.body.len() > maxBody {
                    return Err(failure(413, "BODY_LIMIT", "Fetch response exceeds limit"));
                }
                Ok(json!({
                    "status": result.status,
                    "headers": serde_json::Map::new(),
                    "body": STANDARD.encode(result.body),
                }))
            }
        };
    }

    let url = Url::parse(&input.url).map_err(|_| forbidden())?;
    let origin = url.origin().ascii_serialization();
    if (!origins.contains(&origin) && extra != Some(&origin))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || input.url.encode_utf16().count() > 8192
        || input.body.is_some()
    {
        return Err(forbidden());
    }
    let method = match input.method {
        HttpMethod::Get => Method::GET,
        HttpMethod::Head => Method::HEAD,
        _ => return Err(forbidden()),
    };
    let slot = fetchSlots
        .try_acquire()
        .map_err(|_| failure(429, "BUSY", "Too many fetches"))?;
    timeout(Duration::from_secs(20), async {
        let host = url.host_str().ok_or_else(forbidden)?;
        let port = url.port_or_known_default().ok_or_else(forbidden)?;
        let (_slot, addresses) = if let Ok(ip) = host.parse::<IpAddr>() {
            (slot, vec![SocketAddr::new(ip, port)])
        } else {
            // Absolute name: never expand a relative name against local DNS search suffixes.
            let name = format!("{host}.");
            // System DNS may outlive cancellation. Keep its permit until the resolver returns;
            // only the live requesting future can use the answer to open an HTTPS connection.
            spawn_blocking(move || {
                (name.as_str(), port).to_socket_addrs()
                    .map(|ips| (slot, ips.take(65).collect::<Vec<_>>()))
            }).await.map_err(|_| upstream())?.map_err(|_| upstream())?
        };
        let addresses = publicCandidates(addresses)?;
        // One fresh client: all candidate connections use these addresses; TLS/SNI still verify the hostname.
        let client = Client::builder().no_proxy().https_only(true).redirect(redirect::Policy::none())
            .no_gzip().no_brotli().no_deflate().no_zstd().http1_only().resolve_to_addrs(host, &addresses)
            .build().map_err(|_| upstream())?;
        let mut request = client.request(method, url).header("accept-encoding", "identity");
        for (name, value) in input.headers {
            if ["accept", "accept-language"].iter().any(|allowed| name.eq_ignore_ascii_case(allowed)) {
                request = request.header(name, value);
            }
        }
        let mut response = request.send().await.map_err(|_| upstream())?;
        if !response.remote_addr().is_some_and(|actual| addresses.contains(&actual)) {
            return Err(forbidden());
        }
        if response.status().is_redirection() {
            return Err(failure(403, "REDIRECT_DENIED", "Redirects are not allowed"));
        }
        let tooLarge = || failure(413, "BODY_LIMIT", "Fetch response exceeds limit");
        if response.content_length().is_some_and(|size| size > maxBody as u64) { return Err(tooLarge()); }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| upstream())? {
            if chunk.len() > maxBody - body.len() { return Err(tooLarge()); }
            body.extend_from_slice(&chunk);
        }
        let mut headers = serde_json::Map::new();
        if let Some(mime) = response.headers().get("content-type").and_then(|v| v.to_str().ok()) {
            headers.insert("content-type".into(), json!(mime));
        }
        Ok(json!({"status":response.status().as_u16(), "headers":headers, "body":STANDARD.encode(body)}))
    }).await.map_err(|_| failure(504, "TIMEOUT", "Fetch timed out"))?
}
