//! Antigravity 转录只用于快速探测可读历史和补齐缺失时间，消息正文仍由 ACP 回放。
use super::api::AcpMessage;
use super::timestamp::parseRfc3339Ms;
use serde::Deserialize;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;

const maxAgyTranscriptBytes: u64 = 64 * 1024 * 1024;
const textHintMaxChars: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TranscriptTurn {
    role: &'static str,
    createdAt: u64,
    textHint: String,
}

#[derive(Deserialize)]
struct AgyTranscriptLine {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    thinking: String,
    #[serde(default)]
    tool_calls: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    media: Vec<serde::de::IgnoredAny>,
}

/// 严格校验 `agy` 会话 ID：仅允许 ASCII 字母、数字、`-` 与 `_`，阻断路径穿越。
fn validAgySessionId(sessionId: &str) -> bool {
    !sessionId.is_empty()
        && sessionId.len() <= 128
        && sessionId
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 定位本机 `agy` 非凭据会话记录 `brain/<sessionId>/.system_generated/logs/transcript.jsonl`（绝不触碰任何认证文件）。
fn agyTranscriptPath(sessionId: &str) -> Option<PathBuf> {
    if !validAgySessionId(sessionId) {
        return None;
    }
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");
    let home = PathBuf::from(home?);
    Some(
        home.join(".gemini")
            .join("antigravity-cli")
            .join("brain")
            .join(sessionId)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
    )
}

fn normalizeTextHint(raw: &str) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for word in raw.split_whitespace() {
        if count > 0 {
            if count >= textHintMaxChars {
                break;
            }
            out.push(' ');
            count += 1;
        }
        for ch in word.chars() {
            if count >= textHintMaxChars {
                break;
            }
            out.push(ch);
            count += 1;
        }
        if count >= textHintMaxChars {
            break;
        }
    }
    out
}

fn extractAgyUserRequest(content: &str) -> &str {
    if let Some((_, rest)) = content.split_once("<USER_REQUEST>")
        && let Some((inner, _)) = rest.split_once("</USER_REQUEST>")
    {
        return inner.trim();
    }
    content.trim()
}

/// 探测与回放共享过滤逻辑。回调返回 true 时提前结束，读取失败时已扫描的轮次仍可用于补时。
fn scan(sessionId: &str, mut visit: impl FnMut(AgyTranscriptLine) -> bool) -> Option<bool> {
    let path = agyTranscriptPath(sessionId)?;
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file.take(maxAgyTranscriptBytes));
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => return Some(false),
            Ok(_) => {}
            Err(_) => return None,
        }
        // 跳过占绝大多数体积的 GENERIC / SYSTEM_MESSAGE / CHECKPOINT 行，避免无谓 JSON 解析。
        if !line.contains("\"USER_INPUT\"")
            && !line.contains("\"PLANNER_RESPONSE\"")
            && !line.contains("\"ERROR_MESSAGE\"")
        {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<AgyTranscriptLine>(&line) else {
            continue;
        };
        let readable = match parsed.kind.as_str() {
            "USER_INPUT" => {
                parsed.source != "SYSTEM"
                    && (!extractAgyUserRequest(&parsed.content).is_empty()
                        || !parsed.media.is_empty())
            }
            "PLANNER_RESPONSE" => {
                !parsed.content.trim().is_empty()
                    || !parsed.thinking.trim().is_empty()
                    || !parsed.tool_calls.is_empty()
            }
            "ERROR_MESSAGE" => true,
            _ => false,
        };
        if readable && visit(parsed) {
            return Some(true);
        }
    }
}

/// 只有确切命中时才能跳过 RPC 探测，空文件、不完整或读取失败都允许继续探测。
pub(super) async fn hasReadableTranscript(sessionId: &str) -> bool {
    let id = sessionId.to_owned();
    matches!(
        tokio::task::spawn_blocking(move || scan(&id, |_| true)).await,
        Ok(Some(true))
    )
}

#[derive(Default)]
pub(super) struct TurnTimes(Vec<TranscriptTurn>);

impl TurnTimes {
    /// ACP 重放会清空原消息，提前保留轮次位置和已有时间，不复制正文。
    pub(super) fn fromMessages(messages: &[AcpMessage]) -> Self {
        if !messages.iter().any(|m| m.createdAt != 0) {
            return Self::default();
        }
        Self(turnsFromMessages(messages))
    }

    pub(super) async fn load(sessionId: &str) -> Self {
        let id = sessionId.to_owned();
        tokio::task::spawn_blocking(move || {
            let mut turns = Self::default();
            let _ = scan(&id, |line| {
                turns.append(line);
                false
            });
            turns
        })
        .await
        .unwrap_or_default()
    }

    fn append(&mut self, line: AgyTranscriptLine) {
        let createdAt = parseRfc3339Ms(line.created_at.trim()).unwrap_or(0);
        let user = line.kind == "USER_INPUT";
        let role = if user { "user" } else { "assistant" };
        let textHint = if user {
            normalizeTextHint(extractAgyUserRequest(&line.content))
        } else {
            String::new()
        };
        // 连续的用户输入保留首个有效时间和提示，助手响应与错误取最后一个有效时间。
        if let Some(last) = self.0.last_mut()
            && last.role == role
        {
            if createdAt != 0 && (!user || last.createdAt == 0) {
                last.createdAt = createdAt;
            }
            if user && last.textHint.is_empty() {
                last.textHint = textHint;
            }
        } else {
            self.0.push(TranscriptTurn {
                role,
                createdAt,
                textHint,
            });
        }
    }

    pub(super) fn fill(&self, messages: &mut [AcpMessage]) {
        hydrateMessageTimestamps(messages, &self.0);
    }
}

fn turnsFromMessages(messages: &[AcpMessage]) -> Vec<TranscriptTurn> {
    messages
        .iter()
        .filter_map(|msg| {
            let role = match msg.role.as_str() {
                "user" => "user",
                "assistant" => "assistant",
                _ => return None,
            };
            Some(TranscriptTurn {
                role,
                createdAt: msg.createdAt,
                textHint: if role == "user" {
                    normalizeTextHint(&msg.text)
                } else {
                    String::new()
                },
            })
        })
        .collect()
}

fn userTextMatches(messageHint: &str, turnHint: &str) -> bool {
    if messageHint.is_empty() || turnHint.is_empty() {
        return false;
    }
    messageHint == turnHint
        || messageHint.starts_with(turnHint)
        || turnHint.starts_with(messageHint)
}

/// 将 `transcript.jsonl`（或重放前保留）的轮次时间补齐到 `createdAt == 0` 的回放消息上，绝不覆盖已有非零时间。
fn hydrateMessageTimestamps(messages: &mut [AcpMessage], turns: &[TranscriptTurn]) -> bool {
    if messages.is_empty() || turns.is_empty() {
        return false;
    }
    let mut updated = false;
    let mut apply = |msg: &mut AcpMessage, ts: u64| {
        if msg.createdAt == 0 && ts > 0 {
            msg.createdAt = ts;
            updated = true;
        }
    };

    // 快速路径：条数与角色序列完全一致（绝大多数完整回放）。
    if messages.len() == turns.len()
        && messages
            .iter()
            .zip(turns.iter())
            .all(|(m, t)| m.role == t.role)
    {
        for (msg, turn) in messages.iter_mut().zip(turns.iter()) {
            apply(msg, turn.createdAt);
        }
        return updated;
    }

    // 精确文本对齐：先按用户提问顺序锚定每个 user 消息，再将紧邻的 assistant 消息对齐到同一轮。
    let mut matchedTurnForMsg: Vec<Option<usize>> = vec![None; messages.len()];
    let mut cursor = 0usize;
    let mut anyUserMatched = false;
    for (msgIdx, msg) in messages.iter().enumerate() {
        if msg.role != "user" {
            continue;
        }
        let hint = normalizeTextHint(&msg.text);
        if hint.is_empty() {
            continue;
        }
        if let Some(rel) = turns[cursor..]
            .iter()
            .position(|t| t.role == "user" && userTextMatches(&hint, &t.textHint))
        {
            let turnIdx = cursor + rel;
            matchedTurnForMsg[msgIdx] = Some(turnIdx);
            cursor = turnIdx + 1;
            anyUserMatched = true;
        }
    }

    if anyUserMatched {
        // 如果首条已锚定的 user 之前有一条 assistant，回看前一个 assistant 轮次。
        if let Some(firstMsgIdx) = matchedTurnForMsg.iter().position(Option::is_some)
            && firstMsgIdx == 1
            && messages[0].role == "assistant"
            && let Some(firstTurnIdx) = matchedTurnForMsg[firstMsgIdx]
            && firstTurnIdx > 0
            && turns[firstTurnIdx - 1].role == "assistant"
        {
            apply(&mut messages[0], turns[firstTurnIdx - 1].createdAt);
        }
        for msgIdx in 0..messages.len() {
            let Some(turnIdx) = matchedTurnForMsg[msgIdx] else {
                continue;
            };
            apply(&mut messages[msgIdx], turns[turnIdx].createdAt);
            if msgIdx + 1 < messages.len()
                && messages[msgIdx + 1].role == "assistant"
                && turnIdx + 1 < turns.len()
                && turns[turnIdx + 1].role == "assistant"
            {
                apply(&mut messages[msgIdx + 1], turns[turnIdx + 1].createdAt);
            }
        }
        return updated;
    }

    // 兜底：若历史回放是最近一段后缀（如纯图片提问无文本锚点），按末尾角色序列对齐。
    if messages.len() <= turns.len() {
        let offset = turns.len() - messages.len();
        if messages
            .iter()
            .zip(&turns[offset..])
            .all(|(m, t)| m.role == t.role)
        {
            for (msg, turn) in messages.iter_mut().zip(&turns[offset..]) {
                apply(msg, turn.createdAt);
            }
        }
    }
    updated
}
