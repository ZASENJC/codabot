//! 程序包下载公共件：只走 HTTPS、限定重定向目标、边下边算 SHA-256。FFmpeg 与 Harness 内核管理共用；
//! 摘要是否匹配由调用方核对。
use coda_host::{publicIp, publicName};
use reqwest::{Client, redirect};
use rustls_platform_verifier::BuilderVerifierExt;
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, io::Write, net::IpAddr, path::Path, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use url::Host;

const maxRedirects: usize = 10;

fn canonicalIp(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

pub(super) fn downloadClient() -> Result<Client, String> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| "无法初始化下载 TLS 配置".to_owned())?
    .with_platform_verifier()
    .map_err(|_| "无法初始化下载证书校验".to_owned())?
    .with_no_client_auth();
    let policy = redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= maxRedirects {
            return attempt.error("下载重定向次数过多");
        }
        let url = attempt.url();
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            return attempt.error("下载源重定向目标无效");
        }
        let allowedHost = match url.host() {
            Some(Host::Ipv4(ip)) => publicIp(ip.into()),
            Some(Host::Ipv6(ip)) => publicIp(canonicalIp(ip.into())),
            Some(Host::Domain(domain)) => {
                publicName(&domain.trim_end_matches('.').to_ascii_lowercase())
            }
            None => false,
        };
        if !allowedHost {
            return attempt.error("下载源重定向到不允许的地址");
        }
        attempt.follow()
    });
    Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(policy)
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "无法初始化下载客户端".to_owned())
}

/// 下载到新文件 `target`，返回（SHA-256 十六进制，字节数，声明的总大小）。
pub(super) async fn fetchFile(
    client: &Client,
    url: &str,
    label: &str,
    target: &Path,
    maxBytes: u64,
    cancel: &CancellationToken,
    report: impl Fn(u64, Option<u64>),
) -> Result<(String, u64, Option<u64>), String> {
    let mut response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err("已取消".to_owned()),
        res = client.get(url).send() => res.map_err(|e| format!("{label} 下载失败：{e}"))?,
    };
    if !response.status().is_success() {
        return Err(format!("{label} 下载失败（HTTP {}）", response.status().as_u16()));
    }
    let total = response.content_length().filter(|&n| n > 0);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut received: u64 = 0;
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("已取消".to_owned()),
            chunk = response.chunk() => chunk.map_err(|e| format!("{label} 下载失败：{e}"))?,
        };
        let Some(chunk) = next else { break };
        received = received.saturating_add(chunk.len() as u64);
        if received > maxBytes {
            return Err("下载文件超过允许大小".to_owned());
        }
        hasher.update(&chunk);
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        report(received, total);
    }
    Ok((format!("{:x}", hasher.finalize()), received, total))
}
