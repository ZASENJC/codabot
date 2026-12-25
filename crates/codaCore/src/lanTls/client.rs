//! Outbound Rustls 1.2+ + Hyper HTTP/1.1 client primitives shared by desktop remote-client
//! direct pairing (`lanTls`) and same-account relay (`desktopAccount`).
//!
//! Security invariants:
//! - TLS 1.2+ handshake and certificate verification complete strictly BEFORE any HTTP request
//!   headers, credentials, or body bytes are transmitted;
//! - Never follows HTTP 3xx redirects automatically;
//! - System-CA HTTPS endpoints resolve via `origin::resolvePublicAddresses` (blocking loopback,
//!   private, link-local, and unverified fake-IP SSRF) and pin TCP connections to those public IPs;
//! - Optional credential-echo filtering rejects response headers or chunks echoing outbound secrets.
#![allow(non_snake_case, non_upper_case_globals)]

use super::cert::{self, ParsedLanCert};
use crate::origin;
use axum::body::Body;
use bytes::Bytes;
use hyper::{
    HeaderMap, Method, StatusCode,
    body::{Body as HyperBodyTrait, Frame, Incoming},
    client::conn::http1,
};
use hyper_util::rt::TokioIo;
use memchr::memmem;
use ring::digest::{self, SHA256};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as RustlsError, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{ring::default_provider, verify_tls12_signature, verify_tls13_signature},
};
use rustls_pki_types::{CertificateDer, ServerName, UnixTime};
use std::{
    fmt, io,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{net::TcpStream, sync::mpsc, time::timeout};
use tokio_rustls::TlsConnector;
use url::Url;
use webpki::EndEntityCert;
use zeroize::Zeroizing;

#[derive(Debug, Clone)]
pub struct ClientTlsError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    /// 为真表示连接在发送任何 HTTP 请求字节前失败（TCP/DNS/TLS 阶段），可安全回退而无写副作用。
    pub beforeRequestSent: bool,
}

impl ClientTlsError {
    pub fn badRequest(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: "INVALID_REQUEST",
            message: message.into(),
            beforeRequestSent: true,
        }
    }

    pub fn badGateway(message: impl Into<String>, beforeRequestSent: bool) -> Self {
        Self {
            status: 502,
            code: "BAD_GATEWAY",
            message: message.into(),
            beforeRequestSent,
        }
    }

    pub fn unavailable(
        code: &'static str,
        message: impl Into<String>,
        beforeRequestSent: bool,
    ) -> Self {
        Self {
            status: 503,
            code,
            message: message.into(),
            beforeRequestSent,
        }
    }
}

impl fmt::Display for ClientTlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{} {}] {}", self.status, self.code, self.message)
    }
}

impl std::error::Error for ClientTlsError {}

#[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
#[derive(Debug, Clone)]
pub enum DirectTlsInspection {
    Pinned {
        certPem: String,
        certDer: Vec<u8>,
        serverName: String,
        fingerprint256: String,
        shortFingerprint: String,
    },
    SystemCa {
        fingerprint256: String,
        shortFingerprint: String,
    },
}

#[derive(Clone)]
pub enum OutboundTlsTarget {
    Pinned {
        certDer: Vec<u8>,
        expectedSha256: [u8; 32],
        serverName: String,
    },
    SystemCa {
        caVerifier: Arc<dyn ServerCertVerifier>,
    },
}

pub enum ProxyRequestBody {
    Buffered(Bytes),
    Stream(Body),
}

impl ProxyRequestBody {
    pub fn isEmpty(&self) -> bool {
        matches!(self, Self::Buffered(b) if b.is_empty())
    }

    pub fn isBuffered(&self) -> bool {
        matches!(self, Self::Buffered(_))
    }

    pub fn bufferedLen(&self) -> Option<usize> {
        match self {
            Self::Buffered(b) => Some(b.len()),
            Self::Stream(_) => None,
        }
    }

    pub fn tryClone(&self) -> Option<Self> {
        match self {
            Self::Buffered(b) => Some(Self::Buffered(b.clone())),
            Self::Stream(_) => None,
        }
    }
}

enum OutboundHyperBody {
    Buffered(Option<Bytes>),
    Stream(Body),
}

impl HyperBodyTrait for OutboundHyperBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match &mut *self {
            Self::Buffered(slot) => match slot.take() {
                Some(b) if !b.is_empty() => Poll::Ready(Some(Ok(Frame::data(b)))),
                _ => Poll::Ready(None),
            },
            Self::Stream(body) => Pin::new(body).poll_frame(cx),
        }
    }
}

fn isPublicHttpsHostname(hostname: &str) -> bool {
    let lower = hostname.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower.parse::<IpAddr>().is_ok()
        || lower.starts_with('[')
        || lower == "localhost"
        || lower.ends_with(".local")
        || lower.ends_with(".lan")
    {
        return false;
    }
    lower.contains('.')
}

struct PinnedCertVerifier {
    expectedServerName: ServerName<'static>,
    expectedDer: Vec<u8>,
    expectedSha256: [u8; 32],
}

impl fmt::Debug for PinnedCertVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinnedCertVerifier")
            .field("expectedServerName", &self.expectedServerName)
            .finish()
    }
}

impl ServerCertVerifier for PinnedCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        if server_name != &self.expectedServerName {
            return Err(RustlsError::InvalidCertificate(
                rustls::CertificateError::NotValidForName,
            ));
        }
        let actualDigest = digest::digest(&SHA256, end_entity.as_ref());
        let mut diff = 0u8;
        for (&a, &b) in actualDigest.as_ref().iter().zip(self.expectedSha256.iter()) {
            diff |= a ^ b;
        }
        if std::hint::black_box(diff) != 0 || end_entity.as_ref() != self.expectedDer.as_slice() {
            return Err(RustlsError::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ));
        }
        let cert = EndEntityCert::try_from(end_entity)
            .map_err(|_| RustlsError::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
        let anchor = webpki::anchor_from_trusted_cert(end_entity)
            .map_err(|_| RustlsError::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
        cert.verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &[anchor],
            &[],
            now,
            webpki::KeyUsage::server_auth(),
            None,
            None,
        )
        .map_err(|_| RustlsError::InvalidCertificate(rustls::CertificateError::Expired))?;
        cert.verify_is_valid_for_subject_name(&self.expectedServerName)
            .map_err(|_| {
                RustlsError::InvalidCertificate(rustls::CertificateError::NotValidForName)
            })?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
struct InspectCertVerifier {
    caVerifier: Arc<dyn ServerCertVerifier>,
    isPublicHost: bool,
    expectedFingerprint: Option<String>,
    result: Mutex<Option<Result<DirectTlsInspection, ClientTlsError>>>,
}

impl fmt::Debug for InspectCertVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InspectCertVerifier")
            .field("isPublicHost", &self.isPublicHost)
            .finish()
    }
}

impl ServerCertVerifier for InspectCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        let peerDer = end_entity.as_ref();
        let peerFp = cert::sha256Hex(peerDer);
        let shortFingerprint = cert::formatShortFingerprint(&peerFp);
        let directCert: Option<ParsedLanCert> =
            cert::parseAndVerifyDirectCertDer(peerDer, self.expectedFingerprint.as_deref()).ok();
        let caAuthorized = self.isPublicHost
            && self
                .caVerifier
                .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
                .is_ok();

        let decided = if self.expectedFingerprint.is_some() {
            if let Some(parsed) = directCert {
                Ok(DirectTlsInspection::Pinned {
                    certPem: cert::encodeCertPem(&parsed.der),
                    certDer: parsed.der,
                    serverName: parsed.serverName,
                    fingerprint256: parsed.fingerprint,
                    shortFingerprint: parsed.shortFingerprint,
                })
            } else if caAuthorized {
                Ok(DirectTlsInspection::SystemCa {
                    fingerprint256: peerFp,
                    shortFingerprint,
                })
            } else {
                Err(ClientTlsError::badGateway(
                    "服务器 TLS 证书指纹与二维码不匹配，已阻止连接",
                    true,
                ))
            }
        } else if let Some(parsed) = directCert {
            Ok(DirectTlsInspection::Pinned {
                certPem: cert::encodeCertPem(&parsed.der),
                certDer: parsed.der,
                serverName: parsed.serverName,
                fingerprint256: parsed.fingerprint,
                shortFingerprint: parsed.shortFingerprint,
            })
        } else if caAuthorized {
            Ok(DirectTlsInspection::SystemCa {
                fingerprint256: peerFp,
                shortFingerprint,
            })
        } else {
            Err(ClientTlsError::badGateway(
                "服务器 TLS 证书不受信任，请检查连接地址或重新生成配对码",
                true,
            ))
        };

        let ok = decided.is_ok();
        if let Ok(mut slot) = self.result.lock() {
            *slot = Some(decided);
        }
        if ok {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(RustlsError::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn parseTargetHostPort(url: &Url) -> Result<(String, u16), ClientTlsError> {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err(ClientTlsError::badRequest("设备互联仅允许 HTTPS 加密连接"));
    }
    let port = url
        .port_or_known_default()
        .filter(|&p| p >= 1)
        .ok_or_else(|| ClientTlsError::badRequest("连接端口无效"))?;
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| ClientTlsError::badRequest("连接地址无效"))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    Ok((host, port))
}

async fn connectAddresses(
    addresses: &[SocketAddr],
    connectTimeout: Duration,
) -> Result<TcpStream, ClientTlsError> {
    if addresses.is_empty() {
        return Err(ClientTlsError::unavailable(
            "CONNECT_FAILED",
            "无法连接服务器",
            true,
        ));
    }
    let deadline = tokio::time::Instant::now() + connectTimeout;
    let mut lastErr = None;
    for &addr in addresses {
        let Some(remaining) = deadline.checked_duration_since(tokio::time::Instant::now()) else {
            return Err(ClientTlsError::unavailable(
                "CONNECT_TIMEOUT",
                "连接服务器超时",
                true,
            ));
        };
        match timeout(remaining, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(err)) => lastErr = Some(err),
            Err(_) => {
                return Err(ClientTlsError::unavailable(
                    "CONNECT_TIMEOUT",
                    "连接服务器超时",
                    true,
                ));
            }
        }
    }
    let _ = lastErr;
    Err(ClientTlsError::unavailable(
        "CONNECT_FAILED",
        "无法连接服务器",
        true,
    ))
}

const maxDirectDnsCandidates: usize = 64;
const nonSseStreamIdleTimeout: Duration = Duration::from_secs(60);

fn isForbiddenDirectIp(ip: IpAddr) -> bool {
    match origin::canonicalIp(ip) {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_unspecified() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// 拨号前单次解析直连目标地址：允许局域网私网与公网地址，拒绝回环、未指定（0.0.0.0/::）与链路本地（169.254/16、fe80::/10）。
async fn resolveDirectAddresses(
    host: &str,
    port: u16,
    resolveTimeout: Duration,
) -> Result<Vec<SocketAddr>, ClientTlsError> {
    if port == 0 {
        return Err(ClientTlsError::badRequest("连接端口无效"));
    }
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.is_empty() {
        return Err(ClientTlsError::badRequest("连接地址无效"));
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        let canonical = origin::canonicalIp(ip);
        if isForbiddenDirectIp(canonical) {
            return Err(ClientTlsError::badRequest(
                "连接地址不允许访问本机、回环或链路本地地址",
            ));
        }
        return Ok(vec![SocketAddr::new(canonical, port)]);
    }
    if trimmed.eq_ignore_ascii_case("localhost")
        || trimmed.to_ascii_lowercase().ends_with(".localhost")
    {
        return Err(ClientTlsError::badRequest(
            "连接地址不允许访问本机、回环或链路本地地址",
        ));
    }
    let hostOwned = trimmed.to_owned();
    let resolved = timeout(
        resolveTimeout,
        tokio::task::spawn_blocking(move || {
            (hostOwned.as_str(), port)
                .to_socket_addrs()
                .map(|iter| iter.take(maxDirectDnsCandidates + 1).collect::<Vec<_>>())
        }),
    )
    .await
    .map_err(|_| ClientTlsError::unavailable("DNS_TIMEOUT", "连接服务器超时", true))?
    .map_err(|_| ClientTlsError::unavailable("DNS_UNAVAILABLE", "无法解析目标域名", true))?
    .map_err(|_| ClientTlsError::unavailable("DNS_UNAVAILABLE", "无法解析目标域名", true))?;

    if resolved.is_empty() || resolved.len() > maxDirectDnsCandidates {
        return Err(ClientTlsError::unavailable(
            "DNS_UNAVAILABLE",
            "无法解析目标域名",
            true,
        ));
    }
    let mut out = Vec::with_capacity(resolved.len());
    for addr in resolved {
        let ip = origin::canonicalIp(addr.ip());
        if isForbiddenDirectIp(ip) {
            return Err(ClientTlsError::badRequest(
                "连接地址不允许访问本机、回环或链路本地地址",
            ));
        }
        out.push(SocketAddr::new(ip, port));
    }
    Ok(out)
}

/// 按响应 `Content-Type` 决定流式转发的空闲超时：非 SSE 设 60 秒，SSE 不设（由下游断连 `tx.closed()` 立即回收）。
pub fn responseIdleTimeout(headers: &HeaderMap) -> Option<Duration> {
    let isSse = headers
        .get(hyper::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|ct| ct.trim().eq_ignore_ascii_case("text/event-stream"));
    if isSse {
        None
    } else {
        Some(nonSseStreamIdleTimeout)
    }
}

/// Complete a TLS 1.2+ handshake against a direct pairing endpoint without sending any HTTP data,
/// verifying either a pinned self-signed Coda direct cert or a public HTTPS CA cert.
#[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
pub async fn inspectDirectTlsEndpoint(
    url: &Url,
    expectedFingerprint: Option<&str>,
    caVerifier: Arc<dyn ServerCertVerifier>,
    connectTimeout: Duration,
) -> Result<DirectTlsInspection, ClientTlsError> {
    let (host, port) = parseTargetHostPort(url)?;
    let normalizedExpected = match expectedFingerprint {
        Some(raw) => {
            let bytes = cert::normalizeFingerprint256(raw)
                .ok_or_else(|| ClientTlsError::badRequest("二维码中的证书指纹无效"))?;
            let mut hex = String::with_capacity(64);
            for b in bytes {
                use std::fmt::Write as _;
                let _ = write!(&mut hex, "{b:02x}");
            }
            Some(hex)
        }
        None => None,
    };

    // 拨号前先单次解析并拦截回环/未指定/链路本地地址，再使用已校验 SocketAddr 建连，避免二次解析与换绑窗口。
    let addresses = resolveDirectAddresses(&host, port, connectTimeout).await?;

    let isPublicHost = isPublicHttpsHostname(&host);
    let serverName = ServerName::try_from(host.clone())
        .map_err(|_| ClientTlsError::badRequest("连接地址无效"))?;

    let verifier = Arc::new(InspectCertVerifier {
        caVerifier,
        isPublicHost,
        expectedFingerprint: normalizedExpected,
        result: Mutex::new(None),
    });
    let tlsConfig = ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|_| {
            ClientTlsError::unavailable("TLS_INIT_FAILED", "无法建立安全的 TLS 连接", true)
        })?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();

    let tcp = connectAddresses(&addresses, connectTimeout).await?;
    let peerIp = tcp.peer_addr().ok().map(|a| origin::canonicalIp(a.ip()));

    let handshake = timeout(
        connectTimeout,
        TlsConnector::from(Arc::new(tlsConfig)).connect(serverName, tcp),
    )
    .await;

    let recorded = verifier.result.lock().ok().and_then(|mut s| s.take());
    match handshake {
        Ok(Ok(stream)) => {
            drop(stream);
            match recorded {
                Some(Ok(DirectTlsInspection::SystemCa {
                    fingerprint256,
                    shortFingerprint,
                })) => {
                    // 仅核验本次实际连上的对端 IP 为公网且非 fake-IP，不做第二次 DNS 解析。
                    if !peerIp.is_some_and(|ip| origin::publicIp(ip) && !origin::isFakeIp(ip)) {
                        return Err(ClientTlsError::badGateway(
                            "服务器 TLS 证书不受信任，请检查连接地址或重新生成配对码",
                            true,
                        ));
                    }
                    Ok(DirectTlsInspection::SystemCa {
                        fingerprint256,
                        shortFingerprint,
                    })
                }
                Some(Ok(pinned)) => Ok(pinned),
                Some(Err(err)) => Err(err),
                None => Err(ClientTlsError::badGateway(
                    "服务器未提供有效的 TLS 证书",
                    true,
                )),
            }
        }
        Ok(Err(_)) => match recorded {
            Some(Err(err)) => Err(err),
            _ => Err(ClientTlsError::badGateway(
                "服务器 TLS 证书校验失败",
                true,
            )),
        },
        Err(_) => Err(ClientTlsError::unavailable(
            "TLS_TIMEOUT",
            "连接服务器超时",
            true,
        )),
    }
}

/// Send an HTTP/1.1 request over verified TLS 1.2+ (either pinned self-signed cert or system CA
/// with public-IP SSRF pinning). Never follows redirects automatically.
#[allow(clippy::too_many_arguments)]
pub async fn sendHttpsRequest(
    url: &Url,
    tlsTarget: OutboundTlsTarget,
    method: &Method,
    pathAndQuery: &str,
    headers: HeaderMap,
    body: ProxyRequestBody,
    connectTimeout: Duration,
    headerTimeout: Duration,
) -> Result<hyper::Response<Incoming>, ClientTlsError> {
    let (host, port) = parseTargetHostPort(url)?;

    let (tcp, tlsConfig, serverName) = match tlsTarget {
        OutboundTlsTarget::Pinned {
            certDer,
            expectedSha256,
            serverName,
        } => {
            let sni = ServerName::try_from(serverName)
                .map_err(|_| ClientTlsError::badRequest("设备 TLS 主机身份无效"))?;
            let verifier = Arc::new(PinnedCertVerifier {
                expectedServerName: sni.clone(),
                expectedDer: certDer,
                expectedSha256,
            });
            let cfg = ClientConfig::builder_with_provider(Arc::new(default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| {
                    ClientTlsError::unavailable("TLS_INIT_FAILED", "无法建立安全的 TLS 连接", true)
                })?
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_no_client_auth();
            let addresses = resolveDirectAddresses(&host, port, connectTimeout).await?;
            let tcp = connectAddresses(&addresses, connectTimeout).await?;
            (tcp, cfg, sni)
        }
        OutboundTlsTarget::SystemCa { caVerifier } => {
            if !isPublicHttpsHostname(&host) {
                return Err(ClientTlsError::badRequest(
                    "内网设备连接缺少固定 TLS 证书，请重新扫码或输入配对码配对",
                ));
            }
            let addresses = origin::resolvePublicAddresses(&host, port)
                .await
                .map_err(|err| match err {
                    origin::ResolvePublicError::Forbidden => {
                        ClientTlsError::badRequest("目标地址不允许访问内网或回环地址")
                    }
                    origin::ResolvePublicError::Unavailable(_)
                    | origin::ResolvePublicError::DohUnavailable(_) => {
                        ClientTlsError::unavailable("DNS_UNAVAILABLE", "无法解析目标域名", true)
                    }
                })?;
            let sni = ServerName::try_from(host)
                .map_err(|_| ClientTlsError::badRequest("目标主机名无效"))?;
            let cfg = ClientConfig::builder_with_provider(Arc::new(default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| {
                    ClientTlsError::unavailable("TLS_INIT_FAILED", "无法建立安全的 TLS 连接", true)
                })?
                .dangerous()
                .with_custom_certificate_verifier(caVerifier)
                .with_no_client_auth();
            let tcp = connectAddresses(&addresses, connectTimeout).await?;
            (tcp, cfg, sni)
        }
    };

    // Complete TLS handshake & peer cert verification BEFORE transmitting any HTTP bytes or token.
    let tlsStream = timeout(
        connectTimeout,
        TlsConnector::from(Arc::new(tlsConfig)).connect(serverName, tcp),
    )
    .await
    .map_err(|_| ClientTlsError::unavailable("TLS_TIMEOUT", "连接服务器超时", true))?
    .map_err(|_| ClientTlsError::badGateway("服务器 TLS 证书校验失败", true))?;

    let (mut sender, conn) = http1::handshake(TokioIo::new(tlsStream))
        .await
        .map_err(|_| {
            ClientTlsError::unavailable("HTTP_HANDSHAKE_FAILED", "无法连接服务器", true)
        })?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    sendOverHttp1(&mut sender, method, pathAndQuery, headers, body, headerTimeout).await
}

/// Send an HTTP/1.1 request to a local loopback `http://127.0.0.1|localhost|[::1]` target
/// (strictly for non-production development relay servers, aligned with `oidcAuthority::connectOrigin`).
#[cfg(any(feature = "model", feature = "desktopAccount"))]
pub async fn sendLoopbackHttpRequest(
    url: &Url,
    method: &Method,
    pathAndQuery: &str,
    headers: HeaderMap,
    body: ProxyRequestBody,
    connectTimeout: Duration,
    headerTimeout: Duration,
) -> Result<hyper::Response<Incoming>, ClientTlsError> {
    let addresses = origin::localAddresses(url)
        .filter(|_| url.scheme() == "http")
        .ok_or_else(|| ClientTlsError::badRequest("接力服务地址必须为 HTTPS 站点根地址"))?;
    let tcp = connectAddresses(&addresses, connectTimeout).await?;
    let (mut sender, conn) = http1::handshake(TokioIo::new(tcp))
        .await
        .map_err(|_| {
            ClientTlsError::unavailable("HTTP_HANDSHAKE_FAILED", "无法连接服务器", true)
        })?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    sendOverHttp1(&mut sender, method, pathAndQuery, headers, body, headerTimeout).await
}

async fn sendOverHttp1(
    sender: &mut http1::SendRequest<OutboundHyperBody>,
    method: &Method,
    pathAndQuery: &str,
    headers: HeaderMap,
    body: ProxyRequestBody,
    headerTimeout: Duration,
) -> Result<hyper::Response<Incoming>, ClientTlsError> {
    let hyperBody = match body {
        ProxyRequestBody::Buffered(b) => {
            OutboundHyperBody::Buffered((!b.is_empty()).then_some(b))
        }
        ProxyRequestBody::Stream(b) => OutboundHyperBody::Stream(b),
    };
    let mut reqBuilder = hyper::Request::builder()
        .method(method.clone())
        .uri(pathAndQuery);
    if let Some(map) = reqBuilder.headers_mut() {
        *map = headers;
    }
    let req = reqBuilder
        .body(hyperBody)
        .map_err(|_| ClientTlsError::badRequest("代理请求构造失败"))?;

    timeout(headerTimeout, sender.send_request(req))
        .await
        .map_err(|_| ClientTlsError::unavailable("REQUEST_TIMEOUT", "连接服务器超时", false))?
        .map_err(|_| ClientTlsError::unavailable("REQUEST_FAILED", "无法连接服务器", false))
}

/// Read an entire bounded JSON/text response body with strict size and timeout limits.
pub async fn readHyperBodyLimited(
    mut incoming: Incoming,
    limit: usize,
    readTimeout: Duration,
) -> Result<Vec<u8>, ClientTlsError> {
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + readTimeout;
    loop {
        let Some(remaining) = deadline.checked_duration_since(tokio::time::Instant::now()) else {
            return Err(ClientTlsError::unavailable(
                "RESPONSE_TIMEOUT",
                "连接服务器超时",
                false,
            ));
        };
        let next = timeout(
            remaining,
            std::future::poll_fn(|cx| Pin::new(&mut incoming).poll_frame(cx)),
        )
        .await
        .map_err(|_| ClientTlsError::unavailable("RESPONSE_TIMEOUT", "连接服务器超时", false))?;
        match next {
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    if out.len().saturating_add(data.len()) > limit {
                        return Err(ClientTlsError::badGateway("设备互联响应过大", false));
                    }
                    out.extend_from_slice(&data);
                }
            }
            Some(Err(_)) => {
                return Err(ClientTlsError::unavailable(
                    "RESPONSE_READ_FAILED",
                    "读取远端响应失败",
                    false,
                ));
            }
            None => return Ok(out),
        }
    }
}

struct ReceiverBody {
    rx: mpsc::Receiver<Result<Bytes, io::Error>>,
}

impl HyperBodyTrait for ReceiverBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(Ok(bytes))) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
            Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err(err))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// Convert a Hyper upstream response into an Axum `Body` stream while blocking any credential echo
/// across response headers or streaming chunks. If `idleTimeout` is `None`, SSE streams stay open
/// until upstream closes or the downstream client disconnects.
pub fn streamFilteredIncoming(
    upstream: hyper::Response<Incoming>,
    secretToBlock: Option<Zeroizing<String>>,
    idleTimeout: Option<Duration>,
) -> Result<(StatusCode, HeaderMap, Body), ClientTlsError> {
    let (parts, mut incoming) = upstream.into_parts();
    if let Some(ref secret) = secretToBlock
        && !secret.is_empty()
    {
        let secretBytes = secret.as_bytes();
        for (_, val) in parts.headers.iter() {
            if memmem::find(val.as_bytes(), secretBytes).is_some() {
                return Err(ClientTlsError::badGateway(
                    "上游响应包含敏感凭据，已拦截",
                    false,
                ));
            }
        }
    }

    let (tx, rx) = mpsc::channel::<Result<Bytes, io::Error>>(16);
    tokio::spawn(async move {
        let holdbackLen = secretToBlock
            .as_ref()
            .map_or(0, |s| s.len().saturating_sub(1));
        let mut tail: Vec<u8> = Vec::with_capacity(holdbackLen);

        loop {
            let pollNext = async {
                let pollFut = std::future::poll_fn(|cx| Pin::new(&mut incoming).poll_frame(cx));
                match idleTimeout {
                    Some(dur) => match timeout(dur, pollFut).await {
                        Ok(frame) => Ok(frame),
                        Err(_) => Err(()),
                    },
                    None => Ok(pollFut.await),
                }
            };
            let nextFrame = tokio::select! {
                biased;
                _ = tx.closed() => return,
                res = pollNext => match res {
                    Ok(frame) => frame,
                    Err(()) => {
                        let _ = tx
                            .send(Err(io::Error::other("upstream stream timed out")))
                            .await;
                        return;
                    }
                },
            };
            let chunk = match nextFrame {
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => data,
                    Err(_) => continue,
                },
                None => {
                    if !tail.is_empty() {
                        if let Some(ref secret) = secretToBlock
                            && !secret.is_empty()
                            && memmem::find(&tail, secret.as_bytes()).is_some()
                        {
                            let _ = tx
                                .send(Err(io::Error::other("credential echo detected")))
                                .await;
                            return;
                        }
                        let _ = tx.send(Ok(Bytes::from(tail))).await;
                    }
                    return;
                }
                Some(Err(_)) => {
                    let _ = tx
                        .send(Err(io::Error::other("upstream stream failed")))
                        .await;
                    return;
                }
            };
            if chunk.is_empty() {
                continue;
            }
            if let Some(ref secret) = secretToBlock
                && !secret.is_empty()
            {
                let mut combined = Vec::with_capacity(tail.len() + chunk.len());
                combined.extend_from_slice(&tail);
                combined.extend_from_slice(&chunk);
                if memmem::find(&combined, secret.as_bytes()).is_some() {
                    let _ = tx
                        .send(Err(io::Error::other("credential echo detected")))
                        .await;
                    return;
                }
                // 行内保留固定窗口，避免分块长度暴露凭据前缀。无换行的请求头凭据
                // 不可能跨行匹配，完整 NDJSON 授权卡可立即发出。
                let mut emitEnd = combined.len().saturating_sub(holdbackLen);
                if !secret.as_bytes().contains(&b'\n')
                    && let Some(end) = combined[emitEnd..].iter().rposition(|&b| b == b'\n')
                {
                    emitEnd += end + 1;
                }
                if emitEnd > 0 {
                    let emit = Bytes::copy_from_slice(&combined[..emitEnd]);
                    tail.clear();
                    tail.extend_from_slice(&combined[emitEnd..]);
                    if tx.send(Ok(emit)).await.is_err() {
                        return;
                    }
                } else {
                    tail = combined;
                }
            } else if tx.send(Ok(chunk)).await.is_err() {
                return;
            }
        }
    });

    Ok((parts.status, parts.headers, Body::new(ReceiverBody { rx })))
}
