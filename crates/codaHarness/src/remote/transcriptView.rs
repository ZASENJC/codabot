//! 会话记录的展示级映射（设计 harnessTermViewDesign §4.2）：把 Claude Code 的 JSONL 一行映射成中栏条目。
//! 与给模型看的 [`super::transcript`] 摘要分开：这里保留思考、命令、排队、打断与工具结果配对所需的字段。
//! 解析一律宽容：未知记录类型与坏行跳过；格式随 CLI 版本变化，只读确定存在的字段（TV0 实测，§13）。

use super::convApi::{ConvBody, ConvEntry, ConvMeta};
use super::ptyChannel::claudeEfforts;
use super::transcript::{Format, agyUserRequest, stripAgyTimestamps};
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
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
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

/// 把一行会话记录合并进元数据，只更新实际变化的字段。
pub(crate) fn foldMeta(rec: &Value, meta: &mut ConvMeta) {
    let set = |slot: &mut Option<String>, value: Option<&str>| {
        if let Some(v) = value.filter(|v| !v.is_empty() && v.len() < 512)
            && slot.as_deref() != Some(v)
        {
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
                let total = n("input_tokens")
                    .saturating_add(n("cache_read_input_tokens"))
                    .saturating_add(n("cache_creation_input_tokens"));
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
#[cfg_attr(not(test), allow(dead_code))]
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

/// 子代理自己的会话记录：Claude Code 每条都带 `isSidechain`；`agy` 另把父代理经 `SYSTEM_MESSAGE` 下发的指令映射为 `user`。
pub(crate) fn mapSubagentRecordFor(format: Format, rec: &Value, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    match format {
        Format::Claude => mapAny(rec, offset, limits),
        Format::Agy => mapAgySubagentRecord(rec, offset, limits),
        Format::Codex => mapCodex(rec, offset, limits),
    }
}

#[cfg(test)]
#[allow(dead_code)]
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
        Some("attachment") => attachmentBodies(rec, limits),
        Some("queue-operation") => queueBodies(rec, limits),
        _ => Vec::new(),
    };
    // 只有真人消息与命令要认上级：`/rewind` 之后新消息与被回退的那条同一上级
    let parent = rec.get("parentUuid").map(|p| p.as_str().unwrap_or("root").to_owned());
    bodies
        .into_iter()
        .enumerate()
        .map(|(index, body)| {
            let parent = parent.clone().filter(|_| matches!(body, ConvBody::User { queued: false, .. } | ConvBody::Command { .. }));
            ConvEntry { id: format!("{offset}:{index}"), offset, at: at.clone(), parent, body }
        })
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
                    Some("text") => {
                        if let Some(t) = str(block, "text") {
                            if let Some(tasks) = parseTaskNotifications(t, limits) {
                                out.extend(tasks);
                            } else {
                                texts.push(t.to_owned());
                            }
                        }
                    }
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

/// 去掉开头可能附带的 `<system-reminder>` / `<local-command-caveat>` 块。
fn stripLeadingMetaTags(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start();
        let next = ["system-reminder", "local-command-caveat"].iter().find_map(|tag| {
            let open = format!("<{tag}>");
            let close = format!("</{tag}>");
            let inner = trimmed.strip_prefix(&open)?;
            let end = inner.find(&close)?;
            Some(&inner[end + close.len()..])
        });
        match next {
            Some(rest) => text = rest,
            None => return trimmed,
        }
    }
}

/// 切分一个或多个顶层 `<task-notification>…</task-notification>` 块：
/// 只有后面紧跟下一个 `<task-notification>` 或处于最后一个关闭标签时才断开，防止 `<result>` 中引用标签字面量导致提前截断。
fn taskNotificationBlocks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let openTag = "<task-notification>";
    let closeTag = "</task-notification>";
    let mut rest = text.trim();
    while let Some(open) = rest.strip_prefix(openTag) {
        let mut searchFrom = 0;
        let mut splitAt = None;
        let mut lastClose = None;
        while let Some(rel) = open[searchFrom..].find(closeTag) {
            let pos = searchFrom + rel;
            lastClose = Some(pos);
            let after = open[pos + closeTag.len()..].trim_start();
            if after.starts_with(openTag) {
                splitAt = Some(pos);
                break;
            }
            searchFrom = pos + closeTag.len();
        }
        if let Some(pos) = splitAt {
            out.push(&open[..pos]);
            rest = open[pos + closeTag.len()..].trim_start();
        } else if let Some(pos) = lastClose {
            out.push(&open[..pos]);
            break;
        } else {
            out.push(open);
            break;
        }
    }
    out
}

fn parseOneTaskNotification(note: &str, limits: Limits) -> ConvBody {
    let resultRange = note.find("<result>").map(|start| {
        let bodyStart = start + "<result>".len();
        match note[bodyStart..].rfind("</result>") {
            Some(rel) => (start, bodyStart, bodyStart + rel, bodyStart + rel + "</result>".len()),
            None => {
                let end = note[bodyStart..].rfind("<usage>").map_or(note.len(), |rel| bodyStart + rel);
                (start, bodyStart, end, end)
            }
        }
    });
    let head = resultRange.map_or(note, |(start, _, _, _)| &note[..start]);
    let tail = resultRange.map_or(note, |(_, _, _, end)| &note[end..]);
    let meta = |tag: &str| {
        tagged(head, tag)
            .or_else(|| resultRange.and_then(|_| tagged(tail, tag)))
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let taskId = meta("task-id");
    let toolUseId = meta("tool-use-id");
    let outputFile = meta("output-file");
    let status = meta("status");
    let rawSummary = meta("summary").or_else(|| status.clone()).unwrap_or_else(|| "后台任务更新".to_owned());
    let summary = clip(&stripAnsi(&rawSummary), 500).0;

    let (result, truncated) = match resultRange {
        Some((_, bodyStart, end, _)) => {
            let cleaned = stripAnsi(note[bodyStart..end].trim());
            if cleaned.is_empty() {
                (None, false)
            } else {
                let (clipped, cut) = clip(&cleaned, limits.result);
                (Some(clipped), cut)
            }
        }
        None => (None, false),
    };

    let usageXml = tagged(tail, "usage").or_else(|| tagged(head, "usage"));
    let num = |xml: &str, tag: &str| tagged(xml, tag).and_then(|v| v.trim().parse::<u64>().ok());
    let tokens = usageXml.and_then(|u| num(u, "subagent_tokens").or_else(|| num(u, "total_tokens")));
    let toolUses = usageXml.and_then(|u| num(u, "tool_uses"));
    let durationMs = usageXml.and_then(|u| num(u, "duration_ms"));

    let lower = summary.to_ascii_lowercase();
    let isSubagent = tokens.is_some()
        || toolUses.is_some()
        || lower.starts_with("agent ")
        || lower.starts_with("local agent ")
        || lower.starts_with("subagent ")
        || lower.starts_with("teammate ");
    let taskKind = if isSubagent { "subagent" } else { "background" }.to_owned();

    ConvBody::TaskNotification { taskId, toolUseId, taskKind, status, summary, result, truncated, outputFile, tokens, toolUses, durationMs }
}

/// 识别以 `<task-notification>` 开头的系统任务通知（避免误伤真人对话中提及该标签的句子）。
fn parseTaskNotifications(text: &str, limits: Limits) -> Option<Vec<ConvBody>> {
    let rest = stripLeadingMetaTags(text);
    if !rest.starts_with("<task-notification>") {
        return None;
    }
    let blocks = taskNotificationBlocks(rest);
    if blocks.is_empty() {
        return None;
    }
    Some(blocks.into_iter().map(|note| parseOneTaskNotification(note, limits)).collect())
}

/// 解包 Claude Code 为折叠粘贴写入的 `<pasted_content id="…">\n…\n</pasted_content id="…">` 标签。
/// 仅匹配独立成行且开闭标签 `id` 一致的块，不误伤用户正文里提及该标签的句子；
/// 同时去掉 CC 在消息首尾为标签自动补上的纯换行。
pub(crate) fn unwrapPastedContent(text: &str) -> String {
    const openPrefix: &str = "<pasted_content id=\"";
    if !text.contains(openPrefix) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut unwrappedAny = false;
    while let Some(rel) = text[cursor..].find(openPrefix) {
        let tagStart = cursor + rel;
        let atLineStart = tagStart == 0 || text.as_bytes()[tagStart - 1] == b'\n';
        if !atLineStart {
            out.push_str(&text[cursor..tagStart + openPrefix.len()]);
            cursor = tagStart + openPrefix.len();
            continue;
        }
        let idStart = tagStart + openPrefix.len();
        let Some(idEndRel) = text[idStart..].find("\">") else {
            break;
        };
        let id = &text[idStart..idStart + idEndRel];
        let validId = !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        let afterOpen = idStart + idEndRel + 2;
        let bodyStart = if text[afterOpen..].starts_with('\n') {
            afterOpen + 1
        } else if text[afterOpen..].starts_with("\r\n") {
            afterOpen + 2
        } else {
            out.push_str(&text[cursor..afterOpen]);
            cursor = afterOpen;
            continue;
        };
        if !validId {
            out.push_str(&text[cursor..afterOpen]);
            cursor = afterOpen;
            continue;
        }
        let closeTag = format!("</pasted_content id=\"{id}\">");
        let mut searchFrom = bodyStart;
        let mut matched: Option<(usize, usize)> = None;
        while let Some(cRel) = text[searchFrom..].find(&closeTag) {
            let closeStart = searchFrom + cRel;
            let closeEnd = closeStart + closeTag.len();
            let lineStartOk = closeStart == bodyStart || text.as_bytes()[closeStart - 1] == b'\n';
            let tail = &text[closeEnd..];
            let lineEndOk = tail.is_empty() || tail.starts_with('\n') || tail.starts_with("\r\n");
            if lineStartOk && lineEndOk {
                let bodyEnd = if closeStart > bodyStart && text.as_bytes()[closeStart - 1] == b'\n' {
                    if closeStart >= bodyStart + 2 && text.as_bytes()[closeStart - 2] == b'\r' {
                        closeStart - 2
                    } else {
                        closeStart - 1
                    }
                } else {
                    closeStart
                };
                matched = Some((bodyEnd, closeEnd));
                break;
            }
            searchFrom = closeEnd;
        }
        let Some((bodyEnd, closeEnd)) = matched else {
            out.push_str(&text[cursor..afterOpen]);
            cursor = afterOpen;
            continue;
        };
        let prefix = &text[cursor..tagStart];
        if !(out.is_empty() && prefix.bytes().all(|b| b == b'\n' || b == b'\r')) {
            out.push_str(prefix);
        }
        out.push_str(&text[bodyStart..bodyEnd]);
        cursor = closeEnd;
        unwrappedAny = true;
    }
    let rest = &text[cursor..];
    if !(unwrappedAny && rest.bytes().all(|b| b == b'\n' || b == b'\r')) {
        out.push_str(rest);
    }
    out
}

/// 用户文字里的特殊标记：打断、后台任务/子代理通知、斜杠命令、本地命令输出、`!` 命令与粘贴包裹标签。
fn userText(text: &str, images: u32, limits: Limits) -> Vec<ConvBody> {
    let trimmed = text.trim();
    if trimmed.starts_with("[Request interrupted by user") {
        return vec![ConvBody::Interrupted {}];
    }
    if let Some(tasks) = parseTaskNotifications(text, limits) {
        return tasks;
    }
    // 标记只在 CLI 自己写的记录开头出现；正文里引用这些标签仍是普通文字
    if ["<command-", "<bash-", "<local-command-"].iter().any(|head| trimmed.starts_with(head)) {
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
            return if joined.trim().is_empty() { Vec::new() } else { vec![ConvBody::CommandOutput { text: marked(clip(joined.trim_end(), limits.result)) }] };
        }
    }
    if trimmed.starts_with("<system-reminder>") || trimmed.starts_with("<local-command-caveat>") {
        return Vec::new();
    }
    let unwrapped = unwrapPastedContent(text);
    if unwrapped.trim().is_empty() && images == 0 {
        return Vec::new();
    }
    vec![ConvBody::User { text: clip(&unwrapped, limits.text).0, images, queued: false }]
}

/// 截断过的文字在末尾注明。
fn marked((text, cut): (String, bool)) -> String {
    if cut { format!("{text}\n…（已截断）") } else { text }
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

/// `toolUseResult` 里展示需要的少数字段：提问的答案、子代理 id / 异步状态与用量、后台命令 id、编辑的增删行数、被打断。
fn resultExtra(structured: &Value) -> Option<Value> {
    let Value::Object(obj) = structured else { return None };
    let mut out = Map::new();
    for key in [
        "answers",
        "agentId",
        "totalDurationMs",
        "totalTokens",
        "totalToolUseCount",
        "interrupted",
        "filePath",
        "numFiles",
        "numLines",
        "isAsync",
        "status",
        "backgroundTaskId",
        "backgroundedByUser",
        "outputFile",
        "description",
    ] {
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

fn attachmentBodies(rec: &Value, limits: Limits) -> Vec<ConvBody> {
    let Some(att) = rec.get("attachment") else { return Vec::new() };
    if str(att, "type") != Some("queued_command") {
        return Vec::new();
    }
    let text = att.get("prompt").map(blockText).unwrap_or_default();
    if text.trim().is_empty() {
        return Vec::new();
    }
    if let Some(tasks) = parseTaskNotifications(&text, limits) {
        return tasks;
    }
    if str(att, "commandMode") == Some("task-notification") {
        let (result, truncated) = clip(&stripAnsi(text.trim()), limits.result);
        return vec![ConvBody::TaskNotification {
            taskId: None,
            toolUseId: None,
            taskKind: "background".to_owned(),
            status: None,
            summary: "后台任务更新".to_owned(),
            result: Some(result),
            truncated,
            outputFile: None,
            tokens: None,
            toolUses: None,
            durationMs: None,
        }];
    }
    let trimmed = text.trim_start();
    if trimmed.starts_with("<system-reminder>") || trimmed.starts_with("<local-command-caveat>") {
        return Vec::new();
    }
    let unwrapped = unwrapPastedContent(&text);
    if unwrapped.trim().is_empty() {
        return Vec::new();
    }
    vec![ConvBody::User { text: clip(&unwrapped, limits.text).0, images: 0, queued: true }]
}

fn queueBodies(rec: &Value, limits: Limits) -> Vec<ConvBody> {
    let Some(op) = str(rec, "operation") else { return Vec::new() };
    let text = rec.get("content").map(blockText).unwrap_or_default();
    if let Some(tasks) = parseTaskNotifications(&text, limits) {
        return if op == "enqueue" { tasks } else { Vec::new() };
    }
    vec![ConvBody::Queue { op: op.to_owned(), text: unwrapPastedContent(&text) }]
}

/// 一段字节里的完整行 → 条目（只到最后一个换行），同时合并元数据；返回（条目，消耗的字节数）。
/// 单行超过 `maxLine` 且没有换行时整段跳过，避免卡死（这种记录只可能是巨大的工具输出）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn mapChunk(data: &[u8], startOffset: u64, limits: Limits, meta: &mut ConvMeta) -> (Vec<ConvEntry>, usize) {
    mapChunkFor(Format::Claude, data, startOffset, limits, meta)
}

/// 按会话格式把一段字节里的完整行映射成展示级条目并合并元数据。
/// Claude Code 在同一块里若同时出现 `custom-title` 与 `ai-title`，始终以最新的 `custom-title` 为准。
pub(crate) fn mapChunkFor(format: Format, data: &[u8], startOffset: u64, limits: Limits, meta: &mut ConvMeta) -> (Vec<ConvEntry>, usize) {
    let mut entries = Vec::new();
    let mut consumed = 0usize;
    let mut rest = data;
    let mut customTitle: Option<String> = None;
    while let Some(nl) = rest.iter().position(|b| *b == b'\n') {
        let line = String::from_utf8_lossy(&rest[..nl]);
        if let Ok(rec) = serde_json::from_str::<Value>(&line) {
            if format == Format::Claude
                && str(&rec, "type") == Some("custom-title")
                && let Some(v) = str(&rec, "customTitle").map(str::trim).filter(|v| !v.is_empty() && v.len() < 512)
            {
                customTitle = Some(v.to_owned());
            }
            foldMetaFor(format, &rec, meta);
            entries.extend(mapRecordFor(format, &rec, startOffset + consumed as u64, limits));
        }
        consumed += nl + 1;
        rest = &rest[nl + 1..];
    }
    if let Some(title) = customTitle {
        meta.title = Some(title);
    }
    (entries, consumed)
}

/// 从已映射条目中的首条可读用户输入提取临时会话标题（新会话尚未写入 `ai-title` 时的即时兜底，单行去控制字符至多 120 字）。
pub(crate) fn provisionalUserTitle(entries: &[ConvEntry]) -> Option<String> {
    for entry in entries {
        if let ConvBody::User { text, .. } = &entry.body
            && let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty())
        {
            let clean: String = line.chars().filter(|c| !c.is_control()).take(120).collect::<String>().trim().to_owned();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

pub(crate) fn mapLineFor(format: Format, line: &str, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    let Ok(rec) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    mapRecordFor(format, &rec, offset, limits)
}

pub(crate) fn foldMetaFor(format: Format, rec: &Value, meta: &mut ConvMeta) {
    match format {
        Format::Claude => foldMeta(rec, meta),
        Format::Agy => foldAgyMeta(rec, meta),
        Format::Codex => foldCodex(rec, meta),
    }
}

fn mapRecordFor(format: Format, rec: &Value, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    match format {
        Format::Claude => mapRecord(rec, offset, limits),
        Format::Agy => mapAgyRecord(rec, offset, limits),
        Format::Codex => mapCodex(rec, offset, limits),
    }
}

/// 仅消费 response_item 的可见内容。同一消息的 event_msg 副本不重复展示。
fn mapCodex(rec: &Value, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    let Some(body) = codexBody(rec, limits) else { return Vec::new() };
    vec![ConvEntry {
        id: format!("{offset}:0"),
        offset,
        at: str(rec, "timestamp").map(str::to_owned),
        parent: None,
        body,
    }]
}

fn codexBody(rec: &Value, limits: Limits) -> Option<ConvBody> {
    let payload = &rec["payload"];
    match str(rec, "type")? {
        "event_msg" => {
            return match str(payload, "type")? {
                "task_complete" => Some(ConvBody::TurnEnd {
                    durationMs: payload["duration_ms"].as_u64().unwrap_or_default(),
                }),
                "turn_aborted" => Some(ConvBody::Interrupted {}),
                "error" => Some(ConvBody::Notice {
                    text: clip(str(payload, "message")?, limits.text).0,
                    level: "error".to_owned(),
                }),
                _ => None,
            };
        }
        "compacted" => {
            return Some(ConvBody::Divider {
                reason: "compact".to_owned(),
            });
        }
        "response_item" => {}
        _ => return None,
    }
    let callId = || {
        str(payload, "call_id")
            .or_else(|| str(payload, "id"))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    match str(payload, "type")? {
        "message" => {
            let role = str(payload, "role")?;
            if !matches!(role, "user" | "assistant") {
                return None;
            }
            let content = &payload["content"];
            let raw = super::transcript::contentText(content);
            if raw.trim().is_empty() || (role == "user" && super::transcript::isInjected(&raw)) {
                return None;
            }
            let (text, truncated) = clip(&raw, limits.text);
            if role == "user" {
                let images = content
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| matches!(str(b, "type"), Some("image" | "input_image")))
                    .count() as u32;
                Some(ConvBody::User {
                    text,
                    images,
                    queued: false,
                })
            } else {
                Some(ConvBody::Text {
                    text,
                    messageId: str(payload, "id").map(str::to_owned),
                    aborted: false,
                    truncated,
                })
            }
        }
        "reasoning" => {
            // 只读供显示的摘要，不回放加密载荷、原始思维或开发者消息。
            let summary = payload["summary"]
                .as_array()?
                .iter()
                .filter_map(|p| str(p, "text"))
                .collect::<Vec<_>>()
                .join("\n");
            (!summary.is_empty()).then(|| ConvBody::Thinking {
                text: clip(&summary, limits.text).0,
            })
        }
        "function_call" | "custom_tool_call" | "local_shell_call" | "web_search_call" => {
            let raw = payload
                .get("arguments")
                .or_else(|| payload.get("input"))
                .or_else(|| payload.get("action"))
                .unwrap_or(&Value::Null);
            let decoded = raw
                .as_str()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| raw.clone());
            let (input, truncated) = clipValue(decoded, limits.input);
            let defaultName = if payload["type"] == "web_search_call" {
                "web_search"
            } else {
                "exec_command"
            };
            Some(ConvBody::ToolUse {
                toolUseId: callId()?,
                name: str(payload, "name").unwrap_or(defaultName).to_owned(),
                input,
                truncated,
            })
        }
        "function_call_output" | "custom_tool_call_output" => {
            let output = &payload["output"];
            let raw = output.as_str().map(str::to_owned).unwrap_or_else(|| {
                let text = super::transcript::contentText(output.get("content").unwrap_or(output));
                if text.is_empty() { output.to_string() } else { text }
            });
            let (text, truncated) = clip(&stripAnsi(&raw), limits.result);
            let isError =
                flag(payload, "is_error") || flag(output, "is_error") || output["exit_code"].as_i64().is_some_and(|n| n != 0);
            Some(ConvBody::ToolResult {
                toolUseId: callId()?,
                text,
                isError,
                truncated,
                extra: None,
            })
        }
        _ => None,
    }
}

fn foldCodex(rec: &Value, meta: &mut ConvMeta) {
    let p = &rec["payload"];
    let set = |slot: &mut Option<String>, value: Option<&str>| {
        if let Some(v) = value.filter(|s| !s.is_empty() && s.len() < 1024) {
            *slot = Some(v.to_owned());
        }
    };
    match str(rec, "type") {
        Some("session_meta" | "turn_context") => {
            set(&mut meta.cwd, str(p, "cwd"));
            set(&mut meta.gitBranch, str(&p["git"], "branch"));
            set(&mut meta.model, str(p, "model"));
            set(&mut meta.effort, str(p, "effort").or_else(|| str(p, "reasoning_effort")));
            set(&mut meta.permissionMode, str(&p["sandbox_policy"], "type"));
        }
        Some("event_msg") if p["type"] == "token_count" => {
            if let Some(n) = p["info"]["last_token_usage"]["input_tokens"].as_u64() {
                meta.contextTokens = Some(n);
            }
        }
        _ => {}
    }
}

/// 从 `agy` 的模型标识拆分思考强度后缀（如 `gemini-4-neon-high` → `Some("high")`）。
fn agyEffortSuffix(model: &str) -> Option<&str> {
    let (_, tail) = model.rsplit_once('-')?;
    claudeEfforts.contains(&tail).then_some(tail)
}

/// 从 `agy` 首条用户提问提取会话标题（单行，去控制字符，截断至 80 字符）。
pub(crate) fn agyTitleFromContent(content: &str) -> Option<String> {
    let req = agyUserRequest(content);
    let line = req.lines().map(str::trim).find(|l| !l.is_empty())?;
    let clean: String = line.chars().filter(|c| !c.is_control()).take(80).collect();
    let trimmed = clean.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn foldAgyMeta(rec: &Value, meta: &mut ConvMeta) {
    match str(rec, "type") {
        Some("PLANNER_RESPONSE") => {
            if let Some(model) = str(rec, "model").filter(|m| !m.is_empty() && m.len() < 128) {
                if meta.model.as_deref() != Some(model) {
                    meta.model = Some(model.to_owned());
                }
                if let Some(effort) = agyEffortSuffix(model)
                    && meta.effort.as_deref() != Some(effort)
                {
                    meta.effort = Some(effort.to_owned());
                }
            }
            let input = rec.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
            let cached = rec.get("cache_read_tokens").and_then(Value::as_u64).unwrap_or(0);
            let total = input.saturating_add(cached);
            if total > 0 {
                meta.contextTokens = Some(total);
            }
        }
        Some("USER_INPUT") if str(rec, "source") != Some("SYSTEM") && rec.get("step_index").and_then(Value::as_u64) == Some(0) => {
            if meta.title.is_none()
                && let Some(title) = str(rec, "content").and_then(agyTitleFromContent)
            {
                meta.title = Some(title);
            }
        }
        _ => {}
    }
}

/// `agy` 的 `tool_calls[].args` 字段值通常是 JSON 编码的字符串（如 `"\"/abs/path\""`），解一层 JSON 还原为类型化值。
fn decodeAgyArgs(args: &Value) -> Value {
    let Some(obj) = args.as_object() else { return args.clone() };
    let mut out = Map::with_capacity(obj.len());
    for (k, v) in obj {
        let decoded = match v.as_str() {
            Some(s) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| v.clone()),
            None => v.clone(),
        };
        out.insert(k.clone(), decoded);
    }
    Value::Object(out)
}

fn hasAgyTruncatedContent(rec: &Value) -> bool {
    rec.get("truncated_fields")
        .and_then(Value::as_array)
        .is_some_and(|fields| fields.iter().any(|f| f.as_str() == Some("content")))
}

/// 从 `file:///abs/path` 或绝对路径提取干净的远端路径（去掉句末句号等标点）。
fn agyFilePath(raw: &str) -> Option<String> {
    let token = raw.split_whitespace().next()?;
    let trimmed = token.trim_end_matches(['.', ',', ';', ')', '"', '\'']);
    let path = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    (path.starts_with('/') && path.len() < 1024 && !path.chars().any(char::is_control)).then(|| path.to_owned())
}

/// 从 `agy` 的 `GENERIC` 结果提取子代理创建（`Created the following subagent:`）或后台任务启动（`Tool is running as a background task`）结构化字段。
fn agyGenericExtra(rec: &Value, bodyText: &str) -> Option<Value> {
    let mut out = Map::new();
    if let Some((_, after)) = bodyText.split_once("Created the following subagent:")
        && let Some(start) = after.find('{')
        && let Some(end) = after.rfind('}')
        && end > start
        && let Ok(parsed) = serde_json::from_str::<Value>(&after[start..=end])
        && let Some(cid) = str(&parsed, "conversationId").filter(|id| super::transcript::validSessionId(id))
    {
        out.insert("agentId".to_owned(), json!(cid));
        out.insert("isAsync".to_owned(), json!(true));
        out.insert("status".to_owned(), json!("async_launched"));
        if let Some(logPath) = str(&parsed, "logAbsoluteUri").and_then(agyFilePath) {
            out.insert("outputFile".to_owned(), json!(logPath));
        }
        if let Some(ws) = parsed
            .get("workspaceUris")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            .and_then(agyFilePath)
        {
            out.insert("workspace".to_owned(), json!(ws));
        }
        return Some(Value::Object(out));
    }
    if let Some((_, after)) = bodyText.split_once("Tool is running as a background task with task id:") {
        let taskId = after.lines().next().map(str::trim).unwrap_or("");
        if !taskId.is_empty() && taskId.len() <= 96 && !taskId.chars().any(char::is_control) {
            out.insert("backgroundTaskId".to_owned(), json!(taskId));
            out.insert("isAsync".to_owned(), json!(true));
            out.insert("status".to_owned(), json!(if str(rec, "status") == Some("RUNNING") { "running" } else { "async_launched" }));
            if let Some((_, descAfter)) = bodyText.split_once("Task Description:") {
                let desc = descAfter.lines().next().map(str::trim).unwrap_or("");
                if !desc.is_empty() {
                    out.insert("description".to_owned(), json!(clip(desc, 240).0));
                }
            }
            if let Some((_, logAfter)) = bodyText.split_once("Task logs are available at:")
                && let Some(logPath) = logAfter.lines().next().and_then(agyFilePath)
            {
                out.insert("outputFile".to_owned(), json!(logPath));
            }
            return Some(Value::Object(out));
        }
    }
    None
}

struct AgySystemMsg<'a> {
    sender: &'a str,
    content: &'a str,
}

/// 拆分 `agy` `SYSTEM_MESSAGE` 信封里的多条 `[Message] timestamp=... sender=... priority=... content=...`。
fn parseAgySystemEnvelope(raw: &str) -> Vec<AgySystemMsg<'_>> {
    let Some((_, afterOpen)) = raw.split_once("<SYSTEM_MESSAGE>") else { return Vec::new() };
    let body = match afterOpen.rfind("</SYSTEM_MESSAGE>") {
        Some(end) => &afterOpen[..end],
        None => afterOpen,
    };
    let marker = "[Message] timestamp=";
    let mut starts = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = body[pos..].find(marker) {
        let abs = pos + rel;
        if abs == 0 || body.as_bytes()[abs - 1] == b'\n' {
            starts.push(abs);
        }
        pos = abs + marker.len();
    }
    let mut out = Vec::new();
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(body.len());
        let chunk = body[start..end].trim_end();
        let Some((_, afterSender)) = chunk.split_once(" sender=") else { continue };
        let Some(senderEnd) = afterSender.find(char::is_whitespace) else { continue };
        let sender = &afterSender[..senderEnd];
        let rest = &afterSender[senderEnd..];
        let Some((_, content)) = rest.split_once(" content=") else { continue };
        out.push(AgySystemMsg { sender, content: content.trim() });
    }
    out
}

/// 解析 `Duration: 12s` / `Duration: 1m 23s` / `Duration: 450ms` 为毫秒。
fn parseAgyDurationMs(text: &str) -> Option<u64> {
    let line = text.lines().take(12).find_map(|l| l.trim().strip_prefix("Duration:"))?;
    let mut total = 0u64;
    let mut matched = false;
    for part in line.split_whitespace() {
        let (num, scale) = if let Some(n) = part.strip_suffix("ms") {
            (n, 1u64)
        } else if let Some(n) = part.strip_suffix('s') {
            (n, 1000u64)
        } else if let Some(n) = part.strip_suffix('m') {
            (n, 60_000u64)
        } else if let Some(n) = part.strip_suffix('h') {
            (n, 3_600_000u64)
        } else {
            continue;
        };
        if let Ok(val) = num.parse::<f64>()
            && val.is_finite()
            && val >= 0.0
        {
            total = total.saturating_add((val * scale as f64).round() as u64);
            matched = true;
        }
    }
    matched.then_some(total)
}

fn agyFirstSummary(text: &str, fallback: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .map(|l| l.trim_start_matches(['#', '*', '-', '>', '`']).trim())
        .find(|l| !l.is_empty());
    match line {
        Some(l) => clip(l, 160).0,
        None => fallback.to_owned(),
    }
}

fn agyExitCode(text: &str) -> Option<i32> {
    for line in text.lines().take(16) {
        if let Some(rest) = line.trim().strip_prefix("Command exited with code ") {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
            if let Ok(code) = digits.parse::<i32>() {
                return Some(code);
            }
        }
    }
    None
}

fn agyOutputFileFromBody(text: &str) -> Option<String> {
    for marker in ["You can find the full output in a file at ", "Task logs are available at: ", "Log: "] {
        if let Some((_, after)) = text.split_once(marker)
            && let Some(path) = after.lines().next().and_then(agyFilePath)
        {
            return Some(path);
        }
    }
    None
}

/// 把 `agy` 主会话里的 `SYSTEM_MESSAGE`（子代理回信、子代理失败、后台任务完成/取消、服务端重启停机）映射成 `TaskNotification`。
fn agySystemNotifications(rec: &Value, limits: Limits) -> Vec<ConvBody> {
    let Some(raw) = str(rec, "content") else { return Vec::new() };
    let recTruncated = hasAgyTruncatedContent(rec);
    let mut out = Vec::new();
    for msg in parseAgySystemEnvelope(raw) {
        if msg.sender.contains("/task-") {
            let taskId = msg.sender.to_owned();
            let (canceled, body) = if let Some((_, after)) = msg.content.split_once(" was canceled with result:") {
                (true, after.trim())
            } else if let Some((_, after)) = msg.content.split_once(" finished with result:") {
                (false, after.trim())
            } else {
                (false, msg.content.trim())
            };
            let cleaned = stripAnsi(body);
            let exitCode = agyExitCode(&cleaned);
            let (status, summary) = if canceled {
                ("stopped", "后台任务已取消".to_owned())
            } else if let Some(code) = exitCode {
                if code == 0 {
                    ("completed", "后台命令已完成".to_owned())
                } else {
                    ("failed", format!("后台命令执行失败（退出码 {code}）"))
                }
            } else {
                ("completed", agyFirstSummary(&cleaned, "后台任务已完成"))
            };
            let durationMs = parseAgyDurationMs(&cleaned);
            let outputFile = agyOutputFileFromBody(&cleaned);
            let (clipped, cut) = clip(cleaned.trim(), limits.result);
            out.push(ConvBody::TaskNotification {
                taskId: Some(taskId),
                toolUseId: None,
                taskKind: "background".to_owned(),
                status: Some(status.to_owned()),
                summary,
                result: (!clipped.is_empty()).then_some(clipped),
                truncated: cut || recTruncated,
                outputFile,
                tokens: None,
                toolUses: None,
                durationMs,
            });
            continue;
        }
        if super::transcript::validSessionId(msg.sender) {
            let cleaned = stripAnsi(msg.content);
            let trimmed = cleaned.trim();
            let (clipped, cut) = clip(trimmed, limits.result);
            let summary = agyFirstSummary(trimmed, "子代理已回复");
            out.push(ConvBody::TaskNotification {
                taskId: Some(msg.sender.to_owned()),
                toolUseId: None,
                taskKind: "subagent".to_owned(),
                status: Some("completed".to_owned()),
                summary,
                result: (!clipped.is_empty()).then_some(clipped),
                truncated: cut || recTruncated,
                outputFile: None,
                tokens: None,
                toolUses: None,
                durationMs: None,
            });
            continue;
        }
        if msg.sender == "system" {
            if let Some(after) = msg.content.strip_prefix("The subagent ")
                && let Some((head, afterId)) = after.split_once(" with id \"")
                && let Some((cid, _)) = afterId.split_once('"')
                && super::transcript::validSessionId(cid)
            {
                let role = head.rsplit_once(" (").map_or(head, |(r, _)| r).trim();
                let cleaned = stripAnsi(msg.content);
                let (clipped, cut) = clip(cleaned.trim(), limits.result);
                let summary = if role.is_empty() { "子代理执行失败".to_owned() } else { format!("{role} 执行失败") };
                out.push(ConvBody::TaskNotification {
                    taskId: Some(cid.to_owned()),
                    toolUseId: None,
                    taskKind: "subagent".to_owned(),
                    status: Some("failed".to_owned()),
                    summary,
                    result: (!clipped.is_empty()).then_some(clipped),
                    truncated: cut || recTruncated,
                    outputFile: None,
                    tokens: None,
                    toolUses: None,
                    durationMs: None,
                });
            } else if msg.content.contains("All your subagents and background tasks have been stopped") {
                out.push(ConvBody::TaskNotification {
                    taskId: Some("*".to_owned()),
                    toolUseId: None,
                    taskKind: "all".to_owned(),
                    status: Some("stopped".to_owned()),
                    summary: "服务重启，子代理与后台任务已停止".to_owned(),
                    result: None,
                    truncated: false,
                    outputFile: None,
                    tokens: None,
                    toolUses: None,
                    durationMs: None,
                });
            }
        }
    }
    out
}

/// `agy` 子代理自己的会话记录：父代理经 `SYSTEM_MESSAGE` 发来的指令映射为 `user`，其余沿用主会话规则。
fn mapAgySubagentRecord(rec: &Value, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    if str(rec, "type") == Some("SYSTEM_MESSAGE") {
        let at = str(rec, "created_at").map(str::to_owned);
        let Some(raw) = str(rec, "content") else { return Vec::new() };
        let mut bodies = Vec::new();
        for msg in parseAgySystemEnvelope(raw) {
            if super::transcript::validSessionId(msg.sender) && !msg.content.is_empty() {
                bodies.push(ConvBody::User { text: clip(msg.content, limits.text).0, images: 0, queued: false });
            }
        }
        return bodies
            .into_iter()
            .enumerate()
            .map(|(index, body)| ConvEntry { id: format!("{offset}:{index}"), offset, at: at.clone(), parent: None, body })
            .collect();
    }
    mapAgyRecord(rec, offset, limits)
}

fn mapAgyRecord(rec: &Value, offset: u64, limits: Limits) -> Vec<ConvEntry> {
    let at = str(rec, "created_at").map(str::to_owned);
    let stepIndex = rec.get("step_index").and_then(Value::as_u64);
    let mut bodies = Vec::new();
    match str(rec, "type") {
        Some("USER_INPUT") => {
            if str(rec, "source") == Some("SYSTEM") {
                return Vec::new();
            }
            let raw = str(rec, "content").map(agyUserRequest).unwrap_or("");
            let images = rec.get("media").and_then(Value::as_array).map_or(0, |a| a.len() as u32);
            if !raw.is_empty() || images > 0 {
                bodies.push(ConvBody::User { text: clip(raw, limits.text).0, images, queued: false });
            }
        }
        Some("PLANNER_RESPONSE") => {
            if let Some(thinking) = str(rec, "thinking").map(str::trim).filter(|t| !t.is_empty()) {
                bodies.push(ConvBody::Thinking { text: clip(thinking, limits.text).0 });
            }
            if let Some(content) = str(rec, "content").map(str::trim).filter(|t| !t.is_empty()) {
                let (text, truncated) = clip(content, limits.text);
                bodies.push(ConvBody::Text {
                    text,
                    messageId: stepIndex.map(|s| format!("agy:{s}")),
                    aborted: false,
                    truncated,
                });
            }
            if let Some(calls) = rec.get("tool_calls").and_then(Value::as_array) {
                for (i, call) in calls.iter().enumerate() {
                    let name = str(call, "name").unwrap_or("tool").to_owned();
                    let toolUseId = stepIndex.map_or_else(|| format!("agy:{offset}:{i}"), |s| format!("agy:{}", s + 1 + i as u64));
                    let decoded = decodeAgyArgs(call.get("args").unwrap_or(&Value::Null));
                    let (input, truncated) = clipValue(decoded, limits.input);
                    bodies.push(ConvBody::ToolUse { toolUseId, name, input, truncated });
                }
            }
        }
        Some("GENERIC") => {
            let toolUseId = stepIndex.map_or_else(|| format!("agy:{offset}"), |s| format!("agy:{s}"));
            let raw = str(rec, "content")
                .map(stripAgyTimestamps)
                .filter(|t| !t.is_empty())
                .or_else(|| str(rec, "error").map(str::trim).filter(|t| !t.is_empty()));
            let hasMedia = rec.get("media").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
            let bodyText = match raw {
                Some(t) => t,
                None if hasMedia => "[图片]",
                None => "",
            };
            let extra = agyGenericExtra(rec, bodyText);
            let (text, cut) = clip(bodyText, limits.result);
            let truncated = cut || hasAgyTruncatedContent(rec);
            let isError = rec.get("error").is_some() || matches!(str(rec, "status"), Some("ERROR" | "CANCELED"));
            bodies.push(ConvBody::ToolResult { toolUseId, text, isError, truncated, extra });
        }
        Some("SYSTEM_MESSAGE") => {
            bodies.extend(agySystemNotifications(rec, limits));
        }
        Some("ERROR_MESSAGE") => {
            let err = str(rec, "error").or_else(|| str(rec, "content")).map(str::trim).unwrap_or("");
            if !err.is_empty() {
                bodies.push(ConvBody::Notice { text: clip(err, 2000).0, level: "error".to_owned() });
            }
        }
        _ => {}
    }
    bodies
        .into_iter()
        .enumerate()
        .map(|(index, body)| ConvEntry { id: format!("{offset}:{index}"), offset, at: at.clone(), parent: None, body })
        .collect()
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
        assert!(matches!(&mapLine(&line, 0, Limits::view)[0].body, ConvBody::TaskNotification { summary, taskKind, .. } if summary == "Build done" && taskKind == "background"));
        // 子代理 `<task-notification>` 即使经 `queue-operation` / `attachment` 送入或 `<result>` 内引用标签，也解析为 `TaskNotification` 而非 `Queue` / `User` / `Command`
        let subagentXml = "<task-notification>\n<task-id>a94fc</task-id>\n<tool-use-id>toolu_1</tool-use-id>\n<output-file>/tmp/out.log</output-file>\n<status>completed</status>\n<summary>Agent \"PR review\" completed</summary>\n<result>quoted <command-name>/model</command-name> and </task-notification> inside result</result>\n<usage><subagent_tokens>248114</subagent_tokens>\n<tool_uses>61</tool_uses><duration_ms>243912</duration_ms>\n</usage>\n</task-notification>";
        let queueLine = json!({"type":"queue-operation","operation":"enqueue","content":subagentXml}).to_string();
        assert!(matches!(
            &mapLine(&queueLine, 0, Limits::view)[0].body,
            ConvBody::TaskNotification { taskId, toolUseId, taskKind, status, summary, result, outputFile, tokens, toolUses, durationMs, .. }
            if taskId.as_deref() == Some("a94fc")
                && toolUseId.as_deref() == Some("toolu_1")
                && taskKind == "subagent"
                && status.as_deref() == Some("completed")
                && summary == "Agent \"PR review\" completed"
                && result.as_deref() == Some("quoted <command-name>/model</command-name> and </task-notification> inside result")
                && outputFile.as_deref() == Some("/tmp/out.log")
                && *tokens == Some(248114)
                && *toolUses == Some(61)
                && *durationMs == Some(243912)
        ));
        let removeLine = json!({"type":"queue-operation","operation":"remove","content":subagentXml}).to_string();
        assert!(mapLine(&removeLine, 0, Limits::view).is_empty());
        let attLine = json!({"type":"attachment","attachment":{"type":"queued_command","prompt":subagentXml,"commandMode":"task-notification"}}).to_string();
        assert!(matches!(&mapLine(&attLine, 0, Limits::view)[0].body, ConvBody::TaskNotification { taskKind, .. } if taskKind == "subagent"));
        // 连续多个 `<task-notification>` 与真人句子里提及标签的区分
        let multi = json!({"type":"user","message":{"content":"<task-notification><task-id>1</task-id><summary>A</summary></task-notification>\n<task-notification><task-id>2</task-id><summary>B</summary></task-notification>"}}).to_string();
        assert_eq!(mapLine(&multi, 0, Limits::view).len(), 2);
        let humanMention = json!({"type":"user","message":{"content":"为什么会出现 <task-notification> 输出？"}}).to_string();
        assert!(matches!(&mapLine(&humanMention, 0, Limits::view)[0].body, ConvBody::User { text, .. } if text.contains("<task-notification>")));
        let line = json!({"type":"system","subtype":"compact_boundary"}).to_string();
        assert!(matches!(&mapLine(&line, 0, Limits::view)[0].body, ConvBody::Divider { reason } if reason == "compact"));
        let line = json!({"type":"system","subtype":"informational","content":"Auto mode lets Claude handle permission prompts"}).to_string();
        assert!(mapLine(&line, 0, Limits::view).is_empty());
        let line = json!({"type":"system","subtype":"warning","level":"warning","content":"Rate limited"}).to_string();
        assert!(matches!(&mapLine(&line, 0, Limits::view)[0].body, ConvBody::Notice { level, .. } if level == "warning"));
    }

    #[test]
    fn unwrapsClaudePastedContentTags() {
        // 整条消息被 CC 包进 `\n\n<pasted_content id="4174">\n...\n</pasted_content id="4174">\n`
        let whole = "\n\n<pasted_content id=\"4174\">\n第一点去掉这个限制\n第二行\n</pasted_content id=\"4174\">\n";
        assert_eq!(unwrapPastedContent(whole), "第一点去掉这个限制\n第二行");
        let line = json!({"type":"user","message":{"content":whole}}).to_string();
        assert!(matches!(&mapLine(&line, 0, Limits::view)[0].body, ConvBody::User { text, .. } if text == "第一点去掉这个限制\n第二行"));

        // 引用回复被包裹时，解包后仍以 `> ` 开头，前端引用卡片可正常拆出
        let quoted = "\n\n<pasted_content id=\"7e64\">\n> 原文引用\n\n我的回复\n</pasted_content id=\"7e64\">\n";
        assert_eq!(unwrapPastedContent(quoted), "> 原文引用\n\n我的回复");

        // 正文前后混排与多段粘贴
        let mixed = "请看这段：\n<pasted_content id=\"a1\">\nfoo\nbar\n</pasted_content id=\"a1\">\n再看这段：\n<pasted_content id=\"b2\">\nbaz\n</pasted_content id=\"b2\">\n";
        assert_eq!(unwrapPastedContent(mixed), "请看这段：\nfoo\nbar\n再看这段：\nbaz");

        // 粘贴正文内含 `<command-name>` 不得被误判为斜杠命令
        let withCmd = "\n\n<pasted_content id=\"99aa\">\n日志里出现了 <command-name>/clear</command-name>\n</pasted_content id=\"99aa\">\n";
        let cmdLine = json!({"type":"user","message":{"content":withCmd}}).to_string();
        assert!(matches!(&mapLine(&cmdLine, 0, Limits::view)[0].body, ConvBody::User { text, .. } if text == "日志里出现了 <command-name>/clear</command-name>"));

        // 句子中提及标签与嵌套示例原样保留
        let mention = "为什么发出去会有 <pasted_content id=\"4174\"> 标签？";
        assert_eq!(unwrapPastedContent(mention), mention);
        let nested = "\n\n<pasted_content id=\"4174\">\n示例：\n<pasted_content id=\"0000\">\ninner\n</pasted_content id=\"0000\">\n</pasted_content id=\"4174\">\n";
        assert_eq!(unwrapPastedContent(nested), "示例：\n<pasted_content id=\"0000\">\ninner\n</pasted_content id=\"0000\">");

        // 排队入队与送达同步解包，保证队列去重文本一致
        let qLine = json!({"type":"queue-operation","operation":"enqueue","content":whole}).to_string();
        assert!(matches!(&mapLine(&qLine, 0, Limits::view)[0].body, ConvBody::Queue { op, text } if op == "enqueue" && text == "第一点去掉这个限制\n第二行"));
        let attLine = json!({"type":"attachment","attachment":{"type":"queued_command","prompt":whole}}).to_string();
        assert!(matches!(&mapLine(&attLine, 0, Limits::view)[0].body, ConvBody::User { text, queued: true, .. } if text == "第一点去掉这个限制\n第二行"));
    }
}
