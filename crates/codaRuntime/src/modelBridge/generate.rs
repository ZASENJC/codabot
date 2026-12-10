//! `POST /dsh/v1/generate`：授权 → 映射请求 → 经 `BoundModel` 调用 → 把 `ModelDelta` / `ModelReply` 写成 dsh 的 NDJSON `StreamChunk`。
//! 分片约束（立项 §5.6、DS0 第二阶段 A 组 §5）：每个块都发 `block-end`；每个 `tool-call-delta` 都带 `id` 与 `name`；
//! 可选字段整个省略、不发 `null`；`usage` 在 `finish` 之前，`finish` 只发一次且最后；用户取消不发 `aborted`。

use super::{
    catalog::{codaRoute, customRoute},
    dsh::{Dsh, Registration},
    failure::{Failure, truncatedCode},
    request::{self, Wire},
    server::{DropCancel, Grant, errorResponse, streamResponse},
};
use axum::{http::StatusCode, response::Response};
use bytes::Bytes;
use coda_kernel::embedded::{Block, ModelDelta, ModelReply, ModelTransport, Usage};
use futures_util::stream;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// 等第一条输出或第一个失败的最长时间：快速失败（鉴权、额度、上游 4xx / 5xx）仍能回带 HTTP 状态的 JSON 错误，
/// 超过后才发响应头并开始心跳，之后的失败改走流内 `finish`。远小于 undici 默认的 300 秒响应头 / 空闲超时。
const headWait: Duration = Duration::from_secs(30);
/// 并发名额占满时最多排队等多久、最多排几个；dsh 对 Coda 路由不重试，超限直接失败比短暂排队更伤。
const queueWait: Duration = Duration::from_secs(30);
const maxQueued: usize = 8;
/// 上游 429 / 502 / 503 且还没写出任何分片时，桥内最多重试几次（`BoundModel` 不重试，dsh 的 Coda 路由 `maxRetries: 0`）。
const maxRetries: usize = 2;
/// 流里没有输出时每 15 秒发一个空行（插件按行读取、忽略空行），挡住 Node `fetch` 的空闲超时。
const heartbeat: Duration = Duration::from_secs(15);

enum Item {
    Chunk(Bytes),
    Failed(Failure),
}

struct Open {
    id: String,
    index: usize,
    thinking: bool,
    text: String,
}

/// 把增量与结果写成分片；接收端（HTTP 响应体）没了就报错，让上游请求随之中止。
struct Writer {
    tx: mpsc::UnboundedSender<Item>,
    next: usize,
    open: Option<Open>,
    sent: bool,
}

impl Writer {
    fn send(&mut self, chunk: Value) -> anyhow::Result<()> {
        let mut line = serde_json::to_vec(&chunk)?;
        line.push(b'\n');
        self.tx.send(Item::Chunk(Bytes::from(line))).map_err(|_| anyhow::anyhow!("客户端已断开"))?;
        self.sent = true;
        Ok(())
    }

    fn delta(&mut self, delta: ModelDelta) -> anyhow::Result<()> {
        let (id, text, thinking) = match delta {
            ModelDelta::Text { block_id, delta } => (block_id, delta, false),
            ModelDelta::Thinking { block_id, delta } => (block_id, delta, true),
        };
        if self.open.as_ref().is_none_or(|open| open.id != id || open.thinking != thinking) {
            self.close()?;
            let index = self.next;
            self.next += 1;
            self.send(json!({ "type": "block-start", "index": index, "blockType": if thinking { "reasoning" } else { "text" } }))?;
            self.open = Some(Open { id, index, thinking, text: String::new() });
        }
        let Some(open) = self.open.as_mut() else { return Ok(()) };
        open.text.push_str(&text);
        let index = open.index;
        self.send(json!({ "type": if thinking { "reasoning-delta" } else { "text-delta" }, "index": index, "text": text }))
    }

    fn close(&mut self) -> anyhow::Result<()> {
        let Some(open) = self.open.take() else { return Ok(()) };
        let kind = if open.thinking { "reasoning" } else { "text" };
        self.send(json!({ "type": "block-end", "index": open.index, "block": { "type": kind, "text": open.text } }))
    }

    /// 成功结束：补发工具调用块（`ModelReply` 把工具调用放在完整结果里）、用量与 `finish`。
    fn complete(&mut self, reply: &ModelReply) -> anyhow::Result<()> {
        self.close()?;
        let mut calls = 0;
        for block in &reply.blocks {
            let Block::ToolCall { call } = block else { continue };
            calls += 1;
            let index = self.next;
            self.next += 1;
            let arguments = serde_json::to_string(&call.args)?;
            self.send(json!({ "type": "block-start", "index": index, "blockType": "tool-call" }))?;
            self.send(json!({ "type": "tool-call-delta", "index": index, "id": call.id, "name": call.name, "argumentsDelta": arguments }))?;
            self.send(json!({ "type": "block-end", "index": index, "block": { "type": "tool-call", "id": call.id, "name": call.name, "arguments": arguments } }))?;
        }
        if let Some(usage) = &reply.usage {
            self.send(usageChunk(usage))?;
        }
        self.send(json!({ "type": "finish", "reason": { "kind": if calls > 0 { "tool-calls" } else { "stop" } } }))
    }

    /// 失败：还没发过任何分片就交给处理器回 HTTP 错误；已经发过则关掉打开的块，用 `finish` 收尾。
    fn fail(&mut self, failure: Failure) {
        if !self.sent && failure.code != truncatedCode {
            let _ = self.tx.send(Item::Failed(failure));
            return;
        }
        let _ = self.close();
        let reason = if failure.code == truncatedCode { json!({ "kind": "max-tokens" }) } else { json!({ "kind": "error", "failure": failureJson(&failure) }) };
        let _ = self.send(json!({ "type": "finish", "reason": reason }));
    }
}

fn failureJson(failure: &Failure) -> Value {
    let mut json = json!({ "message": failure.message, "code": failure.code, "status": failure.status });
    if let Some(ms) = failure.retryAfterMs {
        json["providerRetryAfterMs"] = json!(ms);
    }
    json
}

/// Coda 的 `Usage` 与 dsh 同为不相交口径（`input` 不含缓存读写），`totalTokens` 取四项之和。
fn usageChunk(usage: &Usage) -> Value {
    let mut counts = json!({
        "inputTokens": usage.input,
        "outputTokens": usage.output,
        "totalTokens": usage.input + usage.output + usage.cache_read + usage.cache_write,
    });
    if usage.cache_read > 0 {
        counts["cacheReadTokens"] = json!(usage.cache_read);
    }
    if usage.cache_write > 0 {
        counts["cacheWriteTokens"] = json!(usage.cache_write);
    }
    json!({ "type": "usage", "usage": counts })
}

fn failureResponse(failure: &Failure) -> Response {
    let status = StatusCode::from_u16(failure.status).unwrap_or(StatusCode::BAD_GATEWAY);
    errorResponse(status, failure.code, &failure.message, failure.retryAfterMs)
}

/// 路由与模型 ID 必须一致：`coda` 只放账号模型，`coda-custom` 只放 `custom:` 开头的自定义模型。
fn checkRoute(wire: &Wire) -> Result<(), Failure> {
    match (wire.provider.as_str(), wire.model.starts_with("custom:")) {
        (codaRoute, false) | (customRoute, true) => Ok(()),
        _ => Err(Failure::unsupported("所选模型不属于这条路由，请重新选择")),
    }
}

/// 排队计数在等待结束（含请求被丢弃）时归还。
struct Waiting(Arc<AtomicUsize>);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 取并发名额：有空位立即拿；占满时排队最多 `queueWait`（队列也有上限），仍拿不到才回 429。
async fn acquire(grant: &Grant) -> Result<OwnedSemaphorePermit, Failure> {
    if let Ok(permit) = grant.permits.clone().try_acquire_owned() {
        return Ok(permit);
    }
    if grant.waiting.fetch_add(1, Ordering::AcqRel) >= maxQueued {
        grant.waiting.fetch_sub(1, Ordering::AcqRel);
        return Err(Failure::busy());
    }
    let _waiting = Waiting(grant.waiting.clone());
    tokio::select! {
        _ = grant.cancel.cancelled() => Err(Failure::new(401, "AUTH", "令牌已吊销")),
        result = tokio::time::timeout(queueWait, grant.permits.clone().acquire_owned()) => match result {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err(Failure::busy()),
        },
    }
}

/// 只有还没往客户端写过任何分片、且是限流或网关暂不可用时才值得重试。
fn retryable(failure: &Failure) -> bool {
    matches!((failure.code, failure.status), ("RATE_LIMIT", 429) | ("SERVER", 502 | 503))
}

pub(super) async fn handle(dsh: Arc<Dsh>, reg: Arc<Registration>, grant: Grant, body: Bytes) -> Response {
    let permit = match acquire(&grant).await {
        Ok(permit) => permit,
        Err(failure) => return failureResponse(&failure),
    };
    let wire: Wire = match serde_json::from_slice(&body) {
        Ok(wire) => wire,
        Err(_) => return failureResponse(&Failure::invalid("生成请求的格式无效")),
    };
    drop(body);
    if let Err(failure) = checkRoute(&wire) {
        return failureResponse(&failure);
    }
    // 处理器 future 或响应体被丢弃（客户端断开）时取消上游请求。
    let cancel = grant.cancel.child_token();
    let guard = DropCancel(cancel.clone());
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(run(dsh, reg, wire, tx, cancel, permit));
    let first = match tokio::time::timeout(headWait, rx.recv()).await {
        Ok(Some(Item::Failed(failure))) => return failureResponse(&failure),
        Ok(None) => return failureResponse(&Failure::server("模型桥内部错误")),
        Ok(Some(item)) => Some(item),
        Err(_) => None,
    };
    struct Out {
        rx: mpsc::UnboundedReceiver<Item>,
        first: Option<Item>,
        ticker: tokio::time::Interval,
        _guard: DropCancel,
    }
    let ticker = tokio::time::interval_at(tokio::time::Instant::now() + heartbeat, heartbeat);
    let out = Out { rx, first, ticker, _guard: guard };
    let body = stream::unfold(out, |mut out| async move {
        let item = match out.first.take() {
            Some(item) => item,
            None => tokio::select! {
                biased;
                item = out.rx.recv() => item?,
                _ = out.ticker.tick() => return Some((Ok::<Bytes, std::io::Error>(Bytes::from_static(b"\n")), out)),
            },
        };
        let bytes = match item {
            Item::Chunk(bytes) => bytes,
            // 已先发了响应头才失败（首个输出等了很久）：按流内失败收尾。
            Item::Failed(failure) => {
                let mut line = serde_json::to_vec(&json!({ "type": "finish", "reason": { "kind": "error", "failure": failureJson(&failure) } })).unwrap_or_default();
                line.push(b'\n');
                Bytes::from(line)
            }
        };
        Some((Ok(bytes), out))
    });
    streamResponse("application/x-ndjson; charset=utf-8", body)
}

async fn run(dsh: Arc<Dsh>, reg: Arc<Registration>, wire: Wire, tx: mpsc::UnboundedSender<Item>, cancel: CancellationToken, permit: OwnedSemaphorePermit) {
    let _permit = permit;
    let started = Instant::now();
    let writer = Arc::new(Mutex::new(Writer { tx, next: 0, open: None, sent: false }));
    let usage = match execute(&dsh, &reg, &wire, &writer, &cancel).await {
        Ok(usage) => usage,
        Err(failure) => {
            let (status, code) = (failure.status, failure.code);
            writer.lock().fail(failure);
            tracing::info!(route = %wire.provider, model = %wire.model, status, code, ms = started.elapsed().as_millis() as u64, "模型桥生成失败");
            return;
        }
    };
    let usage = usage.unwrap_or_default();
    tracing::info!(
        route = %wire.provider, model = %wire.model, status = 200, ms = started.elapsed().as_millis() as u64,
        input = usage.input, output = usage.output, cacheRead = usage.cache_read, cacheWrite = usage.cache_write,
        "模型桥生成完成"
    );
}

async fn execute(dsh: &Arc<Dsh>, reg: &Arc<Registration>, wire: &Wire, writer: &Arc<Mutex<Writer>>, cancel: &CancellationToken) -> Result<Option<Usage>, Failure> {
    let bound = dsh.bind(reg, wire, cancel).await?;
    if !bound.description().toolCalls && !wire.tools.is_empty() {
        return Err(Failure::unsupported("所选模型不支持工具调用，不能用于 dsh 会话"));
    }
    let request = request::build(wire, &bound, &reg.id, &Uuid::new_v4().to_string())?;
    bound.preflight(&request).map_err(Failure::from)?;
    let emit = {
        let writer = writer.clone();
        move |delta: ModelDelta| writer.lock().delta(delta)
    };
    // ACT: 只对「一个分片都还没写出」的限流与网关暂不可用做有限次重试（间隔 1 秒、2 秒）；已经写出内容的失败交给 dsh 处理，
    // 不在桥里重放，避免重复输出。上游 `Retry-After` 在内核传输里不可见，所以用固定间隔。
    let mut attempt = 0;
    let reply = loop {
        match bound.complete(&request, &emit, cancel.clone()).await {
            Ok(reply) => break reply,
            Err(error) => {
                let failure = Failure::from(error);
                if attempt >= maxRetries || writer.lock().sent || cancel.is_cancelled() || !retryable(&failure) {
                    return Err(failure);
                }
                attempt += 1;
                tracing::info!(attempt, status = failure.status, "模型桥重试上游请求");
                tokio::select! {
                    _ = cancel.cancelled() => return Err(Failure::new(499, "ABORTED", "请求已取消")),
                    _ = tokio::time::sleep(Duration::from_secs(attempt as u64)) => {}
                }
            }
        }
    };
    writer.lock().complete(&reply).map_err(|_| Failure::new(499, "ABORTED", "客户端已断开"))?;
    Ok(reply.usage)
}
