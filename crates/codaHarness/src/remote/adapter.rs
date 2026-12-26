//! CLI 适配器的公共部分（设计 §5.3）：从当前屏文字判定 `AgentView`、对话框与输入框内容。
//! 各 CLI 的模式串集中放在 `claudeTui.rs` / `codexTui.rs` / `agyTui.rs`，这里只放与具体 CLI 无关的版面算法。
//! 不识别的屏幕一律返回 `unknown`，不猜测。

use super::agentApi::{DialogAction, DialogInfo, DialogLayout};
use super::api::{Adapter, AgentState, AgentView, DialogKind};
use super::convApi::LiveTask;
use super::{agyTui, claudeTui, codexTui};
use sha2::{Digest, Sha256};

/// 对话框选项行下方（页脚提示、主题预览等）允许的非空行数；对话框会替换输入框，有输入框的屏幕不判为对话框。
const belowOptionsMax: usize = 10;
/// 标题在选项块上方允许的最大行距：更远的文字不算该对话框的标题。
const titleSpanMax: usize = 8;
/// 找得到对话框上边线时，标题最多往上取多少行。
const panelSpanMax: usize = 80;
/// 对话框原文最大字符数。
const dialogTextMax: usize = 6000;
/// 转圈行与输入框之间允许夹着的行数（待办列表、提示行等）。
const spinnerSpan: usize = 24;
/// 输入框底分隔线下无明确页脚关键词时允许的最大非空行数。
const footerLinesPlainMax: usize = 4;
/// 已确认属于 CLI 输入栏（模式栏、子代理列表或斜杠补全等）时允许的最大非空行数。
const footerLinesExtendedMax: usize = 16;
/// 输入框内部最多跨越的行数（避免跨半屏误匹配历史分隔线）。
const promptSpanMax: usize = 30;
/// 被截断的忙碌片段至少要保留的字符数（如 `esc t…`），更短的不认。
const truncatedMin: usize = 5;
/// 转圈行里动词部分的最大字符数（自定义动词也不会太长）。
const spinnerVerbMax: usize = 40;
/// 对话框选项块内允许的相邻空行数。
const blankGapMax: usize = 1;
/// 幽灵自动补全建议的最大字符数（防止异常屏幕内容进入实时层）。
const suggestionMaxChars: usize = 500;

/// 选择箭头（光标所在选项行的行首标记）。
const selectorGlyphs: &[char] = &['❯', '›', '>', '▶', '➤'];

/// 输入框行尾可能附带的幽灵快捷键尾注（全部小写，仅在其单元格为幽灵样式时剥离）。
const inlineGhostHints: &[&str] = &[
    "tab to accept · ↵ send",
    "tab to edit · ↵ send",
    "tab · ↵ send",
    "tab to accept",
    "enter to send",
    "↵ to send",
    "⏎ to send",
    "↵ send",
    "⏎ send",
    "↩ send",
    "↵ accept",
];

/// 一个 CLI 的屏幕模式串（全部小写，除非另注）。
pub(crate) struct Patterns {
    /// 输入框首行的提示符。
    pub promptGlyph: char,
    /// 出现在输入框上方状态行或下方页脚中、表示「正在运行」的片段。
    pub busy: &'static [&'static str],
    /// 「正在运行」转圈行的行首字形：行首是其一、一个空格、再是以 `…` 收尾的动词（`✻ Cogitating… (12s · ↓ 1.2k tokens)`）；
    /// 结束后的 `✻ Worked for 12s` 没有省略号，不算。空表示该 CLI 不按转圈行判定。
    pub spinnerGlyphs: &'static [char],
    /// 输入框占位文字（整行相等才算占位）。
    pub placeholders: &'static [&'static str],
    /// 输入框占位文字的前缀（`Try "…"` 之类）。
    pub placeholderPrefixes: &'static [&'static str],
    /// 对话框种类关键词：按顺序命中第一项；匹配范围为标题、选项与页脚的小写全文。
    pub dialogKinds: &'static [(DialogKind, &'static [&'static str])],
    /// 没有选项行、只靠文字识别的等待真人画面（如浏览器登录粘贴码）。
    pub textOnly: &'static [(DialogKind, &'static str)],
    /// 粘贴折叠占位的前缀，及其是否带 `#n` 编号。
    pub pasted: &'static str,
    pub pastedNumbered: bool,
    /// 图片占位前缀（`[Image #n]`）。
    pub image: &'static str,
    /// 图片路径粘进输入框后在输入框上方显示 `N media attached` 摘要（`agy`）。
    pub mediaAttached: bool,
    /// 输入框下分隔线与页脚上分隔线之间是否可能出现子代理 / 后台任务状态槽（`agy`）。
    pub statusDock: bool,
    /// 是否可能出现带快捷键提示条的内联权限横幅（如 `agy` 的 `self needs approval for Bash` + `ctrl+k approve · alt+j manage`）。
    pub approvalBanner: bool,
}

/// 输入框内容。
#[derive(Clone, Debug, Default)]
pub(crate) struct PromptBox {
    /// 真实用户输入（纯幽灵自动补全或静态占位符时为空串）。
    pub text: String,
    pub empty: bool,
    /// CLI 在空输入框里给出的幽灵自动补全建议（仅 Claude Code，已去掉 `↵ send` 等尾注与静态占位符）。
    pub suggestion: Option<String>,
    /// 折叠粘贴占位的最大编号（无编号的 CLI 为个数）。
    pub pastedMax: u32,
    pub imageMax: u32,
    /// 多行输入框顶部已向上滚动（`─── ↑ N more ───`），说明框内行数已超出可视区高度。
    pub scrolled: bool,
}

/// 一次观察的结果。
#[derive(Clone, Debug)]
pub(crate) struct Observation {
    pub view: AgentView,
    pub dialog: Option<DialogInfo>,
    pub prompt: Option<PromptBox>,
    /// 屏幕输入框顶分隔线上展示的会话名（如 Claude Code 的 `─── clear-conversation ─`）。
    pub sessionTitle: Option<String>,
    /// 屏幕特征是否被识别（`false` 即 `unknown`）。
    pub recognized: bool,
}

impl Observation {
    fn unknown(adapter: Adapter) -> Self {
        Self { view: AgentView { adapter, state: AgentState::Unknown, dialog: None, compacting: false }, dialog: None, prompt: None, sessionTitle: None, recognized: false }
    }
}

fn patternsOf(adapter: Adapter) -> Option<&'static Patterns> {
    match adapter {
        Adapter::ClaudeCode => Some(&claudeTui::patterns),
        Adapter::Codex => Some(&codexTui::patterns),
        Adapter::Agy => Some(&agyTui::patterns),
        Adapter::Generic => None,
    }
}

/// 由当前屏纯文本判定状态（无单元格样式；单测用）。`generic` 恒为 `unknown`。
#[cfg(test)]
pub(crate) fn observe(adapter: Adapter, contents: &str) -> Observation {
    let rows: Vec<&str> = contents.split('\n').collect();
    observeRows(adapter, &rows, None)
}

/// 由 `vt100::Screen`（含单元格样式）判定状态：按物理行与单元格属性区分真实用户输入和暗淡/灰色的幽灵自动补全或占位文字。
pub(crate) fn observeScreen(adapter: Adapter, screen: &vt100::Screen) -> Observation {
    let cols = screen.size().1.get();
    let ownedRows: Vec<String> = screen.rows(0, cols).collect();
    let rows: Vec<&str> = ownedRows.iter().map(String::as_str).collect();
    observeRows(adapter, &rows, Some(screen))
}

fn observeRows(adapter: Adapter, rows: &[&str], screen: Option<&vt100::Screen>) -> Observation {
    let Some(p) = patternsOf(adapter) else { return Observation::unknown(adapter) };
    let boxed = findBox(rows, p);
    let sessionTitle = (adapter == Adapter::ClaudeCode).then(|| boxed.and_then(|span| separatorTitle(rows[span.top]))).flatten();
    if let Some(dialog) = detectDialog(rows, p, boxed) {
        let view = AgentView { adapter, state: AgentState::AwaitingHuman, dialog: Some(dialog.kind), compacting: false };
        return Observation { view, dialog: Some(dialog), prompt: None, sessionTitle, recognized: true };
    }
    let Some(boxed) = boxed else {
        if hasBusyFallback(rows, p) {
            let view = AgentView { adapter, state: AgentState::Working, dialog: None, compacting: false };
            return Observation { view, dialog: None, prompt: None, sessionTitle: None, recognized: true };
        }
        if let Some(dialog) = detectModalFooter(rows, p) {
            let view = AgentView { adapter, state: AgentState::AwaitingHuman, dialog: Some(dialog.kind), compacting: false };
            return Observation { view, dialog: Some(dialog), prompt: None, sessionTitle: None, recognized: true };
        }
        return Observation::unknown(adapter);
    };
    let busy = isBusy(rows, boxed, p);
    let state = if busy { AgentState::Working } else { AgentState::Idle };
    let compacting = busy && rows[boxed.top.saturating_sub(spinnerSpan)..boxed.top].iter().any(|row| isSpinnerLine(row, p) && row.contains("Compacting conversation"));
    Observation {
        view: AgentView { adapter, state, dialog: None, compacting },
        dialog: None,
        prompt: Some(readPrompt(adapter, rows, boxed, p, screen)),
        sessionTitle,
        recognized: true,
    }
}

/// 输入框：上分隔线 `top`、下分隔线 `bottom`；若输入框下方还夹着状态槽（如 `agy` 子代理面板），
/// `footerTop` 为状态槽下分隔线，否则等于 `bottom`。页脚始终在 `footerTop + 1..`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BoxSpan {
    pub top: usize,
    pub bottom: usize,
    pub footerTop: usize,
    /// 上分隔线为 `─── ↑ N more ───` 滚动提示（输入框首行与提示符已滚出可视区顶部）。
    pub scrolledTop: bool,
}

fn isRuleChar(c: char) -> bool {
    matches!(c, '─' | '━')
}

fn hasForbiddenSepChar(c: char) -> bool {
    matches!(c, '│' | '┃' | '┌' | '┐' | '└' | '┘' | '├' | '┤' | '┬' | '┴' | '┼' | '╭' | '╮' | '╰' | '╯' | '║' | '╔' | '╗' | '╚' | '╝')
}

/// Claude Code 多行输入框滚动时把上/下分隔线画成 `─── ↑ 2 more ─────────` 或 `─── ↓ 2 more ─────────`
/// （右侧同时带会话名时结尾可能是单个 `─`）。
fn isScrolledSeparator(line: &str, arrow: char) -> bool {
    let t = line.trim();
    if !(t.starts_with("───") || t.starts_with("━━━")) || !t.chars().last().is_some_and(isRuleChar) || t.chars().count() < 10 {
        return false;
    }
    let Some((_, afterArrow)) = t.split_once(arrow) else { return false };
    let digits: String = afterArrow.trim_start().chars().take_while(char::is_ascii_digit).collect();
    !digits.is_empty() && afterArrow.contains("more")
}

/// 带内嵌标签的输入框分隔线（如 Claude Code 在顶分隔线右端绘制当前会话名：`─────── clear-conversation ─`）。
fn isLabeledSeparator(t: &str) -> bool {
    if t.chars().count() < 10 || t.chars().any(hasForbiddenSepChar) {
        return false;
    }
    let leftCount = t.chars().take_while(|&c| isRuleChar(c)).count();
    let rightCount = t.chars().rev().take_while(|&c| isRuleChar(c)).count();
    if leftCount == 0 || rightCount == 0 || (leftCount < 3 && rightCount < 3) {
        return false;
    }
    let totalRule = t.chars().filter(|&c| isRuleChar(c)).count();
    if totalRule < 4 {
        return false;
    }
    let middle = t.trim_start_matches(isRuleChar).trim_end_matches(isRuleChar);
    !middle.is_empty()
        && middle.starts_with([' ', '\u{a0}'])
        && middle.ends_with([' ', '\u{a0}'])
        && !middle.trim().is_empty()
}

fn isSeparator(line: &str) -> bool {
    let t = line.trim();
    if t.chars().count() >= 10 && t.chars().all(isRuleChar) {
        return true;
    }
    isScrolledSeparator(t, '↑') || isScrolledSeparator(t, '↓') || isLabeledSeparator(t)
}

fn isScrollLabel(label: &str) -> bool {
    let trimmed = label.trim();
    let Some(rest) = trimmed.strip_prefix('↑').or_else(|| trimmed.strip_prefix('↓')) else {
        return false;
    };
    let digits: String = rest.trim_start().chars().take_while(char::is_ascii_digit).collect();
    !digits.is_empty() && rest.to_ascii_lowercase().contains("more")
}

/// 从 Claude Code 带标签的顶分隔线（如 `─────── clear-conversation ─` 或 `─── ↑ 2 more ──── clear-conversation ─`）
/// 提取会话标题；纯横线、滚动提示与快捷键提示返回 `None`。
pub(crate) fn separatorTitle(line: &str) -> Option<String> {
    let t = line.trim();
    if !isLabeledSeparator(t) {
        return None;
    }
    let beforeRight = t.trim_end_matches(isRuleChar);
    let rest = beforeRight.trim_end();
    // 找 `rest` 中最后一段长度 ≥ 3 的横线，取其后的标签（同时兼容左侧 `─── ↑ N more ───` + 右侧会话名）
    let mut run = 0usize;
    let mut lastRunEnd: Option<usize> = None;
    for (idx, ch) in rest.char_indices() {
        if isRuleChar(ch) {
            run += 1;
            if run >= 3 {
                lastRunEnd = Some(idx + ch.len_utf8());
            }
        } else {
            run = 0;
        }
    }
    let raw = match lastRunEnd {
        Some(end) if end < rest.len() => rest[end..].trim(),
        _ => t.trim_start_matches(isRuleChar).trim_end_matches(isRuleChar).trim(),
    };
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).take(120).collect::<String>().trim().to_owned();
    if cleaned.is_empty() || isScrollLabel(&cleaned) || cleaned.chars().all(|c| isRuleChar(c) || c.is_whitespace()) {
        return None;
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower.starts_with("ctrl+") || lower.starts_with("shift+") || lower.starts_with("esc ") || lower.starts_with("tab ") {
        return None;
    }
    Some(cleaned)
}

fn hasDialogFooter(footer: &[&str], p: &Patterns) -> bool {
    let joined = footer.iter().map(|r| r.to_lowercase()).collect::<Vec<_>>().join("\n");
    if joined.contains("enter to select")
        || joined.contains("enter to confirm")
        || joined.contains("↑/↓ to navigate")
        || joined.contains("tab to amend")
    {
        return true;
    }
    joined.contains("esc to cancel") && !p.busy.contains(&"esc to cancel")
}

/// 分隔线下方的页脚是否明显是 CLI 输入框状态栏（而非对话框导航提示）。
fn isPromptFooter(footer: &[&str], p: &Patterns) -> bool {
    if hasDialogFooter(footer, p) {
        return false;
    }
    let joined = footer.iter().map(|r| r.to_lowercase()).collect::<Vec<_>>().join("\n");
    footer.iter().any(|row| hasBusyMarker(row, p))
        || [
            "shift+tab",
            "auto mode on",
            "manual mode on",
            "accept edits on",
            "plan mode on",
            "bypass permissions on",
            "bypass permissions",
            "accept edits",
            "for shortcuts",
            "paste again to expand",
            "↓ to manage",
            "ctrl+t to",
            "ctrl+o to",
        ]
        .iter()
        .any(|m| joined.contains(m))
        || footer.iter().any(|row| row.trim_start().starts_with("● main"))
}

/// 校验底分隔线下方的页脚行数：常规页脚至多 4 行；确认属于 CLI 输入栏（含子代理列表、自定义 statusLine 或斜杠命令补全）时放宽至 16 行。
fn validFooter(rows: &[&str], top: usize, footerTop: usize, p: &Patterns) -> bool {
    let nonBlank: Vec<&str> = rows[footerTop + 1..].iter().copied().filter(|r| !r.trim().is_empty()).collect();
    if nonBlank.len() <= footerLinesPlainMax {
        return true;
    }
    if nonBlank.len() > footerLinesExtendedMax || hasDialogFooter(&nonBlank, p) {
        return false;
    }
    let head = &nonBlank[..nonBlank.len().min(4)];
    if isPromptFooter(head, p) {
        return true;
    }
    // 斜杠命令补全菜单（用户输入 `❯ /…` 时输入框下方列出候选项）
    let slashPrompt = rows
        .get(top + 1)
        .and_then(|first| stripGlyph(first, p.promptGlyph))
        .is_some_and(|rest| rest.trim_start().starts_with('/'));
    slashPrompt && nonBlank.iter().take(4).any(|r| r.trim_start().starts_with('/'))
}

/// 行首提示符后的文字；不是提示符行返回 `None`。
fn stripGlyph(line: &str, glyph: char) -> Option<&str> {
    // Claude Code 的 `!` 命令模式把提示符换成 `!`：连同 `!` 一起算作输入框内容，普通消息因此不会误当命令执行
    if glyph == '❯' && line.strip_prefix('!').is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\u{a0}'])) {
        return Some(line);
    }
    let rest = line.trim_start().strip_prefix(glyph)?;
    match rest.chars().next() {
        None => Some(""),
        // 提示符后可能是普通空格或不换行空格
        Some(c) if c.is_whitespace() => Some(&rest[c.len_utf8()..]),
        Some(_) => None,
    }
}

fn validPrompt(rows: &[&str], top: usize, bottom: usize, p: &Patterns, forDock: bool) -> bool {
    let Some(inner) = rows.get(top + 1..bottom) else { return false };
    let Some(first) = inner.first() else { return false };
    let scrolledTop = isScrolledSeparator(rows[top], '↑');
    if !scrolledTop && stripGlyph(first, p.promptGlyph).is_none() {
        return false;
    }
    // 框内是编号菜单（对话框被分隔线夹住）时不是输入框；
    // 仅当首行本身是编号选项（`❯ 1. …`）且页脚不是输入框模式栏时才判为菜单，
    // 避免把用户在输入框里手写的多行编号清单（如 `请改：\n1. …\n2. …` 或 `1. …\n2. …`）误判成对话框。
    let numbered = inner.iter().filter(|r| parseNumbered(r).is_some()).count();
    if numbered >= 2 && !scrolledTop {
        let footer = rows.get(bottom + 1..).unwrap_or(&[]);
        if parseNumbered(first).is_some() && !isPromptFooter(footer, p) {
            return false;
        }
    }
    if forDock {
        // 排除历史上已完成的对话回合（首行也是 `> `，但随后带有思考 / 探索 / 派发记录行）
        let looksLikeHistory = inner[1..].iter().any(|r| {
            let t = r.trim_start();
            t.starts_with("○ Thought for ")
                || t.starts_with("O Thought for ")
                || t.starts_with("Thought for ")
                || t.starts_with("● Explored ")
                || t.starts_with("● Spawned ")
        });
        if looksLikeHistory {
            return false;
        }
    }
    true
}

fn findBox(rows: &[&str], p: &Patterns) -> Option<BoxSpan> {
    let seps: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| isSeparator(r)).map(|(i, _)| i).collect();
    if seps.len() < 2 {
        return None;
    }
    let n = seps.len();
    let minBi = n.saturating_sub(3).max(1);
    for bi in (minBi..n).rev() {
        let bottom = seps[bi];
        // 若不是最后一条分隔线，只有其下方明确是输入框状态栏（如自定义 statusLine 带装饰横线）才视作候选底边
        if bi + 1 < n {
            let below: Vec<&str> = rows[bottom + 1..].iter().copied().filter(|r| !r.trim().is_empty()).collect();
            let head = &below[..below.len().min(4)];
            if !isPromptFooter(head, p) {
                continue;
            }
        }
        // 1. 常规输入框：从离 `bottom` 最近的分隔线向上找有效上边（兼容输入框内粘贴的 `────` 横线）
        for ti in (0..bi).rev() {
            let top = seps[ti];
            if bottom.saturating_sub(top) > promptSpanMax {
                break;
            }
            if ti + 1 < bi && isPromptFooter(&rows[seps[ti + 1] + 1..bottom], p) {
                break;
            }
            if validPrompt(rows, top, bottom, p, ti + 1 < bi) && validFooter(rows, top, bottom, p) {
                return Some(BoxSpan { top, bottom, footerTop: bottom, scrolledTop: isScrolledSeparator(rows[top], '↑') });
            }
        }
        // 2. `agy` 有运行中子代理 / 后台任务时，输入框与页脚之间夹着状态槽（第三条分隔线）
        if p.statusDock && bi >= 2 {
            let footerTop = bottom;
            let boxBottom = seps[bi - 1];
            if isStatusDock(&rows[boxBottom + 1..footerTop], p) {
                for ti in (0..bi - 1).rev() {
                    let top = seps[ti];
                    if boxBottom.saturating_sub(top) > promptSpanMax {
                        break;
                    }
                    if validPrompt(rows, top, boxBottom, p, true) && validFooter(rows, top, footerTop, p) {
                        return Some(BoxSpan { top, bottom: boxBottom, footerTop, scrolledTop: isScrolledSeparator(rows[top], '↑') });
                    }
                }
            }
        }
    }
    None
}

/// 输入框定位（`top`、`bottom` 与状态槽下沿 `footerTop`），供实时层取动态区、状态槽与页脚。
pub(crate) fn promptBox(adapter: Adapter, rows: &[&str]) -> Option<BoxSpan> {
    findBox(rows, patternsOf(adapter)?)
}

/// 正在运行：输入框紧上方或页脚有忙碌片段，或输入框上方（可隔着待办列表等）有转圈行。
/// 页脚只靠片段不够：窄终端（侧边栏）里 `⏵⏵ bypass permissions on · esc to interrupt` 会被截成 `… · esc to inter…`。
fn isBusy(rows: &[&str], span: BoxSpan, p: &Patterns) -> bool {
    let above = &rows[span.top.saturating_sub(4)..span.top];
    let below = &rows[span.footerTop + 1..];
    above.iter().chain(below.iter()).any(|row| hasBusyMarker(row, p)) || rows[span.top.saturating_sub(spinnerSpan)..span.top].iter().any(|row| isSpinnerLine(row, p))
}

fn isDockBraille(c: char) -> bool {
    ('\u{2800}'..='\u{28FF}').contains(&c)
}

/// 匹配时长片段（`18s`、`450ms`、`1m 23s`、`2h 5m`、`3.2s`）。
fn isElapsedToken(token: &str) -> bool {
    let t = token.trim();
    if t.is_empty() || t.len() > 16 || !t.is_ascii() {
        return false;
    }
    let mut parts = t.split_whitespace().peekable();
    if parts.peek().is_none() {
        return false;
    }
    parts.all(|part| {
        let rest = part
            .strip_suffix("ms")
            .or_else(|| part.strip_suffix(['s', 'm', 'h']));
        let Some(num) = rest else { return false };
        !num.is_empty()
            && num.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && num.bytes().any(|b| b.is_ascii_digit())
            && num.bytes().filter(|b| *b == b'.').count() <= 1
    })
}

/// 拆分 `Reading file · 18s` → `(Some("Reading file"), Some("18s"))`。
fn splitActivityElapsed(tail: &str) -> (Option<String>, Option<String>) {
    let trimmed = tail.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    if isElapsedToken(trimmed) {
        return (None, Some(trimmed.to_owned()));
    }
    if let Some((head, last)) = trimmed.rsplit_once(" · ")
        && isElapsedToken(last)
    {
        let act = head.trim();
        return ((!act.is_empty()).then(|| act.to_owned()), Some(last.trim().to_owned()));
    }
    (Some(trimmed.to_owned()), None)
}

fn refineDockStatus(base: &'static str, activity: Option<&str>) -> &'static str {
    if base != "running" {
        return base;
    }
    let Some(act) = activity else { return base };
    let lower = act.trim().to_ascii_lowercase();
    if lower.starts_with("waiting")
        || lower.starts_with("idle")
        || lower.starts_with("paused")
        || lower.starts_with("needs approval")
        || lower.starts_with("need approval")
        || lower.starts_with("approval")
    {
        "waiting"
    } else if lower.starts_with("completed") || lower.starts_with("done") || lower.starts_with("finished") {
        "completed"
    } else if lower.starts_with("failed") || lower.starts_with("error") {
        "failed"
    } else if lower.starts_with("stopped") || lower.starts_with("killed") || lower.starts_with("canceled") || lower.starts_with("cancelled") {
        "stopped"
    } else {
        base
    }
}

/// 在 `(` 之后寻找配对的 `)`（支持角色名里自带括号）；窄终端被截断时退回按两个以上空格切分。
fn splitParenSubject(afterOpen: &str) -> (&str, &str) {
    let mut depth = 1usize;
    for (idx, ch) in afterOpen.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return (&afterOpen[..idx], afterOpen[idx + 1..].trim());
                }
            }
            _ => {}
        }
    }
    match afterOpen.find("  ") {
        Some(at) => (&afterOpen[..at], afterOpen[at..].trim()),
        None => (afterOpen, ""),
    }
}

/// 解析状态槽里的一条任务 / 子代理行，如：
/// `● Agent(research: Frontend Modules Researcher)  Reading file · 18s`
pub(crate) fn parseDockTask(row: &str) -> Option<LiveTask> {
    let trimmed = row.trim();
    let mut chars = trimmed.chars();
    let glyph = chars.next()?;
    let baseStatus = match glyph {
        '●' => "running",
        c if isDockBraille(c) => "running",
        '○' | '◯' | '◌' => "waiting",
        '✓' | '✔' => "completed",
        '✗' | '✕' | '✖' => "failed",
        '■' | '▪' | '◼' => "stopped",
        _ => return None,
    };
    if !chars.next()?.is_whitespace() {
        return None;
    }
    let rest = chars.as_str().trim();
    if rest.is_empty() {
        return None;
    }
    // 1. 结构化前缀：`Agent(...)` / `Subagent(...)` 或后台任务前缀 `Task(...)` / `Shell(...)` / `Command(...)` / `Timer(...)` 等
    if let Some(open) = rest.find('(') {
        let prefix = rest[..open].trim();
        let lowerPrefix = prefix.to_ascii_lowercase();
        let afterOpen = &rest[open + 1..];
        if matches!(lowerPrefix.as_str(), "agent" | "subagent") {
            let (inside, tail) = splitParenSubject(afterOpen);
            let inside = inside.trim();
            if inside.is_empty() {
                return None;
            }
            let (subagentType, title) = match inside.split_once(':') {
                Some((ty, role))
                    if !ty.trim().is_empty()
                        && !role.trim().is_empty()
                        && ty.trim().len() <= 32
                        && !ty.trim().contains(char::is_whitespace) =>
                {
                    (Some(ty.trim().to_owned()), role.trim().to_owned())
                }
                _ => (None, inside.to_owned()),
            };
            let (activity, elapsed) = splitActivityElapsed(tail);
            let status = refineDockStatus(baseStatus, activity.as_deref()).to_owned();
            return Some(LiveTask { kind: "subagent".to_owned(), status, title, subagentType, activity, elapsed });
        }
        if matches!(lowerPrefix.as_str(), "task" | "command" | "shell" | "bash" | "timer" | "cron" | "background" | "daemon" | "workflow") {
            let (inside, tail) = splitParenSubject(afterOpen);
            let title = inside.trim();
            if title.is_empty() {
                return None;
            }
            let (activity, elapsed) = splitActivityElapsed(tail);
            let status = refineDockStatus(baseStatus, activity.as_deref()).to_owned();
            return Some(LiveTask { kind: "background".to_owned(), status, title: title.to_owned(), subagentType: None, activity, elapsed });
        }
    }
    // 2. 无括号形态的后台任务行：必须带尾部 ` · <时长>`，且不是主屏对话步骤行
    let (head, last) = rest.rsplit_once(" · ")?;
    if !isElapsedToken(last) {
        return None;
    }
    let headLower = head.trim_start().to_ascii_lowercase();
    if ["explored ", "spawned ", "thought ", "read ", "edited ", "wrote ", "ran ", "searched ", "listed "]
        .iter()
        .any(|verb| headLower.starts_with(verb))
    {
        return None;
    }
    let (title, activity) = match head.rfind("  ") {
        Some(at) => (head[..at].trim(), Some(head[at..].trim()).filter(|s| !s.is_empty()).map(str::to_owned)),
        None => (head.trim(), None),
    };
    if title.is_empty() {
        return None;
    }
    let status = refineDockStatus(baseStatus, activity.as_deref()).to_owned();
    Some(LiveTask {
        kind: "background".to_owned(),
        status,
        title: title.to_owned(),
        subagentType: None,
        activity,
        elapsed: Some(last.trim().to_owned()),
    })
}

fn isDockAuxLine(line: &str) -> bool {
    if line.starts_with("  ") {
        return true;
    }
    let trimmed = line.trim();
    let lower = trimmed.to_ascii_lowercase();
    trimmed.starts_with('…')
        || trimmed.starts_with("...")
        || trimmed.starts_with('+')
        || trimmed.starts_with(['↑', '↓'])
        || lower.starts_with("and ")
        || lower.starts_with("ctrl+")
        || lower.contains(" more")
        || lower.contains("to expand")
        || lower.contains("to manage")
        || lower.contains("subagent")
}

/// 输入框下分隔线与页脚上分隔线之间是否是 `agy` 的子代理 / 后台任务状态槽（防止把旧回合或对话框误当状态槽）。
fn isStatusDock(dock: &[&str], p: &Patterns) -> bool {
    let nonBlank: Vec<&str> = dock.iter().copied().filter(|r| !r.trim().is_empty()).collect();
    if nonBlank.is_empty() || nonBlank.len() > 24 {
        return false;
    }
    if nonBlank.iter().any(|r| stripGlyph(r, p.promptGlyph).is_some() || parseNumbered(r).is_some() || parseSelected(r).is_some()) {
        return false;
    }
    let mut parsed = 0usize;
    for line in &nonBlank {
        if parseDockTask(line).is_some() {
            parsed += 1;
        } else if !isDockAuxLine(line) {
            return false;
        }
    }
    parsed >= 1
}

/// 从 `agy` 状态槽提取实时任务 / 子代理列表（窄屏折行到下一行缩进的动作与耗时一并接回上一项）。
pub(crate) fn dockTasks(adapter: Adapter, rows: &[&str]) -> Vec<LiveTask> {
    let Some(span) = promptBox(adapter, rows) else { return Vec::new() };
    if span.footerTop <= span.bottom {
        return Vec::new();
    }
    let mut out: Vec<LiveTask> = Vec::new();
    for &row in &rows[span.bottom + 1..span.footerTop] {
        if row.trim().is_empty() {
            continue;
        }
        if let Some(task) = parseDockTask(row) {
            out.push(task);
        } else if row.starts_with("  ")
            && let Some(prev) = out.last_mut()
            && prev.activity.is_none()
            && prev.elapsed.is_none()
        {
            let (activity, elapsed) = splitActivityElapsed(row.trim());
            if activity.is_some() || elapsed.is_some() {
                if prev.status == "running" {
                    prev.status = refineDockStatus("running", activity.as_deref()).to_owned();
                }
                prev.activity = activity;
                prev.elapsed = elapsed;
            }
        }
    }
    out
}

/// 行内含忙碌片段；或行尾以 `…` 截断、截断处正好是某个片段的开头（前面是行首、空白或 `·`）。
fn hasBusyMarker(row: &str, p: &Patterns) -> bool {
    let lower = row.to_lowercase();
    if p.busy.iter().any(|m| lower.contains(m)) {
        return true;
    }
    let Some(cut) = lower.trim_end().strip_suffix('…') else { return false };
    p.busy.iter().any(|marker| {
        let ends: Vec<usize> = marker.char_indices().map(|(i, _)| i).skip(truncatedMin).collect();
        ends.into_iter().any(|end| {
            let head = &marker[..end];
            cut.strip_suffix(head).is_some_and(|before| before.is_empty() || before.ends_with(|c: char| c.is_whitespace() || c == '·'))
        })
    })
}

/// 新版 Claude Code（2.1.358 起见到）把转圈字形也画成正文用的 `●`：只认「动词… (时长 …」或单独一个词加 `…`，
/// 不与正文、`● Running 1 shell command…` 混淆。`rest` 是字形与空格之后的内容。
pub(super) fn isBulletSpinner(rest: &str) -> bool {
    let Some((verb, tail)) = rest.trim().split_once('…') else { return false };
    let (verb, tail) = (verb.trim(), tail.trim());
    if !verb.chars().next().is_some_and(char::is_alphabetic) {
        return false;
    }
    let Some(detail) = tail.strip_prefix('(') else {
        return tail.is_empty() && verb.chars().all(|c| c.is_ascii_alphabetic() || matches!(c, '\'' | '-'));
    };
    let digits = detail.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && detail[digits..].starts_with(['s', 'm', 'h'])
}

/// 转圈行：行首（不缩进）是转圈字形与一个空格，随后是以 `…` 或 `...` 收尾、不含括号与 `·` 的动词。
/// 不缩进可排除回复正文里的列表（正文续行缩进两格，首行用 `●` 起头，不在字形表里）。
fn isSpinnerLine(row: &str, p: &Patterns) -> bool {
    let mut chars = row.chars();
    let Some(glyph) = chars.next() else { return false };
    let bullet = matches!(glyph, '●' | '⏺') && !p.spinnerGlyphs.is_empty();
    if !(bullet || p.spinnerGlyphs.contains(&glyph)) || chars.next() != Some(' ') {
        return false;
    }
    let rest = chars.as_str();
    if bullet && !isBulletSpinner(rest) {
        return false;
    }
    let Some((verb, _)) = rest.split_once('…').or_else(|| rest.split_once("...")) else { return false };
    let verb = verb.trim();
    verb.chars().next().is_some_and(char::is_alphabetic) && verb.chars().count() <= spinnerVerbMax && !verb.contains(['(', ')', '·'])
}

/// 屏幕无可见输入框（极矮终端或全屏详细输出态）但底部明确存在忙碌标记或转圈行时，仍判为运行中。
fn hasBusyFallback(rows: &[&str], p: &Patterns) -> bool {
    let tail: Vec<&str> = rows.iter().copied().filter(|r| !r.trim().is_empty()).rev().take(6).collect();
    tail.iter().any(|row| hasBusyMarker(row, p) || isSpinnerLine(row, p))
}

fn isPlaceholder(lower: &str, p: &Patterns) -> bool {
    if p.placeholders.contains(&lower) {
        return true;
    }
    if p.placeholderPrefixes.iter().any(|pre| lower.starts_with(pre) && (lower.ends_with('"') || lower.ends_with('…') || lower.ends_with("..."))) {
        return true;
    }
    // 窄终端里 TUI 会把占位文字末尾截成 `...` 或 `…`（如 agy 的 `accept-edits mode: file edits auto-app...`）
    if let Some(head) = lower.strip_suffix("...").or_else(|| lower.strip_suffix('…'))
        && head.chars().count() >= 10
        && p.placeholders.iter().any(|ph| ph.starts_with(head))
    {
        return true;
    }
    false
}

/// 静态占位文案（如 `Try "…"`、`Press up to edit queued messages`）：虽是幽灵样式但不当作可按 Tab 填入的自动补全建议。
fn isStaticPlaceholder(ghost: &str, p: &Patterns) -> bool {
    let lower = ghost.trim().to_lowercase();
    if isPlaceholder(&lower, p) || p.placeholderPrefixes.iter().any(|pre| lower.starts_with(pre)) {
        return true;
    }
    matches!(
        lower.as_str(),
        "type a message"
            | "type a message..."
            | "type a message…"
            | "type your message"
            | "type your message..."
            | "type your message…"
            | "type / for commands"
            | "ask claude"
            | "ask claude..."
            | "ask claude…"
            | "what should claude do instead?"
    ) || lower.starts_with("? for ")
        || lower.starts_with("press up to edit")
}

/// 单元格前景色是否为暗淡中性灰（覆盖深/浅色真彩主题、256 色量化与 ANSI 亮黑 `\x1b[90m`）。
fn isMutedColor(color: vt100::Color) -> bool {
    match color {
        vt100::Color::Default => false,
        vt100::Color::Idx(8) => true,
        vt100::Color::Idx(59 | 102 | 145) => true,
        vt100::Color::Idx(237..=249) => true,
        vt100::Color::Idx(_) => false,
        vt100::Color::Rgb(r, g, b) => {
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let avg = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
            max - min <= 24 && (55..=182).contains(&avg)
        }
    }
}

/// 单元格是否为幽灵 / 占位暗淡样式：SGR dim（`\x1b[2m`）或非加粗的中性灰前景。
fn isGhostCell(cell: &vt100::Cell, lineBg: vt100::Color) -> bool {
    if cell.bold() {
        return false;
    }
    if cell.dim() {
        return true;
    }
    (cell.bgcolor() == lineBg || cell.inverse()) && isMutedColor(cell.fgcolor())
}

/// 单元格是否为 TUI 在输入框首字上绘制的软件光标（反显或不同于行底色的背景块）。
fn isCursorCell(cell: &vt100::Cell, lineBg: vt100::Color) -> bool {
    cell.inverse() || cell.bgcolor() != lineBg
}

fn isWideChar(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x3FFFD
    )
}

/// 把窄终端里软折行的幽灵建议重新接成单行（两端都是宽字符时不插空格）。
fn joinWrappedLines(lines: &[String]) -> String {
    let mut out = String::new();
    for line in lines {
        let normalized = line.replace('\u{a0}', " ");
        let trimmed = normalized.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            let tight = out.chars().last().is_some_and(isWideChar) && trimmed.chars().next().is_some_and(isWideChar);
            if !tight {
                out.push(' ');
            }
        }
        out.push_str(trimmed);
    }
    out
}

#[derive(Clone)]
struct StyledCell<'a> {
    col: u16,
    width: u16,
    text: &'a str,
    ghost: bool,
    cursor: bool,
    blank: bool,
}

fn trimTrailingBlankCells(cells: &mut Vec<StyledCell<'_>>) {
    while cells.last().is_some_and(|c| c.blank) {
        cells.pop();
    }
}

/// 行背景基准色：从行尾向左取第一个非反显空白格的背景色，避免受首字光标或高亮块影响。
fn rowBackground(screen: &vt100::Screen, row: u16, cols: u16) -> vt100::Color {
    for col in (0..cols).rev() {
        if let Some(cell) = screen.cell(row, col)
            && !cell.inverse()
            && (!cell.has_contents() || cell.contents().chars().all(char::is_whitespace))
        {
            return cell.bgcolor();
        }
    }
    vt100::Color::Default
}

/// 输入框首行提示符与紧跟空白之后的起始列。
fn promptStartCol(screen: &vt100::Screen, row: u16, cols: u16, glyph: char) -> Option<u16> {
    let mut col = 0u16;
    while col < cols {
        let cell = screen.cell(row, col)?;
        if cell.is_wide_continuation() {
            col += 1;
            continue;
        }
        if !cell.has_contents() || cell.contents().chars().all(char::is_whitespace) {
            col += if cell.is_wide() { 2 } else { 1 };
            continue;
        }
        let mut chars = cell.contents().chars();
        if chars.next() != Some(glyph) || chars.next().is_some() {
            return None;
        }
        col += if cell.is_wide() { 2 } else { 1 };
        if let Some(next) = screen.cell(row, col)
            && (!next.has_contents() || next.contents().chars().all(char::is_whitespace))
        {
            col += if next.is_wide() { 2 } else { 1 };
        }
        return Some(col);
    }
    None
}

/// 输入框续行正文起始列（与 `row.strip_prefix("  ").unwrap_or(row.trim_start())` 一致）。
fn contStartCol(screen: &vt100::Screen, row: u16, cols: u16) -> u16 {
    let isSpace = |col: u16| screen.cell(row, col).is_some_and(|c| !c.has_contents() || c.contents() == " ");
    if cols >= 2 && isSpace(0) && isSpace(1) {
        return 2;
    }
    let mut col = 0u16;
    while col < cols {
        let Some(cell) = screen.cell(row, col) else { break };
        if !cell.has_contents() || cell.contents().chars().all(char::is_whitespace) {
            col += if cell.is_wide() { 2 } else { 1 };
        } else {
            break;
        }
    }
    col
}

/// 从单元格序列末尾剥离由 CLI 附带的幽灵快捷键尾注（如右侧对齐的 `↵ send`、`Tab to accept`）。
/// 只有当该尾注与前文以空白隔开（或在行首）且尾注内每个非空单元格都是幽灵样式时才剥离，不误伤用户正常输入。
fn stripTrailingGhostHint(cells: &mut Vec<StyledCell<'_>>) {
    for _ in 0..2 {
        trimTrailingBlankCells(cells);
        if cells.is_empty() {
            return;
        }
        let mut lower = String::new();
        let mut starts = Vec::with_capacity(cells.len());
        for cell in cells.iter() {
            starts.push(lower.len());
            if cell.blank {
                lower.push(' ');
            } else {
                for ch in cell.text.chars() {
                    if ch == '\u{a0}' {
                        lower.push(' ');
                    } else {
                        for lc in ch.to_lowercase() {
                            lower.push(lc);
                        }
                    }
                }
            }
        }
        let matchedStart = inlineGhostHints
            .iter()
            .find_map(|hint| {
                let cut = lower.len().checked_sub(hint.len())?;
                (lower.is_char_boundary(cut) && &lower[cut..] == *hint).then_some(cut)
            })
            .and_then(|byteStart| {
                let cellIdx = starts.iter().position(|&pos| pos == byteStart)?;
                let sepOk = cellIdx == 0 || cells[cellIdx - 1].blank;
                sepOk.then_some(cellIdx)
            })
            .or_else(|| {
                let last = cells.len() - 1;
                let isReturnGlyph = matches!(cells[last].text, "↵" | "⏎" | "↩");
                let farRight = last >= 2 && cells[last - 1].blank && cells[last - 2].blank;
                (isReturnGlyph && farRight).then_some(last)
            });
        let Some(cellIdx) = matchedStart else { return };
        if !cells[cellIdx..].iter().filter(|c| !c.blank).all(|c| c.ghost) {
            return;
        }
        cells.truncate(cellIdx);
        trimTrailingBlankCells(cells);
    }
}

/// 按单元格样式读取输入框：区分真实用户输入与暗淡/灰色的幽灵自动补全或占位文字。
fn readPromptStyled(
    adapter: Adapter,
    screen: &vt100::Screen,
    span: BoxSpan,
    p: &Patterns,
    pastedMax: u32,
    imageMax: u32,
    hasAttachment: bool,
) -> Option<PromptBox> {
    let cols = screen.size().1.get();
    let mut startCol0 = 0u16;
    let mut rowCells: Vec<Vec<StyledCell<'_>>> = Vec::new();
    for (i, r) in (span.top + 1..span.bottom).enumerate() {
        let rowIdx = u16::try_from(r).ok()?;
        let lineBg = rowBackground(screen, rowIdx, cols);
        let startCol = if i == 0 && !span.scrolledTop {
            let col = promptStartCol(screen, rowIdx, cols, p.promptGlyph)?;
            startCol0 = col;
            col
        } else {
            contStartCol(screen, rowIdx, cols)
        };
        let mut cells = Vec::new();
        for col in startCol..cols {
            let Some(cell) = screen.cell(rowIdx, col) else { continue };
            if cell.is_wide_continuation() {
                continue;
            }
            let raw = if cell.has_contents() { cell.contents() } else { " " };
            let blank = !cell.has_contents() || raw.chars().all(char::is_whitespace);
            let width = if cell.is_wide() { 2 } else { 1 };
            let ghost = !blank && isGhostCell(cell, lineBg);
            let cursor = !blank && !ghost && isCursorCell(cell, lineBg);
            cells.push(StyledCell { col, width, text: raw, ghost, cursor, blank });
        }
        stripTrailingGhostHint(&mut cells);
        rowCells.push(cells);
    }
    while rowCells.last().is_some_and(Vec::is_empty) {
        rowCells.pop();
    }

    let firstNonBlank = rowCells
        .iter()
        .enumerate()
        .find_map(|(ri, cells)| cells.iter().enumerate().find(|(_, c)| !c.blank).map(|(ci, c)| (ri, ci, c)));
    let Some((firstRow, firstIdx, firstCell)) = firstNonBlank else {
        return Some(PromptBox { text: String::new(), empty: !hasAttachment && !span.scrolledTop, suggestion: None, pastedMax, imageMax, scrolled: span.scrolledTop });
    };

    // Ink / CC 会在空输入框的幽灵建议首字上画反显/色块软件光标，其余字符为暗淡/灰色；
    // 只有当后续紧邻且至少有一个非空单元格、且所有其余非空单元格均为幽灵样式时，才把首字光标视作幽灵建议的一部分。
    let leadingCursor = !span.scrolledTop && firstRow == 0 && firstCell.col == startCol0 && firstCell.cursor;
    let mut otherNonBlank = 0usize;
    let mut otherAllGhost = true;
    for (ri, cells) in rowCells.iter().enumerate() {
        for (ci, cell) in cells.iter().enumerate() {
            if cell.blank || (ri == firstRow && ci == firstIdx) {
                continue;
            }
            otherNonBlank += 1;
            if !cell.ghost {
                otherAllGhost = false;
                break;
            }
        }
        if !otherAllGhost {
            break;
        }
    }
    let cursorFollowsTightly = !leadingCursor
        || rowCells[0][firstIdx + 1..]
            .iter()
            .find(|c| !c.blank)
            .is_none_or(|next| next.col <= firstCell.col.saturating_add(firstCell.width).saturating_add(1));
    let allGhost = !hasAttachment
        && !span.scrolledTop
        && ((firstCell.ghost && otherAllGhost) || (leadingCursor && otherNonBlank > 0 && otherAllGhost && cursorFollowsTightly));

    if allGhost {
        let lines: Vec<String> = rowCells
            .iter()
            .map(|cells| cells.iter().map(|c| c.text).collect::<String>().trim_end().to_owned())
            .collect();
        let ghostText = joinWrappedLines(&lines);
        let suggestion = (adapter == Adapter::ClaudeCode
            && !ghostText.is_empty()
            && ghostText.chars().count() <= suggestionMaxChars
            && !isStaticPlaceholder(&ghostText, p))
            .then_some(ghostText);
        return Some(PromptBox { text: String::new(), empty: true, suggestion, pastedMax, imageMax, scrolled: false });
    }

    // 存在真实用户输入时，剥离行尾可能紧随的幽灵内联补全，避免污染回显比对与草稿文本
    if !hasAttachment {
        while let Some(cells) = rowCells.last_mut() {
            while cells.last().is_some_and(|c| c.blank || c.ghost) {
                cells.pop();
            }
            if cells.is_empty() {
                rowCells.pop();
            } else {
                break;
            }
        }
    }
    let lines: Vec<String> = rowCells
        .iter()
        .map(|cells| cells.iter().map(|c| c.text).collect::<String>().trim_end().to_owned())
        .collect();
    let text = lines.join("\n");
    let lower = text.trim().to_lowercase();
    let empty = !hasAttachment && !span.scrolledTop && (text.trim().is_empty() || isPlaceholder(&lower, p));
    Some(PromptBox { text: if empty { String::new() } else { text }, empty, suggestion: None, pastedMax, imageMax, scrolled: span.scrolledTop })
}

/// 输入框上方的媒体附件数量（如 agy 的 `▸ 📎 1 media attached (...)`）。
fn countMediaAttached(rows: &[&str], top: usize) -> u32 {
    let mut best = 0u32;
    for row in &rows[top.saturating_sub(3)..top] {
        let lower = row.to_lowercase();
        let Some((before, _)) = lower.split_once(" media attached") else { continue };
        let Some(num) = before.split_whitespace().last().and_then(|s| s.parse::<u32>().ok()) else { continue };
        best = best.max(num);
    }
    best
}

fn readPrompt(adapter: Adapter, rows: &[&str], span: BoxSpan, p: &Patterns, screen: Option<&vt100::Screen>) -> PromptBox {
    let mut lines: Vec<String> = Vec::new();
    for (i, row) in rows[span.top + 1..span.bottom].iter().enumerate() {
        let body = if i == 0 && !span.scrolledTop { stripGlyph(row, p.promptGlyph).unwrap_or("") } else { row.strip_prefix("  ").unwrap_or(row.trim_start()) };
        lines.push(body.trim_end().to_owned());
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let text = lines.join("\n");
    let folded = text.to_lowercase();
    let pastedMax = countPlaceholders(&folded, p.pasted, p.pastedNumbered);
    let mut imageMax = countPlaceholders(&folded, p.image, true);
    if p.mediaAttached {
        imageMax = imageMax.max(countMediaAttached(rows, span.top));
    }
    let hasAttachment = pastedMax > 0 || imageMax > 0;
    if let Some(screen) = screen
        && let Some(styled) = readPromptStyled(adapter, screen, span, p, pastedMax, imageMax, hasAttachment)
    {
        return styled;
    }
    let lower = text.trim().to_lowercase();
    let empty = !hasAttachment && !span.scrolledTop && (text.trim().is_empty() || isPlaceholder(&lower, p));
    PromptBox { text: if empty { String::new() } else { text }, empty, suggestion: None, pastedMax, imageMax, scrolled: span.scrolledTop }
}

/// 折叠占位：带编号时取最大编号，否则取个数。
fn countPlaceholders(text: &str, prefix: &str, numbered: bool) -> u32 {
    let mut best = 0u32;
    let mut count = 0u32;
    for (at, _) in text.match_indices(prefix) {
        count += 1;
        let digits: String = text[at + prefix.len()..].chars().take_while(char::is_ascii_digit).collect();
        best = best.max(digits.parse().unwrap_or(0));
    }
    if numbered { best } else { count }
}

// ---- 对话框 ----

#[derive(Debug)]
struct OptionLine {
    /// 标签起始列（箭头与 `✔` 之后）。
    labelCol: usize,
    label: String,
}

fn indentOf(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\u{a0}').count()
}

/// `1. xxx` / `2) xxx` 形式；返回（数字起始列，标签）。
fn parseNumbered(line: &str) -> Option<(usize, String)> {
    let mut col = indentOf(line);
    let mut rest = line.trim_start();
    if let Some(r) = rest.strip_prefix(selectorGlyphs) {
        col += 1 + indentOf(r);
        rest = r.trim_start();
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let mut after = rest[digits.len()..].chars();
    let punct = after.next();
    let ws = after.next();
    let ok = !digits.is_empty() && digits.len() <= 2 && matches!(punct, Some('.' | ')')) && matches!(ws, Some(' ' | '\u{a0}'));
    ok.then(|| {
        let skip = digits.len() + 1 + ws.map_or(0, char::len_utf8);
        (col, rest[skip..].trim().to_owned())
    })
}

fn parseSelected(line: &str) -> Option<OptionLine> {
    let indent = indentOf(line);
    let rest = line.trim_start();
    let after = rest.strip_prefix(selectorGlyphs)?;
    if !after.starts_with([' ', '\u{a0}']) {
        return None;
    }
    let mut label = after.trim_start();
    let mut col = indent + 1 + indentOf(after);
    if let Some(r) = label.strip_prefix('✔') {
        col += 1 + indentOf(r);
        label = r.trim_start();
    }
    // 编号菜单里选中行也带 `1. `：标签统一去掉编号，使移动光标不改变选项文字
    let label = parseNumbered(&format!("{} {}", " ".repeat(indent), label)).map_or_else(|| label.trim().to_owned(), |(_, l)| l);
    (!label.is_empty()).then_some(OptionLine { labelCol: col, label })
}

fn isDialogControlFooter(line: &str) -> bool {
    let lower = line.trim_start().to_lowercase();
    lower.starts_with("enter to ")
        || lower.starts_with("esc to ")
        || lower.starts_with("press esc")
        || lower.starts_with("↑/↓")
        || lower.starts_with("tab to ")
        || lower.starts_with("keyboard:")
        || lower.contains(" · esc to ")
        || lower.contains(" · enter to ")
}

/// 由下往上找到光标所在的选项行：其下方的非空行不得超过 [`belowOptionsMax`] 加选项块自身。
fn findSelected(rows: &[&str]) -> Option<usize> {
    let mut nonBlank = 0usize;
    for i in (0..rows.len()).rev() {
        if rows[i].trim().is_empty() {
            continue;
        }
        if parseSelected(rows[i]).is_some() {
            return Some(i);
        }
        nonBlank += 1;
        if nonBlank > belowOptionsMax + 4 {
            return None;
        }
    }
    None
}

struct Block {
    first: usize,
    last: usize,
    options: Vec<String>,
    selected: usize,
    numbers: Vec<u32>,
    details: Vec<String>,
}

/// 选项行的编号。
fn numberOf(line: &str) -> Option<u32> {
    parseNumbered(line)?;
    line.trim_start().trim_start_matches(selectorGlyphs).trim_start().chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
}

/// Claude Code 全屏面板的上边线（整行 `▔`）。
fn isPanelEdge(line: &str) -> bool {
    let t = line.trim();
    t.chars().count() >= 20 && t.chars().all(|c| c == '▔')
}

/// 对话框上边线（整行 `▔` / `─`；正文里的 `╌` 是命令与改动的内框，不算）所在行。
fn panelTop(rows: &[&str], upto: usize) -> Option<usize> {
    let from = upto.saturating_sub(panelSpanMax);
    rows[from..upto].iter().rposition(|row| {
        let t = row.trim();
        t.chars().count() >= 10 && t.chars().all(|c| isRuleChar(c) || c == '▔')
    }).map(|i| from + i)
}

fn layoutRows(rows: &[&str], top: usize) -> Vec<String> {
    rows[top..].iter().map(|r| r.trim_end().to_owned()).collect()
}

/// 以光标行为中心向上下扩展出选项块。
fn expandBlock(rows: &[&str], at: usize) -> Block {
    let sel = parseSelected(rows[at]).unwrap_or(OptionLine { labelCol: 0, label: String::new() });
    let numbered = parseNumbered(rows[at]);
    let accept = |line: &str| -> Option<Option<String>> {
        // 返回 Some(Some(标签))：选项行；Some(None)：选项说明行；None：不属于选项块
        match &numbered {
            Some((numCol, _)) => parseNumbered(line).map(|(_, l)| Some(l)).or_else(|| (indentOf(line) > *numCol && !isDialogControlFooter(line)).then_some(None)),
            None => {
                if isPickerControlLine(line) || isDialogControlFooter(line) {
                    None
                } else {
                    let ind = indentOf(line);
                    if ind == sel.labelCol {
                        Some(Some(line.trim().to_owned()))
                    } else if ind > sel.labelCol {
                        Some(None)
                    } else {
                        None
                    }
                }
            }
        }
    };
    let mut first = at;
    let mut gap = 0;
    let mut i = at;
    while i > 0 {
        i -= 1;
        if rows[i].trim().is_empty() {
            gap += 1;
            if gap > blankGapMax {
                break;
            }
            continue;
        }
        if accept(rows[i]).is_none() {
            break;
        }
        gap = 0;
        first = i;
    }
    let mut last = at;
    gap = 0;
    for (j, row) in rows.iter().enumerate().skip(at + 1) {
        if row.trim().is_empty() {
            gap += 1;
            if gap > blankGapMax {
                break;
            }
            continue;
        }
        if accept(row).is_none() {
            break;
        }
        gap = 0;
        last = j;
    }
    let mut options = Vec::new();
    let mut selected = 0;
    let mut numbers = Vec::new();
    let mut details: Vec<String> = Vec::new();
    for (k, row) in rows.iter().enumerate().take(last + 1).skip(first) {
        let label = if k == at { Some(sel.label.clone()) } else { accept(row).flatten() };
        if let Some(label) = label {
            if k == at {
                selected = options.len();
            }
            options.push(label);
            details.push(String::new());
            numbers.extend(numberOf(row));
        } else if let Some(detail) = details.last_mut().filter(|_| !row.trim().is_empty()) {
            if !detail.is_empty() {
                detail.push(' ');
            }
            detail.push_str(row.trim());
        }
    }
    if numbers.len() != options.len() {
        numbers.clear();
    }
    Block { first, last, options, selected, numbers, details }
}

fn detectDialog(rows: &[&str], p: &Patterns, boxed: Option<BoxSpan>) -> Option<DialogInfo> {
    let trimmed = trimTrailingBlank(rows);
    if let Some(info) = detectOptions(trimmed, p, boxed) {
        return Some(info);
    }
    if let Some(info) = detectApprovalBanner(trimmed, p, boxed) {
        return Some(info);
    }
    detectTextOnly(trimmed, p)
}

fn trimTrailingBlank<'a, 'b>(rows: &'b [&'a str]) -> &'b [&'a str] {
    let end = rows.iter().rposition(|r| !r.trim().is_empty()).map_or(0, |i| i + 1);
    &rows[..end]
}

fn detectOptions(rows: &[&str], p: &Patterns, boxed: Option<BoxSpan>) -> Option<DialogInfo> {
    if boxed.is_some() {
        return None;
    }
    let at = findSelected(rows)?;
    let block = expandBlock(rows, at);
    if block.options.len() < 2 {
        return None;
    }
    let below: Vec<&str> = rows[block.last + 1..].iter().copied().filter(|r| !r.trim().is_empty()).collect();
    if below.len() > belowOptionsMax {
        return None;
    }
    // 上边线之上是会话内容，不属于对话框；其他 CLI 的框线不可靠，只在近处认
    let near = block.first.saturating_sub(titleSpanMax);
    let titleFrom = panelTop(rows, block.first).map(|top| top + 1).filter(|from| !p.spinnerGlyphs.is_empty() || *from >= near).unwrap_or(near);
    let title: Vec<&str> = rows[titleFrom..block.first].to_vec();
    if title.iter().all(|r| r.trim().is_empty()) {
        return None;
    }
    // 模型选择器的思考强度 / Planner 控件行随高亮的模型和 `←` / `→` 变化：不入摘要，移动高亮、调强度不算画面变了
    let stableBelow = stableBelowRows(&below);
    let around = clipText(&title.iter().copied().chain(stableBelow).collect::<Vec<_>>());
    let region: Vec<&str> = title.into_iter().chain(rows[block.first..].iter().copied()).collect();
    let text = clipText(&region);
    // 种类只看选项附近：长计划、长命令的正文里可能碰巧有登录、信任之类的字眼
    let kind = classify(&clipText(&rows[near.max(titleFrom)..]), p);
    // 摘要只含标题、页脚与选项文字：光标箭头的位置不入摘要，导航键不改变它
    Some(DialogInfo {
        kind,
        fingerprint: fingerprintOf(kind, &around, &block.options),
        text,
        options: block.options,
        selected: Some(block.selected),
        actions: Vec::new(),
        layout: DialogLayout { numbers: block.numbers, details: block.details, rows: layoutRows(rows, titleFrom) },
    })
}

/// 权限横幅左侧竖线边框字符（Ink / TUI 常见边框与块元素）。
fn isBannerBorder(c: char) -> bool {
    matches!(c, '│' | '┃' | '▎' | '▍' | '▌' | '▏' | '║' | '|')
}

/// 剥离行首可选的竖线边框，返回 `(边框字符, 保留内部缩进的正文)`。
fn stripBannerBorder(row: &str) -> (Option<char>, &str) {
    let trimmed = row.trim_start();
    let mut chars = trimmed.chars();
    if let Some(ch) = chars.next()
        && isBannerBorder(ch)
    {
        let rest = chars.as_str();
        if rest.is_empty() || rest.starts_with(char::is_whitespace) {
            return (Some(ch), rest);
        }
    }
    (None, row)
}

fn isBannerRule(line: &str) -> bool {
    let t = line.trim();
    t.chars().count() >= 10 && t.chars().all(|c| matches!(c, '─' | '━' | '╌' | '┄' | '-' | '═'))
}

fn hasApprovalHeaderText(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.contains("needs approval") || lower.contains("need approval")
}

fn canonicalShortcutKey(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ctrl+k" | "^k" => Some("Ctrl+K"),
        "alt+j" | "option+j" | "opt+j" | "meta+j" | "⌥j" | "⌥+j" => Some("Alt+J"),
        "ctrl+d" | "^d" => Some("Ctrl+D"),
        "ctrl+c" | "^c" => Some("Ctrl+C"),
        "esc" | "escape" => Some("Escape"),
        "enter" | "return" | "↵" => Some("Enter"),
        "tab" => Some("Tab"),
        _ => None,
    }
}

/// 快捷键行末尾可能附带的计数片段（如 `+1 more`、`(+2 more)`、`1/3`、`2 pending`）。
fn isShortcutMetaSegment(segment: &str) -> bool {
    let t = segment.trim().trim_matches(|c| c == '(' || c == ')').trim().to_ascii_lowercase();
    if t.is_empty() || t.len() > 24 {
        return false;
    }
    if t.starts_with('+') && t.contains("more") {
        return true;
    }
    if t.ends_with("pending") || t.ends_with("more") {
        return t.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '+');
    }
    if let Some((a, b)) = t.split_once('/') {
        return !a.is_empty() && !b.is_empty() && a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit());
    }
    false
}

/// 解析权限横幅底部的快捷键提示行（如 `ctrl+k approve · alt+j manage`）。
/// 整行须由 `·` / `•` 分隔的「语义按键 + 简短动作说明」或尾部计数片段构成，且至少含批准类快捷键，避免误把对话正文当横幅。
fn parseApprovalShortcuts(line: &str) -> Option<Vec<DialogAction>> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return None;
    }
    let mut actions = Vec::new();
    for raw in trimmed.split(['·', '•']) {
        let seg = raw.trim();
        if seg.is_empty() || isShortcutMetaSegment(seg) {
            continue;
        }
        let mut parts = seg.splitn(2, char::is_whitespace);
        let rawKey = parts.next()?.trim();
        let rawLabel = parts.next()?.trim();
        let key = canonicalShortcutKey(rawKey)?;
        if rawLabel.is_empty() || rawLabel.chars().count() > 32 || rawLabel.split_whitespace().count() > 4 {
            return None;
        }
        if rawLabel.ends_with(['.', '?', '!', '。', '？', '！']) {
            return None;
        }
        if !actions.iter().any(|a: &DialogAction| a.key == key) {
            actions.push(DialogAction { key: key.to_owned(), label: rawLabel.to_owned() });
        }
    }
    let hasApprove = actions.iter().any(|a| {
        let l = a.label.to_ascii_lowercase();
        a.key == "Ctrl+K" && (l.starts_with("approv") || l.starts_with("allow"))
    });
    (hasApprove && !actions.is_empty()).then_some(actions)
}

/// 判断一行（或窄屏折行拼回的两行）是否为权限横幅底部的快捷键提示行，供实时层构造中栏卡片时剥离。
pub(crate) fn isApprovalShortcutFooter(line: &str) -> bool {
    parseApprovalShortcuts(line).is_some()
}

/// 去掉横幅竖线边框后，按所有非空行的最小前导空格统一回退，保留 Bash 命令内部的缩进结构。
fn dedentBannerLines(lines: &[&str]) -> Vec<String> {
    let minIndent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\u{a0}').count())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                let dropBytes = l.char_indices().nth(minIndent).map_or(l.len(), |(i, _)| i);
                l[dropBytes..].trim_end().to_owned()
            }
        })
        .collect()
}

/// 检测快捷键作答式权限横幅（如 `agy` 子代理申请权限时带左侧竖线的 `self needs approval for Bash` + `ctrl+k approve · alt+j manage`）。
/// 该横幅可出现在输入框上方、状态槽内或替代输入框；只在底部附近或输入框紧上方匹配，不误把对话历史当成待批横幅。
fn detectApprovalBanner(rows: &[&str], p: &Patterns, boxed: Option<BoxSpan>) -> Option<DialogInfo> {
    if !p.approvalBanner || rows.is_empty() {
        return None;
    }
    let mut windows: Vec<(usize, usize, usize)> = Vec::new();
    match boxed {
        Some(span) => {
            if span.footerTop > span.bottom + 1 {
                windows.push((span.bottom + 1, span.footerTop, 3));
            }
            windows.push((0, span.top, 3));
        }
        None => {
            windows.push((0, rows.len(), belowOptionsMax));
        }
    }

    for (winStart, winEnd, maxBelow) in windows {
        let mut nonBlankBelow = 0usize;
        let mut idx = winEnd;
        while idx > winStart {
            idx -= 1;
            let row = rows[idx];
            if row.trim().is_empty() {
                continue;
            }
            let (border, stripped) = stripBannerBorder(row);
            let matched = parseApprovalShortcuts(stripped)
                .map(|actions| (idx, actions))
                .or_else(|| {
                    let b = border?;
                    if idx <= winStart {
                        return None;
                    }
                    let (prevBorder, prevStripped) = stripBannerBorder(rows[idx - 1]);
                    if prevBorder != Some(b) {
                        return None;
                    }
                    let joined = format!("{} {}", prevStripped.trim(), stripped.trim());
                    parseApprovalShortcuts(&joined).map(|actions| (idx - 1, actions))
                });
            let Some((footerStart, actions)) = matched else {
                nonBlankBelow += 1;
                if nonBlankBelow > maxBelow {
                    break;
                }
                continue;
            };

            let (blockStart, rawLines): (usize, Vec<&str>) = if let Some(b) = border {
                let mut top = footerStart;
                while top > winStart {
                    let (prevBorder, _) = stripBannerBorder(rows[top - 1]);
                    if prevBorder == Some(b) {
                        top -= 1;
                    } else {
                        break;
                    }
                }
                let collected = rows[top..=idx].iter().map(|r| stripBannerBorder(r).1).collect();
                (top, collected)
            } else {
                let limit = footerStart.saturating_sub(40).max(winStart);
                let mut headerAt = None;
                let mut sepSeen = 0usize;
                let mut k = footerStart;
                while k > limit {
                    k -= 1;
                    if stripGlyph(rows[k], p.promptGlyph).is_some() {
                        break;
                    }
                    if isSeparator(rows[k]) {
                        sepSeen += 1;
                        if sepSeen > 1 {
                            break;
                        }
                        continue;
                    }
                    if hasApprovalHeaderText(rows[k]) {
                        headerAt = Some(k);
                        break;
                    }
                }
                let Some(top) = headerAt else {
                    nonBlankBelow += 1;
                    if nonBlankBelow > maxBelow {
                        break;
                    }
                    continue;
                };
                (top, rows[top..=idx].to_vec())
            };

            let dedented = dedentBannerLines(&rawLines);
            let footerCount = idx - footerStart + 1;
            let bodySlice = &dedented[..dedented.len().saturating_sub(footerCount)];
            let hasHeader = bodySlice.iter().any(|l| hasApprovalHeaderText(l));
            let hasRule = bodySlice.iter().any(|l| isBannerRule(l));
            let bodyNonEmpty = bodySlice.iter().filter(|l| !l.trim().is_empty() && !isBannerRule(l)).count();
            if !hasHeader && !(border.is_some() && bodyNonEmpty >= 1 && (hasRule || blockStart == winStart)) {
                nonBlankBelow += 1;
                if nonBlankBelow > maxBelow {
                    break;
                }
                continue;
            }

            let text = clipText(&dedented.iter().map(String::as_str).collect::<Vec<_>>());
            let fpText = bodySlice
                .iter()
                .map(String::as_str)
                .filter(|l| !l.trim().is_empty() && !isBannerRule(l))
                .collect::<Vec<_>>()
                .join("\n");
            let fpActions: Vec<String> = actions.iter().map(|a| format!("{}:{}", a.key, a.label)).collect();
            let fingerprint = fingerprintOf(DialogKind::Permission, &fpText, &fpActions);
            return Some(DialogInfo {
                kind: DialogKind::Permission,
                text,
                options: Vec::new(),
                selected: None,
                fingerprint,
                actions,
                layout: DialogLayout::default(),
            });
        }
    }
    None
}

/// 模型选择器的思考强度行（CC：`◉ xHigh effort ←/→ to adjust`、`Effort not supported for …`；
/// `agy`：`Effort  ◂  ●━━◉──○  ▸`、`Planner  [Neon]  Carbon  Argon`）。
fn isPickerControlLine(row: &str) -> bool {
    let trimmed = row.trim_start();
    let lower = trimmed.to_lowercase();
    if lower.contains("effort") && (lower.contains('←') || lower.contains("adjust") || lower.contains("not supported")) {
        return true;
    }
    if lower.starts_with("effort") && (trimmed.contains('◂') || trimmed.contains('◉') || trimmed.contains('○')) {
        return true;
    }
    if lower.starts_with("planner") && trimmed.contains('[') && trimmed.contains(']') {
        return true;
    }
    false
}

/// 去掉选项块下方随光标或 `←`/`→` 动态变化的控件区域（思考强度滑块、档位说明、Planner 与 `Keyboard: …` 提示）。
fn stableBelowRows<'a>(below: &[&'a str]) -> Vec<&'a str> {
    let hasDynamicPicker = below.iter().any(|r| isPickerControlLine(r))
        && below.iter().any(|r| r.trim_start().starts_with("Keyboard:"));
    if hasDynamicPicker {
        // `agy` 模型选择器底部从控件行到 `Keyboard:` 行全随选中模型和档位变化，仅保留其外围稳定行
        let mut out = Vec::new();
        let mut skipping = false;
        for &row in below {
            if isPickerControlLine(row) {
                skipping = true;
                continue;
            }
            if row.trim_start().starts_with("Keyboard:") {
                skipping = false;
                continue;
            }
            if !skipping {
                out.push(row);
            }
        }
        return out;
    }
    below.iter().copied().filter(|r| !isPickerControlLine(r)).collect()
}

fn detectTextOnly(rows: &[&str], p: &Patterns) -> Option<DialogInfo> {
    let tail = &rows[rows.len().saturating_sub(12)..];
    let joined = tail.join("\n").to_lowercase();
    let (kind, _) = p.textOnly.iter().find(|(_, needle)| joined.contains(needle))?;
    let text = clipText(tail);
    Some(DialogInfo { kind: *kind, fingerprint: fingerprintOf(*kind, &text, &[]), text, options: Vec::new(), selected: None, actions: Vec::new(), layout: DialogLayout::default() })
}

/// 无输入框且非标准多选项菜单时的模态浮层（如 `/usage`、`/status`、`/help`、`/config`、仅单项的 `/tasks` 或 `ctrl+o` 详情页）：
/// 根据底部明确的控制提示行归入 `awaitingHuman`，避免终端栏误报「状态未知」。
fn detectModalFooter(rows: &[&str], p: &Patterns) -> Option<DialogInfo> {
    let trimmed = trimTrailingBlank(rows);
    if trimmed.is_empty() {
        return None;
    }
    let footLines: Vec<&str> = trimmed.iter().copied().filter(|r| !r.trim().is_empty()).rev().take(4).collect();
    let foot = footLines.iter().map(|r| r.to_lowercase()).collect::<Vec<_>>().join("\n");
    let hasControl = [
        "enter to select",
        "enter to confirm",
        "enter to continue",
        "↑/↓ to navigate",
        "tab to amend",
        "esc to close",
        "esc to go back",
        "esc to exit",
        "press esc",
        "showing detailed transcript",
        "ctrl+o to toggle",
        "type to search",
    ]
    .iter()
    .any(|m| foot.contains(m))
        || (foot.contains("esc to cancel") && !p.busy.contains(&"esc to cancel"));
    // 面板比屏幕高时（如 `/usage`）页脚的按键提示被裁掉，靠上边线认
    let edge = trimmed.iter().rposition(|r| isPanelEdge(r));
    if !hasControl && edge.is_none() {
        return None;
    }
    let top = edge.or_else(|| panelTop(trimmed, trimmed.len())).map_or(trimmed.len().saturating_sub(16), |at| at + 1);
    let tail = &trimmed[top..];
    if tail.iter().all(|r| r.trim().is_empty()) {
        return None;
    }
    let text = clipText(tail);
    let kind = classify(&clipText(&trimmed[top.max(trimmed.len().saturating_sub(16))..]), p);
    Some(DialogInfo {
        kind,
        fingerprint: fingerprintOf(kind, &text, &[]),
        text,
        options: Vec::new(),
        selected: None,
        actions: Vec::new(),
        layout: DialogLayout { rows: layoutRows(trimmed, top), ..DialogLayout::default() },
    })
}

fn clipText(rows: &[&str]) -> String {
    let joined: Vec<&str> = rows.iter().map(|r| r.trim_end()).collect();
    let text = joined.join("\n");
    let text = text.trim_matches('\n');
    text.chars().take(dialogTextMax).collect()
}

fn classify(text: &str, p: &Patterns) -> DialogKind {
    let lower = text.to_lowercase();
    p.dialogKinds.iter().find(|(_, words)| words.iter().any(|w| lower.contains(w))).map_or(DialogKind::UnknownDialog, |(k, _)| *k)
}

/// 原文与选项的摘要（不含光标位置，导航键不改变它）；空白归一后再取摘要，列宽变化不影响。
fn fingerprintOf(kind: DialogKind, text: &str, options: &[String]) -> String {
    let mut sha = Sha256::new();
    sha.update(format!("{kind:?}").as_bytes());
    for word in text.split_whitespace() {
        sha.update(word.as_bytes());
        sha.update(b" ");
    }
    for option in options {
        sha.update(b"|");
        sha.update(option.as_bytes());
    }
    sha.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizesScrolledClaudePrompt() {
        let screen = [
            "                                             ctrl+g to edit in VS Code",
            "─── ↑ 2 more ────────────────────────────────────────────────────────",
            "  L03",
            "  L04",
            "  L15",
            "─────────────────────────────────────────────────────────────────────",
            "  ⏵⏵ auto mode on (shift+tab to cycle)",
        ]
        .join("\n");
        let obs = observe(Adapter::ClaudeCode, &screen);
        assert_eq!(obs.view.state, AgentState::Idle);
        let prompt = obs.prompt.expect("scrolled prompt recognized");
        assert!(!prompt.empty);
        assert!(prompt.scrolled);
        assert!(prompt.text.contains("L15"));
    }

    #[test]
    fn recognizesNumberedListInsidePromptBox() {
        // 标题行 + 编号清单
        let withHeader = [
            "─────────────────────────────────────────────────────────────────────",
            "❯\u{a0}请改三件事：",
            "  1. 去掉限制",
            "  2. 调整粒度",
            "  3. 长期有效",
            "─────────────────────────────────────────────────────────────────────",
            "  ⏵⏵ auto mode on (shift+tab to cycle)",
        ]
        .join("\n");
        let obs = observe(Adapter::ClaudeCode, &withHeader);
        assert_eq!(obs.view.state, AgentState::Idle);
        assert!(obs.dialog.is_none());
        assert!(obs.prompt.as_ref().is_some_and(|p| !p.empty && p.text.contains("3. 长期有效")));

        // 直接以 1. 起头的编号清单（页脚为输入框模式栏，不误判为对话框）
        let directList = [
            "─────────────────────────────────────────────────────────────────────",
            "❯\u{a0}1. 去掉限制",
            "  2. 调整粒度",
            "─────────────────────────────────────────────────────────────────────",
            "  ⏵⏵ auto mode on (shift+tab to cycle)",
        ]
        .join("\n");
        let obs = observe(Adapter::ClaudeCode, &directList);
        assert_eq!(obs.view.state, AgentState::Idle);
        assert!(obs.dialog.is_none());
        assert!(obs.prompt.as_ref().is_some_and(|p| !p.empty && p.text.contains("2. 调整粒度")));

        // 真正夹在分隔线里的编号对话框（页脚为导航提示）仍判为对话框而非输入框
        let realDialog = [
            "  Do you want to proceed?",
            "─────────────────────────────────────────────────────────────────────",
            "❯ 1. Yes",
            "  2. No",
            "─────────────────────────────────────────────────────────────────────",
            "  ↑/↓ to navigate · Enter to select · Esc to cancel",
        ]
        .join("\n");
        let obs = observe(Adapter::ClaudeCode, &realDialog);
        assert_eq!(obs.view.state, AgentState::AwaitingHuman);
        assert!(obs.prompt.is_none());
        assert!(obs.dialog.is_some());
    }
}
