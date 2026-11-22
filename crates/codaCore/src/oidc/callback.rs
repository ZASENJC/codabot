//! Single-use HTTP/1.1 loopback callback listener bound strictly to 127.0.0.1.
#![allow(non_snake_case, non_upper_case_globals)]
use super::{Cancellation, OidcError, jwt};
use bytes::Bytes;
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Body, Frame, Incoming, SizeHint},
    header,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    io,
    net::{IpAddr, Ipv4Addr},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::{Notify, Semaphore, oneshot},
    task::JoinSet,
    time::Instant,
};
use zeroize::Zeroizing;

const maxRejectedRequests: usize = 32;
const maxConcurrentConns: usize = 4;
const maxQueryBytes: usize = 4096;
const maxQueryParams: usize = 16;
const maxRequestLineBytes: usize = 4224;
const rawBadRequestResponse: &[u8] = concat!(
    "HTTP/1.1 400 Bad Request\r\n",
    "content-type: text/html; charset=utf-8\r\n",
    "cache-control: no-store\r\n",
    "pragma: no-cache\r\n",
    "x-content-type-options: nosniff\r\n",
    "content-security-policy: default-src 'none'\r\n",
    "referrer-policy: no-referrer\r\n",
    "connection: close\r\n",
    "content-length: 66\r\n\r\n",
    "<!doctype html><html><body><h3>Invalid Callback</h3></body></html>",
)
.as_bytes();

struct PrefixedStream {
    prefix: Zeroizing<Vec<u8>>,
    pos: usize,
    inner: TcpStream,
}

impl AsyncRead for PrefixedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.pos < self.prefix.len() {
            let remaining = &self.prefix[self.pos..];
            let take = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..take]);
            self.pos += take;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for PrefixedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

enum HeadCheck {
    Pass(Zeroizing<Vec<u8>>),
    Reject,
    Drop,
}

async fn inspectRequestLine(stream: &TcpStream) -> HeadCheck {
    let mut buf = Zeroizing::new(Vec::with_capacity(512));
    let mut chunk = Zeroizing::new([0u8; 512]);
    loop {
        if stream.readable().await.is_err() {
            return HeadCheck::Drop;
        }
        match stream.try_read(&mut *chunk) {
            Ok(0) => {
                return if buf.is_empty() {
                    HeadCheck::Drop
                } else {
                    HeadCheck::Reject
                };
            }
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                    if nl > maxRequestLineBytes || buf[..nl].contains(&b'#') {
                        return HeadCheck::Reject;
                    }
                    return HeadCheck::Pass(buf);
                }
                if buf.len() > maxRequestLineBytes {
                    return HeadCheck::Reject;
                }
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(_) => return HeadCheck::Drop,
        }
    }
}

async fn writeAllBestEffort(stream: &TcpStream, mut data: &[u8]) {
    while !data.is_empty() {
        if stream.writable().await.is_err() {
            return;
        }
        match stream.try_write(data) {
            Ok(0) => return,
            Ok(n) => data = &data[n..],
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(_) => return,
        }
    }
}

struct StaticBody(Option<Bytes>);
impl Body for StaticBody {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        Poll::Ready(self.0.take().map(|b| Ok(Frame::data(b))))
    }
    fn is_end_stream(&self) -> bool {
        self.0.is_none()
    }
    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.0.as_ref().map_or(0, |b| b.len() as u64))
    }
}

pub(crate) enum CallbackOutcome {
    Code(Zeroizing<String>),
    Error(String),
}

pub(crate) struct CallbackServer {
    listener: TcpListener,
    port: u16,
}

impl CallbackServer {
    pub(crate) async fn bind() -> Result<Self, OidcError> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| OidcError::Unavailable)?;
        let port = listener
            .local_addr()
            .map_err(|_| OidcError::Unavailable)?
            .port();
        if port < 1024 {
            return Err(OidcError::Unavailable);
        }
        Ok(Self { listener, port })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    pub(crate) async fn wait(
        self,
        expectedHost: String,
        expectedIssuer: String,
        expectedState: Zeroizing<String>,
        deadline: Instant,
        cancel: Cancellation,
    ) -> Result<CallbackOutcome, OidcError> {
        let (tx, mut rx) = oneshot::channel();
        let guard = Arc::new(CallbackGuard {
            expectedHost,
            expectedIssuer,
            expectedState,
            consumed: AtomicBool::new(false),
            rejected: AtomicUsize::new(0),
            tx: Mutex::new(Some(tx)),
            rejectLimit: Notify::new(),
            winnerFlushed: Notify::new(),
        });
        let slots = Arc::new(Semaphore::new(maxConcurrentConns));
        let mut connections = JoinSet::new();
        let outcome = loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break Err(OidcError::Cancelled),
                _ = tokio::time::sleep_until(deadline) => break Err(OidcError::Timeout),
                res = &mut rx => break res.map_err(|_| OidcError::Cancelled),
                _ = guard.rejectLimit.notified() => break Err(OidcError::CallbackRejected),
                Some(_) = connections.join_next(), if !connections.is_empty() => {},
                accepted = self.listener.accept() => {
                    let (stream, peer) = match accepted {
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::ConnectionAborted
                                    | io::ErrorKind::ConnectionReset
                                    | io::ErrorKind::Interrupted
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break Err(OidcError::Unavailable),
                        Ok(pair) => pair,
                    };
                    if peer.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
                        continue;
                    }
                    let Ok(permit) = slots.clone().try_acquire_owned() else {
                        continue;
                    };
                    let state = guard.clone();
                    let notifyState = state.clone();
                    connections.spawn(async move {
                        let _permit = permit;
                        let prefix = match tokio::time::timeout(
                            Duration::from_secs(5),
                            inspectRequestLine(&stream),
                        )
                        .await
                        {
                            Ok(HeadCheck::Pass(buf)) => buf,
                            Ok(HeadCheck::Reject) => {
                                notifyState.recordRejection();
                                let _ = tokio::time::timeout(
                                    Duration::from_secs(2),
                                    writeAllBestEffort(&stream, rawBadRequestResponse),
                                )
                                .await;
                                return;
                            }
                            Ok(HeadCheck::Drop) => return,
                            Err(_) => {
                                notifyState.recordRejection();
                                return;
                            }
                        };
                        let won = Arc::new(AtomicBool::new(false));
                        let wonFlag = won.clone();
                        let svc = service_fn(move |req: Request<Incoming>| {
                            let s = state.clone();
                            let w = wonFlag.clone();
                            async move { Ok::<_, Infallible>(handleRequest(&s, &w, req)) }
                        });
                        let prefixed = PrefixedStream {
                            prefix,
                            pos: 0,
                            inner: stream,
                        };
                        let served = tokio::time::timeout(
                            Duration::from_secs(10),
                            http1::Builder::new()
                                .keep_alive(false)
                                .max_buf_size(8192)
                                .header_read_timeout(Duration::from_secs(5))
                                .timer(TokioTimer::new())
                                .serve_connection(TokioIo::new(prefixed), svc),
                        )
                        .await;
                        if won.load(Ordering::Acquire) {
                            notifyState.winnerFlushed.notify_one();
                        } else if !matches!(served, Ok(Ok(()))) {
                            notifyState.recordRejection();
                        }
                    });
                }
            }
        };
        drop(self.listener);
        if outcome.is_ok() {
            let _ =
                tokio::time::timeout(Duration::from_secs(1), guard.winnerFlushed.notified()).await;
        }
        connections.shutdown().await;
        outcome
    }
}

struct CallbackGuard {
    expectedHost: String,
    expectedIssuer: String,
    expectedState: Zeroizing<String>,
    consumed: AtomicBool,
    rejected: AtomicUsize,
    tx: Mutex<Option<oneshot::Sender<CallbackOutcome>>>,
    rejectLimit: Notify,
    winnerFlushed: Notify,
}

impl CallbackGuard {
    fn recordRejection(&self) {
        if self.rejected.fetch_add(1, Ordering::AcqRel) + 1 >= maxRejectedRequests {
            self.rejectLimit.notify_one();
        }
    }

    fn reject(&self, status: StatusCode, body: &'static str) -> Response<StaticBody> {
        self.recordRejection();
        htmlResponse(status, body)
    }
}

fn htmlResponse(status: StatusCode, body: &'static str) -> Response<StaticBody> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::PRAGMA, "no-cache")
        .header("x-content-type-options", "nosniff")
        .header("content-security-policy", "default-src 'none'")
        .header("referrer-policy", "no-referrer")
        .header(header::CONNECTION, "close")
        .body(StaticBody(Some(Bytes::from_static(body.as_bytes()))))
        .expect("static callback response")
}

fn singleHost(req: &Request<Incoming>) -> Option<&str> {
    let mut values = req.headers().get_all(header::HOST).iter();
    let first = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    Some(first)
}

fn hasDisallowedBodyHeaders(req: &Request<Incoming>) -> bool {
    if req.headers().contains_key(header::TRANSFER_ENCODING) {
        return true;
    }
    for val in req.headers().get_all(header::CONTENT_LENGTH) {
        if val.to_str().ok().map(str::trim) != Some("0") {
            return true;
        }
    }
    false
}

fn parseStrictQuery(raw: &str) -> Option<HashMap<String, Zeroizing<String>>> {
    if raw.is_empty()
        || raw.len() > maxQueryBytes
        || raw.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'#')
    {
        return None;
    }
    let mut seen = HashSet::new();
    let mut map = HashMap::new();
    for (k, v) in url::form_urlencoded::parse(raw.as_bytes()) {
        if k.is_empty() || map.len() >= maxQueryParams || !seen.insert(k.to_string()) {
            return None;
        }
        map.insert(k.into_owned(), Zeroizing::new(v.into_owned()));
    }
    Some(map)
}

fn handleRequest(
    guard: &CallbackGuard,
    connWon: &AtomicBool,
    req: Request<Incoming>,
) -> Response<StaticBody> {
    if req.method() != Method::GET {
        return guard.reject(
            StatusCode::METHOD_NOT_ALLOWED,
            "<!doctype html><html><body><h3>Method Not Allowed</h3></body></html>",
        );
    }
    let uri = req.uri();
    if uri.authority().is_some()
        || uri.path() != "/oidc/callback"
        || uri.to_string().contains('#')
        || hasDisallowedBodyHeaders(&req)
        || singleHost(&req) != Some(guard.expectedHost.as_str())
    {
        return guard.reject(
            StatusCode::BAD_REQUEST,
            "<!doctype html><html><body><h3>Invalid Callback</h3></body></html>",
        );
    }
    if guard.consumed.load(Ordering::Acquire) {
        return htmlResponse(
            StatusCode::GONE,
            "<!doctype html><html><body><h3>Callback Closed</h3></body></html>",
        );
    }
    let Some(mut params) = uri.query().and_then(parseStrictQuery) else {
        return guard.reject(
            StatusCode::BAD_REQUEST,
            "<!doctype html><html><body><h3>Invalid Callback</h3></body></html>",
        );
    };
    if let Some(iss) = params.get("iss")
        && iss.as_str() != guard.expectedIssuer.as_str()
    {
        return guard.reject(
            StatusCode::BAD_REQUEST,
            "<!doctype html><html><body><h3>Invalid Callback</h3></body></html>",
        );
    }
    let Some(state) = params.get("state") else {
        return guard.reject(
            StatusCode::BAD_REQUEST,
            "<!doctype html><html><body><h3>Invalid State</h3></body></html>",
        );
    };
    if !jwt::constantTimeEq(&guard.expectedState, state) {
        return guard.reject(
            StatusCode::BAD_REQUEST,
            "<!doctype html><html><body><h3>Invalid State</h3></body></html>",
        );
    }
    let code = params.remove("code");
    let err = params.remove("error");
    let outcome = match (code, err) {
        (Some(code), None)
            if !code.is_empty()
                && code.len() <= 1024
                && code.bytes().all(|b| b.is_ascii_graphic()) =>
        {
            CallbackOutcome::Code(code)
        }
        (None, Some(err))
            if !err.is_empty() && err.len() <= 128 && err.bytes().all(|b| b.is_ascii_graphic()) =>
        {
            CallbackOutcome::Error(err.as_str().to_owned())
        }
        _ => {
            return guard.reject(
                StatusCode::BAD_REQUEST,
                "<!doctype html><html><body><h3>Invalid Callback</h3></body></html>",
            );
        }
    };
    if guard.consumed.swap(true, Ordering::AcqRel) {
        return htmlResponse(
            StatusCode::GONE,
            "<!doctype html><html><body><h3>Callback Closed</h3></body></html>",
        );
    }
    let isError = matches!(outcome, CallbackOutcome::Error(_));
    connWon.store(true, Ordering::Release);
    if let Some(tx) = guard.tx.lock().ok().and_then(|mut slot| slot.take()) {
        let _ = tx.send(outcome);
    }
    if isError {
        htmlResponse(
            StatusCode::OK,
            "<!doctype html><html><body><h3>Authentication Not Completed</h3><p>You may close this window and return to Coda.</p></body></html>",
        )
    } else {
        htmlResponse(
            StatusCode::OK,
            "<!doctype html><html><body><h3>Authentication Complete</h3><p>You may close this window and return to Coda.</p></body></html>",
        )
    }
}
