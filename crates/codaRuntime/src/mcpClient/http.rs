//! HTTP 客户端与 Streamable HTTP 传输。配置的请求头原样发送，重定向只跟随同源地址。
use super::config::{Pairs, header};
use reqwest::header::{HeaderMap, HeaderName};
use rmcp::transport::{
    StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
};
use rustls_platform_verifier::BuilderVerifierExt;
use std::{sync::Arc, time::Duration};

const redirectLimit: usize = 10;
const connectTimeout: Duration = Duration::from_secs(15);
/// 这些头由传输自身填写，配置中的同名值与旧客户端一样不起作用。
const transportHeaders: &[&str] = &[
    "accept",
    "mcp-session-id",
    "mcp-protocol-version",
    "last-event-id",
];

pub(super) fn client() -> Result<reqwest::Client, String> {
    // 与旧 Bun 客户端一样信任操作系统的证书库（含企业根证书、本机自签根）；密码套件用 ring，不引入 aws-lc。
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| error.to_string())?
    .with_platform_verifier()
    .map_err(|error| error.to_string())?
    .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(connectTimeout)
        .pool_max_idle_per_host(0)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let sameOrigin = attempt
                .previous()
                .first()
                .is_some_and(|first| first.origin() == attempt.url().origin());
            if sameOrigin && attempt.previous().len() <= redirectLimit {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|error| error.to_string())
}

pub(super) fn headers(pairs: Option<&Pairs>) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in pairs.into_iter().flatten() {
        // 配置已经过同一规则校验。
        if let Some((name, value)) = header(name, value) {
            map.append(name, value);
        }
    }
    map
}

pub(super) fn streamable(
    url: &str,
    pairs: Option<&Pairs>,
) -> Result<StreamableHttpClientTransport<reqwest::Client>, String> {
    let custom = headers(pairs)
        .iter()
        .filter(|(name, _)| !transportHeaders.contains(&name.as_str()))
        .map(|(name, value): (&HeaderName, _)| (name.clone(), value.clone()))
        .collect();
    let config = StreamableHttpClientTransportConfig::with_uri(url.to_owned())
        .custom_headers(custom)
        // ACT: 会话过期时报错并在下次使用时重连，不自动重放可能有副作用的请求。
        .reinit_on_expired_session(false);
    Ok(StreamableHttpClientTransport::with_client(
        client()?,
        config,
    ))
}
