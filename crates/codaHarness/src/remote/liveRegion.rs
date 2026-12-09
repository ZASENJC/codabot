//! 中栏实时层（设计 harnessTermViewDesign §5）：从后端 `vt100` 屏幕的输入框之上（动态区）取会话记录里还没有的进行中内容——
//! 转圈行（动词、耗时、token 数）、正在生成的正文（TV0 实测 CC 会逐行画出，比会话记录早数秒）、运行中工具的输出尾部、
//! 排队中的消息。按画面变化节流约 60 ms、只在内容变化时推送 `term.live`；只作临时显示，会话记录到达后由前端替换。

use super::adapter::{observe, promptBoxTop};
use super::api::{Adapter, AgentState, Event};
use super::convApi::{LiveDialog, LiveSpinner, LiveTool, LiveView};
use super::RemoteHub;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 推送节流间隔。
const throttle: Duration = Duration::from_millis(60);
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

/// 转圈行：行首（不缩进）转圈字形 + 空格 + 以 `…` 收尾的动词，后面可带 `(耗时 · token 数 …)`。
fn spinnerOf(row: &str) -> Option<LiveSpinner> {
    let mut chars = row.chars();
    let glyph = chars.next()?;
    if !spinnerGlyphs.contains(&glyph) || chars.next() != Some(' ') {
        return None;
    }
    let rest = chars.as_str().trim_end();
    let (verb, tail) = rest.split_once('…')?;
    let verb = verb.trim();
    if verb.is_empty() || verb.contains('(') || verb.contains('·') || verb.chars().count() > 40 {
        return None;
    }
    let tail = tail.trim();
    let detail = tail.strip_prefix('(').and_then(|t| t.strip_suffix(')')).map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned);
    Some(LiveSpinner { verb: verb.to_owned(), detail })
}

/// CC 在主屏打印的子代理 / 后台任务完成提示行（`● Background command "…" completed`、`● Agent "…" completed`），
/// 不作为助手正文推到中栏实时块里，由固定任务条承载。
fn isTaskBullet(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("Background command ")
        || t.starts_with("Background task ")
        || t.starts_with("Local agent ")
        || (t.starts_with("Agent \"") && (t.contains(" completed") || t.contains(" failed") || t.contains(" stopped") || t.contains(" killed")))
}

fn textStart(row: &str) -> Option<&str> {
    let first = row.chars().next()?;
    if !textBullets.contains(&first) {
        return None;
    }
    let rest = &row[first.len_utf8()..];
    rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\u{a0}'))
}

/// `⎿` 行（工具输出、排队提示）：两格缩进后的 `⎿`。
fn hookOf(row: &str) -> Option<&str> {
    row.strip_prefix("  ")?.trim_start().strip_prefix('⎿').map(str::trim)
}

/// CLI 的使用提示（`⎿  Tip: …`）。
fn isTip(rest: &str) -> bool {
    rest.starts_with("Tip:") || rest.starts_with("Tip：")
}

fn isQueuedMark(row: &str) -> bool {
    hookOf(row).is_some_and(|rest| rest.starts_with("Queued"))
}

fn promptText(row: &str) -> Option<&str> {
    let rest = row.strip_prefix('❯')?;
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

/// 把 CLI 按宽度折行的段落接回：上一行写满（接近终端宽度）就与下一行接成一段，空行是分段。
fn unwrap(lines: &[&str], cols: usize) -> String {
    let full = cols.saturating_sub(14).max(20);
    let mut out = String::new();
    let mut prevWidth = 0usize;
    let mut blank = false;
    for (i, line) in lines.iter().enumerate() {
        let body = line.trim_end();
        if body.trim().is_empty() {
            blank = true;
            continue;
        }
        if i > 0 && !out.is_empty() {
            if blank {
                out.push_str("\n\n");
            } else if prevWidth + 2 >= full {
                let joinTight = out.chars().last().is_some_and(isWide) || body.chars().next().is_some_and(isWide);
                if !joinTight {
                    out.push(' ');
                }
            } else {
                out.push('\n');
            }
        }
        blank = false;
        out.push_str(body);
        prevWidth = width(body) + 2;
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
    format!("…{}", &text[cut..])
}

/// 解析一屏（`contents` 为按行拼接的屏幕文字）；不是 Claude Code 或找不到输入框返回 `None`。
/// 只取当前回合（最后一条非排队的 `❯` 用户行之后）里最后一个进行中的块：正在生成的正文或运行中的工具。
pub(crate) fn extract(adapter: Adapter, contents: &str, cols: u16) -> Option<LiveView> {
    if adapter != Adapter::ClaudeCode {
        return None;
    }
    let rows: Vec<&str> = contents.split('\n').collect();
    let top = promptBoxTop(adapter, &rows)?;
    let region = &rows[..top];

    // 自下而上：先收排队中的消息，遇到第一条非排队的 `❯` 行即当前回合开头
    let mut queued: Vec<(usize, usize, String)> = Vec::new();
    let mut start = 0usize;
    let mut i = region.len();
    while i > 0 {
        i -= 1;
        let Some(first) = promptText(region[i]) else { continue };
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
        start = end;
        break;
    }
    queued.reverse();
    let inQueued = |row: usize| queued.iter().any(|(from, to, _)| (*from..*to).contains(&row));

    let turn: Vec<(usize, &str)> = region.iter().enumerate().skip(start).filter(|(row, _)| !inQueued(*row)).map(|(row, line)| (row, *line)).collect();

    // 转圈行之下是它自己的附注（`⎿  Tip: …` 提示、待办摘要），不是会话内容：从转圈行起到输入框之间一概不取
    let mut spinner = None;
    let mut body: Vec<(usize, &str)> = Vec::new();
    for (row, line) in turn {
        if spinner.is_some() {
            continue;
        }
        if let Some(found) = spinnerOf(line) {
            spinner = Some(found);
            continue;
        }
        if hookOf(line).is_some_and(isTip) {
            continue;
        }
        body.push((row, line));
    }
    while body.last().is_some_and(|(_, line)| line.trim().is_empty()) {
        body.pop();
    }

    // 最后一个块：`●` 起头的正文，或 `⎿` 行（其上一行为工具说明）开始的工具
    enum Block {
        Text(usize),
        Tool(usize, usize),
    }
    let mut last: Option<Block> = None;
    for (index, (_, line)) in body.iter().enumerate() {
        if let Some(started) = textStart(line) {
            last = if isTaskBullet(started) { None } else { Some(Block::Text(index)) };
        } else if hookOf(line).is_some() {
            let header = index.checked_sub(1).filter(|h| !body[*h].1.trim().is_empty() && hookOf(body[*h].1).is_none());
            match (&last, header) {
                (Some(Block::Tool(_, _)), _) if header.is_none() => {}
                (_, Some(h)) => last = Some(Block::Tool(h, index)),
                (_, None) => last = Some(Block::Tool(index, index)),
            }
        } else if line.trim_start().starts_with('✻') {
            // 回合结束行（`✻ Crunched for 6s · done`）之后没有进行中的块
            last = None;
        }
    }

    let mut text = None;
    let mut tool = None;
    match last {
        Some(Block::Text(index)) => {
            let lines: Vec<&str> = body[index..]
                .iter()
                .enumerate()
                .map(|(k, (_, line))| if k == 0 { textStart(line).unwrap_or(line) } else { line.strip_prefix("  ").unwrap_or(line) })
                .collect();
            let joined = unwrap(&lines, cols as usize);
            text = (!joined.trim().is_empty()).then(|| clipTail(joined));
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
            tool = Some(LiveTool { title, lines: lines.split_off(skip) });
        }
        None if start == 0 && !body.is_empty() && body.iter().all(|(_, l)| l.trim().is_empty() || l.starts_with("  ")) => {
            // 回合开头与 `●` 都已滚出屏幕（长回复）：整屏都是正文续行
            let lines: Vec<&str> = body.iter().map(|(_, line)| line.strip_prefix("  ").unwrap_or(line)).collect();
            let joined = unwrap(&lines, cols as usize);
            text = (!joined.trim().is_empty()).then(|| clipTail(joined));
        }
        None => {}
    }

    let view = LiveView { spinner, text, tool, queued: queued.into_iter().map(|(_, _, text)| text).collect(), ..LiveView::default() };
    (view != LiveView::default()).then_some(view)
}

fn isRule(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| matches!(c, '─' | '━' | '╌' | '┄' | '-' | '═'))
}

fn isOptionLine(line: &str) -> bool {
    let t = line.trim_start().trim_start_matches(['❯', '›', '>']).trim_start();
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && digits <= 2 && t[digits..].starts_with(['.', ')'])
}

fn footerRows<'a>(adapter: Adapter, rows: &'a [&'a str]) -> &'a [&'a str] {
    let start = match promptBoxTop(adapter, rows) {
        // 输入框（上分隔线、输入行、下分隔线）之下才是页脚
        Some(top) => rows.iter().enumerate().skip(top + 1).find(|(_, row)| isRule(row)).map_or(rows.len(), |(i, _)| i + 1),
        None => rows.len().saturating_sub(3),
    };
    let end = (start + 3).min(rows.len());
    &rows[start..end]
}

/// 终端页脚上的权限模式（输入框之下几行；CC 2.1 实测：`⏵⏵ auto mode on`、`⏸ manual mode on`、`⏵⏵ accept edits on`、
/// `⏸ plan mode on`，旧版默认模式只显示 `? for shortcuts`）。认不出返回 `None`。
pub(crate) fn footerMode(adapter: Adapter, contents: &str) -> Option<&'static str> {
    if adapter != Adapter::ClaudeCode {
        return None;
    }
    let rows: Vec<&str> = contents.split('\n').collect();
    let footer = footerRows(adapter, &rows).iter().map(|row| row.to_lowercase()).collect::<Vec<_>>().join("\n");
    let marks = [("accept edits on", "acceptEdits"), ("plan mode on", "plan"), ("auto mode on", "auto"), ("manual mode on", "default"), ("bypass permissions on", "bypassPermissions")];
    marks.iter().find(|(mark, _)| footer.contains(mark)).map(|(_, mode)| *mode).or_else(|| footer.contains("for shortcuts").then_some("default"))
}

fn wordPrefix(text: &str, word: &str) -> bool {
    let Some(rest) = text.strip_prefix(word) else { return false };
    rest.is_empty() || rest.starts_with([' ', 's', '('])
}

/// 终端页脚上显示的运行中后台任务 / 子代理计数片段（如 `1 shell`、`2 local agents`、`1 background task`）。
pub(crate) fn footerBackground(adapter: Adapter, contents: &str) -> Vec<String> {
    if adapter != Adapter::ClaudeCode {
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
            if segment.is_empty() || segment.len() > 40 {
                continue;
            }
            let digits = segment.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 || segment[..digits].parse::<u32>().ok().unwrap_or(0) == 0 {
                continue;
            }
            let rest = segment[digits..].trim_start().to_ascii_lowercase();
            let matched = wordPrefix(&rest, "shell")
                || wordPrefix(&rest, "bash")
                || rest.starts_with("background ")
                || wordPrefix(&rest, "local agent")
                || wordPrefix(&rest, "remote agent")
                || wordPrefix(&rest, "subagent")
                || wordPrefix(&rest, "agent")
                || wordPrefix(&rest, "monitor")
                || (hasManage && wordPrefix(&rest, "task"));
            if matched {
                out.push(segment.to_owned());
            }
        }
    }
    out
}

/// 模型选择器里的思考强度（`◉ xHigh effort ←/→ to adjust` → `xhigh`）；没有这一行（模型不支持调节）返回 `None`。
pub(crate) fn pickerEffort(contents: &str) -> Option<String> {
    contents.split('\n').find_map(|row| {
        let lower = row.to_lowercase();
        let at = lower.find(" effort")?;
        if !(lower.contains('←') || lower.contains("adjust")) || lower.contains("not supported") {
            return None;
        }
        let word = lower[..at].split_whitespace().last()?.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        super::ptyChannel::claudeEfforts.contains(&word).then(|| word.to_owned())
    })
}

/// 等待主人时屏幕上的编号菜单（TV5）：选项与指纹来自适配器的对话框识别，说明取选项之上的文字（去掉框线）。
pub(crate) fn dialogView(adapter: Adapter, contents: &str) -> Option<LiveDialog> {
    let info = observe(adapter, contents).dialog?;
    if info.options.len() < 2 {
        return None;
    }
    let title: Vec<&str> = info.text.lines().take_while(|line| !isOptionLine(line)).filter(|line| !isRule(line)).map(str::trim).filter(|line| !line.is_empty()).collect();
    let picker = title.iter().any(|line| line.eq_ignore_ascii_case("Select model")).then(|| "model".to_owned());
    Some(LiveDialog { kind: info.kind, title: title.join("\n"), options: info.options, selected: info.selected, fingerprint: info.fingerprint, picker })
}

/// 中栏订阅期间的实时层推送：画面变化后节流读屏，内容变了才发；空闲或不是 CC 时发 `null` 清掉。
pub(crate) async fn run(hub: &Arc<RemoteHub>, terminalId: &str) {
    let Some(term) = hub.terminals.find(terminalId) else { return };
    let mut frames = term.frameWatch();
    let mut last: Option<LiveView> = None;
    let mut sent = false;
    let mut unwantedSince: Option<Instant> = None;
    loop {
        let _ = tokio::time::timeout(idleCheck, frames.changed()).await;
        tokio::time::sleep(throttle).await;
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
                return;
            }
            // 宽限期无人订阅时跳过屏幕解析与推送，避免空耗 CPU
            continue;
        }
        // tmux 回滚模式里画面不是程序当前的输出：保持上一次的结果
        if term.inTmuxScrollback() {
            continue;
        }
        let agent = term.agentView();
        let screen = term.screenNow();
        // 不看 `alternateScreen`：受管 tmux 客户端本身就画在备用屏上
        let mut live = match agent.state {
            AgentState::Working => extract(agent.adapter, &screen.contents, screen.cols),
            AgentState::AwaitingHuman => dialogView(agent.adapter, &screen.contents).map(|dialog| LiveView { dialog: Some(dialog), ..LiveView::default() }),
            _ => None,
        };
        if let Some(mode) = footerMode(agent.adapter, &screen.contents) {
            live.get_or_insert_with(LiveView::default).mode = Some(mode.to_owned());
        }
        let background = footerBackground(agent.adapter, &screen.contents);
        if !background.is_empty() {
            live.get_or_insert_with(LiveView::default).background = background;
        }
        if sent && live == last {
            continue;
        }
        sent = true;
        last = live.clone();
        let event = Event::TermLive { terminalId: terminalId.to_owned(), seq: seq.fetch_add(1, Ordering::Relaxed) + 1, live };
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
}
