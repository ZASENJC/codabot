//! 发送流水线的纯文本工具（设计 §5.4）：输入清洗、开头防误解、分段与语义按键转译。

/// 单段粘贴的上限：UTF-16 长度、字节与换行数。
const segUtf16Max: usize = 16_000;
const segBytesMax: usize = 24 * 1024;
const segNewlinesMax: usize = 400;
/// `key` 动作的 `repeat` 上限。
pub(crate) const repeatMax: u32 = 100;
/// 图片文件名后缀：以它结尾的行不在其后切段。
const imageSuffixes: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp"];

fn isBidi(c: char) -> bool {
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
        "Ctrl+L" => b"\x0c",
        "Ctrl+U" => b"\x15",
        "Ctrl+Z" => b"\x1a",
        _ => return None,
    })
}
