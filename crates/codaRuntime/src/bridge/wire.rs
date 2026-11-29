//! 工具桥线上帧与分块。信封、kind 与限额见 N1-D 交接文档《工具桥过渡协议 v1》。
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// 发送方单帧上限：控制线 3 MiB + 64 KiB，留出随机前缀与换行的余量。
pub const maxFrameBytes: usize = 3 * 1024 * 1024;
const chunkBytes: usize = 2 * 1024 * 1024;
/// 单个分块负载上限，与旧 `/_control/kernel/reply` 的正文上限一致。
pub const maxPayloadBytes: usize = 32 * 1024 * 1024;
/// 每代同时缓存的分块总量上限。
pub const maxBufferedBytes: usize = 64 * 1024 * 1024;
const maxIdUnits: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum Tag {
    #[serde(rename = "legacyTool")]
    LegacyTool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Catalog,
    Refresh,
    Documents,
    Bind,
    Select,
    TemporaryOwner,
    Team,
    TeamEvent,
    Bound,
    Execute,
    Update,
    Result,
    Error,
    Cancel,
    Cancelled,
    Release,
    Question,
    Canvas,
    Workbench,
    Answer,
    Chunk,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    #[serde(rename = "type")]
    pub tag: Tag,
    pub v: u8,
    pub kind: Kind,
    pub generation: String,
    pub sessionId: String,
    pub runId: String,
    pub requestId: String,
    pub toolCallId: String,
    pub seq: u64,
    pub body: Value,
}

impl Envelope {
    pub fn new(kind: Kind, generation: &str, body: Value) -> Self {
        Self {
            tag: Tag::LegacyTool,
            v: 1,
            kind,
            generation: generation.into(),
            sessionId: String::new(),
            runId: String::new(),
            requestId: String::new(),
            toolCallId: String::new(),
            seq: 0,
            body,
        }
    }

    /// 标识长度按 UTF-16 单元计，超过 1024 的帧整帧丢弃。
    pub fn validIds(&self) -> bool {
        [
            &self.generation,
            &self.sessionId,
            &self.runId,
            &self.requestId,
            &self.toolCallId,
        ]
        .iter()
        .all(|id| id.encode_utf16().count() <= maxIdUnits)
    }
}

fn line(frame: &Envelope) -> serde_json::Result<Vec<u8>> {
    let mut payload = serde_json::to_vec(frame)?;
    payload.push(b'\n');
    Ok(payload)
}

/// 编码为一行或一组分块行。负载超过 32 MiB 时返回 None，调用方据此按「未执行」结束。
pub fn encode(frame: &Envelope) -> Option<Vec<Vec<u8>>> {
    let whole = line(frame).ok()?;
    if whole.len() <= maxFrameBytes {
        return Some(vec![whole]);
    }
    let body = serde_json::to_vec(&frame.body).ok()?;
    if body.len() > maxPayloadBytes {
        return None;
    }
    let pieces: Vec<&[u8]> = body.chunks(chunkBytes).collect();
    let parts = pieces.len();
    let mut lines = Vec::with_capacity(parts + 1);
    for (part, piece) in pieces.into_iter().enumerate() {
        let chunk = Envelope {
            kind: Kind::Chunk,
            body: json!({"part": part, "parts": parts, "data": STANDARD.encode(piece)}),
            ..frame.clone()
        };
        lines.push(line(&chunk).ok()?);
    }
    let head = Envelope {
        body: json!({"chunked": {"parts": parts, "bytes": body.len()}}),
        ..frame.clone()
    };
    lines.push(line(&head).ok()?);
    Some(lines)
}

/// 同一 `{requestId, seq}` 的分片，按 part 从 0 连续收齐。
#[derive(Default)]
pub struct Reassembly {
    parts: usize,
    next: usize,
    pub bytes: Vec<u8>,
}

impl Reassembly {
    /// 追加一片；分片不连续、总数变化或超过上限时返回 Err。
    pub fn push(&mut self, body: &Value) -> Result<usize, &'static str> {
        let part = body["part"].as_u64().ok_or("分片序号无效")? as usize;
        let parts = body["parts"].as_u64().ok_or("分片总数无效")? as usize;
        let data = body["data"].as_str().ok_or("分片数据无效")?;
        if body.as_object().is_none_or(|b| b.len() != 3)
            || part != self.next
            || (self.next > 0 && parts != self.parts)
            || part >= parts
            || parts > maxPayloadBytes.div_ceil(chunkBytes)
            || data.is_empty()
            || data.len() > chunkBytes.div_ceil(3) * 4
        {
            return Err("分片不连续");
        }
        let decoded = STANDARD.decode(data).map_err(|_| "分片数据无效")?;
        if self.bytes.len() + decoded.len() > maxPayloadBytes {
            return Err("分块负载超过上限");
        }
        self.parts = parts;
        self.next += 1;
        self.bytes.extend_from_slice(&decoded);
        Ok(decoded.len())
    }

    /// 目标帧到达后核对分片齐全、总字节一致，才解码正文。
    pub fn finish(self, header: &Value) -> Result<Value, &'static str> {
        let chunked = &header["chunked"];
        let parts = chunked["parts"].as_u64().ok_or("分块头无效")? as usize;
        let bytes = chunked["bytes"].as_u64().ok_or("分块头无效")? as usize;
        if parts != self.parts || self.next != parts || bytes != self.bytes.len() {
            return Err("分块未收齐");
        }
        serde_json::from_slice(&self.bytes).map_err(|_| "分块正文无效")
    }
}

/// 目标帧是否只携带分块头。
pub fn isChunkedHeader(body: &Value) -> bool {
    body.as_object()
        .is_some_and(|b| b.len() == 1 && b.contains_key("chunked"))
}
