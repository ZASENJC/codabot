//! 旁路记忆提取切片构建器：按分支游标切分前文锚点与待提取对话切片，
//! 过滤工具结果、占位行、续跑轮、转达与远程联调来信、读过不可信内容的污点轮、图片与长代码块，并做极短确认词预过滤。

use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const maxAnchorChars: usize = 300;
pub const maxSliceChars: usize = 2500;

const maxCodeBlockChars: usize = 200;
const maxMemorySummaryChars: usize = 120;
const maxShortAckChars: usize = 6;
const omittedCodeBlock: &str = "[已省略代码块]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliceOutcome {
    /// 游标不在当前分支祖先链上（切分支/重发）：重置游标到 currentLeaf，本次不提取。
    CursorReset { currentLeaf: String },
    /// 游标已是最新，或过滤后无实质内容/仅剩极短确认词：不调模型，直接推进游标到 endLeaf。
    NoOp { endLeaf: String },
    /// 构造出有效切片，准备送旁路提取模型。
    Ready {
        anchor: String,
        slice: String,
        endLeaf: String,
    },
}

struct ToolCallInfo {
    toolName: String,
    action: Option<String>,
    content: Option<String>,
    nickname: Option<String>,
}

struct BranchMeta<'a> {
    userOverrides: HashMap<&'a str, &'a str>,
    goalRoundUserIds: HashSet<&'a str>,
    relayUserIds: HashSet<&'a str>,
    toolCalls: HashMap<&'a str, ToolCallInfo>,
}

#[derive(Default)]
struct Turn {
    user: String,
    assistant: String,
    memoryWrites: Vec<String>,
}

impl Turn {
    fn isEmpty(&self) -> bool {
        self.user.is_empty() && self.assistant.is_empty() && self.memoryWrites.is_empty()
    }
}

/// 从 `WorkHistory::branch(leaf)` 的分支行数组构建旁路提取切片。
/// 分支没有任何带非空 id 的行时返回 `None`。
pub fn buildSidecarSlice(
    branch: &[&Value],
    cursorLeafId: Option<&str>,
) -> Option<SliceOutcome> {
    let (lastLeafIdx, currentLeaf) = branch
        .iter()
        .enumerate()
        .rev()
        .find_map(|(idx, row)| nonEmptyStr(&row["id"]).map(|id| (idx, id.to_owned())))?;

    let (before, after) = match cursorLeafId {
        Some(cursor) => {
            let Some(idx) = branch
                .iter()
                .rposition(|row| nonEmptyStr(&row["id"]) == Some(cursor))
            else {
                return Some(SliceOutcome::CursorReset { currentLeaf });
            };
            if idx >= lastLeafIdx {
                return Some(SliceOutcome::NoOp {
                    endLeaf: currentLeaf,
                });
            }
            (&branch[..=idx], &branch[idx + 1..])
        }
        None => (&[][..], branch),
    };

    // 新版无主持群聊（codaGroupMsg / codaGroupUser）：经 RoomMessage 适配层切片并自动过滤 tainted 发言。
    if crate::history::roomMessage::hasRoomMessages(branch) {
        let lines = crate::history::roomMessage::extractRoomMemoryLines(branch, cursorLeafId);
        let trivial = lines.iter().all(|(_, line)| {
            line.strip_prefix("[主人]: ").is_some_and(isTrivialUserText)
        });
        let slice = budgetRoomLines(lines.iter().map(|(_, line)| line.as_str()));
        if trivial || slice.is_empty() {
            return Some(SliceOutcome::NoOp {
                endLeaf: currentLeaf,
            });
        }
        return Some(SliceOutcome::Ready {
            anchor: String::new(),
            slice,
            endLeaf: currentLeaf,
        });
    }

    let meta = scanBranchMeta(branch);
    let (beforeTurns, skipAfterBefore) = extractTurns(before, &meta, false);
    let (afterTurns, _) = extractTurns(after, &meta, skipAfterBefore);

    if afterTurns.is_empty()
        || afterTurns
            .iter()
            .all(|turn| turn.memoryWrites.is_empty() && isTrivialUserText(&turn.user))
    {
        return Some(SliceOutcome::NoOp {
            endLeaf: currentLeaf,
        });
    }

    let anchor = beforeTurns.last().map(formatAnchor).unwrap_or_default();
    let slice = formatSlice(&afterTurns);
    if slice.is_empty() {
        return Some(SliceOutcome::NoOp {
            endLeaf: currentLeaf,
        });
    }

    Some(SliceOutcome::Ready {
        anchor,
        slice,
        endLeaf: currentLeaf,
    })
}

/// 群聊切片与单聊同用 `maxSliceChars` 预算：从最新一行往前取，单行超长时保留尾部。
fn budgetRoomLines<'a>(lines: impl DoubleEndedIterator<Item = &'a str>) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut usedChars = 0usize;
    for line in lines.rev() {
        let len = line.chars().count();
        let sep = usize::from(!kept.is_empty());
        if usedChars + sep + len > maxSliceChars {
            if kept.is_empty() {
                let skip = len - maxSliceChars;
                return line.chars().skip(skip).collect();
            }
            break;
        }
        usedChars += sep + len;
        kept.push(line);
    }
    kept.reverse();
    kept.join("\n")
}

fn scanBranchMeta<'a>(branch: &[&'a Value]) -> BranchMeta<'a> {
    let mut meta = BranchMeta {
        userOverrides: HashMap::new(),
        goalRoundUserIds: HashSet::new(),
        relayUserIds: HashSet::new(),
        toolCalls: HashMap::new(),
    };

    for &row in branch {
        match row["type"].as_str() {
            Some("custom") => {
                let data = &row["data"];
                match row["customType"].as_str() {
                    Some("codaUserMessage" | "codaAttachments") => {
                        if let (Some(msgId), Some(content)) =
                            (nonEmptyStr(&data["messageId"]), data["content"].as_str())
                        {
                            meta.userOverrides.insert(msgId, content);
                        }
                    }
                    Some("codaGoalRound") => {
                        if let Some(msgId) = nonEmptyStr(&data["messageId"]) {
                            meta.goalRoundUserIds.insert(msgId);
                        }
                    }
                    // 转达与远程联调来信都不是主人在场的原话：整轮（含助手回复）不进切片，也不作前文锚点。
                    Some("codaRelay" | "codaLinkMessage") => {
                        if let Some(msgId) = nonEmptyStr(&data["messageId"]) {
                            meta.relayUserIds.insert(msgId);
                        }
                    }
                    _ => (),
                }
            }
            Some("message") if row["message"]["role"].as_str() == Some("assistant") => {
                let Some(blocks) = row["message"]["content"].as_array() else {
                    continue;
                };
                for block in blocks {
                    if block["type"].as_str() != Some("toolCall") {
                        continue;
                    }
                    let Some(callId) =
                        nonEmptyStr(&block["id"]).or_else(|| nonEmptyStr(&block["callId"]))
                    else {
                        continue;
                    };
                    let toolName = nonEmptyStr(&block["name"]).unwrap_or_default();
                    let argsRaw = block.get("arguments").or_else(|| block.get("args"));
                    let parsedArgs = argsRaw
                        .and_then(Value::as_str)
                        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
                    let argsObj = parsedArgs.as_ref().or(argsRaw);
                    let action = argsObj
                        .and_then(|args| nonEmptyTrimmed(&args["action"]))
                        .map(str::to_ascii_lowercase);
                    let (content, nickname) = if toolName == "memory" {
                        (
                            argsObj
                                .and_then(|args| nonEmptyTrimmed(&args["content"]))
                                .map(str::to_owned),
                            argsObj
                                .and_then(|args| nonEmptyTrimmed(&args["nickname"]))
                                .map(str::to_owned),
                        )
                    } else {
                        (None, None)
                    };
                    meta.toolCalls.insert(
                        callId,
                        ToolCallInfo {
                            toolName: toolName.to_owned(),
                            action,
                            content,
                            nickname,
                        },
                    );
                }
            }
            _ => (),
        }
    }

    meta
}

fn flushTurn(turns: &mut Vec<Turn>, current: &mut Option<Turn>) {
    if let Some(turn) = current.take()
        && !turn.isEmpty()
    {
        turns.push(turn);
    }
}

fn extractTurns(rows: &[&Value], meta: &BranchMeta<'_>, initialSkip: bool) -> (Vec<Turn>, bool) {
    let mut turns = Vec::new();
    let mut current: Option<Turn> = None;
    let mut skipTurn = initialSkip;

    for &row in rows {
        match row["type"].as_str() {
            Some("custom") => {
                if row["customType"].as_str() == Some("codaDeletedUser") {
                    flushTurn(&mut turns, &mut current);
                    skipTurn = false;
                }
            }
            Some("branch_summary") => {
                flushTurn(&mut turns, &mut current);
                skipTurn = false;
            }
            Some("compaction") => {}
            Some("message") => {
                let message = &row["message"];
                match message["role"].as_str() {
                    Some("user") => {
                        flushTurn(&mut turns, &mut current);
                        let id = nonEmptyStr(&row["id"]);
                        if id.is_some_and(|id| {
                            meta.goalRoundUserIds.contains(id) || meta.relayUserIds.contains(id)
                        }) {
                            skipTurn = true;
                            continue;
                        }
                        skipTurn = false;
                        let rawText = id
                            .and_then(|id| meta.userOverrides.get(id).copied())
                            .map(str::to_owned)
                            .unwrap_or_else(|| extractTextContent(&message["content"]));
                        current = Some(Turn {
                            user: cleanMessageText(&rawText),
                            assistant: String::new(),
                            memoryWrites: Vec::new(),
                        });
                    }
                    Some("assistant") => {
                        if skipTurn {
                            continue;
                        }
                        let assistant = cleanMessageText(&extractTextContent(&message["content"]));
                        if !assistant.is_empty() {
                            let turn = current.get_or_insert_with(Turn::default);
                            turn.assistant = assistant;
                        }
                    }
                    Some("toolResult") => {
                        if skipTurn {
                            continue;
                        }
                        // 读到远端终端、网页等不可信内容的回合：已收集的原话与正文一并丢弃，
                        // 余下行跳到下一条用户消息，既不进切片也不作前文锚点（覆盖未登记或污点推进丢失的回合）。
                        if isTaintedToolResult(message, &meta.toolCalls) {
                            current = None;
                            skipTurn = true;
                            continue;
                        }
                        if let Some(summary) = extractMemoryWriteSummary(message, &meta.toolCalls) {
                            let turn = current.get_or_insert_with(Turn::default);
                            if !turn.memoryWrites.contains(&summary) {
                                turn.memoryWrites.push(summary);
                            }
                        }
                    }
                    _ => (),
                }
            }
            _ => (),
        }
    }

    flushTurn(&mut turns, &mut current);
    (turns, skipTurn)
}

fn isTaintedToolResult(message: &Value, toolCalls: &HashMap<&str, ToolCallInfo>) -> bool {
    let toolName = nonEmptyStr(&message["toolName"])
        .or_else(|| nonEmptyStr(&message["name"]))
        .or_else(|| {
            nonEmptyStr(&message["toolCallId"])
                .or_else(|| nonEmptyStr(&message["callId"]))
                .and_then(|id| toolCalls.get(id))
                .map(|info| info.toolName.as_str())
        });
    toolName.is_some_and(|name| crate::approval::remoteTaintedRow(name, &message["details"]))
}

fn extractMemoryWriteSummary(
    message: &Value,
    toolCalls: &HashMap<&str, ToolCallInfo>,
) -> Option<String> {
    if message["isError"].as_bool() == Some(true) {
        return None;
    }

    let callId =
        nonEmptyStr(&message["toolCallId"]).or_else(|| nonEmptyStr(&message["callId"]));
    let call = callId.and_then(|id| toolCalls.get(id));
    let toolName = nonEmptyStr(&message["toolName"])
        .or_else(|| nonEmptyStr(&message["name"]))
        .or_else(|| call.map(|info| info.toolName.as_str()));

    if toolName != Some("memory") {
        return None;
    }

    let action = call.and_then(|info| info.action.as_deref());
    if matches!(action, Some("read" | "search")) {
        return None;
    }

    let parsedDetails = if message.get("details").is_some_and(Value::is_object) {
        None
    } else {
        let text = extractTextContent(&message["content"]);
        let trimmed = trimText(&text);
        if trimmed.starts_with('{') {
            serde_json::from_str::<Value>(trimmed)
                .ok()
                .filter(Value::is_object)
        } else {
            None
        }
    };
    let details = message
        .get("details")
        .filter(|value| value.is_object())
        .or(parsedDetails.as_ref());

    let rawSummary = match action {
        Some("add") => details
            .and_then(|d| nonEmptyTrimmed(&d["added"]["content"]))
            .map(str::to_owned)
            .or_else(|| call.and_then(|info| info.content.clone()))
            .unwrap_or_else(|| "新增记忆".to_owned()),
        Some("update") => details
            .and_then(|d| nonEmptyTrimmed(&d["updated"]["content"]))
            .map(str::to_owned)
            .or_else(|| call.and_then(|info| info.content.clone()))
            .unwrap_or_else(|| "更新记忆".to_owned()),
        Some("invalidate") => details
            .and_then(|d| nonEmptyTrimmed(&d["invalidated"]))
            .map(|id| format!("作废 {id}"))
            .unwrap_or_else(|| "作废记忆".to_owned()),
        Some("save") => "保存置顶记忆".to_owned(),
        Some("nickname") => match call.and_then(|info| info.nickname.as_deref()) {
            Some(nick) => format!("更新称呼：{nick}"),
            None => "更新称呼".to_owned(),
        },
        Some(_) => return None,
        None => {
            let details = details?;
            if let Some(content) = nonEmptyTrimmed(&details["added"]["content"]) {
                content.to_owned()
            } else if details.get("added").is_some_and(Value::is_object) {
                "新增记忆".to_owned()
            } else if let Some(content) = nonEmptyTrimmed(&details["updated"]["content"]) {
                content.to_owned()
            } else if details.get("updated").is_some_and(Value::is_object) {
                "更新记忆".to_owned()
            } else {
                let id = nonEmptyTrimmed(&details["invalidated"])?;
                format!("作废 {id}")
            }
        }
    };

    let singleLine = collapseWhitespace(&rawSummary);
    if singleLine.is_empty() {
        return None;
    }
    Some(takeHeadChars(&singleLine, maxMemorySummaryChars))
}

fn extractTextContent(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    let Some(blocks) = content.as_array() else {
        return String::new();
    };
    let mut parts = Vec::new();
    for block in blocks {
        if block["type"].as_str() == Some("text")
            && let Some(text) = block["text"].as_str()
            && !trimText(text).is_empty()
        {
            parts.push(text);
        }
    }
    parts.join("\n")
}

fn cleanMessageText(raw: &str) -> String {
    let replaced = replaceLongCodeBlocks(raw);
    trimText(&replaced).to_owned()
}

fn parseFenceOpen(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let mut chars = trimmed.chars();
    let fenceChar = chars.next()?;
    if fenceChar != '`' && fenceChar != '~' {
        return None;
    }
    let mut fenceLen = 1usize;
    while chars.next() == Some(fenceChar) {
        fenceLen += 1;
    }
    if fenceLen < 3 {
        return None;
    }
    let rest = &trimmed[fenceLen..];
    if fenceChar == '`' && rest.contains('`') {
        return None;
    }
    Some((fenceChar, fenceLen))
}

fn isFenceClose(line: &str, fenceChar: char, minLen: usize) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch == fenceChar {
            count += 1;
        } else if ch == ' ' || ch == '\t' {
            if count < minLen {
                return false;
            }
            return trimmed[count..].chars().all(|c| c == ' ' || c == '\t');
        } else {
            return false;
        }
    }
    count >= minLen
}

fn replaceLongCodeBlocks(text: &str) -> String {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    let mut i = 0usize;

    while i < lines.len() {
        let Some((fenceChar, fenceLen)) = parseFenceOpen(lines[i]) else {
            out.push(lines[i]);
            i += 1;
            continue;
        };

        let mut j = i + 1;
        let mut bodyChars = 0usize;
        let mut closed = false;
        while j < lines.len() {
            if isFenceClose(lines[j], fenceChar, fenceLen) {
                closed = true;
                break;
            }
            if j > i + 1 {
                bodyChars += 1;
            }
            bodyChars += lines[j].chars().count();
            j += 1;
        }

        if bodyChars > maxCodeBlockChars {
            out.push(omittedCodeBlock);
        } else {
            let end = if closed { j } else { lines.len() - 1 };
            out.extend_from_slice(&lines[i..=end]);
        }

        i = if closed { j + 1 } else { lines.len() };
    }

    out.join("\n")
}

fn isCommonPunctuation(ch: char) -> bool {
    ch.is_ascii_punctuation()
        || ch == '·'
        || matches!(
            ch,
            '\u{2000}'..='\u{206F}'
                | '\u{3000}'..='\u{303F}'
                | '\u{FF01}'..='\u{FF0F}'
                | '\u{FF1A}'..='\u{FF20}'
                | '\u{FF3B}'..='\u{FF40}'
                | '\u{FF5B}'..='\u{FF65}'
        )
}

fn isTrivialUserText(text: &str) -> bool {
    let normalized: String = text
        .chars()
        .filter(|&c| !c.is_whitespace() && c != '\u{feff}' && !isCommonPunctuation(c))
        .map(|c| c.to_ascii_lowercase())
        .collect();

    if normalized.is_empty() || normalized == "thankyou" {
        return true;
    }
    if normalized.chars().count() > maxShortAckChars {
        return false;
    }

    matches!(
        normalized.as_str(),
        "好"
            | "好的"
            | "好了"
            | "好哒"
            | "好滴"
            | "好嘞"
            | "好呀"
            | "好哦"
            | "好的好的"
            | "嗯"
            | "嗯嗯"
            | "嗯嗯嗯"
            | "嗯哪"
            | "嗯呢"
            | "哦"
            | "哦哦"
            | "噢"
            | "噢噢"
            | "收到"
            | "收到了"
            | "明白"
            | "明白了"
            | "知道了"
            | "了解"
            | "了解了"
            | "行"
            | "行的"
            | "行吧"
            | "可以"
            | "可以的"
            | "继续"
            | "继续吧"
            | "谢谢"
            | "谢谢你"
            | "谢谢啦"
            | "谢谢了"
            | "感谢"
            | "感谢你"
            | "多谢"
            | "多谢了"
            | "好的谢谢"
            | "嗯收到"
            | "ok"
            | "okay"
            | "okk"
            | "kk"
            | "yes"
            | "yep"
            | "yeah"
            | "yup"
            | "sure"
            | "thanks"
            | "thx"
            | "ty"
            | "gotit"
            | "noted"
            | "roger"
    )
}

fn formatMemoryNote(writes: &[String]) -> Option<String> {
    if writes.is_empty() {
        return None;
    }
    let summary = takeHeadChars(&writes.join("；"), maxMemorySummaryChars);
    Some(format!("[该回合已由主模型同步写入记忆：{summary}]"))
}

fn formatTurn(turn: &Turn) -> String {
    let mut lines = Vec::new();
    if !turn.user.is_empty() {
        lines.push(format!("用户：{}", turn.user));
    }
    if !turn.assistant.is_empty() {
        lines.push(format!("助手：{}", turn.assistant));
    }
    if let Some(note) = formatMemoryNote(&turn.memoryWrites) {
        lines.push(note);
    }
    lines.join("\n")
}

fn formatAnchor(turn: &Turn) -> String {
    formatBudgetedTurn(turn, maxAnchorChars, false, false)
}

fn formatSlice(turns: &[Turn]) -> String {
    let formatted: Vec<String> = turns.iter().map(formatTurn).collect();
    let totalChars: usize = formatted
        .iter()
        .enumerate()
        .map(|(idx, text)| text.chars().count() + usize::from(idx > 0) * 2)
        .sum();
    if totalChars <= maxSliceChars {
        return formatted.join("\n\n");
    }

    let mut kept: Vec<&str> = Vec::new();
    let mut usedChars = 0usize;
    for text in formatted.iter().rev() {
        let len = text.chars().count();
        let sep = if kept.is_empty() { 0 } else { 2 };
        if usedChars + sep + len > maxSliceChars {
            break;
        }
        usedChars += sep + len;
        kept.push(text.as_str());
    }

    if !kept.is_empty() {
        kept.reverse();
        return kept.join("\n\n");
    }

    turns
        .last()
        .map(|turn| formatBudgetedTurn(turn, maxSliceChars, true, true))
        .unwrap_or_default()
}

fn formatBudgetedTurn(
    turn: &Turn,
    budget: usize,
    keepTail: bool,
    preserveNote: bool,
) -> String {
    let full = formatTurn(turn);
    if full.chars().count() <= budget {
        return full;
    }

    let note = if preserveNote || (turn.user.is_empty() && turn.assistant.is_empty()) {
        formatMemoryNote(&turn.memoryWrites)
    } else {
        None
    };

    let hasUser = !turn.user.is_empty();
    let hasAssistant = !turn.assistant.is_empty();

    if !hasUser && !hasAssistant {
        return note
            .map(|n| clipText(&n, budget, keepTail))
            .unwrap_or_default();
    }

    let noteChars = note.as_ref().map_or(0, |n| n.chars().count());
    let noteOverhead = if note.is_some() { noteChars + 1 } else { 0 };
    if noteOverhead >= budget {
        return note
            .map(|n| takeHeadChars(&n, budget))
            .unwrap_or_default();
    }

    let textBudget = budget - noteOverhead;
    let mut lines = Vec::new();

    match (hasUser, hasAssistant) {
        (true, true) => {
            let prefixOverhead = 7;
            if textBudget <= prefixOverhead {
                if let Some(note) = note {
                    return takeHeadChars(&note, budget);
                }
                return clipText(&full, budget, keepTail);
            }
            let bodyBudget = textBudget - prefixOverhead;
            let userChars = turn.user.chars().count();
            let asstChars = turn.assistant.chars().count();
            let half = bodyBudget / 2;
            let (userLimit, asstLimit) = if userChars <= half {
                (userChars, bodyBudget - userChars)
            } else if asstChars <= half {
                (bodyBudget - asstChars, asstChars)
            } else {
                (half, bodyBudget - half)
            };
            if userLimit > 0 {
                lines.push(format!("用户：{}", clipText(&turn.user, userLimit, keepTail)));
            }
            if asstLimit > 0 {
                lines.push(format!(
                    "助手：{}",
                    clipText(&turn.assistant, asstLimit, keepTail)
                ));
            }
        }
        (true, false) => {
            let prefixLen = 3;
            if textBudget > prefixLen {
                lines.push(format!(
                    "用户：{}",
                    clipText(&turn.user, textBudget - prefixLen, keepTail)
                ));
            }
        }
        (false, true) => {
            let prefixLen = 3;
            if textBudget > prefixLen {
                lines.push(format!(
                    "助手：{}",
                    clipText(&turn.assistant, textBudget - prefixLen, keepTail)
                ));
            }
        }
        (false, false) => (),
    }

    if let Some(note) = note {
        lines.push(note);
    }

    let result = lines.join("\n");
    if result.chars().count() <= budget {
        result
    } else {
        clipText(&result, budget, keepTail)
    }
}

fn clipText(text: &str, maxChars: usize, keepTail: bool) -> String {
    if keepTail {
        takeTailChars(text, maxChars)
    } else {
        takeHeadChars(text, maxChars)
    }
}

fn takeHeadChars(text: &str, maxChars: usize) -> String {
    if maxChars == 0 {
        return String::new();
    }
    let total = text.chars().count();
    if total <= maxChars {
        return text.to_owned();
    }
    if maxChars == 1 {
        return "…".to_owned();
    }
    let mut out: String = text.chars().take(maxChars - 1).collect();
    out.push('…');
    out
}

fn takeTailChars(text: &str, maxChars: usize) -> String {
    if maxChars == 0 {
        return String::new();
    }
    let total = text.chars().count();
    if total <= maxChars {
        return text.to_owned();
    }
    if maxChars == 1 {
        return "…".to_owned();
    }
    let skip = total - (maxChars - 1);
    let mut out = String::from("…");
    out.extend(text.chars().skip(skip));
    out
}

fn trimText(text: &str) -> &str {
    text.trim_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
}

fn nonEmptyStr(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty())
}

fn nonEmptyTrimmed(value: &Value) -> Option<&str> {
    value.as_str().map(trimText).filter(|s| !s.is_empty())
}

fn collapseWhitespace(text: &str) -> String {
    let mut out = String::new();
    let mut prevSpace = false;
    for ch in trimText(text).chars() {
        if ch.is_whitespace() || ch == '\u{feff}' {
            if !prevSpace {
                out.push(' ');
                prevSpace = true;
            }
        } else {
            out.push(ch);
            prevSpace = false;
        }
    }
    out
}
