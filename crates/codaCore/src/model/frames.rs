use super::{Cancellation, ModelError};
use crate::{credentials::VaultError, origin::Destination};
use bytes::Bytes;
use reqwest::Response;
use serde::Deserialize;
use std::{collections::BTreeMap, time::Duration};
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};
use zeroize::Zeroizing;

#[derive(Deserialize)]
pub struct FunctionDelta {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "argumentFragment")]
    pub arguments: Option<String>,
}
fn argumentFragment<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}
#[derive(Deserialize)]
pub struct ToolDelta {
    pub index: u16,
    pub id: Option<String>,
    pub function: Option<FunctionDelta>,
}
#[derive(Default, Deserialize)]
pub struct Delta {
    pub content: Option<String>,
    #[serde(rename = "reasoning_content", alias = "reasoning")]
    pub reasoning: Option<String>,
    #[serde(rename = "tool_calls", default, deserialize_with = "toolDeltas")]
    pub calls: Vec<ToolDelta>,
}
fn toolDeltas<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ToolDelta>, D::Error> {
    Ok(Option::<Vec<ToolDelta>>::deserialize(d)?.unwrap_or_default())
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Finish {
    Stop,
    Length,
    ToolCalls,
    ContentFilter,
}
#[derive(Deserialize)]
pub struct Choice {
    pub index: u16,
    pub delta: Option<Delta>,
    message: Option<serde::de::IgnoredAny>,
    #[serde(rename = "finish_reason")]
    pub finish: Option<Finish>,
}
#[derive(Deserialize)]
pub struct Usage {
    #[serde(rename = "prompt_tokens")]
    pub input: u64,
    #[serde(rename = "completion_tokens")]
    pub output: u64,
    #[serde(rename = "prompt_tokens_details")]
    pub promptDetails: Option<PromptDetails>,
    #[serde(rename = "input_tokens_details")]
    pub inputDetails: Option<PromptDetails>,
    #[serde(rename = "prompt_cache_hit_tokens")]
    pub cacheHits: Option<u64>,
}
#[derive(Deserialize)]
pub struct PromptDetails {
    #[serde(rename = "cached_tokens")]
    pub cached: Option<u64>,
    #[serde(rename = "cached_creation_tokens")]
    created: Option<u64>,
    #[serde(rename = "cache_write_tokens")]
    write: Option<u64>,
    #[serde(rename = "cache_creation_tokens")]
    creation: Option<u64>,
    #[serde(rename = "cache_creation_input_tokens")]
    creationInput: Option<u64>,
}
impl Usage {
    pub fn cacheRead(&self) -> u64 {
        self.cacheHits
            .into_iter()
            .chain(
                [&self.promptDetails, &self.inputDetails]
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.cached),
            )
            .max()
            .unwrap_or(0)
    }
    pub fn cacheWrite(&self) -> u64 {
        [&self.promptDetails, &self.inputDetails]
            .into_iter()
            .flatten()
            .flat_map(|v| {
                [v.created, v.write, v.creation, v.creationInput]
                    .into_iter()
                    .flatten()
            })
            .max()
            .unwrap_or(0)
    }
}
pub struct ModelChunk {
    pub choices: Vec<Choice>,
    pub usage: Option<Usage>,
}

// Never forward upstream errors, arbitrary headers or extra JSON fields. Check
// decoded strings too: a plaintext token can span several content/tool deltas.
struct EchoGuard<'a> {
    key: &'a str,
    fallback: Vec<usize>,
    pending: BTreeMap<(u8, u16), usize>,
    finished: bool,
}
impl<'a> EchoGuard<'a> {
    fn new(secret: Option<&'a [u8]>) -> Self {
        let key = std::str::from_utf8(secret.unwrap_or_default()).expect("validated ASCII bearer");
        let bytes = key.as_bytes();
        let mut fallback = vec![0; bytes.len()];
        for i in 1..bytes.len() {
            let mut n = fallback[i - 1];
            while n > 0 && bytes[n] != bytes[i] {
                n = fallback[n - 1];
            }
            fallback[i] = n + usize::from(bytes[n] == bytes[i]);
        }
        Self {
            key,
            fallback,
            pending: BTreeMap::new(),
            finished: false,
        }
    }
    // Keep only the length of a possible secret prefix. Real tokens and their
    // prefixes do not escape in earlier deltas when an echo arrives piecemeal.
    fn field(&mut self, lane: (u8, u16), value: &mut Option<String>) -> Result<(), ModelError> {
        let Some(text) = value else { return Ok(()) };
        if self.key.is_empty() {
            return Ok(());
        }
        let bytes = self.key.as_bytes();
        let prior = self.pending.remove(&lane).unwrap_or(0);
        let mut n = prior;
        for &b in text.as_bytes() {
            while n > 0 && bytes[n] != b {
                n = self.fallback[n - 1];
            }
            n += usize::from(bytes[n] == b);
            if n == bytes.len() {
                return Err(ModelError::Denied);
            }
        }
        if prior > 0 {
            text.insert_str(0, &self.key[..prior]);
        }
        if n > 0 {
            self.pending.insert(lane, n);
            text.truncate(text.len() - n);
        }
        Ok(())
    }
    fn flush(&mut self, d: &mut Delta) {
        for ((field, index), n) in std::mem::take(&mut self.pending) {
            let out = match field {
                0 => &mut d.content,
                1 => &mut d.reasoning,
                _ => {
                    if !d.calls.iter().any(|c| c.index == index) {
                        d.calls.push(ToolDelta {
                            index,
                            id: None,
                            function: None,
                        });
                    }
                    let call = d
                        .calls
                        .iter_mut()
                        .rev()
                        .find(|c| c.index == index)
                        .expect("inserted");
                    if field == 2 {
                        &mut call.id
                    } else {
                        let f = call.function.get_or_insert(FunctionDelta {
                            name: None,
                            arguments: None,
                        });
                        if field == 3 {
                            &mut f.name
                        } else {
                            &mut f.arguments
                        }
                    }
                }
            };
            out.get_or_insert_with(String::new).push_str(&self.key[..n]);
        }
    }
    fn decode(&mut self, data: &[u8]) -> Result<ModelChunk, ModelError> {
        #[derive(Deserialize)]
        struct Envelope {
            #[serde(default)]
            choices: Vec<Choice>,
            usage: Option<Usage>,
            error: Option<serde::de::IgnoredAny>,
        }
        let Envelope {
            choices,
            usage,
            error,
        } = serde_json::from_slice(data).map_err(|_| ModelError::Protocol)?;
        let mut chunk = ModelChunk { choices, usage };
        if error.is_some()
            || chunk.choices.len() > 1
            || chunk.choices.is_empty() && chunk.usage.is_none()
            || chunk.usage.as_ref().is_some_and(|u| {
                [u.input, u.output, u.cacheRead(), u.cacheWrite()]
                    .into_iter()
                    .any(|n| n > i32::MAX as u64)
            })
        {
            return Err(ModelError::Protocol);
        }
        if let Some(c) = chunk.choices.first_mut() {
            if c.index != 0 || self.finished || c.message.is_some() {
                return Err(ModelError::Protocol);
            }
            if let Some(d) = &mut c.delta {
                if d.calls.len() > 128 || d.calls.iter().any(|t| t.index >= 128) {
                    return Err(ModelError::Protocol);
                }
                self.field((0, 0), &mut d.content)?;
                self.field((1, 0), &mut d.reasoning)?;
                for t in &mut d.calls {
                    self.field((2, t.index), &mut t.id)?;
                    if let Some(f) = &mut t.function {
                        self.field((3, t.index), &mut f.name)?;
                        self.field((4, t.index), &mut f.arguments)?;
                    }
                }
            }
            if c.finish.is_some() {
                self.finished = true;
                if !self.pending.is_empty() {
                    self.flush(c.delta.get_or_insert_with(Delta::default));
                }
            }
        }
        Ok(chunk)
    }
}

type Item = Result<Option<ModelChunk>, ModelError>;
pub struct StreamingModelResponse {
    pub status: u16,
    rx: mpsc::Receiver<Item>,
    worker: JoinHandle<()>,
    cancel: Cancellation,
    ended: bool,
}
impl StreamingModelResponse {
    pub(super) fn start(
        reply: Response,
        dest: Destination,
        secret: Option<Zeroizing<Vec<u8>>>,
        cancel: Cancellation,
    ) -> Self {
        let status = reply.status().as_u16();
        let (tx, rx) = mpsc::channel(1);
        let stopped = cancel.clone();
        let worker = tokio::spawn(async move {
            let mut guard = EchoGuard::new(secret.as_deref().map(Vec::as_slice));
            let read = async {
                let mut stream = Frames::new(Source::Http(reply));
                loop {
                    let data = stream.next().await?;
                    if data == b"[DONE]" {
                        return if guard.finished {
                            Ok(None)
                        } else {
                            Err(ModelError::Protocol)
                        };
                    }
                    let event = guard.decode(&data)?;
                    if tx.send(Ok(Some(event))).await.is_err() {
                        return Err(ModelError::Cancelled);
                    }
                }
            };
            let terminal = tokio::select! {biased; _=stopped.cancelled()=>return, _=tx.closed()=>return,
            r=timeout(Duration::from_secs(600),read)=>r.unwrap_or(Err(VaultError::Timeout.into()))};
            drop(dest);
            tokio::select! {biased; _=stopped.cancelled()=>{}, _=tx.send(terminal)=>{}}
        });
        Self {
            status,
            rx,
            worker,
            cancel,
            ended: false,
        }
    }
    pub async fn next(&mut self) -> Item {
        if self.ended {
            return Ok(None);
        }
        let item = tokio::select! {biased; _=self.cancel.cancelled()=>Err(ModelError::Cancelled),r=self.rx.recv()=>r.unwrap_or(Err(ModelError::Protocol))};
        if !matches!(&item, Ok(Some(_))) {
            self.ended = true;
            self.worker.abort();
        }
        item
    }
}
impl Drop for StreamingModelResponse {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

enum Source {
    Http(Response),
    #[cfg(any(feature = "offlineProviders", feature = "desktopAccount"))]
    Proxy(axum::body::Body),
}

impl Source {
    fn chunkTimeout(&self) -> Duration {
        match self {
            Self::Http(_) => Duration::from_secs(120),
            // 已由 B4 代理过滤的流与代理自身的 300 秒空闲超时保持一致，避免在静默长思考期间被提前截断。
            #[cfg(any(feature = "offlineProviders", feature = "desktopAccount"))]
            Self::Proxy(_) => Duration::from_secs(300),
        }
    }
    async fn chunk(&mut self) -> Result<Option<Bytes>, ModelError> {
        match self {
            Self::Http(reply) => reply
                .chunk()
                .await
                .map_err(|_| VaultError::Unavailable.into()),
            #[cfg(any(feature = "offlineProviders", feature = "desktopAccount"))]
            Self::Proxy(body) => {
                use axum::body::HttpBody;
                use std::{future::poll_fn, pin::Pin};
                loop {
                    match poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await {
                        Some(Ok(frame)) => {
                            if let Ok(data) = frame.into_data() {
                                return Ok(Some(data));
                            }
                        }
                        Some(Err(_)) => return Err(ModelError::Protocol),
                        None => return Ok(None),
                    }
                }
            }
        }
    }
}

/// 读取已经由桌面 B4 代理过滤过的 SSE 响应，沿用同一组帧、总量与空闲上限。
#[cfg(any(feature = "offlineProviders", feature = "desktopAccount"))]
pub struct ProxyModelFrames {
    frames: Frames,
    completions: EchoGuard<'static>,
}

#[cfg(any(feature = "offlineProviders", feature = "desktopAccount"))]
impl ProxyModelFrames {
    pub fn new(body: axum::body::Body) -> Self {
        Self {
            frames: Frames::new(Source::Proxy(body)),
            completions: EchoGuard::new(None),
        }
    }
    pub async fn nextData(&mut self) -> Result<Vec<u8>, ModelError> {
        self.frames.next().await
    }
    pub async fn nextCompletion(&mut self) -> Result<Option<ModelChunk>, ModelError> {
        let data = self.nextData().await?;
        if data == b"[DONE]" {
            return self
                .completions
                .finished
                .then_some(None)
                .ok_or(ModelError::Protocol);
        }
        self.completions.decode(&data).map(Some)
    }
}

struct Frames {
    reply: Source,
    chunk: Bytes,
    pos: usize,
    total: usize,
    skipLf: bool,
    first: bool,
    line: Vec<u8>,
    data: Vec<u8>,
}
impl Frames {
    fn new(reply: Source) -> Self {
        Self {
            reply,
            chunk: Bytes::new(),
            pos: 0,
            total: 0,
            skipLf: false,
            first: true,
            line: Vec::new(),
            data: Vec::new(),
        }
    }
    async fn next(&mut self) -> Result<Vec<u8>, ModelError> {
        const maxEvent: usize = 1024 * 1024;
        loop {
            if self.pos == self.chunk.len() {
                self.chunk = timeout(self.reply.chunkTimeout(), self.reply.chunk())
                    .await
                    .map_err(|_| VaultError::Timeout)??
                    .ok_or(ModelError::Protocol)?;
                self.total += self.chunk.len();
                self.pos = 0;
                if self.total > 16 * 1024 * 1024 {
                    return Err(VaultError::TooLarge.into());
                }
                if self.chunk.is_empty() {
                    continue;
                }
            }
            if self.skipLf {
                self.skipLf = false;
                if self.chunk[self.pos] == b'\n' {
                    self.pos += 1;
                    continue;
                }
            }
            let bytes = &self.chunk[self.pos..];
            let end = memchr::memchr2(b'\r', b'\n', bytes);
            let n = end.unwrap_or(bytes.len());
            if n > maxEvent - self.line.len() {
                return Err(VaultError::TooLarge.into());
            }
            self.line.extend_from_slice(&bytes[..n]);
            self.pos += n;
            if end.is_none() {
                continue;
            }
            self.skipLf = self.chunk[self.pos] == b'\r';
            self.pos += 1;
            let mut line = self.line.as_slice();
            if self.first {
                self.first = false;
                line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
            }
            if line.is_empty() && !self.data.is_empty() {
                self.data.pop();
                self.line.clear();
                return Ok(std::mem::take(&mut self.data));
            }
            let value = if line == b"data" {
                Some(&b""[..])
            } else {
                line.strip_prefix(b"data:")
            };
            if let Some(v) = value {
                let v = v.strip_prefix(b" ").unwrap_or(v);
                if v.len() + 1 > maxEvent - self.data.len() {
                    return Err(VaultError::TooLarge.into());
                }
                self.data.extend_from_slice(v);
                self.data.push(b'\n');
            }
            self.line.clear();
        }
    }
}
