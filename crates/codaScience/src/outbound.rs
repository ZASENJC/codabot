use crate::error::{ScienceError, ScienceResult};
use coda_core::origin::resolvePublicAddresses;
use reqwest::{
    Client, Response,
    header::{ACCEPT, CONTENT_TYPE, LOCATION, USER_AGENT},
    redirect::Policy,
};
use rustls_platform_verifier::BuilderVerifierExt;
use serde::de::DeserializeOwned;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

pub const connectTimeout: Duration = Duration::from_secs(15);
pub const apiRequestTimeout: Duration = Duration::from_secs(30);
pub const pdfDownloadTimeout: Duration = Duration::from_secs(120);
pub const maxApiResponseBytes: usize = 8 * 1024 * 1024;
pub const maxPdfDownloadBytes: usize = 80 * 1024 * 1024;
pub const maxPdfRedirectHops: usize = 5;

const scienceUserAgent: &str = "CodaScience/0.1 (Academic Research Client; https://codabot.app)";

#[derive(Clone)]
pub struct ScienceOutbound {
    tlsConfig: Arc<rustls::ClientConfig>,
}

impl ScienceOutbound {
    pub fn new() -> ScienceResult<Self> {
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .and_then(|builder| builder.with_platform_verifier())
        .map_err(|_| ScienceError::unavailable("无法初始化安全出站 TLS 配置"))?
        .with_no_client_auth();
        Ok(Self {
            tlsConfig: Arc::new(tls),
        })
    }

    async fn buildPinnedClient(
        &self,
        rawUrl: &str,
        timeout: Duration,
    ) -> ScienceResult<(Url, Client)> {
        let url = Url::parse(rawUrl)?;
        if url.scheme() != "https" {
            return Err(ScienceError::forbidden("学术出站请求仅允许 https:// 协议"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(ScienceError::forbidden("学术出站 URL 不允许携带用户名或密码"));
        }
        let host = match url.host() {
            Some(Host::Domain(domain)) => domain.to_owned(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => format!("[{ip}]"),
            None => return Err(ScienceError::bad("URL 缺少主机名")),
        };
        let port = url
            .port_or_known_default()
            .filter(|&p| p > 0)
            .ok_or_else(|| ScienceError::bad("URL 端口无效"))?;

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
            .map_err(|err| ScienceError::unavailable(format!("构建安全 HTTP 客户端失败：{err}")))?;

        Ok((url, client))
    }

    pub async fn getApiBytes(
        &self,
        url: &str,
        accept: Option<&str>,
        cancel: &CancellationToken,
    ) -> ScienceResult<Vec<u8>> {
        if cancel.is_cancelled() {
            return Err(ScienceError::cancelled());
        }
        let (parsed, client) = self.buildPinnedClient(url, apiRequestTimeout).await?;
        let mut req = client.get(parsed).header(USER_AGENT, scienceUserAgent);
        if let Some(acc) = accept {
            req = req.header(ACCEPT, acc);
        }

        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ScienceError::cancelled()),
            res = req.send() => res.map_err(mapReqwestError)?,
        };

        checkHttpStatus(&response)?;
        readBoundedBody(response, maxApiResponseBytes, cancel).await
    }

    pub async fn getApiText(
        &self,
        url: &str,
        accept: Option<&str>,
        cancel: &CancellationToken,
    ) -> ScienceResult<String> {
        let bytes = self.getApiBytes(url, accept, cancel).await?;
        String::from_utf8(bytes)
            .map_err(|_| ScienceError::badGateway("上游学术接口返回非 UTF-8 文本"))
    }

    pub async fn getApiJson<T: DeserializeOwned>(
        &self,
        url: &str,
        cancel: &CancellationToken,
    ) -> ScienceResult<T> {
        let bytes = self
            .getApiBytes(url, Some("application/json"), cancel)
            .await?;
        serde_json::from_slice(&bytes)
            .map_err(|err| ScienceError::badGateway(format!("学术接口 JSON 格式无效：{err}")))
    }

    /// 开放获取 PDF/全文下载：允许最多 5 跳 HTTPS 重定向，每一跳均重新核验 https:// 与公网单播 IP。
    pub async fn downloadOpenAccessPdf(
        &self,
        initialUrl: &str,
        cancel: &CancellationToken,
    ) -> ScienceResult<(Vec<u8>, String)> {
        let deadline = Instant::now() + pdfDownloadTimeout;
        let mut currentUrl = initialUrl.to_owned();

        for hop in 0..=maxPdfRedirectHops {
            if cancel.is_cancelled() {
                return Err(ScienceError::cancelled());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ScienceError::timeout("下载开放全文超时"));
            }
            let (parsed, client) = self.buildPinnedClient(&currentUrl, remaining).await?;
            let req = client
                .get(parsed.clone())
                .header(USER_AGENT, scienceUserAgent)
                .header(ACCEPT, "application/pdf, application/octet-stream;q=0.9, */*;q=0.5");

            let response = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(ScienceError::cancelled()),
                res = req.send() => res.map_err(mapReqwestError)?,
            };

            let status = response.status();
            if status.is_redirection() {
                if hop >= maxPdfRedirectHops {
                    return Err(ScienceError::badGateway("开放全文重定向次数超过 5 跳上限"));
                }
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| ScienceError::badGateway("重定向响应缺少 Location"))?;
                let nextUrl = parsed
                    .join(location)
                    .map_err(|_| ScienceError::badGateway("重定向目标 URL 无效"))?;
                if nextUrl.scheme() != "https" {
                    return Err(ScienceError::forbidden("拒绝跟随非 HTTPS 的重定向目标"));
                }
                currentUrl = nextUrl.to_string();
                continue;
            }

            checkHttpStatus(&response)?;
            let contentType = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let bytes = readBoundedBody(response, maxPdfDownloadBytes, cancel).await?;
            let hasPdfHeader = bytes
                .windows(5)
                .take(1024)
                .any(|w| w == b"%PDF-");
            if !hasPdfHeader {
                if contentType.contains("text/html") {
                    return Err(ScienceError::forbidden(
                        "目标链接返回网页或验证页而非开放获取 PDF（请通过 Zotero 或本地 PDF 导入）",
                    ));
                }
                return Err(ScienceError::badGateway("下载结果不是有效的 PDF 文件"));
            }
            return Ok((bytes, currentUrl));
        }

        Err(ScienceError::badGateway("开放全文下载超过重定向上限"))
    }
}

fn checkHttpStatus(response: &Response) -> ScienceResult<()> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let code = status.as_u16();
    match code {
        400 => Err(ScienceError::bad("学术信源拒绝请求参数")),
        401 | 403 => Err(ScienceError::forbidden(
            "目标学术资源拒绝访问或需要订阅权限（请通过 Zotero 导入）",
        )),
        404 => Err(ScienceError::notFound("目标学术文献或接口未找到")),
        429 => Err(ScienceError::rateLimited("学术信源请求过于频繁，请稍后重试")),
        500..=599 => Err(ScienceError::unavailable(format!(
            "学术信源服务暂时不可用（HTTP {code}）"
        ))),
        _ => Err(ScienceError::badGateway(format!(
            "学术信源返回异常状态码 HTTP {code}"
        ))),
    }
}

async fn readBoundedBody(
    mut response: Response,
    limit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<u8>> {
    if let Some(len) = response.content_length()
        && len > limit as u64
    {
        return Err(ScienceError::tooLarge(format!(
            "响应体积（{len} B）超过安全上限（{limit} B）"
        )));
    }
    let mut buf = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ScienceError::cancelled()),
            c = response.chunk() => c.map_err(mapReqwestError)?,
        };
        let Some(chunk) = chunk else {
            break;
        };
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(ScienceError::tooLarge("响应体超过允许的最大字节限制"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn mapReqwestError(err: reqwest::Error) -> ScienceError {
    if err.is_timeout() {
        ScienceError::timeout("请求学术信源超时")
    } else if err.is_connect() {
        ScienceError::unavailable(format!("连接学术信源失败：{err}"))
    } else {
        ScienceError::badGateway(format!("学术网络请求失败：{err}"))
    }
}
