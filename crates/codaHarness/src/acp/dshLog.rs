//! DeepSeek Harness（`dsh`）会话日志读取（设计 `docs/harnessDshDesign.md` §4.4～§4.5）：`dsh` 的 ACP 没有 `session/load` 回放，
//! 历史会话的列表信息与消息由 Coda 直接读日志得到。
//!
//! - 日志位置 `<DSH_HOME>/sessions/<按工作目录编码的目录>/<sessionId>/session.v4.jsonl.zstd`（zstd 压缩的 JSONL，头行 `type=session`）。
//!   按 `sessionId` 扫一层子目录定位，不自己实现目录编码。
//! - 只读 `sessions/` 下的日志文件，绝不碰 `DSH_HOME` 里的凭据、环境文件与档位配置。
//! - 流式解压、逐行宽容解析：未知事件、缺字段、半行（写入中或崩溃）一律跳过，不让一行坏数据拖垮整个会话。
//! - 列表信息按（日志路径、修改时间、大小）缓存，不重复解压。

use super::AcpError;
use super::api::{
    AcpDiffBlock, AcpListSessionsResponse, AcpMessage, AcpMessagePart, AcpSessionSummary, AcpToolCall,
};
use super::timestamp::nowMs;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

const logFileName: &str = "session.v4.jsonl.zstd";
/// 本模块认得的日志格式版本（头行 `version`），其他版本不投影。
const supportedLogVersion: u64 = 4;
/// 投影结果在内存里保留的文本量上限：超出后丢弃最早的消息，保留末尾（最近的回合）。
const maxProjectedBytes: usize = 64 * 1024 * 1024;
/// 解压后总量硬上限，防止异常文件拖住后台线程；超出后停止读取，已得到的部分照常返回。
const maxDecodedBytes: u64 = 1 << 30;
/// 单行上限：更长的行（如异常的大请求记录）整行跳过。
const maxLineBytes: usize = 32 * 1024 * 1024;
/// 单个工具输出保留的字节数上限（发给页面的详情里不带无限长的输出）。
const maxToolOutputBytes: usize = 128 * 1024;
const maxTitleChars: usize = 40;
const maxCacheEntries: usize = 4096;
/// 列会话时，凑够条数后最多再多看几条来判断「是否还有更多」，其余未看的保守视为还有。
const maxExtraProbes: usize = 8;
/// 日志格式版本不认识时给出的单条提示。
const unsupportedNotice: &str = "此版本的历史格式暂不支持展示，可以继续对话";
const truncatedNotice: &str = "（历史较长，仅显示最近的部分）";

/// 日志文件位置与指纹。
#[derive(Clone, Debug)]
pub struct LogFile {
    pub path: PathBuf,
    pub mtimeMs: i64,
    pub size: u64,
}

/// 列表用的会话摘要。
#[derive(Clone, Debug)]
pub struct DshSummary {
    pub title: String,
    /// 最后一行事件的时间，RFC 3339（UTC，毫秒），与 `agy` 的 `updatedAt` 同形。
    pub updatedAt: String,
    /// 有对话内容：存在 `source.kind == "user"` 的 `user/message` 或 `turn/start`（失败的 `session/new` 会残留只有头行的幽灵会话）。
    pub hasConversation: bool,
}

/// 日志投影结果。
#[derive(Clone, Debug, Default)]
pub struct DshProjection {
    pub title: String,
    pub messages: Vec<AcpMessage>,
    /// 日志格式版本不认识：`messages` 里只有一条提示。
    pub unsupported: bool,
}

/// 摘要缓存：日志路径 -> （修改时间毫秒、大小、摘要）。
type SummaryCache = HashMap<PathBuf, (i64, u64, DshSummary)>;

fn summaryCache() -> &'static Mutex<SummaryCache> {
    static CACHE: OnceLock<Mutex<SummaryCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn locatedCache() -> &'static Mutex<HashMap<String, PathBuf>> {
    static CACHE: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// `dsh` 的数据目录：环境变量 `DSH_HOME`（须为绝对路径），否则用户主目录下的 `.dsh`。
fn dshHome() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("DSH_HOME").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(value);
        return path.is_absolute().then_some(path);
    }
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE");
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");
    home.filter(|v| !v.is_empty())
        .map(|h| PathBuf::from(h).join(".dsh"))
}

/// `sessionId` 来自页面请求，拼进路径前只放行 UUID 一类的字符。
fn validSessionId(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn statLog(path: &Path) -> Option<LogFile> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let mtimeMs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some(LogFile {
        path: path.to_path_buf(),
        mtimeMs,
        size: meta.len(),
    })
}

/// 按 `sessionId` 找日志：先看上次找到的位置，找不到再扫 `sessions/` 下一层目录。
pub fn locate(sessionId: &str) -> Option<LogFile> {
    if !validSessionId(sessionId) {
        return None;
    }
    let cached = locatedCache().lock().get(sessionId).cloned();
    if let Some(path) = cached {
        if let Some(file) = statLog(&path) {
            return Some(file);
        }
        locatedCache().lock().remove(sessionId);
    }
    let sessionsDir = dshHome()?.join("sessions");
    for entry in std::fs::read_dir(&sessionsDir).ok()?.flatten() {
        let candidate = entry.path().join(sessionId).join(logFileName);
        if let Some(file) = statLog(&candidate) {
            let mut cache = locatedCache().lock();
            if cache.len() >= maxCacheEntries {
                cache.clear();
            }
            cache.insert(sessionId.to_owned(), file.path.clone());
            return Some(file);
        }
    }
    None
}

/// 逐行读 zstd 日志。回调返回 `false` 提前结束；读取出错（半截帧等）按文件结束处理。返回是否因解压总量超限而中止。
fn readLines(path: &Path, mut onLine: impl FnMut(&[u8]) -> bool) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let Ok(mut decoder) = zstd::stream::read::Decoder::new(file) else {
        return false;
    };
    let mut line: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    let mut decoded = 0u64;
    let mut skipping = false;
    loop {
        let n = match decoder.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        decoded += n as u64;
        let mut rest = &chunk[..n];
        while !rest.is_empty() {
            match rest.iter().position(|b| *b == b'\n') {
                Some(pos) => {
                    if !skipping {
                        line.extend_from_slice(&rest[..pos]);
                        if line.len() <= maxLineBytes && !onLine(&line) {
                            return false;
                        }
                    }
                    line.clear();
                    skipping = false;
                    rest = &rest[pos + 1..];
                }
                None => {
                    if !skipping {
                        line.extend_from_slice(rest);
                        if line.len() > maxLineBytes {
                            line.clear();
                            skipping = true;
                        }
                    }
                    break;
                }
            }
        }
        if decoded > maxDecodedBytes {
            return true;
        }
    }
    // 最后一行没有换行符（写入中或进程被杀）：照常交给回调，解析不了就跳过。
    if !skipping && !line.is_empty() {
        onLine(&line);
    }
    false
}

/// 取行首 `{"type":"<类型>"` 里的类型（`dsh` 紧凑写法）；格式对不上时为 `None`，调用方改走完整解析。
fn lineType(line: &[u8]) -> Option<&str> {
    let rest = line.strip_prefix(br#"{"type":""#)?;
    let end = rest.iter().position(|b| *b == b'"')?;
    std::str::from_utf8(&rest[..end]).ok()
}

/// 在行首附近取 `"<key>":<数字>`（`time` 在 `type`、`seq` 之后、`data` 之前），免得为取时间戳解析整行。
fn fastNumber(line: &[u8], needle: &[u8]) -> Option<i64> {
    let head = &line[..line.len().min(192)];
    let at = head.windows(needle.len()).position(|w| w == needle)?;
    let digits: Vec<u8> = head[at + needle.len()..]
        .iter()
        .copied()
        .skip_while(|b| *b == b' ')
        .take_while(u8::is_ascii_digit)
        .collect();
    std::str::from_utf8(&digits).ok()?.parse().ok()
}

/// 1970-01-01 起的天数转公历年月日。
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Unix 毫秒转 RFC 3339（UTC，毫秒精度）。
pub fn isoFromMs(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let milli = ms.rem_euclid(1000);
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{milli:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn parseLine(line: &[u8]) -> Option<Value> {
    serde_json::from_slice(line).ok()
}

/// 消息 `content`（块数组或纯字符串）里的文本块，按行拼接。
fn contentText(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// 用户发来的真实提问（排除 `runtime-context`、`user-approval`、`model-selection` 等合成消息）。
fn isUserPrompt(data: &Value) -> bool {
    data.get("source")
        .and_then(|source| source.get("kind"))
        .and_then(Value::as_str)
        == Some("user")
}

/// 首条提问前 `maxTitleChars` 个字符，空白折叠成单个空格。
fn titleFromPrompt(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(maxTitleChars).collect()
}

/// 解压并扫一遍日志得到摘要。
fn scanSummary(file: &LogFile) -> DshSummary {
    let mut hasConversation = false;
    let mut title = String::new();
    let mut firstPrompt = String::new();
    let mut lastTimeMs: Option<i64> = None;
    readLines(&file.path, |line| {
        if let Some(ms) =
            fastNumber(line, br#""time":"#).or_else(|| fastNumber(line, br#""createdAt":"#))
        {
            lastTimeMs = Some(ms);
        }
        let kind = lineType(line);
        match kind {
            Some("turn/start") => hasConversation = true,
            Some("user/message" | "session/title" | "session") | None => {
                let Some(value) = parseLine(line) else {
                    return true;
                };
                match value.get("type").and_then(Value::as_str) {
                    Some("session") => {
                        // 版本不认识：判断不了有没有对话，宁可显示出来。
                        if value.get("version").and_then(Value::as_u64) != Some(supportedLogVersion)
                        {
                            hasConversation = true;
                        }
                    }
                    Some("turn/start") => hasConversation = true,
                    Some("user/message") => {
                        if let Some(data) = value.get("data").filter(|d| isUserPrompt(d)) {
                            hasConversation = true;
                            if firstPrompt.is_empty() {
                                firstPrompt = titleFromPrompt(&contentText(data.get("content")));
                            }
                        }
                    }
                    Some("session/title") => {
                        if let Some(text) = value
                            .get("data")
                            .and_then(|d| d.get("title"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|t| !t.is_empty())
                        {
                            title = text.to_owned();
                        }
                    }
                    _ => {}
                }
            }
            Some(_) => {}
        }
        true
    });
    DshSummary {
        title: if title.is_empty() { firstPrompt } else { title },
        updatedAt: isoFromMs(lastTimeMs.unwrap_or(file.mtimeMs)),
        hasConversation,
    }
}

/// 带缓存的摘要：日志文件的修改时间与大小都没变就不再解压。
fn summaryOf(file: &LogFile) -> DshSummary {
    if let Some((mtimeMs, size, summary)) = summaryCache().lock().get(&file.path)
        && *mtimeMs == file.mtimeMs
        && *size == file.size
    {
        return summary.clone();
    }
    let summary = scanSummary(file);
    let mut cache = summaryCache().lock();
    if cache.len() >= maxCacheEntries {
        cache.clear();
    }
    cache.insert(
        file.path.clone(),
        (file.mtimeMs, file.size, summary.clone()),
    );
    summary
}

/// 单个会话的摘要；找不到日志时为 `None`。
pub fn summary(sessionId: &str) -> Option<DshSummary> {
    locate(sessionId).map(|file| summaryOf(&file))
}

/// 在候选会话里挑出有对话内容的：按日志修改时间从新到旧逐个看，凑够 `cap` 条后再多看几条判断是否还有更多。
/// 返回（候选下标，摘要）与「是否还有更多」；没有日志的候选直接略过。
pub fn selectConversations(
    sessionIds: &[String],
    cap: Option<usize>,
) -> (Vec<(usize, DshSummary)>, bool) {
    selectIndexed(sessionIds.iter().map(String::as_str).enumerate(), cap)
}

// 保留候选原下标，过滤已在内存的会话和重复项时无需复制整份 ID 列表。
fn selectIndexed<'a>(
    candidates: impl Iterator<Item = (usize, &'a str)>,
    cap: Option<usize>,
) -> (Vec<(usize, DshSummary)>, bool) {
    let mut files: Vec<(usize, LogFile)> = candidates
        .filter_map(|(index, id)| locate(id).map(|file| (index, file)))
        .collect();
    files.sort_by_key(|(_, file)| std::cmp::Reverse(file.mtimeMs));
    let mut matched = Vec::new();
    let mut hasMore = false;
    let mut extraProbes = 0usize;
    for (index, file) in files {
        if cap.is_some_and(|cap| matched.len() >= cap) {
            if extraProbes >= maxExtraProbes {
                hasMore = true;
                break;
            }
            extraProbes += 1;
            if summaryOf(&file).hasConversation {
                hasMore = true;
                break;
            }
            continue;
        }
        let summary = summaryOf(&file);
        if summary.hasConversation {
            matched.push((index, summary));
        }
    }
    (matched, hasMore)
}

/// 将 Hub 在锁内截取的活动摘要与 CLI 返回的历史候选合并。目录归属由调用方先行确认。
/// 所有日志 I/O 只占一个阻塞任务，不为每个活动会话串行创建任务。
pub(super) async fn listSessions(
    directory: String,
    listed: Vec<String>,
    active: Vec<AcpSessionSummary>,
    limit: Option<usize>,
    morePages: bool,
) -> Result<AcpListSessionsResponse, AcpError> {
    tokio::task::spawn_blocking(move || {
        let mut seen: HashSet<_> = active.iter().map(|s| s.sessionId.as_str()).collect();
        let candidates = listed
            .iter()
            .map(String::as_str)
            .enumerate()
            .filter(|&(_, id)| seen.insert(id));
        let cap = limit.map(|n| n.clamp(1, 200));
        let (picked, moreLogs) = selectIndexed(candidates, cap);
        let mut sessions = Vec::with_capacity(picked.len() + active.len());
        for (index, summary) in picked {
            sessions.push(AcpSessionSummary {
                sessionId: listed[index].clone(),
                cwd: directory.clone(),
                title: summary.title,
                updatedAt: summary.updatedAt,
                running: false,
                background: false,
            });
        }
        for mut item in active {
            // 活动回合的日志写入有节流，时间用当前值。有标题时无需再解压。
            let busy = item.running || item.background;
            let logged = if busy && !item.title.is_empty() {
                None
            } else {
                summary(&item.sessionId)
            };
            item.updatedAt = match &logged {
                Some(summary) if !busy => summary.updatedAt.clone(),
                _ => isoFromMs(nowMs() as i64),
            };
            if item.title.is_empty()
                && let Some(summary) = logged
            {
                item.title = summary.title;
            }
            sessions.push(item);
        }
        sessions.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));
        let hasMore = morePages || moreLogs || cap.is_some_and(|n| sessions.len() > n);
        if let Some(cap) = cap {
            sessions.truncate(cap);
        }
        AcpListSessionsResponse { sessions, hasMore }
    })
    .await
    .map_err(|_| AcpError::badGateway("ACP_LIST_FAILED", "读取 dsh 会话日志的任务被中断"))
}

/// 日志读取失败仍可通过 session/resume 继续会话。
pub(super) async fn replay(sessionId: &str) -> Option<DshProjection> {
    let id = sessionId.to_owned();
    tokio::task::spawn_blocking(move || project(&id)).await.ok().flatten()
}

/// 助手消息里各块的粗略字节数，用于控制内存。
fn approxSize(message: &AcpMessage) -> usize {
    message.text.len()
        + message
            .parts
            .iter()
            .map(|part| match part {
                AcpMessagePart::Text { text } | AcpMessagePart::Thinking { text } => text.len(),
                AcpMessagePart::Tool { tool } => {
                    tool.output.as_ref().map_or(0, String::len)
                        + tool.args.to_string().len()
                        + tool
                            .diffs
                            .iter()
                            .map(|d| d.newText.len() + d.oldText.as_ref().map_or(0, String::len))
                            .sum::<usize>()
                }
                _ => 0,
            })
            .sum::<usize>()
}

fn truncateOutput(text: String) -> String {
    if text.len() <= maxToolOutputBytes {
        return text;
    }
    let mut end = maxToolOutputBytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…（输出过长，已截断）", &text[..end])
}

/// 投影状态：把日志事件折成与实时会话同形的消息列表（连续的助手步骤合成一条消息，直到下一条用户提问）。
struct Projector {
    title: String,
    /// 首条提问的前几十个字，没有 `session/title` 时当标题。
    firstPrompt: String,
    messages: Vec<AcpMessage>,
    retained: usize,
    truncated: bool,
    /// 本回合已经标过「已中断」。
    interruptedMarked: bool,
}

impl Projector {
    fn new() -> Self {
        Self {
            title: String::new(),
            firstPrompt: String::new(),
            messages: Vec::new(),
            retained: 0,
            truncated: false,
            interruptedMarked: false,
        }
    }

    /// 最后一条是助手消息就沿用，否则新开一条；同轮后续步骤有较新非零时间时顺手刷新回复时间。
    fn assistant(&mut self, id: Option<&str>, createdAt: u64) -> &mut AcpMessage {
        if self.messages.last().is_none_or(|m| m.role != "assistant") {
            self.messages.push(AcpMessage {
                id: id.map_or_else(|| Uuid::new_v4().to_string(), str::to_owned),
                role: "assistant".to_owned(),
                text: String::new(),
                parts: Vec::new(),
                attachments: Vec::new(),
                createdAt,
            });
        } else if createdAt > 0
            && let Some(last) = self.messages.last_mut()
        {
            last.createdAt = createdAt;
        }
        self.messages.last_mut().expect("助手消息刚推入")
    }

    fn note(&mut self, text: String, createdAt: u64) {
        let message = self.assistant(None, createdAt);
        message.parts.push(AcpMessagePart::Text { text });
    }

    /// 超出保留量就从最早的消息开始丢弃。
    fn enforceBudget(&mut self) {
        if self.retained <= maxProjectedBytes {
            return;
        }
        self.truncated = true;
        while self.retained > maxProjectedBytes / 4 * 3 && self.messages.len() > 1 {
            let dropped = self.messages.remove(0);
            self.retained = self.retained.saturating_sub(approxSize(&dropped));
        }
    }

    fn onUser(&mut self, data: &Value, createdAt: u64) {
        let text = contentText(data.get("content"));
        if text.trim().is_empty() {
            return;
        }
        if self.firstPrompt.is_empty() {
            self.firstPrompt = titleFromPrompt(&text);
        }
        let message = AcpMessage {
            id: data
                .get("id")
                .and_then(Value::as_str)
                .map_or_else(|| Uuid::new_v4().to_string(), str::to_owned),
            role: "user".to_owned(),
            text,
            parts: Vec::new(),
            attachments: Vec::new(),
            createdAt,
        };
        self.retained += approxSize(&message);
        self.messages.push(message);
        self.enforceBudget();
    }

    fn onAssistant(&mut self, data: &Value, createdAt: u64) {
        let Some(message) = data.get("message") else {
            return;
        };
        let id = message.get("id").and_then(Value::as_str);
        let blocks = message.get("content").and_then(Value::as_array);
        let interrupted = data.get("interrupted").and_then(Value::as_bool) == Some(true);
        let mut added = 0usize;
        let target = self.assistant(id, createdAt);
        for block in blocks.into_iter().flatten() {
            match block.get("type").and_then(Value::as_str) {
                Some("reasoning") => {
                    if let Some(text) = block
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                    {
                        added += text.len();
                        target.parts.push(AcpMessagePart::Thinking {
                            text: text.to_owned(),
                        });
                    }
                }
                Some("text") => {
                    if let Some(text) = block
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                    {
                        if !target.text.is_empty() {
                            target.text.push_str("\n\n");
                        }
                        target.text.push_str(text);
                        added += text.len() * 2;
                        target.parts.push(AcpMessagePart::Text {
                            text: text.to_owned(),
                        });
                    }
                }
                Some("tool-call") => {
                    let Some(callId) = block.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let args = match block.get("arguments") {
                        Some(Value::String(raw)) => {
                            serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.clone()))
                        }
                        Some(other) => other.clone(),
                        None => json!({}),
                    };
                    added += args.to_string().len() + name.len();
                    target.parts.push(AcpMessagePart::Tool {
                        tool: Box::new(AcpToolCall {
                            toolCallId: callId.to_owned(),
                            title: name.clone(),
                            name,
                            kind: "other".to_owned(),
                            status: "in_progress".to_owned(),
                            args,
                            output: None,
                            diffs: Vec::new(),
                            locations: Vec::new(),
                            locationDetails: Vec::new(),
                            media: Vec::new(),
                            resourceLinks: Vec::new(),
                            terminalIds: Vec::new(),
                        }),
                    });
                }
                _ => {}
            }
        }
        if interrupted {
            target.parts.push(AcpMessagePart::Text {
                text: "（已中断）".to_owned(),
            });
            self.interruptedMarked = true;
        }
        self.retained += added;
        self.enforceBudget();
    }

    fn onToolResult(&mut self, data: &Value) {
        let Some(message) = data.get("message") else {
            return;
        };
        let Some(callId) = message.get("toolCallId").and_then(Value::as_str) else {
            return;
        };
        let isError = message.get("isError").and_then(Value::as_bool) == Some(true);
        let mut output = contentText(message.get("content"));
        if output.is_empty() && isError {
            output = data
                .get("error")
                .and_then(|e| e.get("code").or_else(|| e.get("name")))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
        }
        let diffs: Vec<AcpDiffBlock> = data
            .get("meta")
            .and_then(|meta| meta.get("diffs"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        Some(AcpDiffBlock {
                            path: item.get("path").and_then(Value::as_str)?.to_owned(),
                            oldText: item
                                .get("oldText")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            newText: item
                                .get("newText")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        // 结果紧跟在调用之后，只往最近几条消息里找。
        let tool = self
            .messages
            .iter_mut()
            .rev()
            .take(8)
            .flat_map(|m| m.parts.iter_mut().rev())
            .find_map(|part| match part {
                AcpMessagePart::Tool { tool } if tool.toolCallId == callId => Some(tool.as_mut()),
                _ => None,
            });
        let Some(tool) = tool else {
            return;
        };
        let added = output.len()
            + diffs
                .iter()
                .map(|d| d.newText.len() + d.oldText.as_ref().map_or(0, String::len))
                .sum::<usize>();
        tool.status = if isError { "failed" } else { "completed" }.to_owned();
        tool.output = (!output.is_empty()).then(|| truncateOutput(output));
        tool.diffs = diffs;
        self.retained += added;
        self.enforceBudget();
    }

    fn onTurnEnd(&mut self, data: &Value, createdAt: u64) {
        let reason = data.get("reason");
        match reason.and_then(|r| r.get("kind")).and_then(Value::as_str) {
            Some("error") => {
                let error = reason.and_then(|r| r.get("error"));
                let message = error
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let code = error
                    .and_then(|e| e.get("code"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let mut text = if message.is_empty() {
                    "本回合失败".to_owned()
                } else {
                    format!("本回合失败：{message}")
                };
                if !code.is_empty() {
                    text.push_str(&format!("（{code}）"));
                }
                self.note(text, createdAt);
            }
            Some("aborted") => {
                if !self.interruptedMarked {
                    self.note("（已中断）".to_owned(), createdAt);
                }
            }
            Some("max-tokens") => self.note("（回合因达到输出上限而结束）".to_owned(), createdAt),
            _ => {}
        }
        self.interruptedMarked = false;
    }
}

/// 把会话日志投影成与实时会话同形的消息列表。
/// 日志不存在或无法打开为 `None`；头行版本不认识时不投影，只给一条提示（页面仍可继续对话）。
pub fn project(sessionId: &str) -> Option<DshProjection> {
    let file = locate(sessionId)?;
    let mut projector = Projector::new();
    let mut unsupported = false;
    let decodeCapped = readLines(&file.path, |line| {
        let Some(value) = parseLine(line) else {
            return true;
        };
        let timeMs = value
            .get("time")
            .or_else(|| value.get("createdAt"))
            .or_else(|| value.get("timestamp"))
            .and_then(super::timestamp::parseTimestampValue)
            .unwrap_or(0);
        let Some(data) = value.get("data") else {
            if value.get("type").and_then(Value::as_str) == Some("session")
                && value.get("version").and_then(Value::as_u64) != Some(supportedLogVersion)
            {
                unsupported = true;
                return false;
            }
            return true;
        };
        match value.get("type").and_then(Value::as_str) {
            Some("turn/start") => projector.interruptedMarked = false,
            Some("user/message") => {
                if isUserPrompt(data) {
                    projector.onUser(data, timeMs);
                }
            }
            Some("assistant/message") => projector.onAssistant(data, timeMs),
            Some("tool/result") => projector.onToolResult(data),
            Some("turn/end") => projector.onTurnEnd(data, timeMs),
            Some("session/title") => {
                if let Some(text) = data
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                {
                    projector.title = text.to_owned();
                }
            }
            _ => {}
        }
        true
    });
    if unsupported {
        return Some(DshProjection {
            title: String::new(),
            messages: vec![AcpMessage {
                id: Uuid::new_v4().to_string(),
                role: "assistant".to_owned(),
                text: unsupportedNotice.to_owned(),
                parts: vec![AcpMessagePart::Text {
                    text: unsupportedNotice.to_owned(),
                }],
                attachments: Vec::new(),
                createdAt: 0,
            }],
            unsupported: true,
        });
    }
    // 没等到结果的工具调用（回合被中断或进程被杀）不再显示为进行中。
    for message in &mut projector.messages {
        for part in &mut message.parts {
            if let AcpMessagePart::Tool { tool } = part
                && tool.status == "in_progress"
            {
                tool.status = "failed".to_owned();
            }
        }
    }
    let mut messages = projector.messages;
    if projector.truncated || decodeCapped {
        messages.insert(
            0,
            AcpMessage {
                id: Uuid::new_v4().to_string(),
                role: "assistant".to_owned(),
                text: truncatedNotice.to_owned(),
                parts: vec![AcpMessagePart::Text {
                    text: truncatedNotice.to_owned(),
                }],
                attachments: Vec::new(),
                createdAt: 0,
            },
        );
    }
    Some(DshProjection {
        title: if projector.title.is_empty() {
            projector.firstPrompt
        } else {
            projector.title
        },
        messages,
        unsupported: false,
    })
}
