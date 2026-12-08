//! 会话记录的展示级映射（设计 harnessTermViewDesign §4.2）：把 Claude Code 的 JSONL 一行映射成中栏条目。
//! 与给模型看的 [`super::transcript`] 摘要分开：这里保留思考、命令、排队、打断与工具结果配对所需的字段。
//! 解析一律宽容：未知记录类型与坏行跳过；格式随 CLI 版本变化，只读确定存在的字段（TV0 实测，§13）。

use super::convApi::{ConvBody, ConvEntry, ConvMeta};
use serde_json::{Map, Value, json};

/// 截断上限：给事件与分页用；按偏移另取全文时不截断。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub text: usize,
    pub input: usize,
    pub result: usize,
}

impl Limits {
    pub(crate) const view: Self = Self { text: 64 * 1024, input: 4000, result: 4000 };
    pub(crate) const full: Self = Self { text: usize::MAX, input: usize::MAX, result: usize::MAX };
}

fn clip(text: &str, max: usize) -> (String, bool) {
    if max == usize::MAX || text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut cut = max;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    (text[..cut].to_owned(), true)
}

/// 去掉 ANSI 转义（命令输出里常带颜色）。
fn stripAnsi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                for n in chars.by_ref() {
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(n) = chars.next() {
                    if n == '\u{7}' || (n == '\u{1b}' && chars.peek() == Some(&'\\')) {
                        break;
                    }
                }
            }
            _ => {
                chars.next();
            }
        }
    }
    out
}

/// 取 `<tag>…</tag>` 之间的文字。
fn tagged<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(&text[start..end])
}

fn str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool) == Some(true)
}

/// 把一行会话记录合并进元数据（只改这一行里出现的字段），返回是否有变化。
pub(crate) fn foldMeta(rec: &Value, meta: &mut ConvMeta) -> bool {
    let before = meta.clone();
    let set = |slot: &mut Option<String>, value: Option<&str>| {
        if let Some(v) = value.filter(|v| !v.is_empty() && v.len() < 512) {
            *slot = Some(v.to_owned());
        }
    };
    match str(rec, "type") {
        Some("permission-mode") => set(&mut meta.permissionMode, str(rec, "permissionMode")),
        Some("ai-title") => set(&mut meta.title, str(rec, "aiTitle")),
        Some("custom-title") => set(&mut meta.title, str(rec, "customTitle")),
        Some("assistant") if !flag(rec, "isSidechain") => {
            set(&mut meta.model, rec.pointer("/message/model").and_then(Value::as_str).filter(|m| !m.starts_with('<')));
            set(&mut meta.effort, str(rec, "effort"));
            if let Some(usage) = rec.pointer("/message/usage") {
                let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
                let total = n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
                if total > 0 {
                    meta.contextTokens = Some(total);
                }
            }
        }
        Some("user") if !flag(rec, "isSidechain") => {
            set(&mut meta.permissionMode, str(rec, "permissionMode"));
            // 中栏不显示切换模型 / 思考强度的命令输出，改由状态条立即反映（下一条回复之前会话记录里还没有新模型）
            if let Some(stdout) = rec.pointer("/message/content").and_then(Value::as_str).and_then(|c| tagged(c, "local-command-stdout")) {
                let (model, effort) = switchNote(stdout);
                set(&mut meta.model, model.as_deref());
                set(&mut meta.effort, effort.as_deref());
            }
        }
        Some("system") if str(rec, "subtype") == Some("local_command") => {
            if let Some(stdout) = str(rec, "content").and_then(|c| tagged(c, "local-command-stdout")) {
                let (model, effort) = switchNote(stdout);
                set(&mut meta.model, model.as_deref());
                set(&mut meta.effort, effort.as_deref());
            }
        }
        _ => {}
    }
    if matches!(str(rec, "type"), Some("user" | "assistant")) && !flag(rec, "isSidechain") {
        set(&mut meta.cwd, str(rec, "cwd"));
        set(&mut meta.gitBranch, str(rec, "gitBranch").filter(|b| *b != "HEAD"));
    }
    *meta != before
}

/// `/model`、`/effort` 的输出里的新模型与思考强度：`Set model to \`Haiku 5.5\` for this session only with \`low\` effort`、
/// `Set effort level to high (saved …)`。认不出的返回 `(None, None)`。
pub(crate) fn switchNote(text: &str) -> (Option<String>, Option<String>) {
    let text = stripAnsi(text);
    let word = |rest: &str| -> Option<String> {
        let rest = rest.trim_start();
        let value = match rest.strip_prefix('`') {
            Some(quoted) => quoted.split('`').next().unwrap_or_default(),
            None => rest.split(|c: char| c.is_whitespace() || c == ':' || c == '(').next().unwrap_or_default(),
        };
        let value = value.trim();
        (!value.is_empty() && value.len() < 80).then(|| value.to_owned())
    };
    if let Some(rest) = text.trim().strip_prefix("Set effort level to ") {
        return (None, word(rest).map(|e| e.to_lowercase()));
    }
    let Some(rest) = text.trim().strip_prefix("Set model to ") else { return (None, None) };
    let model = match rest.strip_prefix('`') {
        Some(quoted) => quoted.split('`').next().map(str::to_owned),
        None => rest.split(" for ").next().and_then(|m| m.split(" with ").next()).map(|m| m.trim().to_owned()),
    }
    .filter(|m| !m.is_empty() && m.len() < 80);
    let effort = rest.rfind(" with ").map(|at| &rest[at + 6..]).filter(|tail| tail.trim_end().ends_with("effort")).and_then(word).map(|e| e.to_lowercase());
    (model, effort)
}

/// 一行记录 → 条目（`offset` 为该行起始偏移）。
pub(crate) fn mapLine(line: &str, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    let Ok(rec) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    mapRecord(&rec, offset, limits)
}

pub(crate) fn mapRecord(rec: &Value, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    if flag(rec, "isSidechain") {
        return Vec::new();
    }
    mapAny(rec, offset, limits)
}

/// 子代理自己的会话记录（每条都带 `isSidechain`）：照常映射（TV5）。
pub(crate) fn mapSubagentLine(line: &str, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    let Ok(rec) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    mapAny(&rec, offset, limits)
}

fn mapAny(rec: &Value, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    let at = str(rec, "timestamp").map(str::to_owned);
    let bodies = match str(rec, "type") {
        Some("user") if !flag(rec, "isMeta") && !flag(rec, "isCompactSummary") && !flag(rec, "isVisibleInTranscriptOnly") => userBodies(rec, limits),
        Some("assistant") => assistantBodies(rec, limits),
        Some("system") => systemBodies(rec),
        Some("attachment") => attachmentBodies(rec),
        Some("queue-operation") => queueBodies(rec),
        _ => Vec::new(),
    };
    bodies
        .into_iter()
        .enumerate()
        .map(|(index, body)| ConvEntry { id: format!("{offset}:{index}"), offset, at: at.clone(), body })
        .collect()
}

fn userBodies(rec: &Value, limits: Limits) -> Vec<ConvBody> {
    let content = rec.pointer("/message/content").unwrap_or(&Value::Null);
    let mut out = Vec::new();
    let mut texts = Vec::new();
    let mut images = 0u32;
    match content {
        Value::String(text) => texts.push(text.clone()),
        Value::Array(blocks) => {
            for block in blocks {
                match str(block, "type") {
                    Some("text") => texts.extend(str(block, "text").map(str::to_owned)),
                    Some("image") => images += 1,
                    Some("tool_result") => out.push(toolResult(block, rec.get("toolUseResult"), limits)),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    let text = texts.join("\n");
    if !text.trim().is_empty() || images > 0 {
        out.extend(userText(&text, images, limits));
    }
    out
}

/// 用户文字里的特殊标记：斜杠命令、本地命令输出、`!` 命令、后台任务通知、打断。
fn userText(text: &str, images: u32, limits: Limits) -> Vec<ConvBody> {
    let trimmed = text.trim();
    if trimmed.starts_with("[Request interrupted by user") {
        return vec![ConvBody::Interrupted {}];
    }
    if let Some(name) = tagged(text, "command-name") {
        let args = tagged(text, "command-args").unwrap_or("").trim().to_owned();
        return vec![ConvBody::Command { name: name.trim().to_owned(), args }];
    }
    if let Some(input) = tagged(text, "bash-input") {
        return vec![ConvBody::Command { name: "!".to_owned(), args: input.trim().to_owned() }];
    }
    let outputs: Vec<&str> = ["local-command-stdout", "local-command-stderr", "bash-stdout", "bash-stderr"].iter().filter_map(|tag| tagged(text, tag)).collect();
    if !outputs.is_empty() {
        let joined = stripAnsi(&outputs.into_iter().filter(|o| !o.trim().is_empty()).collect::<Vec<_>>().join("\n"));
        return if joined.trim().is_empty() { Vec::new() } else { vec![ConvBody::CommandOutput { text: clip(joined.trim_end(), limits.result).0 }] };
    }
    if let Some(note) = tagged(text, "task-notification") {
        let summary = tagged(note, "summary").or_else(|| tagged(note, "status")).unwrap_or(note);
        return vec![ConvBody::Notice { text: clip(summary.trim(), 2000).0, level: "info".to_owned() }];
    }
    if trimmed.starts_with("<system-reminder>") || trimmed.starts_with("<local-command-caveat>") {
        return Vec::new();
    }
    vec![ConvBody::User { text: clip(text, limits.text).0, images, queued: false }]
}

fn blockText(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match str(item, "type") {
                Some("text") => str(item, "text").map(str::to_owned),
                Some("image") => Some("[图片]".to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn toolResult(block: &Value, structured: Option<&Value>, limits: Limits) -> ConvBody {
    let raw = stripAnsi(&blockText(block.get("content").unwrap_or(&Value::Null)));
    let (text, truncated) = clip(&raw, limits.result);
    ConvBody::ToolResult {
        toolUseId: str(block, "tool_use_id").unwrap_or_default().to_owned(),
        text,
        isError: flag(block, "is_error"),
        truncated,
        extra: structured.and_then(resultExtra),
    }
}

/// `toolUseResult` 里展示需要的少数字段：提问的答案、子代理 id 与用量、编辑的增删行数、被打断。
fn resultExtra(structured: &Value) -> Option<Value> {
    let Value::Object(obj) = structured else { return None };
    let mut out = Map::new();
    for key in ["answers", "agentId", "totalDurationMs", "totalTokens", "totalToolUseCount", "interrupted", "filePath", "numFiles", "numLines"] {
        if let Some(value) = obj.get(key).filter(|v| !v.is_null() && *v != &Value::Bool(false)) {
            out.insert(key.to_owned(), value.clone());
        }
    }
    if let Some(Value::Array(hunks)) = obj.get("structuredPatch") {
        let (mut added, mut removed) = (0u64, 0u64);
        for line in hunks.iter().filter_map(|h| h.get("lines")).filter_map(Value::as_array).flatten().filter_map(Value::as_str) {
            if line.starts_with('+') {
                added += 1;
            } else if line.starts_with('-') {
                removed += 1;
            }
        }
        out.insert("added".to_owned(), json!(added));
        out.insert("removed".to_owned(), json!(removed));
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

fn assistantBodies(rec: &Value, limits: Limits) -> Vec<ConvBody> {
    let messageId = rec.pointer("/message/id").and_then(Value::as_str).map(str::to_owned);
    let aborted = flag(rec, "isAbortedMidStream");
    let Some(Value::Array(blocks)) = rec.pointer("/message/content") else { return Vec::new() };
    if flag(rec, "isApiErrorMessage") {
        let text = blocks.iter().filter_map(|b| str(b, "text")).collect::<Vec<_>>().join("\n");
        return if text.trim().is_empty() { Vec::new() } else { vec![ConvBody::Notice { text: clip(&text, 2000).0, level: "error".to_owned() }] };
    }
    let mut out = Vec::new();
    for block in blocks {
        match str(block, "type") {
            Some("text") => {
                let raw = str(block, "text").unwrap_or_default();
                if raw.trim().is_empty() || raw.trim() == "(no content)" {
                    continue;
                }
                let (text, truncated) = clip(raw, limits.text);
                out.push(ConvBody::Text { text, messageId: messageId.clone(), aborted, truncated });
            }
            Some("thinking") => out.push(ConvBody::Thinking { text: clip(str(block, "thinking").unwrap_or_default(), limits.text).0 }),
            Some("redacted_thinking") => out.push(ConvBody::Thinking { text: String::new() }),
            Some("tool_use" | "server_tool_use") => {
                let (input, truncated) = clipValue(block.get("input").cloned().unwrap_or(Value::Null), limits.input);
                out.push(ConvBody::ToolUse {
                    toolUseId: str(block, "id").unwrap_or_default().to_owned(),
                    name: str(block, "name").unwrap_or("tool").to_owned(),
                    input,
                    truncated,
                });
            }
            _ => {}
        }
    }
    out
}

/// 工具入参里过长的字符串逐个截断（结构保留，前端按字段展示）。
fn clipValue(value: Value, max: usize) -> (Value, bool) {
    match value {
        Value::String(s) => {
            let (text, cut) = clip(&s, max);
            (Value::String(text), cut)
        }
        Value::Array(items) => {
            let mut any = false;
            let items = items.into_iter().map(|v| {
                let (v, cut) = clipValue(v, max);
                any |= cut;
                v
            });
            (Value::Array(items.collect()), any)
        }
        Value::Object(obj) => {
            let mut any = false;
            let obj = obj.into_iter().map(|(k, v)| {
                let (v, cut) = clipValue(v, max);
                any |= cut;
                (k, v)
            });
            (Value::Object(obj.collect()), any)
        }
        other => (other, false),
    }
}

fn systemBodies(rec: &Value) -> Vec<ConvBody> {
    match str(rec, "subtype") {
        Some("turn_duration") => rec.get("durationMs").and_then(Value::as_u64).map(|durationMs| ConvBody::TurnEnd { durationMs }).into_iter().collect(),
        Some("compact_boundary") => vec![ConvBody::Divider { reason: "compact".to_owned() }],
        Some("local_command") => {
            let content = str(rec, "content").unwrap_or_default();
            let text = tagged(content, "local-command-stdout").or_else(|| tagged(content, "local-command-stderr")).unwrap_or_default();
            let text = stripAnsi(text);
            if text.trim().is_empty() { Vec::new() } else { vec![ConvBody::CommandOutput { text: text.trim_end().to_owned() }] }
        }
        // `informational` 是 CLI 自己的提示与公告（用法提示、插件已装好、空闲时已压缩等），不是会话内容，中栏不显示
        Some("api_error" | "warning") => {
            let text = str(rec, "content").map(stripAnsi).unwrap_or_default();
            if text.trim().is_empty() || flag(rec, "isMeta") {
                return Vec::new();
            }
            let level = match str(rec, "level") {
                Some("error") => "error",
                Some("warning") => "warning",
                _ if str(rec, "subtype") == Some("api_error") => "error",
                _ => "info",
            };
            vec![ConvBody::Notice { text: clip(text.trim(), 2000).0, level: level.to_owned() }]
        }
        _ => Vec::new(),
    }
}

fn attachmentBodies(rec: &Value) -> Vec<ConvBody> {
    let Some(att) = rec.get("attachment") else { return Vec::new() };
    if str(att, "type") != Some("queued_command") {
        return Vec::new();
    }
    let text = att.get("prompt").map(blockText).unwrap_or_default();
    if text.trim().is_empty() {
        return Vec::new();
    }
    vec![ConvBody::User { text, images: 0, queued: true }]
}

fn queueBodies(rec: &Value) -> Vec<ConvBody> {
    let Some(op) = str(rec, "operation") else { return Vec::new() };
    let text = rec.get("content").map(blockText).unwrap_or_default();
    vec![ConvBody::Queue { op: op.to_owned(), text }]
}

/// 一段字节里的完整行 → 条目（只到最后一个换行），同时合并元数据；返回（条目，消耗的字节数）。
/// 单行超过 `maxLine` 且没有换行时整段跳过，避免卡死（这种记录只可能是巨大的工具输出）。
pub(crate) fn mapChunk(data: &[u8], startOffset: u64, limits: Limits, meta: &mut ConvMeta) -> (Vec<ConvEntry>, usize) {
    let mut entries = Vec::new();
    let mut consumed = 0usize;
    let mut rest = data;
    while let Some(nl) = rest.iter().position(|b| *b == b'\n') {
        let line = String::from_utf8_lossy(&rest[..nl]);
        if let Ok(rec) = serde_json::from_str::<Value>(&line) {
            foldMeta(&rec, meta);
            entries.extend(mapRecord(&rec, startOffset + consumed as u64, limits));
        }
        consumed += nl + 1;
        rest = &rest[nl + 1..];
    }
    (entries, consumed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fixtureA: &str = include_str!("fixtures/ccTui/transcriptA.jsonl");
    const fixtureB: &str = include_str!("fixtures/ccTui/transcriptB.jsonl");

    fn kinds(entries: &[ConvEntry]) -> Vec<String> {
        entries.iter().map(|e| serde_json::to_value(&e.body).unwrap()["kind"].as_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn mapsWholeSession() {
        let mut meta = ConvMeta::default();
        let (entries, consumed) = mapChunk(fixtureA.as_bytes(), 0, Limits::view, &mut meta);
        assert_eq!(consumed, fixtureA.len());
        let k = kinds(&entries);
        // 6 个回合：用户 6 条（含 1 条 `/model` 命令另算）+ 1 条排队送达
        assert_eq!(k.iter().filter(|x| *x == "user").count(), 7, "{k:?}");
        assert_eq!(k.iter().filter(|x| *x == "turnEnd").count(), 5);
        assert_eq!(k.iter().filter(|x| *x == "toolUse").count(), 4);
        assert_eq!(k.iter().filter(|x| *x == "toolResult").count(), 4);
        assert_eq!(k.iter().filter(|x| *x == "interrupted").count(), 1);
        assert_eq!(k.iter().filter(|x| *x == "command").count(), 1);
        assert_eq!(k.iter().filter(|x| *x == "commandOutput").count(), 1);
        assert_eq!(k.iter().filter(|x| *x == "queue").count(), 2);
        assert_eq!(meta.title.as_deref(), Some("Tide pools"));
        assert_eq!(meta.model.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!(meta.permissionMode.as_deref(), Some("default"));
        assert!(meta.contextTokens.unwrap_or(0) > 30_000);
        assert_eq!(meta.cwd.as_deref(), Some("/home/dev/proj"));
    }

    #[test]
    fn switchNotesFoldIntoMeta() {
        assert_eq!(switchNote("Set model to `Haiku 5.5` for this session only with `low` effort"), (Some("Haiku 5.5".into()), Some("low".into())));
        assert_eq!(switchNote("Set model to Sonnet 5.5 for this session only"), (Some("Sonnet 5.5".into()), None));
        assert_eq!(switchNote("Set effort level to xhigh (saved as your default for new sessions)"), (None, Some("xhigh".into())));
        assert_eq!(switchNote("Kept model as Opus 5.5"), (None, None));
        // 命令输出之后、下一条回复之前，状态条已是新模型与新强度
        let mut meta = ConvMeta::default();
        let line = r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to `Haiku 5.5` for this session only with `low` effort</local-command-stdout>"}}"#;
        foldMeta(&serde_json::from_str(line).unwrap(), &mut meta);
        assert_eq!((meta.model.as_deref(), meta.effort.as_deref()), (Some("Haiku 5.5"), Some("low")));
    }

    #[test]
    fn idsAreStableAndOrdered() {
        let mut meta = ConvMeta::default();
        let (entries, _) = mapChunk(fixtureA.as_bytes(), 1000, Limits::view, &mut meta);
        let mut seen = std::collections::HashSet::new();
        let mut last = 0;
        for e in &entries {
            assert!(seen.insert(e.id.clone()));
            assert!(e.offset >= last && e.offset >= 1000);
            last = e.offset;
        }
    }

    #[test]
    fn mapsSpecialRecords() {
        let mut meta = ConvMeta::default();
        let (entries, _) = mapChunk(fixtureA.as_bytes(), 0, Limits::view, &mut meta);
        let bodies: Vec<&ConvBody> = entries.iter().map(|e| &e.body).collect();
        assert!(bodies.iter().any(|b| matches!(b, ConvBody::Command { name, .. } if name == "/model")));
        assert!(bodies.iter().any(|b| matches!(b, ConvBody::CommandOutput { text } if text.contains("Haiku 5.5"))));
        assert!(bodies.iter().any(|b| matches!(b, ConvBody::User { text, queued: true, .. } if text.contains("banana"))));
        assert!(bodies.iter().any(|b| matches!(b, ConvBody::Text { aborted: true, text, .. } if text.starts_with("one\n"))));
        assert!(bodies.iter().any(|b| matches!(b, ConvBody::ToolResult { extra: Some(extra), .. } if extra.get("answers").is_some())));
        // 打断后的提示不当作用户消息
        assert!(!bodies.iter().any(|b| matches!(b, ConvBody::User { text, .. } if text.contains("interrupted"))));
        let paired = bodies.iter().filter_map(|b| match b {
            ConvBody::ToolUse { toolUseId, .. } => Some(toolUseId.clone()),
            _ => None,
        });
        for id in paired {
            assert!(bodies.iter().any(|b| matches!(b, ConvBody::ToolResult { toolUseId, .. } if *toolUseId == id)));
        }
    }

    #[test]
    fn clearedSessionStartsWithCommand() {
        let mut meta = ConvMeta::default();
        let (entries, _) = mapChunk(fixtureB.as_bytes(), 0, Limits::view, &mut meta);
        let k = kinds(&entries);
        assert_eq!(k.first().map(String::as_str), Some("command"), "{k:?}");
        assert!(k.contains(&"text".to_owned()));
        assert_eq!(meta.title.as_deref(), Some("Lighthouse at dusk description"));
    }

    #[test]
    fn partialLineIsNotConsumed() {
        let mut meta = ConvMeta::default();
        let cut = fixtureB.len() - 10;
        let (_, consumed) = mapChunk(&fixtureB.as_bytes()[..cut], 0, Limits::view, &mut meta);
        assert!(consumed < cut);
        assert_eq!(fixtureB.as_bytes()[consumed - 1], b'\n');
    }

    #[test]
    fn clipsLongValues() {
        let line = json!({"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"t","name":"Write","input":{"file_path":"/a","content":"x".repeat(10_000)}}]}}).to_string();
        let entries = mapLine(&line, 0, Limits::view);
        let ConvBody::ToolUse { input, truncated, .. } = &entries[0].body else { panic!() };
        assert!(*truncated);
        assert_eq!(input["content"].as_str().unwrap().len(), 4000);
        let full = mapLine(&line, 0, Limits::full);
        let ConvBody::ToolUse { input, truncated, .. } = &full[0].body else { panic!() };
        assert!(!*truncated);
        assert_eq!(input["content"].as_str().unwrap().len(), 10_000);
    }

    #[test]
    fn stripsAnsiAndTags() {
        assert_eq!(stripAnsi("\u{1b}[1mBold\u{1b}[22m ok"), "Bold ok");
        let line = json!({"type":"user","message":{"content":"<bash-input>ls</bash-input>"}}).to_string();
        assert!(matches!(&mapLine(&line, 0, Limits::view)[0].body, ConvBody::Command { name, args } if name == "!" && args == "ls"));
        let line = json!({"type":"user","message":{"content":"<task-notification><summary>Build done</summary></task-notification>"}}).to_string();
        assert!(matches!(&mapLine(&line, 0, Limits::view)[0].body, ConvBody::Notice { text, .. } if text == "Build done"));
        let line = json!({"type":"system","subtype":"compact_boundary"}).to_string();
        assert!(matches!(&mapLine(&line, 0, Limits::view)[0].body, ConvBody::Divider { reason } if reason == "compact"));
        let line = json!({"type":"system","subtype":"informational","content":"Auto mode lets Claude handle permission prompts"}).to_string();
        assert!(mapLine(&line, 0, Limits::view).is_empty());
        let line = json!({"type":"system","subtype":"warning","level":"warning","content":"Rate limited"}).to_string();
        assert!(matches!(&mapLine(&line, 0, Limits::view)[0].body, ConvBody::Notice { level, .. } if level == "warning"));
    }
}
