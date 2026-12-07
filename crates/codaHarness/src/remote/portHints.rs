//! 终端输出中的本机端口提示（设计 §4.1 第 4 项）：从输出里识别 `localhost:<port>`、`127.0.0.1:<port>`、
//! `0.0.0.0:<port>`、`[::1]:<port>`，每个终端同一端口只提示一次。扫描前先去掉终端转义序列，
//! 并跨输出分片保留一小段文字，使被分片切开的地址仍能识别。

use std::collections::HashSet;

/// 滚动窗口保留的字符数（足以覆盖带协议头的地址）。
const windowChars: usize = 160;
/// 提示文字的最大长度。
const hintMaxChars: usize = 80;
const hostMarkers: [&str; 4] = ["localhost:", "127.0.0.1:", "0.0.0.0:", "[::1]:"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum EscState {
    Plain,
    /// 刚收到 ESC。
    Esc,
    /// CSI：直到终止字节 `@`–`~`。
    Csi,
    /// OSC / DCS 等字符串：直到 BEL 或 ST。
    Str,
    /// 字符串内收到 ESC，等待 `\`。
    StrEsc,
}

/// 单个终端的端口提示扫描器。
pub(crate) struct PortHintScanner {
    state: EscState,
    window: String,
    seen: HashSet<u16>,
}

impl PortHintScanner {
    pub(crate) fn new() -> Self {
        Self { state: EscState::Plain, window: String::new(), seen: HashSet::new() }
    }

    /// 喂入一段输出，返回新发现的 `(端口, 文字)`。
    pub(crate) fn feed(&mut self, data: &[u8]) -> Vec<(u16, String)> {
        for &byte in data {
            self.step(byte);
        }
        self.trimWindow();
        self.scan()
    }

    fn step(&mut self, byte: u8) {
        match self.state {
            EscState::Plain => self.plain(byte),
            EscState::Esc => {
                self.state = match byte {
                    b'[' => EscState::Csi,
                    b']' | b'P' | b'_' | b'^' | b'X' => EscState::Str,
                    0x20..=0x2f => EscState::Esc,
                    _ => EscState::Plain,
                }
            }
            EscState::Csi => {
                if (0x40..=0x7e).contains(&byte) {
                    self.state = EscState::Plain;
                }
            }
            EscState::Str => match byte {
                0x07 => self.state = EscState::Plain,
                0x1b => self.state = EscState::StrEsc,
                _ => {}
            },
            EscState::StrEsc => self.state = if byte == b'\\' { EscState::Plain } else { EscState::Str },
        }
    }

    fn plain(&mut self, byte: u8) {
        match byte {
            0x1b => self.state = EscState::Esc,
            b'\n' | b'\r' | b'\t' => self.window.push(' '),
            0x20..=0x7e => self.window.push(char::from(byte)),
            // 非 ASCII 与其他控制字符一律当作分隔
            _ => self.window.push(' '),
        }
    }

    fn trimWindow(&mut self) {
        if self.window.len() > windowChars * 2 {
            let cut = self.window.len() - windowChars;
            self.window.drain(..cut);
        }
    }

    fn scan(&mut self) -> Vec<(u16, String)> {
        let mut found = Vec::new();
        for (port, text) in matches(&self.window) {
            if self.seen.insert(port) {
                found.push((port, text));
            }
        }
        found
    }
}

/// 在窗口文字中找出全部「主机标记 + 端口」；端口后必须跟非数字字符（避免把还没收全的端口当成完整端口）。
fn matches(window: &str) -> Vec<(u16, String)> {
    let bytes = window.as_bytes();
    let mut out = Vec::new();
    for marker in hostMarkers {
        let mut from = 0;
        while let Some(pos) = window[from..].find(marker) {
            let start = from + pos;
            from = start + marker.len();
            if !leftBoundaryOk(bytes, start) {
                continue;
            }
            if let Some((port, end)) = readPort(bytes, from) {
                out.push((port, hintText(window, start, end)));
            }
        }
    }
    out
}

fn leftBoundaryOk(bytes: &[u8], start: usize) -> bool {
    start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || matches!(bytes[start - 1], b'.' | b'-' | b'_'))
}

/// 读取端口数字：1–5 位、值在 1–65535，且后面紧跟一个非数字字符。
fn readPort(bytes: &[u8], from: usize) -> Option<(u16, usize)> {
    let digits = bytes[from..].iter().take_while(|b| b.is_ascii_digit()).count();
    let end = from + digits;
    if digits == 0 || digits > 5 || end >= bytes.len() {
        return None;
    }
    let port: u32 = std::str::from_utf8(&bytes[from..end]).ok()?.parse().ok()?;
    (1..=65535).contains(&port).then_some((port as u16, end))
}

/// 提示文字：向前带上 `http://` / `https://` 协议头（若有）。
fn hintText(window: &str, start: usize, end: usize) -> String {
    let head = &window[..start];
    let from = ["https://", "http://"].iter().find(|scheme| head.ends_with(*scheme)).map_or(start, |scheme| start - scheme.len());
    window[from..end].chars().take(hintMaxChars).collect()
}
