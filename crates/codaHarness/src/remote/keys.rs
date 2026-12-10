//! 发送流水线的纯文本工具（设计 §5.4）：输入清洗、开头防误解、分段与语义按键转译。

/// 单段粘贴的上限：UTF-16 长度、字节与换行数。
const segUtf16Max: usize = 16_000;
const segBytesMax: usize = 24 * 1024;
const segNewlinesMax: usize = 400;
/// Claude Code 逐行直输（不触发 `[Pasted text #n]` 与 `<pasted_content>`）：
/// CC 对单次 bracketed paste 超过 3 行或 800 字符会折叠为外部粘贴；拆成单行且不超 600 UTF-16 单元的短粘贴，
/// 行间以 `Ctrl+J`（`0x0a`）换行，既保留 `\t` 又不触发折叠；超大文本（超 80 行或 8000 UTF-16）仍走整段粘贴。
const claudeInlineChunkUtf16Max: usize = 600;
const claudeInlineMaxLines: usize = 80;
const claudeInlineMaxUtf16: usize = 8_000;
/// `key` 动作的 `repeat` 上限。
pub(crate) const repeatMax: u32 = 100;
/// 图片文件名后缀：以它结尾的行不在其后切段。
const imageSuffixes: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp"];

pub(crate) fn isBidi(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// 清洗：`\r\n`、`\r`、U+2028、U+2029 统一为 `\n`；删除除 `\n`、`\t` 外的 C0、DEL、C1 与双向控制符。
pub(crate) fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\u{2028}' | '\u{2029}' => out.push('\n'),
            '\n' | '\t' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{7f}' || ('\u{80}'..='\u{9f}').contains(&c) || isBidi(c) => {}
            c => out.push(c),
        }
    }
    out
}

/// 首个非空白字符为 `/`、`!`、`#`、`&` 时前置换行，使其按普通文字处理。
pub(crate) fn guardLeading(text: String) -> String {
    match text.trim_start().chars().next() {
        Some('/' | '!' | '#' | '&') => format!("\n{text}"),
        _ => text,
    }
}

/// 组合用字符：不能与前一个字符分开。
fn isExtend(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}' | '\u{E0100}'..='\u{E01EF}')
}

fn isRegional(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

/// 在 `at`（字节下标）处切开是否会拆开一个字符簇。
fn splitsCluster(text: &str, at: usize) -> bool {
    let (before, after) = (text[..at].chars().next_back(), text[at..].chars().next());
    let (Some(b), Some(a)) = (before, after) else { return false };
    if isExtend(a) || b == '\u{200D}' {
        return true;
    }
    // 区域指示符成对出现：前面连续奇数个时不能切
    if isRegional(a) && isRegional(b) {
        let run = text[..at].chars().rev().take_while(|c| isRegional(*c)).count();
        return run % 2 == 1;
    }
    false
}

/// 窗口末端：累计超过任一上限前的最大字节下标。
fn windowEnd(text: &str) -> usize {
    let (mut utf16, mut newlines) = (0usize, 0usize);
    for (i, c) in text.char_indices() {
        utf16 += c.len_utf16();
        if c == '\n' {
            newlines += 1;
        }
        if utf16 > segUtf16Max || i + c.len_utf8() > segBytesMax || newlines > segNewlinesMax {
            return i;
        }
    }
    text.len()
}

fn endsWithImageName(line: &str) -> bool {
    let lower = line.trim_end().to_lowercase();
    imageSuffixes.iter().any(|s| lower.ends_with(s))
}

/// 在窗口内选切点：优先换行之后（跳过以图片文件名结尾的行），其次空格之后，最后在不拆字符簇的位置硬切。
fn pickCut(text: &str, end: usize) -> usize {
    let window = &text[..end];
    let floor = end / 2;
    let newline = window.rmatch_indices('\n').map(|(i, _)| i + 1).find(|&cut| cut > floor && !endsWithImageName(window[..cut - 1].rsplit('\n').next().unwrap_or("")));
    if let Some(cut) = newline {
        return cut;
    }
    if let Some(cut) = window.rmatch_indices(' ').map(|(i, _)| i + 1).find(|&cut| cut > floor) {
        return cut;
    }
    let mut cut = end;
    while cut > 0 && (!text.is_char_boundary(cut) || splitsCluster(text, cut)) {
        cut -= 1;
    }
    if cut == 0 { end } else { cut }
}

/// 按上限切段；每段一次 bracketed paste。
pub(crate) fn splitSegments(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let end = windowEnd(rest);
        if end >= rest.len() {
            out.push(rest.to_owned());
            break;
        }
        let cut = pickCut(rest, end);
        out.push(rest[..cut].to_owned());
        rest = &rest[cut..];
    }
    out
}

/// 将不含换行的单行文本按 UTF-16 上限切分为若干段，优先在空格后切、绝不拆开 UTF-8 字符或组合字符簇。
fn splitInlineChunks(line: &str, utf16Max: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        let mut utf16 = 0usize;
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            let next = utf16 + c.len_utf16();
            if next > utf16Max {
                end = i;
                break;
            }
            utf16 = next;
        }
        if end >= rest.len() {
            out.push(rest);
            break;
        }
        let window = &rest[..end];
        let floor = end / 2;
        let cut = window
            .rmatch_indices(' ')
            .map(|(i, _)| i + 1)
            .find(|&c| c > floor)
            .unwrap_or_else(|| {
                let mut c = end;
                while c > 0 && (!rest.is_char_boundary(c) || splitsCluster(rest, c)) {
                    c -= 1;
                }
                if c > 0 { c } else { rest.chars().next().map_or(rest.len(), char::len_utf8) }
            });
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    out
}

/// 文本是否适合在 Claude Code 中走「单行短粘贴 + `Ctrl+J` 换行」模式：
/// 多行或超过单块 600 UTF-16 单元，且总行数与总长度在常规手输范围内（避免超大日志撑爆终端渲染）。
pub(crate) fn shouldUseClaudeInline(text: &str) -> bool {
    let mut lines = 1usize;
    let mut utf16 = 0usize;
    for c in text.chars() {
        if c == '\n' {
            lines += 1;
            if lines > claudeInlineMaxLines {
                return false;
            }
        }
        utf16 += c.len_utf16();
        if utf16 > claudeInlineMaxUtf16 {
            return false;
        }
    }
    lines > 1 || utf16 > claudeInlineChunkUtf16Max
}

/// 编码为 Claude Code 的逐行内联序列：每行切成不超 600 UTF-16 单元的 bracketed paste，行间以 `0x0a`（`Ctrl+J`）换行。
pub(crate) fn encodeClaudeInline(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() + 32);
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            bytes.push(b'\n');
        }
        if line.is_empty() {
            continue;
        }
        for chunk in splitInlineChunks(line, claudeInlineChunkUtf16Max) {
            bytes.extend_from_slice(b"\x1b[200~");
            bytes.extend_from_slice(chunk.as_bytes());
            bytes.extend_from_slice(b"\x1b[201~");
        }
    }
    bytes
}

/// 回显核对用的末尾片段：去空白后的最后若干个字符。
pub(crate) fn tailKey(segment: &str) -> String {
    let chars: Vec<char> = segment.chars().filter(|c| !c.is_whitespace()).collect();
    chars[chars.len().saturating_sub(24)..].iter().collect()
}

/// 去掉全部空白，用于屏幕回显与会话记录的宽松比对。
pub(crate) fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 方向键、翻页与取消类按键不改变对话框的选择结果，其余按键视为确认类（设计 §5.6）。
pub(crate) fn isNavKey(name: &str) -> bool {
    matches!(name, "Up" | "Down" | "Left" | "Right" | "Tab" | "Shift+Tab" | "Home" | "End" | "PageUp" | "PageDown" | "Escape" | "Ctrl+C")
}

/// 语义按键转标准 xterm 序列；`appCursor` 为远端开启了应用光标键模式。未知按键返回 `None`。
pub(crate) fn keyBytes(name: &str, appCursor: bool) -> Option<&'static [u8]> {
    let arrow = |normal: &'static [u8], app: &'static [u8]| if appCursor { app } else { normal };
    Some(match name {
        "Enter" => b"\r",
        "Tab" => b"\t",
        "Shift+Tab" => b"\x1b[Z",
        "Escape" => b"\x1b",
        "Backspace" => b"\x7f",
        "Up" => arrow(b"\x1b[A", b"\x1bOA"),
        "Down" => arrow(b"\x1b[B", b"\x1bOB"),
        "Right" => arrow(b"\x1b[C", b"\x1bOC"),
        "Left" => arrow(b"\x1b[D", b"\x1bOD"),
        "Home" => arrow(b"\x1b[H", b"\x1bOH"),
        "End" => arrow(b"\x1b[F", b"\x1bOF"),
        "PageUp" => b"\x1b[5~",
        "PageDown" => b"\x1b[6~",
        "Ctrl+C" => b"\x03",
        "Ctrl+D" => b"\x04",
        "Ctrl+K" => b"\x0b",
        "Ctrl+L" => b"\x0c",
        "Ctrl+U" => b"\x15",
        "Ctrl+Z" => b"\x1a",
        "Alt+J" => b"\x1bj",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claudeInlineThresholds() {
        assert!(!shouldUseClaudeInline("单行短消息"));
        assert!(shouldUseClaudeInline("第一行\n第二行"));
        assert!(shouldUseClaudeInline(&"字".repeat(601)));
        assert!(!shouldUseClaudeInline(&vec!["x"; 81].join("\n")));
        assert!(!shouldUseClaudeInline(&"a".repeat(8001)));
    }

    #[test]
    fn claudeInlineEncoding() {
        let encoded = encodeClaudeInline("第一行\n\n\t第二行\n第三行");
        assert_eq!(encoded, b"\x1b[200~\xe7\xac\xac\xe4\xb8\x80\xe8\xa1\x8c\x1b[201~\n\n\x1b[200~\t\xe7\xac\xac\xe4\xba\x8c\xe8\xa1\x8c\x1b[201~\n\x1b[200~\xe7\xac\xac\xe4\xb8\x89\xe8\xa1\x8c\x1b[201~");
        // 前导换行（guardLeading）与尾部空行不生成多余的空粘贴包裹
        assert_eq!(encodeClaudeInline("\n/help\n"), b"\n\x1b[200~/help\x1b[201~\n");
        // 超 600 UTF-16 的单行切分为多段短粘贴且保留全部字符、不拆组合字符簇
        let longLine = format!("{}👨‍👩‍👧‍👦{}", "测".repeat(598), "末".repeat(50));
        let bytes = encodeClaudeInline(&longLine);
        let decoded = String::from_utf8(bytes).unwrap();
        let parts: Vec<&str> = decoded
            .split("\x1b[201~")
            .filter(|p| !p.is_empty())
            .map(|p| p.strip_prefix("\x1b[200~").expect("paste prefix"))
            .collect();
        assert!(parts.len() >= 2);
        assert!(parts.iter().all(|p| !p.contains('\n') && p.encode_utf16().count() <= claudeInlineChunkUtf16Max));
        assert_eq!(parts.concat(), longLine);
    }
}
