//! 中栏实时层（设计 harnessTermViewDesign §5）：从后端 `vt100` 屏幕的输入框之上（动态区）取会话记录里还没有的进行中内容——
//! 转圈行（动词、耗时、token 数）、正在生成的正文（TV0 实测 CC 会逐行画出，比会话记录早数秒）、运行中工具的输出尾部、
//! 排队中的消息。按画面变化节流约 60 ms、只在内容变化时推送 `term.live`；只作临时显示，会话记录到达后由前端替换。

use super::adapter::{Observation, dockTasks, isApprovalShortcutFooter, promptBox};
use super::agentApi::{DialogAction, DialogInfo, DialogLayout};
use super::api::{Adapter, AgentState, Event};
use super::convApi::{LiveDialog, LiveSpinner, LiveTool, LiveView};
use super::terminal::Terminal;
use super::RemoteHub;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 推送节流间隔。
const throttle: Duration = Duration::from_millis(60);
/// 多包 Ink 重绘突发期的短静默等待与单次合帧上限（兼顾流畅度与避开半帧撕裂）。
const quietSettle: Duration = Duration::from_millis(35);
const settleMax: Duration = Duration::from_millis(140);
/// DEC 同步输出帧（`CSI ? 2026 h` … `l`）的安全等待上限。
const syncUpdateMax: Duration = Duration::from_millis(250);
/// 工作中遇半帧重绘（输入框一时未识别或瞬态误判对话框）时保持上一帧画面的宽限。
const redrawGrace: Duration = Duration::from_millis(600);
/// 工作中实时正文无明确收尾原因而骤然消失、或跳回同回合旧块时的抗闪宽限。
const textDropGrace: Duration = Duration::from_millis(450);
/// 工作中实时正文被 Ink 重绘瞬间截短或切到无关块时的抗闪宽限。
const textShrinkGrace: Duration = Duration::from_millis(350);
/// 同回合内已结束的正文指纹上限（防重绘瞬间回退暴露旧 `●` 段落）。
const supersededCap: usize = 16;
/// 没有画面变化时也隔这么久核对一次（状态从工作中回到空闲时清掉实时块）。
const idleCheck: Duration = Duration::from_secs(1);
/// 运行中工具最多带几行输出。
const toolLinesMax: usize = 8;
/// 正文最多带多少字符（超出只留末尾）。
const textMax: usize = 16 * 1024;

const spinnerGlyphs: &[char] = &['·', '✢', '✳', '✶', '✻', '✽', '*'];
const textBullets: &[char] = &['●', '⏺'];

/// 全局递增：跟读任务重启后序号也不回退，前端只收序号不小于已收到的。
static seq: AtomicU64 = AtomicU64::new(0);

/// 显示宽度：CJK 等宽字符算 2 列。
fn width(text: &str) -> usize {
    text.chars().map(|c| if isWide(c) { 2 } else { 1 }).sum()
}

fn isWide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x20000..=0x3FFFD)
}

fn isBrailleSpinner(c: char) -> bool {
    ('\u{2800}'..='\u{28FF}').contains(&c)
}

/// 转圈行：CC 为行首转圈字形 + 空格 + 以 `…` 收尾的动词；`agy` 为盲文转圈字形 + 空格 + 以 `...` / `…` 收尾的动词。
fn spinnerOf(adapter: Adapter, row: &str) -> Option<LiveSpinner> {
    let mut chars = row.chars();
    let glyph = chars.next()?;
    let matched = match adapter {
        Adapter::ClaudeCode => {
            let bullet = textBullets.contains(&glyph);
            (bullet || spinnerGlyphs.contains(&glyph)) && chars.next() == Some(' ') && (!bullet || super::adapter::isBulletSpinner(chars.as_str()))
        }
        Adapter::Agy => isBrailleSpinner(glyph) && chars.next() == Some(' '),
        _ => false,
    };
    if !matched {
        return None;
    }
    let rest = chars.as_str().trim();
    if rest.is_empty() || isRule(rest) {
        return None;
    }
    let (verb, tail) = rest.split_once('…').or_else(|| rest.split_once("..."))?;
    let verb = verb.trim();
    if verb.is_empty() || verb.contains('(') || verb.contains('·') || verb.chars().count() > 40 {
        return None;
    }
    let tail = tail.trim();
    let detail = tail.strip_prefix('(').and_then(|t| t.strip_suffix(')')).map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned);
    Some(LiveSpinner { verb: verb.to_owned(), detail })
}

/// CC 在主屏打印的子代理 / 后台任务完成提示行（`● Background command "…" completed`、`● Agent "…" completed`）、
/// 带圆点的折叠工具活动行（如 `● Running 1 shell command…`）与 `agy` 的动作摘要行（`● Explored …`、`● Spawned …`），
/// 不作为助手正文推到中栏实时块里。
fn isNonProseBullet(adapter: Adapter, text: &str) -> bool {
    let t = text.trim_start();
    if t.starts_with("Background command ")
        || t.starts_with("Background task ")
        || t.starts_with("Local agent ")
        || (t.starts_with("Agent \"") && (t.contains(" completed") || t.contains(" failed") || t.contains(" stopped") || t.contains(" killed")))
    {
        return true;
    }
    if adapter == Adapter::ClaudeCode && isCollapsedActivityText(t) {
        return true;
    }
    adapter == Adapter::Agy && (t.starts_with("Explored ") || t.starts_with("Spawned ") || t.starts_with("Thought for "))
}

/// 剥离行尾附带的 `(ctrl+o to expand)` 等快捷键附注。
fn stripCtrlHint(text: &str) -> &str {
    let trimmed = text.trim_end();
    if let Some(open) = trimmed.rfind(" (ctrl+")
        && trimmed.ends_with(')')
    {
        return trimmed[..open].trim_end();
    }
    trimmed
}

/// Claude Code 2.1+ 在终端动态区打印的仅 UI 思考/步骤摘要块（`● ... · summary`）：
/// 不会写入 JSONL 正文，不能当作助手回复推到中栏，否则会在中栏反复闪现后消失。
fn isSummaryBullet(adapter: Adapter, lines: &[&str]) -> bool {
    if adapter != Adapter::ClaudeCode {
        return false;
    }
    let Some(last) = lines.iter().rev().map(|line| stripCtrlHint(line.trim())).find(|line| !line.is_empty()) else {
        return false;
    };
    let lower = last.to_ascii_lowercase();
    let Some(beforeWord) = lower.strip_suffix("summary") else {
        return false;
    };
    let beforeWord = beforeWord.trim_end();
    let Some(beforeDot) = beforeWord.strip_suffix('·').or_else(|| beforeWord.strip_suffix('•')) else {
        return false;
    };
    beforeDot.is_empty() || beforeDot.ends_with(char::is_whitespace)
}

/// 识别 Claude Code 的折叠工具活动短句（如 `Ran 3 shell commands`、`Read 1 file, listed 1 directory`、`Running 1 shell command…`）。
const activityNouns: &[&str] = &[
    "shell command", "shell commands", "bash command", "bash commands",
    "background command", "background commands", "command", "commands",
    "file", "files", "directory", "directories", "folder", "folders", "path", "paths",
    "pattern", "patterns", "search", "searches", "query", "queries", "match", "matches",
    "url", "urls", "page", "pages", "web search", "web searches", "fetch", "fetches",
    "task", "tasks", "background task", "background tasks", "agent", "agents",
    "local agent", "local agents", "subagent", "subagents", "tool", "tools",
    "mcp tool", "mcp tools", "hook", "hooks", "script", "scripts",
    "notebook", "notebooks", "resource", "resources", "edit", "edits",
];

const activityPastVerbs: &[&str] = &[
    "ran", "read", "listed", "searched", "edited", "wrote", "created", "updated", "deleted",
    "fetched", "explored", "checked", "used", "called", "killed", "stopped", "monitored",
    "globbed", "grepped",
];

const activityActiveVerbs: &[&str] = &[
    "running", "reading", "listing", "searching", "editing", "writing", "creating", "updating",
    "deleting", "fetching", "exploring", "checking", "using", "calling", "waiting", "killing",
    "stopping", "monitoring",
];

fn isActivityCountNoun(text: &str) -> bool {
    let mut parts = text.splitn(2, char::is_whitespace);
    let Some(count) = parts.next() else { return false };
    let Some(rest) = parts.next().map(str::trim) else { return false };
    !count.is_empty()
        && count.len() <= 6
        && count.bytes().all(|b| b.is_ascii_digit())
        && count.parse::<u32>().ok().unwrap_or(0) > 0
        && activityNouns.contains(&rest)
}

fn isActivityClause(clause: &str, first: bool, inProgress: bool) -> bool {
    let trimmed = clause.trim();
    if trimmed.is_empty() || (first && !trimmed.chars().next().is_some_and(|c| c.is_ascii_uppercase())) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "searched the web" | "searching the web") {
        return lower.starts_with("searched") || inProgress;
    }
    if inProgress && matches!(lower.as_str(), "searching" | "exploring" | "fetching") {
        return true;
    }
    if !first && isActivityCountNoun(&lower) {
        return true;
    }
    let mut parts = lower.splitn(2, char::is_whitespace);
    let Some(verb) = parts.next() else { return false };
    let Some(mut rest) = parts.next().map(str::trim) else { return false };
    if !activityPastVerbs.contains(&verb) && !(inProgress && activityActiveVerbs.contains(&verb)) {
        return false;
    }
    if let Some(after) = rest.strip_prefix("for ").or_else(|| rest.strip_prefix("in ")) {
        rest = after.trim_start();
    }
    isActivityCountNoun(rest)
}

fn isCollapsedActivityText(joined: &str) -> bool {
    let clean = stripTimer(stripCtrlHint(joined.trim()));
    let (body, inProgress) = if let Some(s) = clean.strip_suffix('…') {
        (s.trim_end(), true)
    } else if let Some(s) = clean.strip_suffix("...") {
        (s.trim_end(), true)
    } else {
        (clean, false)
    };
    if body.is_empty() || body.ends_with(['.', '!', '?', '。', '！', '？', ':', '：']) {
        return false;
    }
    let clauses: Vec<&str> = body.split(", ").collect();
    if clauses.is_empty() || clauses.len() > 6 {
        return false;
    }
    clauses.iter().enumerate().all(|(idx, clause)| isActivityClause(clause, idx == 0, inProgress))
}

/// 判断一段缩进 2 格的独立短段落是否为 Claude Code 折叠工具活动行（运行中或已完成）。
fn isCollapsedActivityParagraph(adapter: Adapter, lines: &[&str]) -> bool {
    if adapter != Adapter::ClaudeCode || lines.is_empty() || lines.len() > 3 {
        return false;
    }
    if !lines.iter().all(|l| l.starts_with("  ") && !l.starts_with("   ") && hookOf(l).is_none()) {
        return false;
    }
    let joined = lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
    isCollapsedActivityText(&joined)
}

fn textStart(row: &str) -> Option<&str> {
    let first = row.chars().next()?;
    if !textBullets.contains(&first) {
        return None;
    }
    let rest = &row[first.len_utf8()..];
    rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\u{a0}'))
}

/// `⎿` / `└` 行（工具输出、排队与提示）：两格缩进后的 `⎿` 或 `└`（后跟空白或行尾），不误伤正文里的树形目录 `└─`。
fn hookOf(row: &str) -> Option<&str> {
    let rest = row.strip_prefix("  ")?;
    let after = rest.strip_prefix('⎿').or_else(|| rest.strip_prefix('└'))?;
    if !after.is_empty() && !after.starts_with([' ', '\u{a0}']) {
        return None;
    }
    Some(after.trim())
}

/// CLI 的使用提示（`⎿  Tip: …`、`└ Tip: …`）。
fn isTip(rest: &str) -> bool {
    rest.starts_with("Tip:") || rest.starts_with("Tip：")
}

fn isQueuedMark(row: &str) -> bool {
    hookOf(row).is_some_and(|rest| rest.starts_with("Queued"))
}

fn promptText(adapter: Adapter, row: &str) -> Option<&str> {
    let glyph = match adapter {
        Adapter::ClaudeCode => '❯',
        Adapter::Agy => '>',
        _ => return None,
    };
    let rest = row.strip_prefix(glyph)?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// 去掉行尾的计时（`· 3s`、`(3s · 3 lines)`）。
fn stripTimer(text: &str) -> &str {
    let t = text.trim_end();
    if let Some(open) = t.rfind(" (")
        && t.ends_with(')')
        && t[open..].contains('s')
        && t[open + 2..].starts_with(|c: char| c.is_ascii_digit())
    {
        return t[..open].trim_end();
    }
    if let Some((head, tail)) = t.rsplit_once(" · ") {
        let tail = tail.trim();
        if tail.ends_with('s') && tail.starts_with(|c: char| c.is_ascii_digit()) && tail.len() <= 8 {
            return head.trim_end();
        }
    }
    t
}

/// 将终端 Markdown 渲染器使用的 Unicode 列表项目符号（`•` / `◦` / `▪` 等）还原为标准 `- `，
/// 避免流式预览阶段被当成普通段落、等会话记录落盘后再跳变成列表。
fn normalizeTerminalBullet(line: &str) -> Cow<'_, str> {
    let trimmed = line.trim_start_matches(' ');
    let indentLen = line.len() - trimmed.len();
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return Cow::Borrowed(line);
    };
    if matches!(first, '•' | '◦' | '▪' | '▫' | '‣' | '⁃')
        && let Some(ws) = chars.next()
        && matches!(ws, ' ' | '\u{a0}')
    {
        return Cow::Owned(format!("{}- {}", &line[..indentLen], chars.as_str()));
    }
    Cow::Borrowed(line)
}

fn fenceDelimiter(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let first = trimmed.chars().next()?;
    if !matches!(first, '`' | '~') {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    (count >= 3).then_some((first, count))
}

fn isMarkdownHr(trimmed: &str) -> bool {
    if isRule(trimmed) {
        return true;
    }
    for ch in ['-', '*', '_'] {
        let count = trimmed.chars().filter(|&c| c == ch).count();
        if count >= 3 && trimmed.chars().all(|c| c == ch || c == ' ') {
            return true;
        }
    }
    false
}

fn isOrderedListLine(trimmed: &str) -> bool {
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 4 {
        return false;
    }
    let mut after = trimmed[digits..].chars();
    matches!(after.next(), Some('.' | ')')) && matches!(after.next(), Some(' ' | '\u{a0}'))
}

fn isHeadingLine(trimmed: &str) -> bool {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    hashes > 0 && hashes <= 6 && trimmed[hashes..].starts_with([' ', '\u{a0}'])
}

fn isTableOrBoxLine(trimmed: &str) -> bool {
    trimmed.starts_with(['|', '┌', '├', '└', '│', '╭', '╰'])
}

/// 独立结构行（列表项、标题、引用、表格、分隔线、代码块围栏）：无论上一行多宽都绝不粘到上一行末尾。
fn startsStructuredLine(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    if fenceDelimiter(trimmed).is_some() || isMarkdownHr(trimmed) || isHeadingLine(trimmed) || isTableOrBoxLine(trimmed) || isOrderedListLine(trimmed) {
        return true;
    }
    if trimmed == ">" || trimmed.starts_with("> ") || trimmed.starts_with(">\u{a0}") {
        return true;
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else { return false };
    matches!(first, '-' | '*' | '+' | '•' | '◦' | '▪' | '▫' | '‣' | '⁃' | '☐' | '☑' | '☒')
        && matches!(chars.next(), Some(' ' | '\u{a0}'))
}

/// 本身构成完整结构块的行（标题、表格、分隔线、代码围栏）：其后一行绝不向上拼接。
fn isStandaloneStructuredLine(line: &str) -> bool {
    let trimmed = line.trim_start();
    fenceDelimiter(trimmed).is_some() || isMarkdownHr(trimmed) || isHeadingLine(trimmed) || isTableOrBoxLine(trimmed)
}

/// 把 CLI 按宽度折行的段落接回：保护列表、标题、表格、引用与代码块围栏不被误合并，
/// 续行拼接时剥离悬挂缩进空格，并在长词（如文件路径、网址）因超出终端宽度而提前折行时准确接回。
fn unwrap(lines: &[&str], cols: usize) -> String {
    let full = cols.saturating_sub(14).max(20);
    let wrapLimit = cols.saturating_sub(2).max(20);
    let mut out = String::new();
    let mut prevWidth = 0usize;
    let mut prevStandalone = false;
    let mut blank = false;
    let mut inFence: Option<(char, usize)> = None;

    for (i, line) in lines.iter().enumerate() {
        let body = line.trim_end();
        if let Some((fenceCh, fenceLen)) = inFence {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(body);
            let trimmed = body.trim();
            if trimmed.len() >= fenceLen && trimmed.chars().all(|c| c == fenceCh) {
                inFence = None;
                prevStandalone = true;
            }
            blank = false;
            prevWidth = width(body) + 2;
            continue;
        }
        if body.trim().is_empty() {
            blank = true;
            continue;
        }
        let norm = normalizeTerminalBullet(body);
        if let Some(delim) = fenceDelimiter(&norm) {
            if i > 0 && !out.is_empty() {
                out.push_str(if blank { "\n\n" } else { "\n" });
            }
            out.push_str(&norm);
            inFence = Some(delim);
            blank = false;
            prevWidth = width(body) + 2;
            prevStandalone = true;
            continue;
        }
        let structured = startsStructuredLine(&norm);
        if i > 0 && !out.is_empty() {
            if blank {
                out.push_str("\n\n");
                out.push_str(&norm);
            } else if !structured && !prevStandalone {
                let cont = norm.trim_start();
                let firstWord = cont.split_whitespace().next().unwrap_or("");
                let overflowed = !firstWord.is_empty()
                    && !out.ends_with([':', '：'])
                    && prevWidth + 1 + width(firstWord) > wrapLimit;
                if prevWidth + 2 >= full || overflowed {
                    let joinTight = out.chars().last().is_some_and(isWide) || cont.chars().next().is_some_and(isWide);
                    if !joinTight {
                        out.push(' ');
                    }
                    out.push_str(cont);
                } else {
                    out.push('\n');
                    out.push_str(&norm);
                }
            } else {
                out.push('\n');
                out.push_str(&norm);
            }
        } else {
            out.push_str(&norm);
        }
        blank = false;
        prevWidth = width(body) + 2;
        prevStandalone = isStandaloneStructuredLine(&norm);
    }
    out
}

fn clipTail(text: String) -> String {
    if text.len() <= textMax {
        return text;
    }
    let mut cut = text.len() - textMax;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    if let Some(nl) = text[cut..].find('\n')
        && nl < 256
    {
        cut += nl + 1;
    }
    format!("…{}", &text[cut..])
}

#[derive(Clone, Debug, Default)]
struct ExtractOutcome {
    view: Option<LiveView>,
    /// 正文来自「`●` 已滚出屏顶」的续行回退：供跨帧拼接滚出部分，保持列表/长回复头部不丢失。
    scrolledTop: bool,
    /// 当前回合最后一个 `●` 块已因工具、折叠活动行或回合结束行收尾，可立即清掉上一帧实时正文。
    endedText: bool,
    /// 当前回合首条用户提示行哈希，用于检测新回合重置抗闪记忆。
    turnKey: Option<u64>,
}

fn hashStr(text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// 解析一屏（`contents` 为按行拼接的屏幕文字）；不是 Claude Code / Antigravity 或找不到输入框返回 `None`。
/// 只取当前回合（最后一条非排队的用户提示行之后）里最后一个进行中的块：正在生成的正文或运行中的工具。
#[cfg(test)]
pub(crate) fn extract(adapter: Adapter, contents: &str, cols: u16) -> Option<LiveView> {
    extractDetailed(adapter, contents, cols).view
}

/// 屏幕上此刻排队中的消息。
pub(super) fn queuedNow(term: &Terminal) -> Vec<String> {
    let adapter = term.agentView().adapter;
    let (screen, _) = term.observeScreen(adapter);
    extractDetailed(adapter, &screen.contents, screen.cols).view.map(|view| view.queued).unwrap_or_default()
}

/// Codex 的输入框上方是最后一个 `•` 正文或工具块，以及包含 Esc 提示的活动行。
/// 只在自己的提示符与活动行同时可辨认时展示，避免把旧输出或授权菜单认作新回复。
fn codexLive(contents: &str, cols: u16) -> ExtractOutcome {
    let rows: Vec<_> = contents.lines().collect();
    let Some(span) = promptBox(Adapter::Codex, &rows) else {
        return ExtractOutcome::default();
    };
    let region = &rows[..span.top];
    let Some(busy) = region
        .iter()
        .rposition(|line| line.to_ascii_lowercase().contains("esc to interrupt"))
    else {
        return ExtractOutcome::default();
    };
    let status = region[busy].trim().trim_start_matches(['•', '◦', '⠋']).trim();
    let verb = status.split('(').next().unwrap_or_default().trim();
    let mut live = LiveView {
        spinner: Some(LiveSpinner {
            verb: if verb.is_empty() {
                "Working".to_owned()
            } else {
                verb.chars().take(100).collect()
            },
            detail: status.split_once('(').map(|(_, tail)| tail.trim_end_matches(')').to_owned()),
        }),
        ..LiveView::default()
    };
    let task = region[..busy].iter().rposition(|l| l.trim_start().starts_with('›'));
    let lines = &region[task.map_or(0, |i| i + 1)..busy];
    if let Some(index) = lines.iter().rposition(|l| l.starts_with("• ")) {
        let title = lines[index].trim_start_matches("• ").trim();
        let rest = &lines[index + 1..];
        if rest.iter().any(|line| line.trim_start().starts_with('└'))
            || title.starts_with("Running ")
            || title.starts_with("Ran ")
            || title.starts_with("Explored")
        {
            live.tool = Some(LiveTool {
                title: title.to_owned(),
                lines: rest.iter().filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_owned()).collect(),
            });
        } else if !title.is_empty() {
            let mut body = vec![title];
            body.extend(rest.iter().map(|s| s.strip_prefix("  ").unwrap_or(s)));
            live.text = Some(unwrap(&body, cols as usize));
        }
    }
    ExtractOutcome {
        view: Some(live),
        turnKey: task.map(|i| hashStr(region[i])),
        ..ExtractOutcome::default()
    }
}

fn extractDetailed(adapter: Adapter, contents: &str, cols: u16) -> ExtractOutcome {
    if adapter == Adapter::Codex { return codexLive(contents, cols); }
    if !matches!(adapter, Adapter::ClaudeCode | Adapter::Agy) {
        return ExtractOutcome::default();
    }
    let rows: Vec<&str> = contents.split('\n').collect();
    let Some(top) = promptBox(adapter, &rows).map(|b| b.top) else {
        return ExtractOutcome::default();
    };
    // 输入框正上方贴右边的一行是 CLI 的按键提示（`ctrl+y to paste deleted text`），不是会话内容
    let corner = top.checked_sub(1).is_some_and(|i| isCornerHint(rows[i], cols as usize));
    let region = &rows[..top - usize::from(corner)];

    // 自下而上：先收排队中的消息，遇到第一条非排队的用户提示行即当前回合开头
    let mut queued: Vec<(usize, usize, String)> = Vec::new();
    let mut start = 0usize;
    let mut turnKey = None;
    let mut i = region.len();
    while i > 0 {
        i -= 1;
        let Some(first) = promptText(adapter, region[i]) else { continue };
        let mut end = i + 1;
        let mut lines = vec![first.trim_end().to_owned()];
        while end < region.len() && region[end].starts_with("  ") && hookOf(region[end]).is_none() && !region[end].trim().is_empty() {
            lines.push(region[end].trim().to_owned());
            end += 1;
        }
        if end < region.len() && isQueuedMark(region[end]) {
            queued.push((i, end + 1, lines.join("\n")));
            continue;
        }
        turnKey = Some(hashStr(&lines.join("\n")));
        start = end;
        break;
    }
    queued.reverse();
    let inQueued = |row: usize| queued.iter().any(|(from, to, _)| (*from..*to).contains(&row));

    let turn: Vec<(usize, &str)> = region.iter().enumerate().skip(start).filter(|(row, _)| !inQueued(*row)).map(|(row, line)| (row, *line)).collect();

    // 转圈行之下是它自己的附注（`⎿  Tip: …` / `└ Tip: …` 提示、待办摘要、分隔线），不是会话内容：从转圈行起到输入框之间一概不取
    let mut spinner = None;
    let mut body: Vec<(usize, &str)> = Vec::new();
    let mut inTip = false;
    for (row, line) in turn {
        if spinner.is_some() {
            continue;
        }
        if let Some(found) = spinnerOf(adapter, line) {
            spinner = Some(found);
            inTip = false;
            continue;
        }
        if adapter == Adapter::Agy && line.chars().next().is_some_and(isBrailleSpinner) {
            inTip = false;
            continue;
        }
        if hookOf(line).is_some_and(isTip) {
            inTip = true;
            continue;
        }
        if inTip {
            if line.starts_with("    ") && !line.trim().is_empty() && textStart(line).is_none() && hookOf(line).is_none() {
                continue;
            }
            inTip = false;
        }
        body.push((row, line));
    }
    while body.last().is_some_and(|(_, line)| line.trim().is_empty()) {
        body.pop();
    }

    // 最后一个块：`●` 起头的正文，或 `⎿` 行（其上一行为工具说明）开始的工具；
    // 独立的 Claude Code 折叠工具活动段落（如 `Running 1 shell command…`、`Ran 3 shell commands`、`Read 1 file, listed 1 directory`）
    // 与回合结束行（`✻ …`）都表示上一块正文已收尾。
    enum Block {
        Text(usize),
        Tool(usize, usize),
    }
    let mut last: Option<Block> = None;
    let mut endedText = false;
    let mut idx = 0usize;
    while idx < body.len() {
        let (_, line) = body[idx];
        if let Some(started) = textStart(line) {
            if isNonProseBullet(adapter, started) {
                last = None;
                endedText = true;
            } else {
                last = Some(Block::Text(idx));
                endedText = false;
            }
            idx += 1;
            continue;
        }
        if hookOf(line).is_some() {
            let header = idx.checked_sub(1).filter(|h| !body[*h].1.trim().is_empty() && hookOf(body[*h].1).is_none());
            match (&last, header) {
                (Some(Block::Tool(_, _)), _) if header.is_none() => {}
                (_, Some(h)) => last = Some(Block::Tool(h, idx)),
                (_, None) => last = Some(Block::Tool(idx, idx)),
            }
            endedText = true;
            idx += 1;
            continue;
        }
        if line.trim_start().starts_with('✻') {
            // 回合结束行（`✻ Crunched for 6s · done`）之后没有进行中的块
            last = None;
            endedText = true;
            idx += 1;
            continue;
        }
        // 独立段落（位于开头或紧跟空行）若整体为 CC 折叠工具活动行，则不并入上文，并标记上文已收尾
        let afterBreak = idx == 0 || body[idx - 1].1.trim().is_empty();
        if afterBreak && !line.trim().is_empty() {
            let mut end = idx + 1;
            while end < body.len()
                && !body[end].1.trim().is_empty()
                && textStart(body[end].1).is_none()
                && hookOf(body[end].1).is_none()
                && !body[end].1.trim_start().starts_with('✻')
            {
                end += 1;
            }
            let para: Vec<&str> = body[idx..end].iter().map(|(_, l)| *l).collect();
            if isCollapsedActivityParagraph(adapter, &para) {
                last = None;
                endedText = true;
                idx = end;
                continue;
            }
        }
        idx += 1;
    }

    let mut text = None;
    let mut tool = None;
    let mut scrolledTop = false;
    match last {
        Some(Block::Text(index)) => {
            let lines: Vec<&str> = body[index..]
                .iter()
                .enumerate()
                .map(|(k, (_, line))| if k == 0 { textStart(line).unwrap_or(line) } else { line.strip_prefix("  ").unwrap_or(line) })
                .collect();
            if isSummaryBullet(adapter, &lines) {
                endedText = true;
            } else {
                let joined = unwrap(&lines, cols as usize);
                text = (!joined.trim().is_empty()).then(|| clipTail(joined));
            }
        }
        Some(Block::Tool(header, hook)) => {
            let title = if header < hook { stripTimer(body[header].1.trim()).to_owned() } else { String::new() };
            let mut lines: Vec<String> = Vec::new();
            for (_, line) in &body[hook..] {
                let content = hookOf(line).map(str::to_owned).unwrap_or_else(|| line.trim().to_owned());
                if content.is_empty() || (content.starts_with("(ctrl+") && content.ends_with(')')) {
                    continue;
                }
                lines.push(stripTimer(&content).to_owned());
            }
            let skip = lines.len().saturating_sub(toolLinesMax);
            // 新版把正文用的 `●` 与走秒也画在工具行上（`● Running sleep 25 · 3s`）
            let title = title.trim_start_matches(textBullets).trim_start().trim_end_matches('…').trim_end();
            let title = title.rsplit_once(" · ").filter(|(_, t)| isClock(t)).map_or(title, |(head, _)| head).to_owned();
            tool = Some(LiveTool { title, lines: lines.split_off(skip) });
        }
        None if !endedText && start == 0 && !body.is_empty() && body.iter().all(|(_, l)| l.trim().is_empty() || l.starts_with("  ")) => {
            // 回合开头与 `●` 都已滚出屏幕（长回复 / 长列表）：整屏都是正文续行
            let lines: Vec<&str> = body.iter().map(|(_, line)| line.strip_prefix("  ").unwrap_or(line)).collect();
            if isSummaryBullet(adapter, &lines) {
                endedText = true;
            } else {
                let joined = unwrap(&lines, cols as usize);
                if !joined.trim().is_empty() {
                    text = Some(clipTail(joined));
                    scrolledTop = true;
                }
            }
        }
        None => {}
    }

    let view = LiveView { spinner, text, tool, queued: queued.into_iter().map(|(_, _, text)| text).collect(), ..LiveView::default() };
    ExtractOutcome { view: (view != LiveView::default()).then_some(view), scrolledTop, endedText, turnKey }
}

/// 右对齐到屏幕边缘的单行提示：左半边全空、右端贴边。
fn isCornerHint(line: &str, cols: usize) -> bool {
    let line = line.trim_end();
    let lead = line.len() - line.trim_start_matches(' ').len();
    lead > cols / 2 && width(line) + 4 >= cols
}

/// 走秒：`3s`、`1m 20s`。
fn isClock(text: &str) -> bool {
    !text.is_empty() && text.split(' ').all(|part| part.strip_suffix(['s', 'm', 'h']).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())))
}

fn isRule(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| matches!(c, '─' | '━' | '╌' | '┄' | '-' | '═' | '▔' | '▁'))
}

fn isOptionLine(line: &str) -> bool {
    let t = line.trim_start().trim_start_matches(['❯', '›', '>']).trim_start();
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && digits <= 2 && t[digits..].starts_with(['.', ')'])
}

fn footerRows<'a>(adapter: Adapter, rows: &'a [&'a str]) -> &'a [&'a str] {
    let start = match promptBox(adapter, rows) {
        // 输入框与可选状态槽（如 `agy` 子代理面板）之下才是页脚
        Some(span) => span.footerTop + 1,
        None => rows.len().saturating_sub(3),
    };
    let end = (start + 3).min(rows.len());
    &rows[start..end]
}

/// 从 `agy` 页脚中取出右侧状态段（去掉左侧 `? for shortcuts` / `esc to cancel`）按 `·` 拆分的字段。
fn agyFooterSegments<'a>(rows: &'a [&'a str]) -> Option<(bool, Vec<&'a str>)> {
    let lines = footerRows(Adapter::Agy, rows);
    let mut hasLeftHint = false;
    let mut best: Vec<&'a str> = Vec::new();
    for &row in lines {
        let trimmed = row.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        let rest = if lower.starts_with("? for shortcuts") {
            hasLeftHint = true;
            trimmed["? for shortcuts".len()..].trim()
        } else if lower.starts_with("esc to cancel") {
            hasLeftHint = true;
            trimmed["esc to cancel".len()..].trim()
        } else if lower.starts_with("esc to interrupt") {
            hasLeftHint = true;
            trimmed["esc to interrupt".len()..].trim()
        } else {
            trimmed
        };
        if !rest.is_empty() {
            let parts: Vec<&str> = rest.split('·').map(str::trim).filter(|s| !s.is_empty()).collect();
            if parts.len() > best.len() {
                best = parts;
            }
        }
    }
    (hasLeftHint || !best.is_empty()).then_some((hasLeftHint, best))
}

fn agyModeToken(token: &str) -> Option<&'static str> {
    match token.trim().to_ascii_lowercase().as_str() {
        "accept-edits" | "accept edits" => Some("acceptEdits"),
        "plan" => Some("plan"),
        "auto" => Some("auto"),
        "bypass-permissions" | "full-access" => Some("bypassPermissions"),
        _ => None,
    }
}

/// 终端页脚上的权限模式（输入框之下几行；CC 2.1 实测：`⏵⏵ auto mode on`、`⏸ manual mode on`、`⏵⏵ accept edits on`、
/// `⏸ plan mode on`，旧版默认模式只显示 `? for shortcuts`；`agy` 1.5 实测：右侧以 `accept-edits` / `plan` / `auto` 标出，
/// 默认模式省略模式名）。认不出返回 `None`。
pub(crate) fn footerMode(adapter: Adapter, contents: &str) -> Option<&'static str> {
    let rows: Vec<&str> = contents.split('\n').collect();
    match adapter {
        Adapter::ClaudeCode => {
            let footer = footerRows(adapter, &rows).iter().map(|row| row.to_lowercase()).collect::<Vec<_>>().join("\n");
            let marks = [("accept edits on", "acceptEdits"), ("plan mode on", "plan"), ("auto mode on", "auto"), ("manual mode on", "default"), ("bypass permissions on", "bypassPermissions")];
            marks.iter().find(|(mark, _)| footer.contains(mark)).map(|(_, mode)| *mode).or_else(|| footer.contains("for shortcuts").then_some("default"))
        }
        Adapter::Agy => {
            promptBox(adapter, &rows)?;
            let (hasLeftHint, parts) = agyFooterSegments(&rows)?;
            if let Some(mode) = parts.first().and_then(|t| agyModeToken(t)) {
                return Some(mode);
            }
            hasLeftHint.then_some("default")
        }
        _ => None,
    }
}

/// 只认真实输入框下方状态栏的首项，不能从对话正文里提取 UUID。
pub(crate) fn codexSessionId(contents: &str) -> Option<String> {
    let rows: Vec<_> = contents.lines().collect();
    let span = promptBox(Adapter::Codex, &rows)?;
    let first = rows[span.footerTop + 1..].iter().find(|row| !row.trim().is_empty())?;
    let id = first.split('·').next()?.trim();
    if id.len() != 36 { return None; }
    uuid::Uuid::parse_str(id).ok().map(|uuid| uuid.to_string())
}

/// `agy` 终端页脚右侧的模型名与思考强度（如 `auto · Gemini 4 Neon · high · 2 subagent(s)` → `(Some("Gemini 4 Neon"), Some("high"))`）。
pub(crate) fn footerModelEffort(adapter: Adapter, contents: &str) -> (Option<String>, Option<String>) {
    if adapter == Adapter::Codex {
        let rows: Vec<_> = contents.lines().collect();
        if let Some(span) = promptBox(adapter, &rows) {
            for row in rows[span.footerTop + 1..].iter().take(3) {
                let mut parts = row.split('·').map(str::trim);
                let Some(mut prefix) = parts.next() else { continue };
                if uuid::Uuid::parse_str(prefix).is_ok() {
                    let Some(model) = parts.next() else { continue };
                    prefix = model;
                }
                let mut fields = prefix.split_whitespace();
                let Some(model) = fields.next() else { continue };
                let effort = fields
                    .next()
                    .filter(|e| matches!(*e, "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra" | "none"));
                if model.to_ascii_lowercase().starts_with("gpt-") || model.contains("codex") || effort.is_some() {
                    return (Some(model.to_owned()), effort.map(str::to_owned));
                }
            }
        }
    }
    if adapter != Adapter::Agy {
        return (None, None);
    }
    let rows: Vec<&str> = contents.split('\n').collect();
    if promptBox(adapter, &rows).is_none() {
        return (None, None);
    }
    let Some((_, parts)) = agyFooterSegments(&rows) else {
        return (None, None);
    };
    let rest = match parts.first().and_then(|t| agyModeToken(t)) {
        Some(_) => &parts[1..],
        None => &parts[..],
    };
    let modelParts: Vec<&str> = rest
        .iter()
        .copied()
        .filter(|seg| !isBackgroundSegment(Adapter::Agy, seg, false))
        .collect();
    let cleanModel = |raw: &str| -> Option<String> {
        let trimmed = raw.trim();
        let ok = !trimmed.is_empty()
            && trimmed.len() <= 64
            && !trimmed.ends_with('…')
            && !trimmed.ends_with("...")
            && trimmed.chars().any(char::is_alphabetic)
            && !trimmed.to_ascii_lowercase().contains("shortcut");
        ok.then(|| trimmed.to_owned())
    };
    match modelParts.as_slice() {
        [model, effort, ..] => {
            let eff = effort.trim().to_ascii_lowercase();
            let validEff = super::ptyChannel::claudeEfforts.contains(&eff.as_str()).then_some(eff);
            (cleanModel(model), validEff)
        }
        [model] => (cleanModel(model), None),
        _ => (None, None),
    }
}

fn wordPrefix(text: &str, word: &str) -> bool {
    let Some(rest) = text.strip_prefix(word) else { return false };
    rest.is_empty() || rest.starts_with([' ', 's', '('])
}

fn isBackgroundSegment(adapter: Adapter, segment: &str, hasManage: bool) -> bool {
    if segment.is_empty() || segment.len() > 40 {
        return false;
    }
    let digits = segment.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || segment[..digits].parse::<u32>().ok().unwrap_or(0) == 0 {
        return false;
    }
    let rest = segment[digits..].trim_start().to_ascii_lowercase();
    wordPrefix(&rest, "shell")
        || wordPrefix(&rest, "bash")
        || rest.starts_with("background ")
        || wordPrefix(&rest, "local agent")
        || wordPrefix(&rest, "remote agent")
        || wordPrefix(&rest, "subagent")
        || wordPrefix(&rest, "agent")
        || wordPrefix(&rest, "monitor")
        || (adapter == Adapter::Agy && (wordPrefix(&rest, "task") || wordPrefix(&rest, "timer") || wordPrefix(&rest, "daemon") || wordPrefix(&rest, "background")))
        || (hasManage && wordPrefix(&rest, "task"))
}

/// 终端页脚上显示的运行中后台任务 / 子代理计数片段（如 `1 shell`、`2 local agents`、`2 subagent(s)`、`1 task(s)`）。
pub(crate) fn footerBackground(adapter: Adapter, contents: &str) -> Vec<String> {
    if !matches!(adapter, Adapter::ClaudeCode | Adapter::Agy) {
        return Vec::new();
    }
    let rows: Vec<&str> = contents.split('\n').collect();
    let lines = footerRows(adapter, &rows);
    let hasManage = lines.iter().any(|row| {
        let lower = row.to_ascii_lowercase();
        lower.contains("to manage") || lower.contains("background")
    });
    let mut out = Vec::new();
    for row in lines {
        for raw in row.split('·') {
            let segment = raw.trim();
            if isBackgroundSegment(adapter, segment, hasManage) {
                out.push(segment.to_owned());
            }
        }
    }
    out
}

/// 模型选择器里当前高亮模型支持的思考强度档位：
/// - `agy`：`Effort  ◂  ●━━◉──○  ▸` 下一行直接列出全部可用档位（如 `low medium high xhigh` 或 `low medium high`）；
///   在 `Switch Model` 选择器里无 `Effort` 行（如 `Orchestrator`）时返回 `Some(vec![])` 表示明确不支持；
/// - CC：只显示当前档位，仅在出现 `Effort not supported`（如 `Haiku`）时返回 `Some(vec![])`，其余返回 `None`。
pub(crate) fn pickerEffortLevels(contents: &str) -> Option<Vec<String>> {
    let rows: Vec<&str> = contents.split('\n').collect();
    let mut isAgyPicker = false;
    for (index, row) in rows.iter().enumerate() {
        let trimmed = row.trim();
        let lower = trimmed.to_lowercase();
        if trimmed.eq_ignore_ascii_case("Switch Model") {
            isAgyPicker = true;
        }
        if lower.contains("effort") && lower.contains("not supported") {
            return Some(Vec::new());
        }
        if lower.starts_with("effort") && (row.contains('◉') || row.contains('●') || row.contains('○')) {
            let labelsRow = rows[index + 1..].iter().find(|r| !r.trim().is_empty())?;
            let levels: Vec<String> = labelsRow
                .split_whitespace()
                .map(|w| w.trim().to_ascii_lowercase())
                .filter(|w| super::ptyChannel::claudeEfforts.contains(&w.as_str()))
                .collect();
            if !levels.is_empty() {
                return Some(levels);
            }
        }
    }
    isAgyPicker.then(Vec::new)
}

/// 模型选择器里的思考强度：
/// - CC：`◉ xHigh effort ←/→ to adjust` → `xhigh`；
/// - `agy`：`Effort  ◂  ●━━●━━◉──○  ▸` 下一行 `low medium high xhigh`，按 `◉` 在圆点序列中的位置取对应档位。
///
/// 模型不支持调节时返回 `None`。
pub(crate) fn pickerEffort(contents: &str) -> Option<String> {
    let rows: Vec<&str> = contents.split('\n').collect();
    for (index, row) in rows.iter().enumerate() {
        let lower = row.to_lowercase();
        if let Some(at) = lower.find(" effort")
            && (lower.contains('←') || lower.contains("adjust"))
            && !lower.contains("not supported")
            && let Some(word) = lower[..at].split_whitespace().last().map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
            && super::ptyChannel::claudeEfforts.contains(&word)
        {
            return Some(word.to_owned());
        }
        if lower.trim_start().starts_with("effort") && row.contains('◉') {
            let dotIndex = row.chars().filter(|c| matches!(c, '●' | '◉' | '○')).position(|c| c == '◉')?;
            let labelsRow = rows[index + 1..].iter().find(|r| !r.trim().is_empty())?;
            let labels: Vec<&str> = labelsRow.split_whitespace().collect();
            let word = labels.get(dotIndex)?.trim().to_ascii_lowercase();
            if super::ptyChannel::claudeEfforts.contains(&word.as_str()) {
                return Some(word);
            }
        }
    }
    None
}

fn stripOptionLead(line: &str) -> &str {
    let rest = line.trim_start().trim_start_matches(['❯', '›', '>', '▶', '➤']).trim_start();
    rest.strip_prefix('✔').map_or(rest, str::trim_start).trim()
}

/// 等待主人时屏幕上的编号菜单（单测辅助：由纯文本转给 [`dialogViewFrom`]）。
#[cfg(test)]
pub(crate) fn dialogView(adapter: Adapter, contents: &str) -> Option<LiveDialog> {
    super::adapter::observe(adapter, contents).dialog.and_then(dialogViewFrom)
}

/// 由已有适配器对话框结果构造中栏卡片视图（与 `observeScreen` 共用同一份屏幕观察，避免指纹漂移）。
pub(crate) fn dialogViewFrom(info: DialogInfo) -> Option<LiveDialog> {
    if !info.actions.is_empty() {
        let mut lines: Vec<&str> = info.text.lines().collect();
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        if lines.last().is_some_and(|l| isApprovalShortcutFooter(l)) {
            lines.pop();
        } else if lines.len() >= 2 {
            let joined = format!("{} {}", lines[lines.len() - 2].trim(), lines[lines.len() - 1].trim());
            if isApprovalShortcutFooter(&joined) {
                lines.truncate(lines.len() - 2);
            }
        }
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let mut body: Vec<&str> = Vec::with_capacity(lines.len());
        for line in lines {
            if isRule(line) {
                continue;
            }
            if line.trim().is_empty() && (body.is_empty() || body.last().is_some_and(|prev| prev.trim().is_empty())) {
                continue;
            }
            body.push(line.trim_end());
        }
        return Some(LiveDialog {
            kind: info.kind,
            title: body.join("\n"),
            options: Vec::new(),
            selected: None,
            fingerprint: info.fingerprint,
            picker: None,
            effortLevels: None,
            actions: info.actions,
            ..LiveDialog::blank(info.kind)
        });
    }
    let hints = footerHints(&info.layout.rows);
    let isPicker = info.text.lines().any(|line| isModelTitle(line.trim()));
    if info.options.len() < 2 || (info.layout.numbers.is_empty() && !isPicker) {
        let screen = panelScreen(&info.layout.rows);
        return (!screen.is_empty()).then(|| LiveDialog { fingerprint: info.fingerprint, screen, keypad: true, hints, ..LiveDialog::blank(info.kind) });
    }
    let firstOption = info.options.first().map(String::as_str);
    let mut title: Vec<&str> = info
        .text
        .lines()
        .take_while(|line| !isOptionLine(line) && firstOption.is_none_or(|opt| stripOptionLead(line) != opt))
        .filter(|line| !isRule(line))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if let Some(at) = title.iter().position(|line| line.eq_ignore_ascii_case("Switch Model")) {
        title = title.split_off(at);
    }
    let picker = title
        .iter()
        .any(|line| isModelTitle(line))
        .then(|| "model".to_owned());
    let effortLevels = if picker.is_some() { pickerEffortLevels(&info.text) } else { None };
    let DialogLayout { numbers, mut details, .. } = info.layout;
    let mut hints = hints;
    // 多页提问选项下面的「Next」是翻到下一题，等同 `→`
    if let Some(last) = details.last_mut()
        && let Some(head) = last.strip_suffix("Next").or_else(|| last.strip_suffix("Submit")).filter(|head| head.is_empty() || head.ends_with(' '))
    {
        *last = head.trim_end().to_owned();
        hints.insert(0, DialogAction { key: "Right".to_owned(), label: "next".to_owned() });
    }
    // 多选、多页提问与需要打字的选项光靠数字键答不完
    let keypad = picker.is_none()
        && (title.iter().any(|line| line.starts_with("Ask ") || line.starts_with('←'))
            || info.options.iter().any(|o| {
                let lower = o.to_lowercase();
                ["[ ]", "[✔]", "[x]", "☐", "☑", "☒"].iter().any(|mark| lower.starts_with(mark)) || lower.starts_with("type something") || lower.starts_with("chat about this")
            })
            || hints.iter().any(|h| h.key == "Tab"));
    Some(LiveDialog {
        title: title.join("\n"),
        options: info.options,
        selected: info.selected,
        fingerprint: info.fingerprint,
        picker,
        effortLevels,
        numbers: if numbers.iter().zip(1..).all(|(a, b)| *a == b) { Vec::new() } else { numbers },
        details: if details.iter().all(String::is_empty) { Vec::new() } else { details },
        keypad,
        hints,
        ..LiveDialog::blank(info.kind)
    })
}

impl LiveDialog {
    fn blank(kind: super::api::DialogKind) -> Self {
        Self {
            kind,
            title: String::new(),
            options: Vec::new(),
            selected: None,
            fingerprint: String::new(),
            picker: None,
            effortLevels: None,
            actions: Vec::new(),
            numbers: Vec::new(),
            details: Vec::new(),
            screen: Vec::new(),
            keypad: false,
            hints: Vec::new(),
        }
    }
}

fn isModelTitle(line: &str) -> bool {
    line.eq_ignore_ascii_case("Select model") || line.eq_ignore_ascii_case("Switch Model")
}

/// 面板画面：去掉首尾空行与共同缩进。
fn panelScreen(rows: &[String]) -> Vec<String> {
    let blank = |row: &&String| row.trim().is_empty() || isRule(row);
    let body: Vec<&String> = rows.iter().skip_while(blank).collect();
    let keep = body.iter().rposition(|row| !blank(row)).map_or(0, |at| at + 1);
    let indent = body[..keep].iter().filter(|r| !r.trim().is_empty()).map(|r| r.chars().take_while(|c| c.is_whitespace()).count()).min().unwrap_or(0);
    body[..keep].iter().map(|r| r.chars().skip(indent).collect()).collect()
}

/// 页脚的按键提示：`enter to view · x to stop · esc to close` → 按键与作用。方向键不列（按键区固定有）。
fn footerHints(rows: &[String]) -> Vec<DialogAction> {
    let mut hints: Vec<DialogAction> = Vec::new();
    let tail: Vec<&String> = rows.iter().rev().filter(|r| !r.trim().is_empty()).take(3).collect();
    for part in tail.iter().rev().flat_map(|row| row.split('·')) {
        let Some((key, label)) = part.trim().split_once(" to ") else { continue };
        let key = match key.trim().to_ascii_lowercase().as_str() {
            "enter" => "Enter".to_owned(),
            "esc" => "Escape".to_owned(),
            "tab" => "Tab".to_owned(),
            "shift+tab" => "Shift+Tab".to_owned(),
            "space" => "Space".to_owned(),
            single if single.chars().count() == 1 && single.chars().all(|c| c.is_ascii_graphic()) => key.trim().to_owned(),
            _ => continue,
        };
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 40 || hints.iter().any(|h| h.key == key) {
            continue;
        }
        hints.push(DialogAction { key, label: label.to_owned() });
    }
    hints
}

/// 文本前段指纹（忽略空白与常见符号），用于识别同回合内已被新块或工具取代的旧 `●` 段落。
fn textFingerprint(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '`' | '*' | '_' | '#' | '>' | '~' | '|' | '[' | ']' | '(' | ')' | '-' | '•'))
        .take(48)
        .collect()
}

/// 比较两段实时正文是否属于同一块内容，返回公共前缀字节数与较小长度。
fn commonPrefixChars(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

fn isClippedContinuation(prev: &str, next: &str) -> bool {
    let Some(rest) = next.strip_prefix('…') else {
        return false;
    };
    let anchor: String = rest.chars().take(64).collect();
    anchor.trim().chars().count() >= 16 && prev.contains(anchor.as_str())
}

fn isSameTextBlock(prev: &str, next: &str) -> bool {
    if prev == next || next.starts_with(prev) || prev.starts_with(next) {
        return true;
    }
    if isClippedContinuation(prev, next) {
        return true;
    }
    let fpPrev = textFingerprint(prev);
    let fpNext = textFingerprint(next);
    if fpPrev.is_empty() || fpNext.is_empty() {
        return false;
    }
    if fpNext.starts_with(&fpPrev) || fpPrev.starts_with(&fpNext) {
        return true;
    }
    let minChars = fpPrev.chars().count().min(fpNext.chars().count());
    minChars >= 8 && commonPrefixChars(&fpPrev, &fpNext) * 10 >= minChars * 7
}

/// 长回复 / 长列表滚出终端顶部时，用上一帧已采集的前文与本帧可见尾部按重叠行拼接，
/// 避免顶部逐行消失导致中栏来回跳动与 Markdown 整块重解析。
fn stitchScrolled(prev: &str, next: &str) -> Option<String> {
    let prevLines: Vec<&str> = prev.split('\n').collect();
    let nextLines: Vec<&str> = next.split('\n').collect();
    let firstNonEmpty = nextLines.iter().position(|l| !l.trim().is_empty())?;
    let nextSlice = &nextLines[firstNonEmpty..];
    if nextSlice.is_empty() {
        return None;
    }
    let searchStart = prevLines.len().saturating_sub(120);
    let maxWindow = nextSlice.len().min(3);
    for win in (1..=maxWindow).rev() {
        let needle = &nextSlice[..win];
        if win == 1 && needle[0].trim().chars().count() < 4 {
            continue;
        }
        for i in (searchStart..prevLines.len()).rev() {
            if win == 1 {
                let atPrevEnd = i + 1 == prevLines.len();
                let splitPrevEnd = nextSlice.len() >= 2
                    && i + 2 == prevLines.len()
                    && !prevLines[i + 1].trim().is_empty()
                    && nextSlice[1].starts_with(prevLines[i + 1]);
                if !atPrevEnd && !splitPrevEnd {
                    continue;
                }
            }
            if i + win <= prevLines.len() && &prevLines[i..i + win] == needle {
                let mut combined = Vec::with_capacity(i + nextSlice.len());
                combined.extend_from_slice(&prevLines[..i]);
                combined.extend_from_slice(nextSlice);
                let joined = combined.join("\n");
                if joined.len() < prev.len() {
                    continue;
                }
                return Some(clipTail(joined));
            }
        }
    }
    // 顶部段落被截半滚出：`nextSlice[0]` 是上一帧某一段落行的后缀，后续行与之后对齐
    if nextSlice.len() >= 2 && nextSlice[0].trim().chars().count() >= 4 {
        let tailWin = (nextSlice.len() - 1).min(2);
        let tailNeedle = &nextSlice[1..1 + tailWin];
        for i in (searchStart..prevLines.len()).rev() {
            if prevLines[i].ends_with(nextSlice[0].trim_start())
                && i + 1 + tailWin <= prevLines.len()
                && &prevLines[i + 1..i + 1 + tailWin] == tailNeedle
            {
                let mut combined = Vec::with_capacity(i + nextSlice.len());
                combined.extend_from_slice(&prevLines[..=i]);
                combined.extend_from_slice(&nextSlice[1..]);
                let joined = combined.join("\n");
                if joined.len() < prev.len() {
                    continue;
                }
                return Some(clipTail(joined));
            }
        }
    }
    None
}

fn isTextSuperseded(superseded: &VecDeque<String>, text: &str) -> bool {
    let fp = textFingerprint(text);
    if fp.chars().count() < 6 {
        return false;
    }
    superseded.iter().any(|old| {
        old == &fp
            || (old.chars().count() >= 12 && (fp.starts_with(old.as_str()) || old.starts_with(fp.as_str())))
    })
}

fn rememberSuperseded(superseded: &mut VecDeque<String>, text: &str) {
    let fp = textFingerprint(text);
    if fp.chars().count() < 6 || superseded.iter().any(|old| old == &fp) {
        return;
    }
    if superseded.len() >= supersededCap {
        superseded.pop_front();
    }
    superseded.push_back(fp);
}

#[derive(Clone, Debug)]
enum PendingTextChange {
    Drop,
    Shrink,
    Replace(String),
}

impl PendingTextChange {
    fn sameKind(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Drop, Self::Drop) | (Self::Shrink, Self::Shrink) => true,
            (Self::Replace(a), Self::Replace(b)) => isSameTextBlock(a, b),
            _ => false,
        }
    }
}

/// 跨帧实时层抗闪稳定器：
/// - 工作中遇半帧重绘（输入框一时未识别或瞬态误判对话框）保持上一帧视图，直至宽限到期或状态离开 `Working`；
/// - 长回复 / 长列表滚出终端顶部时按重叠行拼接，保持中栏文本单调增长；
/// - 实时正文无明确收尾原因而骤然消失、大幅截短或跳回同回合旧 `●` 段落时短暂保持上一帧正文，避免 Ink 重绘导致中栏来回闪烁。
#[derive(Default)]
struct LiveStabilizer {
    lastWorking: Option<LiveView>,
    unrecognizedSince: Option<Instant>,
    stableText: Option<String>,
    pending: Option<(PendingTextChange, Instant)>,
    superseded: VecDeque<String>,
    turnKey: Option<u64>,
}

impl LiveStabilizer {
    fn resetWorking(&mut self) {
        self.lastWorking = None;
        self.unrecognizedSince = None;
        self.stableText = None;
        self.pending = None;
        self.superseded.clear();
        self.turnKey = None;
    }

    fn holdPending(&mut self, change: PendingTextChange, grace: Duration, now: Instant) -> Option<Duration> {
        match &self.pending {
            Some((prev, since)) if prev.sameKind(&change) => {
                let elapsed = now.saturating_duration_since(*since);
                if elapsed >= grace {
                    self.pending = None;
                    None
                } else {
                    Some(grace - elapsed)
                }
            }
            _ => {
                self.pending = Some((change, now));
                Some(grace)
            }
        }
    }

    fn apply(
        &mut self,
        agentState: AgentState,
        adapter: Adapter,
        contents: &str,
        cols: u16,
        obs: &Observation,
        now: Instant,
    ) -> (Option<LiveView>, Option<Duration>) {
        if agentState != AgentState::Working {
            self.resetWorking();
            let mut live = match agentState {
                AgentState::AwaitingHuman => obs.dialog.clone().and_then(dialogViewFrom).map(|dialog| LiveView { dialog: Some(dialog), ..LiveView::default() }),
                _ => None,
            };
            attachScreenMeta(adapter, contents, obs, &mut live);
            return (live, None);
        }

        if !obs.recognized || obs.dialog.is_some() {
            if let Some(prev) = &self.lastWorking {
                let since = *self.unrecognizedSince.get_or_insert(now);
                let elapsed = now.saturating_duration_since(since);
                if elapsed < redrawGrace {
                    return (Some(prev.clone()), Some(redrawGrace - elapsed));
                }
            }
            self.resetWorking();
            let mut live = None;
            attachScreenMeta(adapter, contents, obs, &mut live);
            return (live, None);
        }

        self.unrecognizedSince = None;
        let extracted = extractDetailed(adapter, contents, cols);
        if extracted.turnKey.is_some() && extracted.turnKey != self.turnKey {
            self.stableText = None;
            self.pending = None;
            self.superseded.clear();
            self.turnKey = extracted.turnKey;
        }

        let mut live = extracted.view;
        let mut recheck: Option<Duration> = None;
        let hasTool = live.as_ref().and_then(|v| v.tool.as_ref()).is_some();

        if extracted.endedText || hasTool {
            if let Some(old) = self.stableText.take() {
                rememberSuperseded(&mut self.superseded, &old);
            }
            self.pending = None;
        } else if let Some(rawText) = live.as_ref().and_then(|v| v.text.clone()) {
            match self.stableText.clone() {
                None => {
                    if isTextSuperseded(&self.superseded, &rawText) {
                        if let Some(left) = self.holdPending(PendingTextChange::Replace(rawText.clone()), textDropGrace, now) {
                            if let Some(slot) = live.as_mut() {
                                slot.text = None;
                            }
                            recheck = Some(left);
                        } else {
                            self.stableText = Some(rawText);
                        }
                    } else {
                        self.stableText = Some(rawText);
                        self.pending = None;
                    }
                }
                Some(prev) => {
                    let (candidate, stitched) = if extracted.scrolledTop {
                        match stitchScrolled(&prev, &rawText) {
                            Some(s) => (s, true),
                            None => (rawText, false),
                        }
                    } else {
                        (rawText, false)
                    };
                    let clippedGrowth = isClippedContinuation(&prev, &candidate);
                    let sameBlock = stitched || clippedGrowth || isSameTextBlock(&prev, &candidate);
                    let minorShrink = prev.len().saturating_sub(candidate.len()) <= 4;
                    if sameBlock && (stitched || clippedGrowth || candidate.len() >= prev.len() || minorShrink) {
                        self.stableText = Some(candidate.clone());
                        self.pending = None;
                        if let Some(slot) = live.as_mut() {
                            slot.text = Some(candidate);
                        }
                    } else {
                        let (kind, grace) = if sameBlock {
                            (PendingTextChange::Shrink, textShrinkGrace)
                        } else {
                            let wait = if isTextSuperseded(&self.superseded, &candidate) { textDropGrace } else { textShrinkGrace };
                            (PendingTextChange::Replace(candidate.clone()), wait)
                        };
                        if let Some(left) = self.holdPending(kind, grace, now) {
                            if let Some(slot) = live.as_mut() {
                                slot.text = Some(prev);
                            }
                            recheck = Some(left);
                        } else {
                            if !sameBlock {
                                rememberSuperseded(&mut self.superseded, &prev);
                            }
                            self.stableText = Some(candidate.clone());
                            if let Some(slot) = live.as_mut() {
                                slot.text = Some(candidate);
                            }
                        }
                    }
                }
            }
        } else if let Some(prev) = self.stableText.clone() {
            if let Some(left) = self.holdPending(PendingTextChange::Drop, textDropGrace, now) {
                live.get_or_insert_with(LiveView::default).text = Some(prev);
                recheck = Some(left);
            } else {
                rememberSuperseded(&mut self.superseded, &prev);
                self.stableText = None;
            }
        }

        if live.as_ref().is_some_and(|v| *v == LiveView::default()) {
            live = None;
        }
        attachScreenMeta(adapter, contents, obs, &mut live);
        self.lastWorking = live.clone();
        (live, recheck)
    }
}

fn attachScreenMeta(adapter: Adapter, contents: &str, obs: &Observation, live: &mut Option<LiveView>) {
    if let Some(mode) = footerMode(adapter, contents) {
        live.get_or_insert_with(LiveView::default).mode = Some(mode.to_owned());
    }
    let (model, effort) = footerModelEffort(adapter, contents);
    if model.is_some() || effort.is_some() {
        let slot = live.get_or_insert_with(LiveView::default);
        slot.model = model;
        slot.effort = effort;
    }
    let background = footerBackground(adapter, contents);
    if !background.is_empty() {
        live.get_or_insert_with(LiveView::default).background = background;
    }
    let rows: Vec<&str> = contents.split('\n').collect();
    let tasks = dockTasks(adapter, &rows);
    if !tasks.is_empty() {
        live.get_or_insert_with(LiveView::default).tasks = tasks;
    }
    if obs.view.state == AgentState::Idle
        && let Some(suggestion) = obs.prompt.as_ref().and_then(|p| p.suggestion.clone())
    {
        live.get_or_insert_with(LiveView::default).suggestion = Some(suggestion);
    }
    if obs.view.state == AgentState::Working && rows.iter().rev().take(24).any(|row| row.contains("to run in background")) {
        live.get_or_insert_with(LiveView::default).canBackground = true;
    }
}

/// 等画面节流并短暂合帧：单包输出保持 60 ms 延迟，多包 Ink 重绘或 DEC 同步输出帧（`?2026h`…`l`）等待本帧收尾（至多 `settleMax`）。
async fn settleFrame(
    term: &Terminal,
    frames: &mut tokio::sync::watch::Receiver<u64>,
    agentTicks: &mut tokio::sync::watch::Receiver<u64>,
) {
    let deadline = Instant::now() + settleMax;
    tokio::time::sleep(throttle).await;
    loop {
        if Instant::now() >= deadline {
            return;
        }
        if agentTicks.has_changed().unwrap_or(false) {
            let _ = agentTicks.borrow_and_update();
            return;
        }
        if frames.has_changed().unwrap_or(false) {
            let _ = frames.borrow_and_update();
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = quietSettle.min(left);
            let _ = tokio::time::timeout(wait, frames.changed()).await;
            continue;
        }
        if term.inSyncUpdate(syncUpdateMax) {
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = quietSettle.min(left);
            match tokio::time::timeout(wait, frames.changed()).await {
                Ok(Ok(())) => continue,
                _ => return,
            }
        }
        return;
    }
}

/// 中栏订阅期间的实时层推送：画面变化后节流合帧读屏，经抗闪稳定器过滤半帧与旧块跳变，内容变了才发；空闲或不是 CC 时发 `null` 清掉。
pub(crate) async fn run(hub: &Arc<RemoteHub>, terminalId: &str) {
    let Some(term) = hub.terminals.find(terminalId) else { return };
    let mut frames = term.frameWatch();
    let mut agentTicks = term.ctx().watch();
    let mut stabilizer = LiveStabilizer::default();
    let mut last: Option<LiveView> = None;
    let mut sent = false;
    let mut first = true;
    let mut unwantedSince: Option<Instant> = None;
    let mut recheck: Option<Duration> = None;
    loop {
        if first {
            first = false;
        } else {
            let wait = recheck.take().map_or(idleCheck, |d| d.min(idleCheck));
            let mut stateChanged = false;
            let woke = tokio::time::timeout(wait, async {
                tokio::select! {
                    _ = frames.changed() => {}
                    _ = agentTicks.changed() => { stateChanged = true; }
                }
            })
            .await;
            if woke.is_ok() && !stateChanged {
                settleFrame(&term, &mut frames, &mut agentTicks).await;
            }
        }
        if hub.terminals.find(terminalId).is_none() {
            return;
        }
        if hub.streams.wantsConversation(terminalId) {
            // 宽限期内重新切回订阅：清掉去重标志，立刻补发一次当前实时画面
            if unwantedSince.take().is_some() {
                sent = false;
            }
        } else {
            if unwantedSince.get_or_insert_with(Instant::now).elapsed() >= super::transcriptTail::unwantedGrace {
                hub.convTails.forgetLive(terminalId);
                return;
            }
            // 宽限期无人订阅时跳过屏幕解析与推送，避免空耗 CPU
            continue;
        }
        // tmux 回滚模式里画面不是程序当前的输出：保持上一次的结果
        if term.inTmuxScrollback() {
            continue;
        }
        let _ = frames.borrow_and_update();
        let _ = agentTicks.borrow_and_update();
        let agent = term.agentView();
        let (screen, obs) = term.observeScreen(agent.adapter);
        // 不看 `alternateScreen`：受管 tmux 客户端本身就画在备用屏上
        let (live, nextRecheck) = stabilizer.apply(agent.state, agent.adapter, &screen.contents, screen.cols, &obs, Instant::now());
        recheck = nextRecheck;
        if sent && live == last {
            continue;
        }
        sent = true;
        last = live.clone();
        hub.convTails.rememberLive(terminalId, live.clone());
        let event = Event::TermLive { terminalId: terminalId.to_owned(), seq: seq.fetch_add(1, Ordering::Relaxed) + 1, live: live.map(Box::new) };
        hub.streams.sendConversation(terminalId, &event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn screen(name: &str) -> String {
        let all: Value = serde_json::from_str(include_str!("fixtures/ccTui/screens.json")).unwrap();
        all[name].as_array().unwrap().iter().map(|row| row.as_str().unwrap()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn streamingTextIsUnwrapped() {
        let live = extract(Adapter::ClaudeCode, &screen("streamingText"), 110).unwrap();
        let text = live.text.unwrap();
        assert!(text.starts_with("Tide pools form along rocky shorelines"));
        assert!(text.contains("Twice a day, as the tide ebbs"), "折行没有接回：{text}");
        assert!(text.contains("toughest on the planet.\n\nEach zone of the shore"), "段落没有分开：{text}");
        assert!(live.spinner.is_none() && live.tool.is_none() && live.queued.is_empty());
    }

    #[test]
    fn runningToolAndSpinner() {
        let live = extract(Adapter::ClaudeCode, &screen("toolRunning"), 110).unwrap();
        let spinner = live.spinner.unwrap();
        assert_eq!(spinner.verb, "Schlepping");
        assert_eq!(spinner.detail.as_deref(), Some("2s · ↓ 118 tokens"));
        let tool = live.tool.unwrap();
        assert_eq!(tool.title, "Printing lines 1 to 8 with one-second pauses");
        assert_eq!(tool.lines, ["$ for i in 1 2 3 4 5 6 7 8; do echo line$i; sleep 1; done"]);
        assert!(live.text.is_none(), "已结束回合的正文不算进行中");
    }

    #[test]
    fn queuedMessagesAreSeparated() {
        let live = extract(Adapter::ClaudeCode, &screen("queued"), 110).unwrap();
        assert_eq!(live.queued, ["After that, say the word banana."]);
        let tool = live.tool.unwrap();
        assert_eq!(tool.title, "Printing lines 1 to 8 with one-second pauses");
        assert_eq!(tool.lines, ["$ for i in 1 2 3 4 5 6 7 8; do echo line$i; sleep 1; done"]);
        assert_eq!(live.spinner.unwrap().verb, "Schlepping");
    }

    #[test]
    fn spinnerOnlyBeforeAnyOutput() {
        let live = extract(Adapter::ClaudeCode, &screen("spinnerThinking"), 110).unwrap();
        assert_eq!(live.spinner.unwrap(), LiveSpinner { verb: "Frolicking".into(), detail: None });
        assert!(live.text.is_none() && live.tool.is_none());
    }

    #[test]
    fn longReplyScrolledPastTurnStart() {
        let live = extract(Adapter::ClaudeCode, &screen("streamingTail"), 110).unwrap();
        let text = live.text.unwrap();
        assert!(text.starts_with("twenty-eight\ntwenty-nine"), "{text}");
        assert!(text.ends_with("sixty-two"));
    }

    #[test]
    fn idleScreenHasNothingInProgress() {
        assert!(extract(Adapter::ClaudeCode, &screen("idle"), 110).is_none());
        assert!(extract(Adapter::Codex, &screen("streamingText"), 110).is_none());
    }

    #[test]
    fn permissionMenuBecomesCard() {
        let dialog = dialogView(Adapter::ClaudeCode, &screen("permission")).unwrap();
        assert_eq!(dialog.kind, super::super::api::DialogKind::Permission);
        assert!(dialog.title.starts_with("Bash command\n"), "{}", dialog.title);
        assert!(dialog.title.ends_with("Do you want to proceed?"), "{}", dialog.title);
        assert_eq!(dialog.options.len(), 4);
        assert_eq!(dialog.options[0], "Yes");
        assert_eq!(dialog.options[3], "No");
        assert_eq!(dialog.selected, Some(0));
        assert!(!dialog.fingerprint.is_empty());
    }

    #[test]
    fn footerModes() {
        assert_eq!(footerMode(Adapter::ClaudeCode, &screen("idle")), Some("auto"));
        assert_eq!(footerMode(Adapter::ClaudeCode, &screen("queued")), Some("default"));
        assert_eq!(footerMode(Adapter::ClaudeCode, &screen("modelPicker")), None);
        assert_eq!(footerMode(Adapter::Generic, &screen("idle")), None);
        let withShell = "❯ hello\n\n● Background command \"check\" completed (exit code 0)\n\n────────────────────────────────────────\n❯ \n────────────────────────────────────────\n  ▸▸ bypass permissions on · PR #69 · 1 shell · esc to interrupt · ↓ to manage";
        assert_eq!(footerBackground(Adapter::ClaudeCode, withShell), vec!["1 shell"]);
        assert!(extract(Adapter::ClaudeCode, withShell, 110).is_none());
    }

    #[test]
    fn modelPickerIsMarked() {
        let dialog = dialogView(Adapter::ClaudeCode, &screen("modelPicker")).unwrap();
        assert_eq!(dialog.picker.as_deref(), Some("model"));
        assert_eq!(dialog.options.len(), 5, "{:?}", dialog.options);
        assert!(dialog.options[4].starts_with("Haiku 5.5"), "{:?}", dialog.options);
        assert_eq!(dialog.selected, Some(1));
        assert!(!dialog.kind.needsOwner());
        assert!(dialogView(Adapter::ClaudeCode, &screen("permission")).unwrap().picker.is_none());
    }

    #[test]
    fn pickerEffortLine() {
        let picker = screen("modelPicker");
        assert_eq!(pickerEffort(&picker).as_deref(), Some("xhigh"));
        assert_eq!(pickerEffort("  ◑ Medium effort ←/→ to adjust").as_deref(), Some("medium"));
        assert_eq!(pickerEffort(&screen("idle")), None);
        // 强度行变了（调强度、移到不支持调节的模型）不改对话框指纹
        let base = dialogView(Adapter::ClaudeCode, &picker).unwrap().fingerprint;
        let line = picker.lines().find(|l| l.contains("effort ←")).unwrap().to_owned();
        for other in ["  ◑ Medium effort ←/→ to adjust", "  Effort not supported for Haiku 5.5"] {
            let changed = picker.replace(&line, other);
            assert_eq!(dialogView(Adapter::ClaudeCode, &changed).unwrap().fingerprint, base, "{other}");
            assert_ne!(pickerEffort(&changed).as_deref(), Some("xhigh"));
        }
    }

    #[test]
    fn tipsUnderSpinnerAreSkipped() {
        let rows = screen("toolRunning");
        let lines: Vec<&str> = rows.split('\n').collect();
        let at = lines.iter().position(|l| l.starts_with("· Schlepping")).unwrap();
        let mut patched: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
        patched.insert(at + 1, "  ⎿  Tip: Use /statusline to set up a custom status line".to_owned());
        patched.insert(at + 2, "     that shows below the prompt".to_owned());
        let view = extract(Adapter::ClaudeCode, &patched.join("\n"), 110).unwrap();
        let tool = view.tool.expect("running tool");
        assert!(tool.lines.iter().all(|l| !l.contains("Tip")), "{:?}", tool.lines);
        assert!(tool.title.starts_with("Printing lines"), "{}", tool.title);
        // 没有运行中工具时，转圈行下的提示也不会被当成工具
        let idleTurn = "❯ hello\n\n✢ Thinking… (2s)\n  ⎿  Tip: Press shift+tab to switch modes\n\n".to_owned() + &lines[lines.len() - 4..].join("\n");
        let view = extract(Adapter::ClaudeCode, &idleTurn, 110).unwrap();
        assert!(view.tool.is_none() && view.text.is_none(), "{view:?}");
        assert_eq!(view.spinner.unwrap().verb, "Thinking");
    }

    #[test]
    fn askQuestionMenu() {
        let dialog = dialogView(Adapter::ClaudeCode, &screen("askQuestion")).unwrap();
        assert!(dialog.title.contains("Ask · Color") && dialog.title.contains("Which color do you prefer?"), "{}", dialog.title);
        assert_eq!(dialog.options, ["Red", "Blue", "Type something else"]);
        assert!(dialogView(Adapter::ClaudeCode, &screen("idle")).is_none());
    }

    #[test]
    fn cjkWrapJoinsWithoutSpace() {
        let first = "中".repeat(50);
        let lines = [first.as_str(), "文续行"];
        assert_eq!(unwrap(&lines, 110), format!("{first}文续行"));
        assert_eq!(stripTimer("Printing lines · 3s"), "Printing lines");
        assert_eq!(stripTimer("$ for i (3s · 3 lines)"), "$ for i");
    }

    fn ccFooter() -> &'static str {
        "────────────────────────────────────────────────────────\n❯ \n────────────────────────────────────────────────────────\n  ▸▸ bypass permissions on · esc to interrupt"
    }

    #[test]
    fn summaryBulletsAndCollapsedToolActivityDoNotLeakIntoLiveText() {
        // 复现 Claude Code 终端画面：多段 `· summary` 思考摘要 + 折叠工具活动行 + 转圈行与 Tip
        let sample = format!(
            concat!(
                "● The notes are in the project's\n",
                "  /home/dev/proj/guide.md. Reading them (read-only):\n\n",
                "  Ran 3 shell commands\n\n",
                "● I'm following the earlier build notes as the\n",
                "  template. · summary\n\n",
                "  Read 1 file, listed 1 directory\n\n",
                "● All sample fixtures are disabled right now,\n",
                "  so I'm updating the seed helper to prefer enabled\n",
                "  items without requiring them, keeping defaults\n",
                "  intact for later re-enabling. · summary\n\n",
                "  Running 1 shell command...\n\n",
                "· Beboppin'... (1m 7s · ↓ 5.1k tokens)\n",
                "  └ Tip: shift+tab to cycle between manual mode,\n",
                "    auto-accept edit mode, and plan mode\n\n",
                "{}"
            ),
            ccFooter()
        );
        let live = extract(Adapter::ClaudeCode, &sample, 58).expect("spinner only");
        assert!(live.text.is_none(), "摘要与折叠工具行不应进入实时正文：{:?}", live.text);
        assert!(live.tool.is_none(), "折叠工具行不应伪造实时工具：{:?}", live.tool);
        assert_eq!(live.spinner.unwrap().verb, "Beboppin'");

        // 即使下面还没有 `Running ...`，单独出现的 `· summary`（含折行到下一行的）也不进正文
        let summaryOnly = format!(
            "❯ check\n\n● Checking recent log entries to see why the flag changed.\n  · summary\n\n· Beboppin'… (5s)\n\n{}",
            ccFooter()
        );
        let live = extract(Adapter::ClaudeCode, &summaryOnly, 58).unwrap();
        assert!(live.text.is_none(), "仅含 · summary 的块不应进入正文：{:?}", live.text);

        // 真实正文之后出现折叠工具活动行（含窄屏折成两行的），表示上一段正文已结束，不再粘在一起
        let realThenCollapsed = format!(
            "❯ check\n\n● Next a read-only look at the config:\n\n  Read 2 files, searched for 1 pattern, ran 3 shell\n  commands\n\n· Thinking… (3s)\n\n{}",
            ccFooter()
        );
        let live = extract(Adapter::ClaudeCode, &realThenCollapsed, 58).unwrap();
        assert!(live.text.is_none(), "正文后已进入工具阶段：{:?}", live.text);

        // 真正以句子写的助手正文不会被误当成折叠工具活动行
        let realProse = format!(
            "❯ explain\n\n● I checked the logs:\n\n  Ran 3 shell commands to verify the database.\n\n{}",
            ccFooter()
        );
        let live = extract(Adapter::ClaudeCode, &realProse, 58).unwrap();
        let text = live.text.expect("real prose kept");
        assert!(text.contains("Ran 3 shell commands to verify the database."), "{text}");
    }

    #[test]
    fn listUnwrappingPreservesMarkdownStructure() {
        let lines = [
            "本次修改涉及以下文件：",
            "",
            "- crates/demoCore/src/pricing.rs：新增配置表迁",
            "  移种子逻辑，优先读取启用的分组",
            "- crates/demoServer/src/cache.rs：更新配置快照",
            "  加载与回退逻辑",
            "• apps/demo/web/src/adminView.vue",
            "  ◦ 后台配置管理页面",
            "- docs/architectureNotes.md §6.4",
        ];
        let joined = unwrap(&lines, 56);
        let expected = concat!(
            "本次修改涉及以下文件：\n\n",
            "- crates/demoCore/src/pricing.rs：新增配置表迁移种子逻辑，优先读取启用的分组\n",
            "- crates/demoServer/src/cache.rs：更新配置快照加载与回退逻辑\n",
            "- apps/demo/web/src/adminView.vue\n",
            "  - 后台配置管理页面\n",
            "- docs/architectureNotes.md §6.4"
        );
        assert_eq!(joined, expected);

        // 有序列表、长路径提前折行、代码块与表格都不被误合并
        let structured = [
            "1. crates/demoCore/src/pricing.rs（更新逻辑）",
            "2. update",
            "   crates/demoServer/src/veryLongDirectoryName/cache.rs",
            "",
            "```rust",
            "let total = input_tokens + cache_read_input_tokens + cache_creation_input_tokens;",
            "let next = compute_something_else();",
            "```",
            "",
            "| Model | Input | Output | Cache Read |",
            "| --- | --- | --- | --- |",
            "| Opus 5.5 | 15 | 75 | 1.5 |",
        ];
        let out = unwrap(&structured, 56);
        assert!(out.contains("1. crates/demoCore/src/pricing.rs（更新逻辑）\n2. update crates/demoServer/src/veryLongDirectoryName/cache.rs"), "{out}");
        assert!(out.contains("cache_creation_input_tokens;\nlet next = compute_something_else();"), "{out}");
        assert!(out.contains("| Model | Input | Output | Cache Read |\n| --- | --- | --- | --- |\n| Opus 5.5 | 15 | 75 | 1.5 |"), "{out}");
    }

    #[test]
    fn treeDiagramInsideProseDoesNotBecomeTool() {
        let tree = format!(
            "❯ show layout\n\n● Directory layout:\n\n  src/\n  ├─ pricing.rs\n  └─ cache.rs\n\n{}",
            ccFooter()
        );
        let live = extract(Adapter::ClaudeCode, &tree, 80).unwrap();
        assert!(live.tool.is_none(), "树形目录不应误判为工具：{:?}", live.tool);
        let text = live.text.expect("tree stays prose");
        assert!(text.contains("├─ pricing.rs\n└─ cache.rs"), "{text}");
    }

    #[test]
    fn stabilizerHoldsThroughRedrawGlitchesAndStitchesScrolledLists() {
        let mut stab = LiveStabilizer::default();
        let t0 = Instant::now();
        let mkList = |n: usize| -> String {
            let items: Vec<String> = (1..=n).map(|i| format!("  - item {i}: crates/mod{i}/src/lib.rs")).collect();
            format!("❯ list files\n\n● 修改清单：\n\n{}\n\n{}", items.join("\n"), ccFooter())
        };

        // 1. 首帧 8 项列表立即出现
        let s8 = mkList(8);
        let obs8 = super::super::adapter::observe(Adapter::ClaudeCode, &s8);
        let (v1, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &s8, 80, &obs8, t0);
        let text1 = v1.and_then(|v| v.text).expect("initial list");
        assert!(text1.contains("- item 1:") && text1.contains("- item 8:"), "{text1}");

        // 2. Ink 重绘中间帧（输入框暂时未画出 -> !obs.recognized）：保持原列表不闪烁
        let half = "● 修改清单：\n\n  - item 1: crates/mod1/src/lib.rs";
        let obsHalf = super::super::adapter::observe(Adapter::ClaudeCode, half);
        assert!(!obsHalf.recognized);
        let (v2, recheck) = stab.apply(AgentState::Working, Adapter::ClaudeCode, half, 80, &obsHalf, t0 + Duration::from_millis(80));
        assert_eq!(v2.and_then(|v| v.text).as_deref(), Some(text1.as_str()));
        assert!(recheck.is_some());

        // 3. Ink 重绘仅画出前 3 项（骤然截短）：在缩窄宽限内保持原 8 项
        let s3 = mkList(3);
        let obs3 = super::super::adapter::observe(Adapter::ClaudeCode, &s3);
        let (v3, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &s3, 80, &obs3, t0 + Duration::from_millis(140));
        assert_eq!(v3.and_then(|v| v.text).as_deref(), Some(text1.as_str()));

        // 4. 长列表滚出屏顶（`●` 已滚出，仅剩 item 4..=12）：自动与前文重叠拼接，顶部不丢失
        let tailItems: Vec<String> = (4..=12).map(|i| format!("  - item {i}: crates/mod{i}/src/lib.rs")).collect();
        let scrolled = format!("{}\n\n{}", tailItems.join("\n"), ccFooter());
        let obsScrolled = super::super::adapter::observe(Adapter::ClaudeCode, &scrolled);
        let (v4, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &scrolled, 80, &obsScrolled, t0 + Duration::from_millis(200));
        let text4 = v4.and_then(|v| v.text).expect("stitched list");
        assert!(text4.starts_with("修改清单：\n\n- item 1:"), "滚出屏顶的前文丢失：{text4}");
        assert!(text4.contains("- item 12:"), "新增尾部缺失：{text4}");

        // 5. 工具活动行出现立即收尾并记入 superseded；随后若重绘瞬间抹掉活动行重新暴露旧 `●`，不再闪回
        let withActivity = format!("❯ list files\n\n● 修改清单：\n\n  - item 1: crates/mod1/src/lib.rs\n\n  Running 1 shell command...\n\n{}", ccFooter());
        let obsAct = super::super::adapter::observe(Adapter::ClaudeCode, &withActivity);
        let (v5, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &withActivity, 80, &obsAct, t0 + Duration::from_millis(300));
        assert!(v5.as_ref().and_then(|v| v.text.as_ref()).is_none(), "进入工具阶段应立即清掉正文");

        let glitchOld = mkList(8);
        let obsOld = super::super::adapter::observe(Adapter::ClaudeCode, &glitchOld);
        let (v6, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &glitchOld, 80, &obsOld, t0 + Duration::from_millis(360));
        assert!(v6.as_ref().and_then(|v| v.text.as_ref()).is_none(), "同回合已结束的旧块不应在重绘瞬间闪回");

        // 6. 切到 Idle 立即清空
        let (v7, _) = stab.apply(AgentState::Idle, Adapter::ClaudeCode, &screen("idle"), 110, &super::super::adapter::observe(Adapter::ClaudeCode, &screen("idle")), t0 + Duration::from_millis(500));
        assert!(v7.as_ref().and_then(|v| v.text.as_ref()).is_none());
    }

    #[test]
    fn stabilizerCommitsGenuineNewStreamingBlockWithoutResettingTimer() {
        let mut stab = LiveStabilizer::default();
        let t0 = Instant::now();
        let blockA = format!("❯ task\n\n● First paragraph about checking cluster status.\n\n{}", ccFooter());
        let obsA = super::super::adapter::observe(Adapter::ClaudeCode, &blockA);
        let (v0, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &blockA, 80, &obsA, t0);
        assert_eq!(v0.and_then(|v| v.text).as_deref(), Some("First paragraph about checking cluster status."));

        // 全新块逐字增长：宽限计时不应被增长打断重置，到点后平稳切换
        let b1 = format!("❯ task\n\n● Second\n\n{}", ccFooter());
        let b2 = format!("❯ task\n\n● Second reply streaming now\n\n{}", ccFooter());
        let b3 = format!("❯ task\n\n● Second reply streaming now with details.\n\n{}", ccFooter());
        let (v1, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &b1, 80, &super::super::adapter::observe(Adapter::ClaudeCode, &b1), t0 + Duration::from_millis(50));
        assert_eq!(v1.and_then(|v| v.text).as_deref(), Some("First paragraph about checking cluster status."));
        let (v2, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &b2, 80, &super::super::adapter::observe(Adapter::ClaudeCode, &b2), t0 + Duration::from_millis(200));
        assert_eq!(v2.and_then(|v| v.text).as_deref(), Some("First paragraph about checking cluster status."));
        let (v3, _) = stab.apply(AgentState::Working, Adapter::ClaudeCode, &b3, 80, &super::super::adapter::observe(Adapter::ClaudeCode, &b3), t0 + Duration::from_millis(420));
        assert_eq!(v3.and_then(|v| v.text).as_deref(), Some("Second reply streaming now with details."));
    }
}
