//! 会话记录（transcript）：定位远端 CLI 写下的会话文件，经 `exec` 通道按字节偏移增量读取，
//! 并把 Claude Code、Codex 与 Antigravity（`agy`）的 JSONL 记录规范化为 [`TranscriptEntry`]（设计 §5.1、§5.3）。
//! 解析一律宽容：未知记录类型与坏行直接跳过。格式依据公开文档与开源实现，并在本机实测核对过 CLI 实际写出的文件。

use super::RemoteError;
use super::RemoteHub;
use super::agentApi::{ToolCallSummary, TranscriptEntry, TranscriptPage, TranscriptRole};
use super::api::Adapter;
use super::procTree::runSh;
use super::remoteShell::shellQuote;
use flate2::read::GzDecoder;
use serde_json::Value;
use std::io::Read as _;
use std::time::Duration;

/// 单条记录文字上限（字符数）。
const entryTextMax: usize = 4000;
/// 工具结果文字上限。
const toolResultMax: usize = 1200;
/// 工具调用摘要上限。
const toolSummaryMax: usize = 120;
/// 一页条目文字的总字节上限。
const pageBytesMax: usize = 64 * 1024;
/// 一次从远端读取的字节数。
const chunkBytes: usize = 1024 * 1024;
/// 核对用户消息时一次读取的字节数（整条消息可能很长）。
const verifyChunk: usize = 4 * 1024 * 1024;
/// `limit` 的缺省与上限（条目数）。
const limitDefault: usize = 100;
const limitMax: usize = 500;
/// 从会话记录末尾读多少字节找最近的工作目录：先读一小段，找不到（末尾是很长的工具输出）再多读一些。
const workDirTails: [usize; 2] = [64 * 1024, 512 * 1024];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Claude,
    Codex,
    Agy,
}

impl Format {
    pub(crate) fn of(adapter: Adapter) -> Option<Self> {
        match adapter {
            Adapter::ClaudeCode => Some(Self::Claude),
            Adapter::Codex => Some(Self::Codex),
            Adapter::Agy => Some(Self::Agy),
            Adapter::Generic => None,
        }
    }
}

/// 已定位的会话文件。
#[derive(Clone, Debug)]
pub(crate) struct TranscriptRef {
    pub path: String,
    pub format: Format,
}

fn unavailable() -> RemoteError {
    RemoteError::notFound("TRANSCRIPT_UNAVAILABLE", "该终端没有可读取的会话记录，请改读屏幕")
}

pub(crate) fn transcriptUnavailable() -> RemoteError {
    unavailable()
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push_str("…（已截断）");
    out
}

fn compact(text: &str, max: usize) -> String {
    clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

/// 工具入参里最能说明「做什么」的字段。
fn toolSummary(input: &Value) -> String {
    const keys: &[&str] = &["command", "file_path", "path", "pattern", "url", "query", "description", "prompt", "cmd"];
    if let Some(text) = keys.iter().find_map(|k| input.get(k).and_then(Value::as_str)) {
        return compact(text, toolSummaryMax);
    }
    if let Some(items) = input.get("command").and_then(Value::as_array) {
        let words: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
        return compact(&words.join(" "), toolSummaryMax);
    }
    match input {
        Value::String(s) => compact(s, toolSummaryMax),
        Value::Null => String::new(),
        other => compact(&other.to_string(), toolSummaryMax),
    }
}

fn entry(role: TranscriptRole, text: String) -> TranscriptEntry {
    TranscriptEntry { role, text, tools: Vec::new() }
}

/// 文本块、图片块与其他块 → 文字（图片换成 `[图片]`）。
fn blockText(block: &Value) -> Option<String> {
    match block.get("type").and_then(Value::as_str)? {
        "text" | "input_text" | "output_text" => block.get("text").and_then(Value::as_str).map(str::to_owned),
        "image" | "input_image" => Some("[图片]".to_owned()),
        _ => None,
    }
}

fn contentText(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().filter_map(blockText).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

// ---- Claude Code ----

fn claudeEntries(rec: &Value) -> Vec<TranscriptEntry> {
    if rec.get("isSidechain").and_then(Value::as_bool) == Some(true) || rec.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return Vec::new();
    }
    let content = rec.pointer("/message/content").unwrap_or(&Value::Null);
    match rec.get("type").and_then(Value::as_str) {
        Some("user") => claudeUser(content),
        Some("assistant") => claudeAssistant(content),
        _ => Vec::new(),
    }
}

fn claudeUser(content: &Value) -> Vec<TranscriptEntry> {
    let Value::Array(items) = content else {
        let text = super::transcriptView::unwrapPastedContent(&contentText(content));
        return if text.trim().is_empty() { Vec::new() } else { vec![entry(TranscriptRole::User, clip(&text, entryTextMax))] };
    };
    let mut out = Vec::new();
    let mut texts = Vec::new();
    for item in items {
        if item.get("type").and_then(Value::as_str) == Some("tool_result") {
            let text = contentText(item.get("content").unwrap_or(&Value::Null));
            out.push(entry(TranscriptRole::Tool, clip(&text, toolResultMax)));
        } else if let Some(text) = blockText(item) {
            texts.push(text);
        }
    }
    if !texts.is_empty() {
        let text = super::transcriptView::unwrapPastedContent(&texts.join("\n"));
        if !text.trim().is_empty() {
            out.insert(0, entry(TranscriptRole::User, clip(&text, entryTextMax)));
        }
    }
    out
}

fn claudeAssistant(content: &Value) -> Vec<TranscriptEntry> {
    let mut texts = Vec::new();
    let mut tools = Vec::new();
    match content {
        Value::String(s) => texts.push(s.clone()),
        Value::Array(items) => {
            for item in items {
                if item.get("type").and_then(Value::as_str) == Some("tool_use") {
                    let name = item.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned();
                    tools.push(ToolCallSummary { name, summary: toolSummary(item.get("input").unwrap_or(&Value::Null)) });
                } else if item.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(text) = item.get("text").and_then(Value::as_str)
                {
                    texts.push(text.to_owned());
                }
            }
        }
        _ => {}
    }
    let text = clip(texts.join("\n").trim(), entryTextMax);
    if text.is_empty() && tools.is_empty() {
        return Vec::new();
    }
    vec![TranscriptEntry { role: TranscriptRole::Assistant, text, tools }]
}

// ---- Codex ----

/// Codex 在用户角色下注入的上下文消息，不是真人输入。
fn isInjected(text: &str) -> bool {
    let t = text.trim_start();
    ["<environment_context", "<user_instructions", "<permissions", "<collaboration_mode", "<skills_instructions", "# AGENTS.md", "<INSTRUCTIONS", "<user_shell_command", "<turn_aborted"].iter().any(|p| t.starts_with(p))
}

fn codexEntries(rec: &Value) -> Vec<TranscriptEntry> {
    if rec.get("type").and_then(Value::as_str) != Some("response_item") {
        return Vec::new();
    }
    let Some(payload) = rec.get("payload") else { return Vec::new() };
    match payload.get("type").and_then(Value::as_str) {
        Some("message") => codexMessage(payload),
        Some("function_call" | "custom_tool_call" | "local_shell_call") => codexCall(payload),
        Some("function_call_output" | "custom_tool_call_output") => codexOutput(payload),
        _ => Vec::new(),
    }
}

fn codexMessage(payload: &Value) -> Vec<TranscriptEntry> {
    let role = match payload.get("role").and_then(Value::as_str) {
        Some("user") => TranscriptRole::User,
        Some("assistant") => TranscriptRole::Assistant,
        _ => return Vec::new(),
    };
    let text = contentText(payload.get("content").unwrap_or(&Value::Null));
    if text.trim().is_empty() || (role == TranscriptRole::User && isInjected(&text)) {
        return Vec::new();
    }
    vec![entry(role, clip(&text, entryTextMax))]
}

fn codexCall(payload: &Value) -> Vec<TranscriptEntry> {
    let name = payload.get("name").and_then(Value::as_str).unwrap_or("shell").to_owned();
    let raw = payload.get("arguments").or_else(|| payload.get("input")).or_else(|| payload.get("action"));
    let input = match raw {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| Value::String(s.clone())),
        Some(other) => other.clone(),
        None => Value::Null,
    };
    vec![TranscriptEntry { role: TranscriptRole::Assistant, text: String::new(), tools: vec![ToolCallSummary { name, summary: toolSummary(&input) }] }]
}

fn codexOutput(payload: &Value) -> Vec<TranscriptEntry> {
    let output = payload.get("output").unwrap_or(&Value::Null);
    let text = match output {
        Value::String(s) => s.clone(),
        other => other.get("content").map(contentText).filter(|t| !t.is_empty()).unwrap_or_else(|| other.to_string()),
    };
    vec![entry(TranscriptRole::Tool, clip(&text, toolResultMax))]
}

// ---- Antigravity (agy) ----

/// 提取 `<USER_REQUEST>…</USER_REQUEST>` 中的用户原文（去掉 `agy` 追加的时间/设置元数据块）。
pub(crate) fn agyUserRequest(content: &str) -> &str {
    if let Some(after) = content.split_once("<USER_REQUEST>").map(|(_, rest)| rest)
        && let Some((inner, _)) = after.split_once("</USER_REQUEST>")
    {
        return inner.trim();
    }
    content.trim()
}

/// `agy` 的 `tool_calls[].args` 值常为 JSON 编码的字符串（如 `"\"ls -la\""`），先尝试解一层引号再取摘要。
fn agyToolSummary(args: &Value) -> String {
    const keys: &[&str] = &["CommandLine", "Path", "toolSummary", "command", "file_path", "path", "pattern", "url", "query", "description", "prompt", "Prompt", "ToolName", "cmd"];
    if let Some(val) = keys.iter().find_map(|k| args.get(*k)) {
        if let Some(raw) = val.as_str() {
            let unquoted = serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.to_owned());
            return compact(&unquoted, toolSummaryMax);
        }
        return toolSummary(val);
    }
    toolSummary(args)
}

/// 去掉 `GENERIC` 工具结果开头的 `Created At:` / `Completed At:` 时间头，给摘要留出正文预算。
pub(crate) fn stripAgyTimestamps(text: &str) -> &str {
    let mut rest = text;
    for prefix in ["Created At:", "Completed At:"] {
        if rest.starts_with(prefix) {
            rest = rest.split_once('\n').map_or("", |(_, tail)| tail);
        }
    }
    rest.trim()
}

fn agyHasMedia(rec: &Value) -> bool {
    rec.get("media").and_then(Value::as_array).is_some_and(|items| !items.is_empty())
}

fn agyEntries(rec: &Value) -> Vec<TranscriptEntry> {
    match rec.get("type").and_then(Value::as_str) {
        Some("USER_INPUT") => {
            if rec.get("source").and_then(Value::as_str) == Some("SYSTEM") {
                return Vec::new();
            }
            let text = rec.get("content").and_then(Value::as_str).map(agyUserRequest).unwrap_or("");
            let combined = match (text.is_empty(), agyHasMedia(rec)) {
                (true, true) => "[图片]".to_owned(),
                (true, false) => return Vec::new(),
                (false, true) => format!("{text}\n[图片]"),
                (false, false) => text.to_owned(),
            };
            vec![entry(TranscriptRole::User, clip(&combined, entryTextMax))]
        }
        Some("PLANNER_RESPONSE") => {
            let text = rec.get("content").and_then(Value::as_str).map(str::trim).unwrap_or("");
            let tools: Vec<ToolCallSummary> = rec
                .get("tool_calls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|call| {
                    let name = call.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned();
                    let summary = agyToolSummary(call.get("args").unwrap_or(&Value::Null));
                    ToolCallSummary { name, summary }
                })
                .collect();
            let text = clip(text, entryTextMax);
            if text.is_empty() && tools.is_empty() {
                return Vec::new();
            }
            vec![TranscriptEntry { role: TranscriptRole::Assistant, text, tools }]
        }
        Some("GENERIC") => {
            let body = rec
                .get("content")
                .and_then(Value::as_str)
                .map(stripAgyTimestamps)
                .filter(|t| !t.is_empty())
                .or_else(|| rec.get("error").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()));
            let text = match body {
                Some(t) => t,
                None if agyHasMedia(rec) => "[图片]",
                None => return Vec::new(),
            };
            vec![entry(TranscriptRole::Tool, clip(text, toolResultMax))]
        }
        _ => Vec::new(),
    }
}

/// 解析一行记录：非 JSON、未知类型返回空。
pub(crate) fn parseLine(format: Format, line: &str) -> Vec<TranscriptEntry> {
    let Ok(rec) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    match format {
        Format::Claude => claudeEntries(&rec),
        Format::Codex => codexEntries(&rec),
        Format::Agy => agyEntries(&rec),
    }
}

// ---- 增量读取 ----

fn entryBytes(e: &TranscriptEntry) -> usize {
    e.text.len() + e.tools.iter().map(|t| t.name.len() + t.summary.len()).sum::<usize>() + 16
}

/// 一次读取的结果。
pub(crate) struct Read {
    pub page: TranscriptPage,
}

/// 用户消息的原文（不截断），供发送后核对会话记录；`queued` 时另认 Claude Code 工作中排队的消息（`queue-operation` 的 `enqueue`，TV0 实测）。
pub(crate) fn submittedTexts(format: Format, line: &str, queued: bool) -> Vec<String> {
    let Ok(rec) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    if queued && format == Format::Claude && rec.get("type").and_then(Value::as_str) == Some("queue-operation") && rec.get("operation").and_then(Value::as_str) == Some("enqueue") {
        return rec.get("content").map(contentText).into_iter().collect();
    }
    match format {
        Format::Claude => {
            let user = rec.get("type").and_then(Value::as_str) == Some("user") && rec.get("isSidechain").and_then(Value::as_bool) != Some(true);
            let content = rec.pointer("/message/content").unwrap_or(&Value::Null);
            let blocks = !matches!(content, Value::Array(items) if items.iter().any(|i| i.get("type").and_then(Value::as_str) == Some("tool_result")));
            if user && blocks { vec![contentText(content)] } else { Vec::new() }
        }
        Format::Codex => {
            let payload = rec.get("payload");
            let isUser = rec.get("type").and_then(Value::as_str) == Some("response_item")
                && payload.and_then(|p| p.get("type")).and_then(Value::as_str) == Some("message")
                && payload.and_then(|p| p.get("role")).and_then(Value::as_str) == Some("user");
            let text = payload.map(|p| contentText(p.get("content").unwrap_or(&Value::Null))).unwrap_or_default();
            if isUser && !isInjected(&text) { vec![text] } else { Vec::new() }
        }
        Format::Agy => {
            let isUser = rec.get("type").and_then(Value::as_str) == Some("USER_INPUT")
                && rec.get("source").and_then(Value::as_str) != Some("SYSTEM");
            let text = rec.get("content").and_then(Value::as_str).map(agyUserRequest).unwrap_or("");
            if !isUser {
                Vec::new()
            } else if !text.is_empty() {
                vec![text.to_owned()]
            } else if agyHasMedia(&rec) {
                vec!["[图片]".to_owned()]
            } else {
                Vec::new()
            }
        }
    }
}

/// 达到此字节阈值才启用远端 `gzip -1` 压缩传输，小块省去 `gzip` 子进程开销。
const compressMinBytes: usize = 4096;

/// 读取 `offset` 起的原始字节（至多 `chunk`），返回（文件大小，数据）；大块自动走 `gzip -1` 压缩传输。
pub(crate) async fn readRaw(hub: &RemoteHub, hostId: &str, path: &str, offset: u64, chunk: usize) -> Result<(u64, Vec<u8>), RemoteError> {
    let script = format!(
        "f={}\ns=$(wc -c < \"$f\" 2>/dev/null || echo -1)\n[ \"$s\" -ge 0 ] 2>/dev/null || {{ printf 'SIZE -1\\n'; exit 0; }}\nif [ {chunk} -ge {compressMinBytes} ] && command -v gzip >/dev/null 2>&1; then\n  printf 'SIZE %s gz\\n' \"$s\"\n  tail -c +{} \"$f\" 2>/dev/null | head -c {chunk} | gzip -1\nelse\n  printf 'SIZE %s\\n' \"$s\"\n  tail -c +{} \"$f\" 2>/dev/null | head -c {chunk}\nfi\nexit 0\n",
        shellQuote(path),
        offset + 1,
        offset + 1
    );
    let maxWire = chunk + (chunk / 100) + 1024;
    let out = runSh(hub, hostId, &script, Duration::from_secs(20), maxWire).await?;
    let (size, compressed, payload) = splitHeader(&out.stdout)?;
    let data = decodePayload(payload, compressed, chunk)?;
    Ok((size, data))
}

/// 一次往返直接读取文件末尾至多 `maxBytes`（合并 `wc -c` + `tail` + 可选 `gzip -1`），返回（文件总大小，起始偏移，数据）。
pub(crate) async fn readTail(hub: &RemoteHub, hostId: &str, path: &str, maxBytes: usize) -> Result<(u64, u64, Vec<u8>), RemoteError> {
    let script = format!(
        "f={}\ns=$(wc -c < \"$f\" 2>/dev/null || echo -1)\n[ \"$s\" -ge 0 ] 2>/dev/null || {{ printf 'TAIL -1 0 raw\\n'; exit 0; }}\nfrom=$(( s > {maxBytes} ? s - {maxBytes} : 0 ))\nlen=$(( s - from ))\nif [ \"$len\" -ge {compressMinBytes} ] && command -v gzip >/dev/null 2>&1; then\n  printf 'TAIL %s %s gz\\n' \"$s\" \"$from\"\n  tail -c +$((from + 1)) \"$f\" 2>/dev/null | head -c \"$len\" | gzip -1\nelse\n  printf 'TAIL %s %s raw\\n' \"$s\" \"$from\"\n  tail -c +$((from + 1)) \"$f\" 2>/dev/null | head -c \"$len\"\nfi\nexit 0\n",
        shellQuote(path),
    );
    let maxWire = maxBytes + (maxBytes / 100) + 1024;
    let out = runSh(hub, hostId, &script, Duration::from_secs(20), maxWire).await?;
    let (size, from, compressed, payload) = splitTailHeader(&out.stdout)?;
    let data = decodePayload(payload, compressed, maxBytes)?;
    Ok((size, from, data))
}

/// `offset` 之后出现的用户消息原文（各带其所在行末尾的偏移），以及读到的完整行末尾偏移。
pub(crate) async fn readUsers(hub: &RemoteHub, hostId: &str, tr: &TranscriptRef, offset: u64, queued: bool) -> Result<(Vec<(String, u64)>, u64), RemoteError> {
    let (_, data) = readRaw(hub, hostId, &tr.path, offset, verifyChunk).await?;
    let end = data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let mut texts = Vec::new();
    let mut at = offset;
    for line in data[..end].split_inclusive(|b| *b == b'\n') {
        at += line.len() as u64;
        texts.extend(submittedTexts(tr.format, &String::from_utf8_lossy(line), queued).into_iter().map(|t| (t, at)));
    }
    Ok((texts, offset + end as u64))
}

/// 从 `offset` 起读一页：偏移只前进到完整行末尾；`limit` 为条目数上限。
pub(crate) async fn readPage(hub: &RemoteHub, hostId: &str, tr: &TranscriptRef, offset: u64, limit: Option<u32>) -> Result<Read, RemoteError> {
    let limit = limit.map_or(limitDefault, |l| (l as usize).clamp(1, limitMax));
    let (size, data) = readRaw(hub, hostId, &tr.path, offset, chunkBytes).await?;
    Ok(Read { page: pageOf(tr.format, &data, offset, size, limit) })
}

fn splitHeader(raw: &[u8]) -> Result<(u64, bool, &[u8]), RemoteError> {
    let end = raw.iter().position(|b| *b == b'\n').ok_or_else(unavailable)?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut parts = head.strip_prefix("SIZE ").ok_or_else(unavailable)?.split_whitespace();
    let size: i64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(-1);
    if size < 0 {
        return Err(unavailable());
    }
    let compressed = parts.next() == Some("gz");
    Ok((size as u64, compressed, &raw[end + 1..]))
}

fn splitTailHeader(raw: &[u8]) -> Result<(u64, u64, bool, &[u8]), RemoteError> {
    let end = raw.iter().position(|b| *b == b'\n').ok_or_else(unavailable)?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut parts = head.strip_prefix("TAIL ").ok_or_else(unavailable)?.split_whitespace();
    let size: i64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(-1);
    if size < 0 {
        return Err(unavailable());
    }
    let from: u64 = parts.next().and_then(|s| s.parse().ok()).ok_or_else(unavailable)?;
    let compressed = parts.next() == Some("gz");
    Ok((size as u64, from, compressed, &raw[end + 1..]))
}

/// 解压远端 `gzip` 负载；限制解压字节上限防止畸形输入膨胀。
fn decodePayload(payload: &[u8], compressed: bool, limit: usize) -> Result<Vec<u8>, RemoteError> {
    if !compressed || payload.is_empty() {
        return Ok(payload.to_vec());
    }
    let cap = limit.saturating_add(4096);
    let mut out = Vec::with_capacity(payload.len().saturating_mul(4).min(cap));
    GzDecoder::new(payload).take(cap as u64).read_to_end(&mut out).map_err(|_| unavailable())?;
    Ok(out)
}

fn pageOf(format: Format, data: &[u8], offset: u64, size: u64, limit: usize) -> TranscriptPage {
    let mut entries = Vec::new();
    let (mut consumed, mut bytes) = (0usize, 0usize);
    let mut truncated = false;
    let mut rest = data;
    while let Some(nl) = rest.iter().position(|b| *b == b'\n') {
        let parsed = parseLine(format, &String::from_utf8_lossy(&rest[..nl]));
        let added: usize = parsed.iter().map(entryBytes).sum();
        if !entries.is_empty() && (entries.len() + parsed.len() > limit || bytes + added > pageBytesMax) {
            truncated = true;
            break;
        }
        bytes += added;
        entries.extend(parsed);
        consumed += nl + 1;
        rest = &rest[nl + 1..];
    }
    // 整块读满却没有换行：单行超过块大小，跳过它避免卡死
    if consumed == 0 && data.len() >= chunkBytes && !data.contains(&b'\n') {
        consumed = data.len();
    }
    let nextOffset = offset + consumed as u64;
    TranscriptPage { entries, nextOffset, truncated: truncated || (data.len() >= chunkBytes && nextOffset < size) }
}

/// CLI Agent 最近一次记录的工作目录与分支。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkDir {
    pub path: String,
    pub branch: Option<String>,
}

/// 读会话记录末尾，取最后一条带工作目录的记录：Claude Code 每条记录带 `cwd` 与 `gitBranch`；
/// Codex 的 `turn_context` / `session_meta` 在 `payload.cwd`，分支只在 `session_meta` 的 `payload.git.branch`；
/// `agy` 会话记录不记 `cwd`，直接跳过读取。
pub(crate) async fn readWorkDir(hub: &RemoteHub, hostId: &str, tr: &TranscriptRef) -> Option<WorkDir> {
    if tr.format == Format::Agy {
        return None;
    }
    for tail in workDirTails {
        let script = format!("tail -c {tail} {} 2>/dev/null\nexit 0\n", shellQuote(&tr.path));
        let out = runSh(hub, hostId, &script, Duration::from_secs(15), tail + 64).await.ok()?;
        // 第一行可能从中间截断，解析失败自然跳过；从最新的一行往前找
        if let Some(found) = String::from_utf8_lossy(&out.stdout).lines().rev().find_map(|line| workDirOf(tr.format, line)) {
            return Some(found);
        }
        if out.stdout.len() < tail {
            // 整个文件都读过了
            return None;
        }
    }
    None
}

fn workDirOf(format: Format, line: &str) -> Option<WorkDir> {
    if !line.contains("\"cwd\"") {
        return None;
    }
    let value: Value = serde_json::from_str(line).ok()?;
    let (holder, branch) = match format {
        Format::Claude => (&value, value.get("gitBranch")),
        Format::Codex => {
            let payload = value.get("payload")?;
            (payload, payload.get("git").and_then(|git| git.get("branch")))
        }
        Format::Agy => return None,
    };
    let path = holder.get("cwd")?.as_str()?;
    let clean = |text: &str| !text.is_empty() && text.len() < 1024 && !text.chars().any(char::is_control);
    if !path.starts_with('/') || !clean(path) {
        return None;
    }
    let branch = branch.and_then(Value::as_str).filter(|b| clean(b) && *b != "HEAD").map(str::to_owned);
    Some(WorkDir { path: path.to_owned(), branch })
}

/// `agy` 会话标题查询脚本：只读 `$HOME/.gemini/antigravity-cli/conversation_summaries.db` 中该会话的 `title` 与 `preview`（绝不触碰凭据）。
const agyTitlePy: &str = r#"import os, sqlite3, sys
from urllib.parse import quote

cid = sys.argv[1]
db = os.path.join(os.path.expanduser("~"), ".gemini", "antigravity-cli", "conversation_summaries.db")
if not os.path.isfile(db):
    sys.exit(0)
uri = "file:" + quote(db, safe="/")
con = None
row = None
for q in ("?mode=ro", "?mode=ro&immutable=1"):
    try:
        con = sqlite3.connect(uri + q, uri=True, timeout=2.0)
        row = con.execute("SELECT title, preview FROM conversation_summaries WHERE conversation_id = ?", (cid,)).fetchone()
        break
    except Exception:
        if con is not None:
            try:
                con.close()
            except Exception:
                pass
            con = None
if con is not None:
    try:
        con.close()
    except Exception:
        pass
if row:
    clean = lambda v: (v if isinstance(v, str) else "").replace("\t", " ").replace("\r", " ").replace("\n", " ").strip()
    print("{}\t{}".format(clean(row[0]), clean(row[1])))
"#;

/// Claude Code 会话标题查询脚本：优先级 `custom-title` > `ai-title` > 首条可读用户消息（大文件分块按字节扫描，不漏中段标题）。
const claudeTitlePy: &str = r#"import json, os, re, sys

path = sys.argv[1]
if not os.path.isfile(path):
    sys.exit(0)
size = os.path.getsize(path)
if size <= 0:
    sys.exit(0)

ansi_re = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
pasted_re = re.compile(r'(?:^|\n)<pasted_content id="([A-Za-z0-9_-]{1,32})">\r?\n(?:(.*?)\r?\n)?</pasted_content id="\1">(?=\r?\n|$)', re.DOTALL)
hidden_cmds = {"/model", "/effort", "/fast", "/output-style", "/theme", "/config", "/statusline", "/vim", "/color", "/clear", "/exit", "/quit"}

def tagged(text, tag):
    o, c = "<" + tag + ">", "</" + tag + ">"
    i = text.find(o)
    if i < 0:
        return None
    j = text.find(c, i + len(o))
    return text[i + len(o):j] if j >= 0 else None

def strip_meta(text):
    while True:
        s = text.lstrip()
        matched = False
        for tag in ("system-reminder", "local-command-caveat"):
            o, c = "<" + tag + ">", "</" + tag + ">"
            if s.startswith(o):
                j = s.find(c, len(o))
                if j >= 0:
                    text = s[j + len(c):]
                    matched = True
                    break
        if not matched:
            return s

def first_line(text):
    for ln in text.splitlines():
        s = ln.strip()
        if s:
            return s[:120]
    return ""

def unwrap_pasted(text):
    if '<pasted_content id="' not in text:
        return text
    return pasted_re.sub(lambda m: ("\n" if m.group(0).startswith("\n") else "") + (m.group(2) or ""), text).strip()

def user_cand(text):
    s = strip_meta(text).strip()
    if not s or s.startswith("[Request interrupted by user") or s.startswith("<task-notification>"):
        return ""
    if not s.startswith('<pasted_content id="'):
        cmd = tagged(text, "command-name")
        if cmd is not None:
            name = cmd.strip()
            if name in hidden_cmds:
                return ""
            args = (tagged(text, "command-args") or "").strip()
            return (name + (" " + args if args else ""))[:120]
        bash_in = tagged(text, "bash-input")
        if bash_in is not None:
            return ("! " + bash_in.strip())[:120]
        for tag in ("local-command-stdout", "local-command-stderr", "bash-stdout", "bash-stderr"):
            if tagged(text, tag) is not None:
                return ""
    if s.startswith("<system-reminder>") or s.startswith("<local-command-caveat>"):
        return ""
    return first_line(ansi_re.sub("", unwrap_pasted(s)))

custom_title = ""
ai_title = ""
first = ""

def visit(raw, titles_only=False):
    global custom_title, ai_title, first
    try:
        rec = json.loads(raw)
    except Exception:
        return
    if not isinstance(rec, dict):
        return
    t = rec.get("type")
    if t == "custom-title":
        v = rec.get("customTitle")
        if isinstance(v, str) and v.strip():
            custom_title = v.strip()
        return
    if t == "ai-title":
        v = rec.get("aiTitle")
        if isinstance(v, str) and v.strip():
            ai_title = v.strip()
        return
    if titles_only or first or rec.get("isSidechain") is True or rec.get("agentId"):
        return
    if t == "user":
        if rec.get("isMeta") is True or rec.get("isCompactSummary") is True or rec.get("isVisibleInTranscriptOnly") is True:
            return
        msg = rec.get("message")
        content = msg.get("content") if isinstance(msg, dict) else None
        if isinstance(content, str):
            first = user_cand(content)
        elif isinstance(content, list):
            parts = [b.get("text") for b in content if isinstance(b, dict) and b.get("type") == "text" and isinstance(b.get("text"), str)]
            if parts:
                first = user_cand("\n".join(parts))

try:
    with open(path, "rb") as fh:
        read_b = 0
        for raw in fh:
            read_b += len(raw)
            if b'"custom-title"' in raw or b'"ai-title"' in raw or (not first and b'"user"' in raw):
                visit(raw, False)
            if first and read_b >= 262144:
                break
            if read_b >= 524288:
                break
        if size > read_b:
            max_scan = 64 * 1024 * 1024
            if size - read_b > max_scan:
                fh.seek(size - max_scan)
                fh.readline()
            carry = b""
            while True:
                chunk = fh.read(524288)
                if not chunk:
                    break
                buf = carry + chunk
                nl = buf.rfind(b"\n")
                if nl < 0:
                    carry = buf if len(buf) <= 262144 else b""
                    continue
                body = buf[:nl + 1]
                carry = buf[nl + 1:]
                if b'"custom-title"' in body or b'"ai-title"' in body:
                    for raw in body.splitlines():
                        if b'"custom-title"' in raw or b'"ai-title"' in raw:
                            visit(raw, True)
            if carry and (b'"custom-title"' in carry or b'"ai-title"' in carry):
                visit(carry, True)
except OSError:
    sys.exit(0)

out = (custom_title or ai_title or first).replace("\t", " ").replace("\r", " ").replace("\n", " ").strip()
if out:
    print(out)
"#;

/// `agy` 远端 `conversation_summaries.db` 中单条会话的标题与预览（只读，绝不触碰凭据）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AgyDbTitle {
    pub title: Option<String>,
    pub preview: Option<String>,
}

fn cleanSessionTitle(raw: &str) -> Option<String> {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).take(120).collect::<String>().trim().to_owned();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// 读远端 `$HOME/.gemini/antigravity-cli/conversation_summaries.db` 中指定会话的 `title` 与 `preview`。
pub(crate) async fn readAgyTitle(hub: &RemoteHub, hostId: &str, sessionId: &str) -> AgyDbTitle {
    if !validSessionId(sessionId) {
        return AgyDbTitle::default();
    }
    let script = format!(
        "if command -v python3 >/dev/null 2>&1; then\n\
  python3 -c {} {}\n\
  exit 0\n\
fi\n\
db=\"$HOME/.gemini/antigravity-cli/conversation_summaries.db\"\n\
[ -f \"$db\" ] && command -v sqlite3 >/dev/null 2>&1 || exit 0\n\
sqlite3 -readonly -separator $'\\t' \"$db\" \"SELECT replace(replace(title,char(10),' '),char(9),' '), replace(replace(preview,char(10),' '),char(9),' ') FROM conversation_summaries WHERE conversation_id = '{sessionId}' LIMIT 1;\" 2>/dev/null\n\
exit 0\n",
        shellQuote(agyTitlePy),
        shellQuote(sessionId),
    );
    let Ok(out) = runSh(hub, hostId, &script, Duration::from_secs(8), 4096).await else {
        return AgyDbTitle::default();
    };
    let text = out.stdoutText();
    let Some(line) = text.lines().next() else {
        return AgyDbTitle::default();
    };
    let mut parts = line.splitn(2, '\t');
    let title = parts.next().and_then(cleanSessionTitle);
    let preview = parts.next().and_then(cleanSessionTitle);
    AgyDbTitle { title, preview }
}

/// 读远端 Claude Code 会话文件的最新标题（`custom-title` > `ai-title` > 首条可读用户消息）。
pub(crate) async fn readClaudeTitle(hub: &RemoteHub, hostId: &str, path: &str) -> Option<String> {
    let quoted = shellQuote(path);
    let script = format!(
        "if command -v python3 >/dev/null 2>&1; then\n\
  python3 -c {} {quoted}\n\
  exit 0\n\
fi\n\
[ -f {quoted} ] || exit 0\n\
awk 'BEGIN{{ct=\"\";at=\"\"}} /\"customTitle\"[[:space:]]*:/{{s=$0;sub(/.*\"customTitle\"[[:space:]]*:[[:space:]]*\"/,\"\",s);sub(/\".*/,\"\",s);if(s!=\"\") ct=s}} /\"aiTitle\"[[:space:]]*:/{{s=$0;sub(/.*\"aiTitle\"[[:space:]]*:[[:space:]]*\"/,\"\",s);sub(/\".*/,\"\",s);if(s!=\"\") at=s}} END{{if(ct!=\"\") print ct; else if(at!=\"\") print at}}' {quoted} 2>/dev/null\n\
exit 0\n",
        shellQuote(claudeTitlePy),
    );
    let out = runSh(hub, hostId, &script, Duration::from_secs(10), 4096).await.ok()?;
    out.stdoutText().lines().next().and_then(cleanSessionTitle)
}

/// 读远端 CLI 会话的显示标题（供终端标签与可接入列表显示）。
pub(crate) async fn readSessionTitle(hub: &RemoteHub, hostId: &str, tr: &TranscriptRef) -> Option<String> {
    match tr.format {
        Format::Agy => {
            let sid = agySessionIdOf(&tr.path)?;
            let found = readAgyTitle(hub, hostId, sid).await;
            found.title.or(found.preview)
        }
        Format::Claude => readClaudeTitle(hub, hostId, &tr.path).await,
        Format::Codex => None,
    }
}

/// 会话文件当前大小（字节）；文件不存在返回 `None`。
pub(crate) async fn fileSize(hub: &RemoteHub, hostId: &str, path: &str) -> Option<u64> {
    let script = format!("wc -c < {} 2>/dev/null\nexit 0\n", shellQuote(path));
    let out = runSh(hub, hostId, &script, Duration::from_secs(8), 64).await.ok()?;
    out.stdoutText().trim().parse().ok()
}

// ---- 定位 ----

/// 路径输出的校验：绝对路径、单行、不含控制字符。
fn validPath(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    (line.starts_with('/') && line.len() < 1024 && !line.chars().any(char::is_control)).then(|| line.to_owned())
}

pub(crate) fn validSessionId(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Claude Code 会话文件：先查内存缓存，再优先 O(1) 测 `cwd` 精确路径，未命中回退 `<配置目录>/projects/*/<sessionId>.jsonl`。
pub(crate) async fn locateClaudeBySessionHint(hub: &RemoteHub, hostId: &str, sid: &str, cwd: Option<&str>) -> Option<TranscriptRef> {
    if !validSessionId(sid) {
        return None;
    }
    if let Some(cached) = hub.cachedTranscriptPath(hostId, sid) {
        return Some(TranscriptRef { path: cached, format: Format::Claude });
    }
    let fast = cwd
        .filter(|c| c.starts_with('/'))
        .map(|c| format!("exact=\"$H/projects/\"{}/{sid}.jsonl\n[ -f \"$exact\" ] && {{ echo \"$exact\"; exit 0; }}\n", shellQuote(&claudeProjectDir(c))))
        .unwrap_or_default();
    let script = format!("H=\"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}\"\n{fast}for f in \"$H\"/projects/*/{sid}.jsonl; do [ -f \"$f\" ] && {{ echo \"$f\"; break; }}; done\nexit 0\n");
    let out = runSh(hub, hostId, &script, Duration::from_secs(10), 4096).await.ok()?;
    let path = validPath(&out.stdoutText())?;
    hub.rememberTranscriptPath(hostId, sid, &path);
    Some(TranscriptRef { path, format: Format::Claude })
}

/// 进程刚启动后等待其写出 `sessions/<pid>.json` / `log/cli-*.log` 的宽限秒数；窗口内不走目录级 `find` 盲猜。
const sessionRegisterGraceSecs: u64 = 5;

/// 按远端进程定位会话记录时的上下文与排除提示：防止新会话尚未建文件前串到同目录其他活跃会话。
pub(crate) struct ProcessLocate<'a> {
    pub pid: u32,
    pub startedAt: u64,
    pub elapsed: u64,
    /// 是否允许在缺少进程会话登记文件时回退到目录/全局 `find -newermt`（预设了 `--session-id` / `--resume` / 索引会话时为 `false`）。
    pub allowDirFallback: bool,
    pub excludePaths: &'a [String],
    pub excludeSids: &'a [String],
}

fn cleanSkipList(items: &[String]) -> String {
    items
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .collect::<Vec<_>>()
        .join("\n")
}

fn claudeLocateByProcessScript(hint: &ProcessLocate<'_>, cwdCmd: &str) -> String {
    let mut script = format!(
        "H=\"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}\"\n\
cwd=$({cwdCmd})\n\
dir=\n\
[ -n \"$cwd\" ] && dir=$(printf '%s' \"$cwd\" | LC_ALL=C tr -c 'A-Za-z0-9' '-')\n\
sf=\"$H/sessions/{pid}.json\"\n\
if [ -f \"$sf\" ]; then\n\
  sid=$(head -c 2000 \"$sf\" 2>/dev/null | grep -oE '\"sessionId\"[[:space:]]*:[[:space:]]*\"[^\"]*\"' | head -n 1 | sed -E 's/^\"sessionId\"[[:space:]]*:[[:space:]]*\"//;s/\"$//')\n\
  if [ -n \"$sid\" ]; then\n\
    if [ -n \"$dir\" ] && [ -f \"$H/projects/$dir/$sid.jsonl\" ]; then echo \"$H/projects/$dir/$sid.jsonl\"; exit 0; fi\n\
    for f in \"$H\"/projects/*/\"$sid\".jsonl; do [ -f \"$f\" ] && {{ echo \"$f\"; exit 0; }}; done\n\
  fi\n\
  exit 0\n\
fi\n",
        pid = hint.pid,
    );
    if !hint.allowDirFallback {
        script.push_str("exit 0\n");
        return script;
    }
    if hint.elapsed < sessionRegisterGraceSecs {
        script.push_str("[ -d \"$H/sessions\" ] && exit 0\n");
    }
    let skipPaths = shellQuote(&cleanSkipList(hint.excludePaths));
    let skipSids = shellQuote(&cleanSkipList(hint.excludeSids));
    script.push_str(&format!(
        "[ -n \"$dir\" ] && [ -d \"$H/projects/$dir\" ] || exit 0\n\
nl='\n'\n\
skip_paths={skipPaths}\n\
skip_sids={skipSids}\n\
busy_sids=$(for f in \"$H\"/sessions/*.json; do\n\
  [ -f \"$f\" ] || continue\n\
  head -c 2000 \"$f\" 2>/dev/null | grep -oE '\"sessionId\"[[:space:]]*:[[:space:]]*\"[^\"]*\"' | head -n 1 | sed -E 's/^\"sessionId\"[[:space:]]*:[[:space:]]*\"//;s/\"$//'\n\
done)\n\
(find \"$H/projects/$dir\" -maxdepth 1 -name '*.jsonl' ! -name 'agent-*.jsonl' -type f -newermt \"@{startedAt}\" 2>/dev/null || ls -t \"$H/projects/$dir\"/*.jsonl 2>/dev/null) | head -n 50 | while IFS= read -r f; do\n\
  [ -f \"$f\" ] || continue\n\
  b=${{f##*/}}\n\
  case \"$b\" in agent-*.jsonl) continue ;; esac\n\
  b=${{b%.jsonl}}\n\
  if [ -n \"$skip_paths\" ]; then case \"$nl$skip_paths$nl\" in *\"$nl$f$nl\"*) continue ;; esac; fi\n\
  if [ -n \"$skip_sids\" ]; then case \"$nl$skip_sids$nl\" in *\"$nl$b$nl\"*) continue ;; esac; fi\n\
  if [ -n \"$busy_sids\" ]; then case \"$nl$busy_sids$nl\" in *\"$nl$b$nl\"*) continue ;; esac; fi\n\
  m=$(stat -c %Y \"$f\" 2>/dev/null || stat -f %m \"$f\" 2>/dev/null)\n\
  [ -n \"$m\" ] && [ \"$m\" -ge {startedAt} ] || continue\n\
  echo \"$m $f\"\n\
done | sort -rn | head -n 1 | cut -d' ' -f2-\n\
exit 0\n",
        startedAt = hint.startedAt,
    ));
    script
}

/// 手动启动或切换会话后的 Claude Code：单次往返内合并读 `<配置目录>/sessions/<pid>.json`、优先匹配 `cwd` 精确路径再通配定位 `.jsonl`。
/// 一旦 `sessions/<pid>.json` 已存在或调用方已预设 `sessionId`，对应 `.jsonl` 尚未落盘时直接返回 `None`，绝不回退目录扫描串到其他会话；
/// 仅对手动启动且缺少进程登记文件的旧版 CLI 回退 `/proc/<pid>/cwd` 扫描，并排除其他 `sessions/*.json` 与同机已认领终端的会话文件。
pub(crate) async fn locateClaudeByProcess(hub: &RemoteHub, hostId: &str, hint: &ProcessLocate<'_>) -> Option<TranscriptRef> {
    let cwdCmd = format!("readlink /proc/{}/cwd 2>/dev/null", hint.pid);
    let script = claudeLocateByProcessScript(hint, &cwdCmd);
    let out = runSh(hub, hostId, &script, Duration::from_secs(10), 4096).await.ok()?;
    let path = validPath(&out.stdoutText())?;
    if let Some(sid) = path.rsplit('/').next().and_then(|n| n.strip_suffix(".jsonl")).filter(|s| validSessionId(s)) {
        hub.rememberTranscriptPath(hostId, sid, &path);
    }
    Some(TranscriptRef { path, format: Format::Claude })
}

/// 进程登记的当前会话 id（`<配置目录>/sessions/<pid>.json`）；`/clear`、`/resume` 之后随之更新（TV0 实测）。
pub(crate) async fn claudeSessionOfPid(hub: &RemoteHub, hostId: &str, pid: u32) -> Option<String> {
    let script = format!("H=\"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}\"\nhead -c 2000 \"$H/sessions/{pid}.json\" 2>/dev/null | grep -oE '\"sessionId\"[[:space:]]*:[[:space:]]*\"[^\"]*\"' | head -n 1 | sed -E 's/^\"sessionId\"[[:space:]]*:[[:space:]]*\"//;s/\"$//'\nexit 0\n");
    let out = runSh(hub, hostId, &script, Duration::from_secs(10), 4096).await.ok()?;
    let sid = out.stdoutText().lines().next()?.trim().to_owned();
    validSessionId(&sid).then_some(sid)
}

/// 工作目录在 Claude Code 项目目录名里的写法：非字母数字一律换成 `-`。
fn claudeProjectDir(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

fn codexLocateScript(cwd: &str, startedAt: u64, excludePaths: &[String]) -> Option<String> {
    if cwd.contains(['"', '\\', '\n']) {
        return None;
    }
    let needle = shellQuote(&format!("\"cwd\":\"{cwd}\""));
    let skipPaths = shellQuote(&cleanSkipList(excludePaths));
    Some(format!(
        "H=\"${{CODEX_HOME:-$HOME/.codex}}\"\n\
[ -d \"$H/sessions\" ] || exit 0\n\
nl='\n'\n\
skip_paths={skipPaths}\n\
(find \"$H/sessions\" -name 'rollout-*.jsonl' -type f -newermt \"@{startedAt}\" 2>/dev/null || find \"$H/sessions\" -name 'rollout-*.jsonl' -type f 2>/dev/null) | sort -r | head -n 40 | while IFS= read -r f; do\n\
  [ -f \"$f\" ] || continue\n\
  if [ -n \"$skip_paths\" ]; then case \"$nl$skip_paths$nl\" in *\"$nl$f$nl\"*) continue ;; esac; fi\n\
  m=$(stat -c %Y \"$f\" 2>/dev/null || stat -f %m \"$f\" 2>/dev/null)\n\
  [ -n \"$m\" ] && [ \"$m\" -ge {startedAt} ] || continue\n\
  if head -c 6000 \"$f\" | grep -q -F -- {needle}; then echo \"$f\"; break; fi\n\
done\n\
exit 0\n"
    ))
}

/// Codex 会话文件：`<CODEX_HOME>/sessions/**/rollout-*.jsonl`，按启动时间之后创建且首行 `cwd` 一致的最新文件（排除同机其他终端已认领文件）。
pub(crate) async fn locateCodex(hub: &RemoteHub, hostId: &str, cwd: &str, startedAt: u64, excludePaths: &[String]) -> Option<TranscriptRef> {
    let script = codexLocateScript(cwd, startedAt, excludePaths)?;
    let out = runSh(hub, hostId, &script, Duration::from_secs(10), 4096).await.ok()?;
    validPath(&out.stdoutText()).map(|path| TranscriptRef { path, format: Format::Codex })
}

/// 从 `.../brain/<uuid>/.system_generated/logs/transcript.jsonl` 提取会话 UUID。
pub(crate) fn agySessionIdOf(path: &str) -> Option<&str> {
    let before = path.strip_suffix("/.system_generated/logs/transcript.jsonl")?;
    let id = before.rsplit('/').next()?;
    (before.contains("/.gemini/antigravity-cli/brain/") && validSessionId(id)).then_some(id)
}

/// 按已知 UUID 直接定位 `agy` 会话文件（续接、重启接回与已结束历史查看）；绝不触碰任何认证或凭据文件。
pub(crate) async fn locateAgyBySessionId(hub: &RemoteHub, hostId: &str, sid: &str) -> Option<TranscriptRef> {
    if !validSessionId(sid) {
        return None;
    }
    if let Some(cached) = hub.cachedTranscriptPath(hostId, sid)
        && cached.ends_with("/.system_generated/logs/transcript.jsonl")
    {
        return Some(TranscriptRef { path: cached, format: Format::Agy });
    }
    let script = format!(
        "p=\"$HOME/.gemini/antigravity-cli/brain/{sid}/.system_generated/logs/transcript.jsonl\"\n[ -f \"$p\" ] && echo \"$p\"\nexit 0\n"
    );
    let out = runSh(hub, hostId, &script, Duration::from_secs(10), 4096).await.ok()?;
    let path = validPath(&out.stdoutText())?;
    if !path.ends_with("/.system_generated/logs/transcript.jsonl") {
        return None;
    }
    hub.rememberTranscriptPath(hostId, sid, &path);
    Some(TranscriptRef { path, format: Format::Agy })
}

/// 读取 `agy` 进程当前打开的 `log/cli-*.log` 中最新一条会话 UUID（用于跟读换文件检测，不跨进程兜底）。
pub(crate) async fn agySessionOfPid(hub: &RemoteHub, hostId: &str, pid: u32) -> Option<String> {
    let script = format!(
        "A=\"$HOME/.gemini/antigravity-cli\"\n\
lf=\n\
for fd in /proc/{pid}/fd/*; do\n\
  t=$(readlink \"$fd\" 2>/dev/null) || continue\n\
  case \"$t\" in */antigravity-cli/log/cli-*.log) lf=\"$t\"; break ;; esac\n\
done\n\
if [ -z \"$lf\" ] && [ -d \"$A/log\" ]; then\n\
  lf=$(ls -t \"$A/log\"/cli-*.log 2>/dev/null | head -n 30 | while IFS= read -r f; do\n\
    if head -n 5 \"$f\" 2>/dev/null | grep -q -E 'with pid {pid}([^0-9]|$)'; then printf '%s\\n' \"$f\"; break; fi\n\
  done)\n\
fi\n\
[ -n \"$lf\" ] && [ -f \"$lf\" ] || exit 0\n\
cid=$(tail -c 262144 \"$lf\" 2>/dev/null | grep -oE '(Created|Streaming|Sending user message to) conversation [0-9a-f-]+' | tail -n 1)\n\
if [ -z \"$cid\" ]; then\n\
  cid=$(grep -oE '(Created|Streaming|Sending user message to) conversation [0-9a-f-]+' \"$lf\" 2>/dev/null | tail -n 1)\n\
fi\n\
cid=${{cid##* }}\n\
printf '%s\\n' \"$cid\"\n\
exit 0\n"
    );
    let out = runSh(hub, hostId, &script, Duration::from_secs(10), 256).await.ok()?;
    let sid = out.stdoutText().lines().next()?.trim().to_owned();
    validSessionId(&sid).then_some(sid)
}

fn agyLocateScript(hint: &ProcessLocate<'_>) -> String {
    let mut script = format!(
        "A=\"$HOME/.gemini/antigravity-cli\"\n\
lf=\n\
for fd in /proc/{pid}/fd/*; do\n\
  t=$(readlink \"$fd\" 2>/dev/null) || continue\n\
  case \"$t\" in */antigravity-cli/log/cli-*.log) lf=\"$t\"; break ;; esac\n\
done\n\
if [ -z \"$lf\" ] && [ -d \"$A/log\" ]; then\n\
  lf=$(ls -t \"$A/log\"/cli-*.log 2>/dev/null | head -n 30 | while IFS= read -r f; do\n\
    if head -n 5 \"$f\" 2>/dev/null | grep -q -E 'with pid {pid}([^0-9]|$)'; then printf '%s\\n' \"$f\"; break; fi\n\
  done)\n\
fi\n\
if [ -n \"$lf\" ] && [ -f \"$lf\" ]; then\n\
  cid=$(tail -c 262144 \"$lf\" 2>/dev/null | grep -oE '(Created|Streaming|Sending user message to) conversation [0-9a-f-]+' | tail -n 1)\n\
  if [ -z \"$cid\" ]; then\n\
    cid=$(grep -oE '(Created|Streaming|Sending user message to) conversation [0-9a-f-]+' \"$lf\" 2>/dev/null | tail -n 1)\n\
  fi\n\
  cid=${{cid##* }}\n\
  case \"$cid\" in \"\"|*[!0-9a-f-]*) cid= ;; esac\n\
  if [ -n \"$cid\" ] && [ -f \"$A/brain/$cid/.system_generated/logs/transcript.jsonl\" ]; then\n\
    echo \"$A/brain/$cid/.system_generated/logs/transcript.jsonl\"\n\
  fi\n\
  exit 0\n\
fi\n",
        pid = hint.pid,
    );
    if !hint.allowDirFallback {
        script.push_str("exit 0\n");
        return script;
    }
    if hint.elapsed < sessionRegisterGraceSecs {
        script.push_str("[ -d \"$A/log\" ] && exit 0\n");
    }
    let skipPaths = shellQuote(&cleanSkipList(hint.excludePaths));
    let skipSids = shellQuote(&cleanSkipList(hint.excludeSids));
    script.push_str(&format!(
        "[ -d \"$A/brain\" ] || exit 0\n\
nl='\n'\n\
skip_paths={skipPaths}\n\
skip_sids={skipSids}\n\
(find \"$A/brain\" -maxdepth 4 -path '*/.system_generated/logs/transcript.jsonl' -type f -newermt \"@{startedAt}\" 2>/dev/null || find \"$A/brain\" -maxdepth 4 -path '*/.system_generated/logs/transcript.jsonl' -type f 2>/dev/null) | head -n 50 | while IFS= read -r f; do\n\
  [ -f \"$f\" ] || continue\n\
  if [ -n \"$skip_paths\" ]; then case \"$nl$skip_paths$nl\" in *\"$nl$f$nl\"*) continue ;; esac; fi\n\
  if [ -n \"$skip_sids\" ]; then\n\
    c=${{f%/.system_generated/logs/transcript.jsonl}}\n\
    c=${{c##*/}}\n\
    case \"$nl$skip_sids$nl\" in *\"$nl$c$nl\"*) continue ;; esac\n\
  fi\n\
  m=$(stat -c %Y \"$f\" 2>/dev/null || stat -f %m \"$f\" 2>/dev/null)\n\
  [ -n \"$m\" ] && [ \"$m\" -ge {startedAt} ] || continue\n\
  head -n 1 \"$f\" 2>/dev/null | grep -Eq '\"type\"[[:space:]]*:[[:space:]]*\"SYSTEM_MESSAGE\"' && continue\n\
  echo \"$m $f\"\n\
done | sort -rn | head -n 1 | cut -d' ' -f2-\n\
exit 0\n",
        startedAt = hint.startedAt,
    ));
    script
}

/// Antigravity（`agy`）会话文件：`$HOME/.gemini/antigravity-cli/brain/<uuid>/.system_generated/logs/transcript.jsonl`。
/// 优先经该进程的 `log/cli-*.log`（先查 `/proc/<pid>/fd`，再扫最近日志前 5 行的 `with pid <pid>`）取出最新会话 UUID
/// 精确对应，不串到同机其他 `agy` 进程；预设了已知 `sessionId` 或刚启动等待日志建档窗口内不回退全局扫描，
/// 回退扫描时跳过子代理与同机其他终端已认领会话。绝不读取任何认证或凭据文件。
pub(crate) async fn locateAgy(hub: &RemoteHub, hostId: &str, hint: &ProcessLocate<'_>) -> Option<TranscriptRef> {
    let script = agyLocateScript(hint);
    let out = runSh(hub, hostId, &script, Duration::from_secs(10), 4096).await.ok()?;
    let path = validPath(&out.stdoutText())?;
    if !path.ends_with("/.system_generated/logs/transcript.jsonl") {
        return None;
    }
    if let Some(sid) = agySessionIdOf(&path) {
        hub.rememberTranscriptPath(hostId, sid, &path);
    }
    Some(TranscriptRef { path, format: Format::Agy })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("codaTranscriptTest_{label}_{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn runScript(script: &str, envs: &[(&str, &str)]) -> String {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let out = cmd.output().expect("run sh");
        assert!(out.status.success(), "sh failed: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn nowSecs() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
    }

    #[test]
    fn claudeProcessLocateDoesNotStealPeerWhenRegisteredFileMissing() {
        let tmp = TempDir::new("ccReg");
        let claudeDir = tmp.path().join("claude");
        let projDir = claudeDir.join("projects").join(claudeProjectDir("/opt/workspace/codabot"));
        let sessionsDir = claudeDir.join("sessions");
        std::fs::create_dir_all(&projDir).unwrap();
        std::fs::create_dir_all(&sessionsDir).unwrap();

        let peerSid = "11111111-1111-4111-8111-111111111111";
        let newSid = "22222222-2222-4222-8222-222222222222";
        std::fs::write(projDir.join(format!("{peerSid}.jsonl")), "{\"type\":\"user\"}\n").unwrap();
        std::fs::write(sessionsDir.join("4242.json"), format!("{{\"pid\":4242,\"sessionId\":\"{newSid}\"}}\n")).unwrap();

        let startedAt = nowSecs().saturating_sub(5);
        let cwdCmd = "printf '%s' '/opt/workspace/codabot'";
        let env = [("CLAUDE_CONFIG_DIR", claudeDir.to_str().unwrap())];

        for allowDirFallback in [false, true] {
            let hint = ProcessLocate {
                pid: 4242,
                startedAt,
                elapsed: 10,
                allowDirFallback,
                excludePaths: &[],
                excludeSids: &[],
            };
            let script = claudeLocateByProcessScript(&hint, cwdCmd);
            assert_eq!(runScript(&script, &env), "", "allowDirFallback={allowDirFallback} 不得串到同目录已有会话");
        }

        // 首条消息落盘后应精确命中新会话文件
        let newFile = projDir.join(format!("{newSid}.jsonl"));
        std::fs::write(&newFile, "{\"type\":\"user\"}\n").unwrap();
        let hint = ProcessLocate {
            pid: 4242,
            startedAt,
            elapsed: 10,
            allowDirFallback: false,
            excludePaths: &[],
            excludeSids: &[],
        };
        let script = claudeLocateByProcessScript(&hint, cwdCmd);
        assert_eq!(runScript(&script, &env), newFile.to_str().unwrap());
    }

    #[test]
    fn claudeProcessLocateBlocksDirFallbackWhenSessionKnown() {
        let tmp = TempDir::new("ccKnown");
        let claudeDir = tmp.path().join("claude");
        let projDir = claudeDir.join("projects").join(claudeProjectDir("/opt/workspace/codabot"));
        let sessionsDir = claudeDir.join("sessions");
        std::fs::create_dir_all(&projDir).unwrap();
        std::fs::create_dir_all(&sessionsDir).unwrap();

        let peerSid = "33333333-3333-4333-8333-333333333333";
        let resumedSid = "44444444-4444-4444-8444-444444444444";
        std::fs::write(projDir.join(format!("{peerSid}.jsonl")), "{\"type\":\"user\"}\n").unwrap();
        let resumedFile = projDir.join(format!("{resumedSid}.jsonl"));
        std::fs::write(&resumedFile, "{\"type\":\"user\"}\n").unwrap();

        let startedAt = nowSecs().saturating_sub(5);
        let cwdCmd = "printf '%s' '/opt/workspace/codabot'";
        let env = [("CLAUDE_CONFIG_DIR", claudeDir.to_str().unwrap())];

        // 预设了 `--session-id`、进程刚拉起尚未写出 `sessions/<pid>.json`：不得回退目录扫描
        let hint = ProcessLocate {
            pid: 4242,
            startedAt,
            elapsed: 0,
            allowDirFallback: false,
            excludePaths: &[],
            excludeSids: &[],
        };
        let script = claudeLocateByProcessScript(&hint, cwdCmd);
        assert_eq!(runScript(&script, &env), "");

        // 若进程经 `/resume` 或 `/clear` 写入了 `sessions/<pid>.json`，即使禁用目录扫描也能精确找到目标文件
        std::fs::write(sessionsDir.join("4242.json"), format!("{{\"pid\":4242,\"sessionId\":\"{resumedSid}\"}}\n")).unwrap();
        assert_eq!(runScript(&script, &env), resumedFile.to_str().unwrap());
    }

    #[test]
    fn claudeProcessLocateManualGraceAndPeerExclusion() {
        let tmp = TempDir::new("ccManual");
        let claudeDir = tmp.path().join("claude");
        let projDir = claudeDir.join("projects").join(claudeProjectDir("/opt/workspace/codabot"));
        let sessionsDir = claudeDir.join("sessions");
        std::fs::create_dir_all(&projDir).unwrap();
        std::fs::create_dir_all(&sessionsDir).unwrap();

        let otherPidSid = "55555555-5555-4555-8555-555555555555";
        let claimedPathSid = "66666666-6666-4666-8666-666666666666";
        let claimedSid = "77777777-7777-4777-8777-777777777777";
        let targetSid = "88888888-8888-4888-8888-888888888888";

        std::fs::write(sessionsDir.join("9999.json"), format!("{{\"pid\":9999,\"sessionId\":\"{otherPidSid}\"}}\n")).unwrap();
        std::fs::write(projDir.join(format!("{otherPidSid}.jsonl")), "{\"type\":\"user\"}\n").unwrap();
        let claimedPath = projDir.join(format!("{claimedPathSid}.jsonl"));
        std::fs::write(&claimedPath, "{\"type\":\"user\"}\n").unwrap();
        std::fs::write(projDir.join(format!("{claimedSid}.jsonl")), "{\"type\":\"user\"}\n").unwrap();
        let targetFile = projDir.join(format!("{targetSid}.jsonl"));
        std::fs::write(&targetFile, "{\"type\":\"user\"}\n").unwrap();

        let startedAt = nowSecs().saturating_sub(10);
        let cwdCmd = "printf '%s' '/opt/workspace/codabot'";
        let env = [("CLAUDE_CONFIG_DIR", claudeDir.to_str().unwrap())];
        let excludePaths = [claimedPath.to_str().unwrap().to_owned()];
        let excludeSids = [claimedSid.to_owned()];

        // 刚启动处于宽限期内且存在 `sessions/` 目录：等待登记文件落盘，不盲扫目录
        let early = ProcessLocate {
            pid: 4242,
            startedAt,
            elapsed: 1,
            allowDirFallback: true,
            excludePaths: &excludePaths,
            excludeSids: &excludeSids,
        };
        assert_eq!(runScript(&claudeLocateByProcessScript(&early, cwdCmd), &env), "");

        // 超过宽限期仍无 `sessions/<pid>.json`（旧版无登记机制）：排除其他 PID 与已认领终端后只命中未认领文件
        let fallback = ProcessLocate { elapsed: sessionRegisterGraceSecs, ..early };
        assert_eq!(runScript(&claudeLocateByProcessScript(&fallback, cwdCmd), &env), targetFile.to_str().unwrap());

        // 若未认领文件也不存在，返回空而不串到其他会话
        std::fs::remove_file(&targetFile).unwrap();
        assert_eq!(runScript(&claudeLocateByProcessScript(&fallback, cwdCmd), &env), "");
    }

    #[test]
    fn agyLocateRespectsLogGraceAndPeerExclusions() {
        let tmp = TempDir::new("agyLoc");
        let home = tmp.path();
        let agyRoot = home.join(".gemini/antigravity-cli");
        let logDir = agyRoot.join("log");
        let peerSid = "aaaa1111-1111-4111-8111-111111111111";
        let subSid = "bbbb2222-2222-4222-8222-222222222222";
        let ownSid = "cccc3333-3333-4333-8333-333333333333";

        let peerFile = agyRoot.join(format!("brain/{peerSid}/.system_generated/logs/transcript.jsonl"));
        let subFile = agyRoot.join(format!("brain/{subSid}/.system_generated/logs/transcript.jsonl"));
        let ownFile = agyRoot.join(format!("brain/{ownSid}/.system_generated/logs/transcript.jsonl"));
        std::fs::create_dir_all(&logDir).unwrap();
        std::fs::create_dir_all(peerFile.parent().unwrap()).unwrap();
        std::fs::create_dir_all(subFile.parent().unwrap()).unwrap();
        std::fs::write(&peerFile, "{\"type\":\"USER_INPUT\",\"content\":\"hi\"}\n").unwrap();
        std::fs::write(&subFile, "{\"type\":\"SYSTEM_MESSAGE\",\"content\":\"sub\"}\n").unwrap();

        let startedAt = nowSecs().saturating_sub(10);
        let env = [("HOME", home.to_str().unwrap())];

        // 预设会话 id 时禁用全局扫描
        let known = ProcessLocate {
            pid: 5151,
            startedAt,
            elapsed: 10,
            allowDirFallback: false,
            excludePaths: &[],
            excludeSids: &[],
        };
        assert_eq!(runScript(&agyLocateScript(&known), &env), "");

        // 刚启动宽限期内存在 `log/` 目录：等待 `cli-*.log` 建立，不全局扫描
        let early = ProcessLocate {
            pid: 5151,
            startedAt,
            elapsed: 1,
            allowDirFallback: true,
            excludePaths: &[],
            excludeSids: &[],
        };
        assert_eq!(runScript(&agyLocateScript(&early), &env), "");

        // 超过宽限期走回退时排除同机其他终端与子代理
        let excludePaths = [peerFile.to_str().unwrap().to_owned()];
        let fallback = ProcessLocate {
            pid: 5151,
            startedAt,
            elapsed: sessionRegisterGraceSecs,
            allowDirFallback: true,
            excludePaths: &excludePaths,
            excludeSids: &[],
        };
        assert_eq!(runScript(&agyLocateScript(&fallback), &env), "");

        // 命中本进程 `cli-*.log` 但尚未创建会话或尚未落盘：直接返回空，不回退扫描
        let logFile = logDir.join("cli-1.log");
        std::fs::write(&logFile, "Starting antigravity cli with pid 5151\n").unwrap();
        assert_eq!(runScript(&agyLocateScript(&fallback), &env), "");

        std::fs::write(&logFile, format!("Starting antigravity cli with pid 5151\nCreated conversation {ownSid}\n")).unwrap();
        assert_eq!(runScript(&agyLocateScript(&fallback), &env), "");

        std::fs::create_dir_all(ownFile.parent().unwrap()).unwrap();
        std::fs::write(&ownFile, "{\"type\":\"USER_INPUT\",\"content\":\"own\"}\n").unwrap();
        assert_eq!(runScript(&agyLocateScript(&known), &env), ownFile.to_str().unwrap());
    }

    #[test]
    fn codexLocateExcludesPeerPaths() {
        let tmp = TempDir::new("codexLoc");
        let codexHome = tmp.path().join("codex");
        let sessionsDir = codexHome.join("sessions/2026/12/10");
        std::fs::create_dir_all(&sessionsDir).unwrap();

        let peerFile = sessionsDir.join("rollout-2026-12-10-b.jsonl");
        let ownFile = sessionsDir.join("rollout-2026-12-10-a.jsonl");
        std::fs::write(&peerFile, "{\"cwd\":\"/opt/workspace/codabot\"}\n").unwrap();
        std::fs::write(&ownFile, "{\"cwd\":\"/opt/workspace/codabot\"}\n").unwrap();

        let startedAt = nowSecs().saturating_sub(10);
        let env = [("CODEX_HOME", codexHome.to_str().unwrap())];
        let excludePaths = [peerFile.to_str().unwrap().to_owned()];
        let script = codexLocateScript("/opt/workspace/codabot", startedAt, &excludePaths).unwrap();
        assert_eq!(runScript(&script, &env), ownFile.to_str().unwrap());
    }
}
