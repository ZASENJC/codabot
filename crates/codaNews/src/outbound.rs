use crate::error::{NewsError, NewsResult};
use coda_core::origin::resolvePublicAddresses;
use reqwest::{
    Client, Response,
    header::{ACCEPT, CONTENT_TYPE, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, LOCATION, USER_AGENT},
    redirect::Policy,
};
use rustls_platform_verifier::BuilderVerifierExt;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

pub const connectTimeout: Duration = Duration::from_secs(10);
pub const requestTimeout: Duration = Duration::from_secs(20);
pub const maxNewsResponseBytes: usize = 4 * 1024 * 1024;
pub const maxRedirectHops: usize = 5;

const newsUserAgent: &str = "CodaNews/0.1 (+https://codabot.app)";

#[derive(Debug, Clone, Copy, Default)]
pub struct FetchHeaders<'a> {
    pub accept: Option<&'a str>,
    pub ifNoneMatch: Option<&'a str>,
    pub ifModifiedSince: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub enum FetchOutcome {
    Ok {
        bytes: Vec<u8>,
        contentType: Option<String>,
        finalUrl: String,
        etag: Option<String>,
        lastModified: Option<String>,
    },
    NotModified,
}

#[derive(Clone)]
pub struct NewsOutbound {
    tlsConfig: Arc<rustls::ClientConfig>,
}

impl NewsOutbound {
    pub fn new() -> NewsResult<Self> {
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .and_then(|builder| builder.with_platform_verifier())
        .map_err(|_| NewsError::unavailable("UPSTREAM_UNAVAILABLE", "无法初始化安全出站 TLS 配置"))?
        .with_no_client_auth();
        Ok(Self {
            tlsConfig: Arc::new(tls),
        })
    }

    async fn buildPinnedPublicClient(
        &self,
        rawUrl: &str,
        timeout: Duration,
    ) -> NewsResult<(Url, Client)> {
        let url = Url::parse(rawUrl)?;
        if url.scheme() != "https" {
            return Err(NewsError::invalidUrl("资讯出站请求仅允许 https:// 协议"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(NewsError::invalidUrl("资讯出站 URL 不允许携带用户名或密码"));
        }
        let host = match url.host() {
            Some(Host::Domain(domain)) => domain.to_owned(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => format!("[{ip}]"),
            None => return Err(NewsError::invalidUrl("URL 缺少主机名")),
        };
        let port = url
            .port_or_known_default()
            .filter(|&p| p > 0)
            .ok_or_else(|| NewsError::invalidUrl("URL 端口无效"))?;

        let hostForPin = host.trim_start_matches('[').trim_end_matches(']').to_owned();
        let addrs = resolvePublicAddresses(&hostForPin, port).await?;

        let client = Client::builder()
            .tls_backend_preconfigured((*self.tlsConfig).clone())
            .connect_timeout(connectTimeout)
            .timeout(timeout)
            .pool_max_idle_per_host(0)
            .no_proxy()
            .redirect(Policy::none())
            .resolve_to_addrs(&hostForPin, &addrs)
            .build()
            .map_err(|err| {
                NewsError::unavailable("UPSTREAM_UNAVAILABLE", format!("构建安全 HTTP 客户端失败：{err}"))
            })?;

        Ok((url, client))
    }

    /// 公开网络抓包：强制 `https://`、禁凭据、DNS 锁定公网单播 IP、最多 5 跳手工重定向（每跳重验）、4 MiB 上限。
    pub async fn fetchPublic(
        &self,
        initialUrl: &str,
        headers: FetchHeaders<'_>,
        cancel: &CancellationToken,
    ) -> NewsResult<FetchOutcome> {
        let deadline = Instant::now() + requestTimeout;
        let mut currentUrl = initialUrl.to_owned();

        for hop in 0..=maxRedirectHops {
            if cancel.is_cancelled() {
                return Err(NewsError::cancelled());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(NewsError::timeout("请求目标站点超时"));
            }

            let (parsed, client) = self.buildPinnedPublicClient(&currentUrl, remaining).await?;
            let mut req = client.get(parsed.clone()).header(USER_AGENT, newsUserAgent);
            if let Some(accept) = headers.accept {
                req = req.header(ACCEPT, accept);
            }
            if let Some(etag) = headers.ifNoneMatch {
                req = req.header(IF_NONE_MATCH, etag);
            }
            if let Some(ims) = headers.ifModifiedSince {
                req = req.header(IF_MODIFIED_SINCE, ims);
            }

            let response = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(NewsError::cancelled()),
                res = req.send() => res.map_err(mapReqwestError)?,
            };

            let status = response.status();
            if status == reqwest::StatusCode::NOT_MODIFIED {
                return Ok(FetchOutcome::NotModified);
            }
            if status.is_redirection() {
                if hop >= maxRedirectHops {
                    return Err(NewsError::badGateway(
                        "UPSTREAM_REDIRECT_REJECTED",
                        "目标站点重定向次数超过 5 跳上限",
                    ));
                }
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        NewsError::badGateway("UPSTREAM_REDIRECT_REJECTED", "重定向响应缺少 Location")
                    })?;
                let nextUrl = parsed.join(location).map_err(|_| {
                    NewsError::badGateway("UPSTREAM_REDIRECT_REJECTED", "重定向目标 URL 无效")
                })?;
                if nextUrl.scheme() != "https" {
                    return Err(NewsError::badGateway(
                        "UPSTREAM_REDIRECT_REJECTED",
                        "拒绝跟随非 HTTPS 的重定向目标",
                    ));
                }
                if !nextUrl.username().is_empty() || nextUrl.password().is_some() {
                    return Err(NewsError::badGateway(
                        "UPSTREAM_REDIRECT_REJECTED",
                        "拒绝跟随包含凭据的重定向目标",
                    ));
                }
                currentUrl = nextUrl.to_string();
                continue;
            }

            checkHttpStatus(&response)?;
            let contentType = headerValue(&response, CONTENT_TYPE);
            let etag = headerValue(&response, ETAG);
            let lastModified = headerValue(&response, LAST_MODIFIED);
            let bytes = readBoundedBody(response, maxNewsResponseBytes, cancel).await?;
            return Ok(FetchOutcome::Ok {
                bytes,
                contentType,
                finalUrl: currentUrl,
                etag,
                lastModified,
            });
        }

        Err(NewsError::badGateway(
            "UPSTREAM_REDIRECT_REJECTED",
            "请求超过最大重定向次数限制",
        ))
    }

    /// 请求云端聚合服务：仅当 `baseUrl` 显式配置为本机回环地址（用于本地 `wrangler dev` 联调）时允许 `http://`（禁用重定向），
    /// 否则严格委托给 `fetchPublic`（`https://` + 公网 IP 锁定）。
    pub async fn fetchCloud(
        &self,
        baseUrl: &str,
        pathAndQuery: &str,
        headers: FetchHeaders<'_>,
        cancel: &CancellationToken,
    ) -> NewsResult<FetchOutcome> {
        let trimmedBase = baseUrl.trim().trim_end_matches('/');
        let rel = if pathAndQuery.starts_with('/') {
            pathAndQuery.to_owned()
        } else {
            format!("/{pathAndQuery}")
        };
        let targetUrl = format!("{trimmedBase}{rel}");

        let baseParsed = Url::parse(trimmedBase)?;
        if isExplicitLoopbackHttp(&baseParsed) {
            if cancel.is_cancelled() {
                return Err(NewsError::cancelled());
            }
            if !baseParsed.username().is_empty() || baseParsed.password().is_some() {
                return Err(NewsError::invalidUrl("云端地址不允许携带用户名或密码"));
            }
            let targetParsed = Url::parse(&targetUrl)?;
            if !isExplicitLoopbackHttp(&targetParsed) {
                return Err(NewsError::ssrfBlocked("非法的本地云端目标地址"));
            }

            let client = Client::builder()
                .tls_backend_preconfigured((*self.tlsConfig).clone())
                .connect_timeout(connectTimeout)
                .timeout(requestTimeout)
                .pool_max_idle_per_host(0)
                .no_proxy()
                .redirect(Policy::none())
                .build()
                .map_err(|err| {
                    NewsError::unavailable(
                        "UPSTREAM_UNAVAILABLE",
                        format!("构建本地云端客户端失败：{err}"),
                    )
                })?;

            let mut req = client.get(targetParsed).header(USER_AGENT, newsUserAgent);
            if let Some(accept) = headers.accept {
                req = req.header(ACCEPT, accept);
            }
            if let Some(etag) = headers.ifNoneMatch {
                req = req.header(IF_NONE_MATCH, etag);
            }
            if let Some(ims) = headers.ifModifiedSince {
                req = req.header(IF_MODIFIED_SINCE, ims);
            }

            let response = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(NewsError::cancelled()),
                res = req.send() => res.map_err(mapReqwestError)?,
            };

            let status = response.status();
            if status == reqwest::StatusCode::NOT_MODIFIED {
                return Ok(FetchOutcome::NotModified);
            }
            if status.is_redirection() {
                return Err(NewsError::badGateway(
                    "UPSTREAM_REDIRECT_REJECTED",
                    "本地回环云端服务禁止重定向",
                ));
            }
            checkHttpStatus(&response)?;
            let contentType = headerValue(&response, CONTENT_TYPE);
            let etag = headerValue(&response, ETAG);
            let lastModified = headerValue(&response, LAST_MODIFIED);
            let bytes = readBoundedBody(response, maxNewsResponseBytes, cancel).await?;
            return Ok(FetchOutcome::Ok {
                bytes,
                contentType,
                finalUrl: targetUrl,
                etag,
                lastModified,
            });
        }

        self.fetchPublic(&targetUrl, headers, cancel).await
    }
}

pub fn isExplicitLoopbackHttp(url: &Url) -> bool {
    if url.scheme() != "http" {
        return false;
    }
    match url.host() {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn headerValue(response: &Response, name: reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn checkHttpStatus(response: &Response) -> NewsResult<()> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let code = status.as_u16();
    match code {
        400 => Err(NewsError::bad("上游资讯源拒绝请求参数")),
        401 | 403 => Err(NewsError::forbidden("目标资讯源拒绝访问或需要权限")),
        404 => Err(NewsError::notFound("NOT_FOUND", "目标资讯或订阅源未找到")),
        429 => Err(NewsError::rateLimited("COOLDOWN", "目标资讯源请求过于频繁，请稍后重试")),
        500..=599 => Err(NewsError::unavailable(
            "UPSTREAM_UNAVAILABLE",
            format!("目标资讯源暂时不可用（HTTP {code}）"),
        )),
        _ => Err(NewsError::badGateway(
            "UPSTREAM_UNAVAILABLE",
            format!("目标资讯源返回异常状态码 HTTP {code}"),
        )),
    }
}

async fn readBoundedBody(
    mut response: Response,
    limit: usize,
    cancel: &CancellationToken,
) -> NewsResult<Vec<u8>> {
    if let Some(len) = response.content_length()
        && len > limit as u64
    {
        return Err(NewsError::tooLarge(
            "UPSTREAM_RESPONSE_TOO_LARGE",
            format!("响应体积（{len} B）超过安全上限（{limit} B）"),
        ));
    }
    let mut buf = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(NewsError::cancelled()),
            c = response.chunk() => c.map_err(mapReqwestError)?,
        };
        let Some(chunk) = chunk else {
            break;
        };
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(NewsError::tooLarge(
                "UPSTREAM_RESPONSE_TOO_LARGE",
                "响应体超过 4 MiB 安全限制",
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn mapReqwestError(err: reqwest::Error) -> NewsError {
    if err.is_timeout() {
        NewsError::timeout("请求资讯源超时")
    } else if err.is_connect() {
        NewsError::unavailable("UPSTREAM_UNAVAILABLE", format!("连接资讯源失败：{err}"))
    } else {
        NewsError::badGateway("UPSTREAM_UNAVAILABLE", format!("资讯网络请求失败：{err}"))
    }
}
