//! 终端屏幕模型：`vt100` 网格 + 查询应答器 + 「自上次清屏以来绘制的文字」扫描器（设计 §4.3）。

use std::num::NonZeroU16;
use std::time::{Duration, Instant};

/// 回滚行数（普通终端，设计 §4.3）。
const scrollbackRows: usize = 2000;
/// `plain` 视图最多保留的字节数，超出时丢弃最旧的一半。
const plainCapBytes: usize = 256 * 1024;
/// 清屏标记后无新绘制满此时长，`seen` 视图改取当前屏。
const seenQuietAfterClear: Duration = Duration::from_millis(1500);

/// 主设备属性应答：VT220 级（62）、支持 ANSI 颜色（22）。与常见 xterm 兼容终端一致，保守不声明 sixel 等能力。
const da1Reply: &[u8] = b"\x1b[?62;22c";
/// 次级设备属性应答：类型 1（VT220 系）、固件版本 10、ROM 0。
const da2Reply: &[u8] = b"\x1b[>1;10;0c";

/// `vt100` 回调：只回答光标位置与设备属性查询（唯一应答者），其余回读类查询（标题、颜色、窗口尺寸等）一律不答。
/// 回调在 `process` 过程中触发，此刻的网格正好是查询之前所有字节处理后的状态。
#[derive(Default)]
pub(crate) struct Responder {
    replies: Vec<u8>,
}

fn firstParam(params: &[&[u16]]) -> Option<u16> {
    params.first().and_then(|p| p.first().copied())
}

impl Responder {
    fn cursorReport(&mut self, screen: &vt100::Screen, decPrivate: bool) {
        let (row, col) = screen.cursor_position();
        let mark = if decPrivate { "?" } else { "" };
        let text = format!("\x1b[{mark}{};{}R", row as u32 + 1, col as u32 + 1);
        self.replies.extend_from_slice(text.as_bytes());
    }
}

impl vt100::Callbacks for Responder {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        if i2.is_some() {
            return;
        }
        let first = firstParam(params);
        match (i1, c) {
            (None, 'n') if first == Some(6) => self.cursorReport(screen, false),
            (Some(b'?'), 'n') if first == Some(6) => self.cursorReport(screen, true),
            (None, 'c') if matches!(first, None | Some(0)) => self.replies.extend_from_slice(da1Reply),
            (Some(b'>'), 'c') if matches!(first, None | Some(0)) => self.replies.extend_from_slice(da2Reply),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanMode {
    Ground,
    Esc,
    EscInter,
    Csi,
    Str,
    StrEsc,
}

/// 去转义的文字扫描器：识别清屏标记（`CSI 2J` / `CSI 3J`、`ESC c`、备用屏幕切换）并清空已累计文字，
/// 同时跟踪 DEC 同步输出帧（`CSI ? 2026 h` … `l`），供实时层避开 Ink / tmux 半帧重绘。
struct PlainScanner {
    mode: ScanMode,
    csi: Vec<u8>,
    bytes: Vec<u8>,
    clearedAt: Option<Instant>,
    syncSince: Option<Instant>,
}

fn hasPrivateParam(params: &[u8], target: &[u8]) -> bool {
    let Some(rest) = params.strip_prefix(b"?") else { return false };
    rest.split(|&b| b == b';').any(|part| part == target)
}

impl PlainScanner {
    fn new() -> Self {
        Self { mode: ScanMode::Ground, csi: Vec::new(), bytes: Vec::new(), clearedAt: None, syncSince: None }
    }

    fn clear(&mut self, now: Instant) {
        self.bytes.clear();
        self.clearedAt = Some(now);
        self.syncSince = None;
    }

    fn feed(&mut self, data: &[u8], now: Instant) {
        for &b in data {
            self.step(b, now);
        }
        if self.bytes.len() > plainCapBytes {
            self.bytes.drain(..plainCapBytes / 2);
        }
    }

    fn step(&mut self, b: u8, now: Instant) {
        match self.mode {
            ScanMode::Ground => self.ground(b),
            ScanMode::Esc => self.esc(b, now),
            ScanMode::EscInter => {
                if !(0x20..=0x2f).contains(&b) {
                    self.mode = ScanMode::Ground;
                }
            }
            ScanMode::Csi => self.csiByte(b, now),
            ScanMode::Str => match b {
                0x07 => self.mode = ScanMode::Ground,
                0x1b => self.mode = ScanMode::StrEsc,
                _ => {}
            },
            ScanMode::StrEsc => self.mode = if b == b'\\' { ScanMode::Ground } else { ScanMode::Esc },
        }
    }

    fn ground(&mut self, b: u8) {
        match b {
            0x1b => self.mode = ScanMode::Esc,
            b'\n' | b'\t' => self.bytes.push(b),
            0x20..=0x7e | 0x80..=0xff => self.bytes.push(b),
            _ => {}
        }
    }

    fn esc(&mut self, b: u8, now: Instant) {
        self.mode = match b {
            b'[' => {
                self.csi.clear();
                ScanMode::Csi
            }
            b']' | b'P' | b'X' | b'^' | b'_' => ScanMode::Str,
            b'c' => {
                self.clear(now);
                ScanMode::Ground
            }
            0x20..=0x2f => ScanMode::EscInter,
            0x1b => ScanMode::Esc,
            _ => ScanMode::Ground,
        };
    }

    fn csiByte(&mut self, b: u8, now: Instant) {
        match b {
            0x40..=0x7e => {
                self.csiFinal(b, now);
                self.mode = ScanMode::Ground;
            }
            0x1b => self.mode = ScanMode::Esc,
            _ => {
                if self.csi.len() < 64 {
                    self.csi.push(b);
                }
            }
        }
    }

    fn csiFinal(&mut self, fin: u8, now: Instant) {
        let params = self.csi.as_slice();
        let eraseAll = fin == b'J' && (params == b"2" || params == b"3");
        let altSwitch = matches!(fin, b'h' | b'l')
            && [&b"?1049"[..], b"?1047", b"?47"].contains(&params);
        let sync2026 = hasPrivateParam(params, b"2026");
        if eraseAll || altSwitch {
            self.clear(now);
        }
        if sync2026 {
            match fin {
                b'h' => self.syncSince = Some(now),
                b'l' => self.syncSince = None,
                _ => {}
            }
        }
    }
}

/// 当前屏视图（`now`）。行列与光标坐标均从 0 起算。
#[derive(Clone, Debug)]
pub struct ScreenNow {
    pub contents: String,
    pub cursorRow: u16,
    pub cursorCol: u16,
    pub cursorHidden: bool,
    pub alternateScreen: bool,
    pub cols: u16,
    pub rows: u16,
    pub frameSeq: u64,
}

/// 以 `[数字/数字]` 结尾。
fn isPositionMark(row: &str) -> bool {
    let Some(body) = row.strip_suffix(']') else { return false };
    let Some((_, mark)) = body.rsplit_once('[') else { return false };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    mark.split_once('/').is_some_and(|(at, total)| digits(at) && digits(total))
}

/// 一个终端的屏幕：网格、应答、文字扫描与 `frameSeq`。
pub(crate) struct Screen {
    parser: vt100::Parser<Responder>,
    plain: PlainScanner,
    pub(crate) frameSeq: u64,
}

fn nonZero(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v.max(1)).unwrap_or(NonZeroU16::MIN)
}

impl Screen {
    pub(crate) fn new(cols: u16, rows: u16) -> Self {
        let parser = vt100::Parser::new_with_callbacks(nonZero(rows), nonZero(cols), scrollbackRows, Responder::default());
        Self { parser, plain: PlainScanner::new(), frameSeq: 0 }
    }

    /// 处理一段输出，返回需要写回 PTY 的应答字节（可能为空）。
    pub(crate) fn process(&mut self, data: &[u8]) -> Vec<u8> {
        self.parser.process(data);
        self.plain.feed(data, Instant::now());
        self.frameSeq += 1;
        std::mem::take(&mut self.parser.callbacks_mut().replies)
    }

    pub(crate) fn resize(&mut self, cols: u16, rows: u16) {
        self.parser.set_size(nonZero(rows), nonZero(cols));
        self.frameSeq += 1;
    }

    pub(crate) fn bump(&mut self) {
        self.frameSeq += 1;
    }

    pub(crate) fn now(&self) -> ScreenNow {
        let screen = self.parser.screen();
        let (row, col) = screen.cursor_position();
        let (rows, cols) = screen.size();
        ScreenNow {
            contents: screen.contents(),
            cursorRow: row,
            cursorCol: col,
            cursorHidden: screen.hide_cursor(),
            alternateScreen: screen.alternate_screen(),
            cols: cols.get(),
            rows: rows.get(),
            frameSeq: self.frameSeq,
        }
    }

    pub(crate) fn plain(&self) -> String {
        String::from_utf8_lossy(&self.plain.bytes).into_owned()
    }

    /// `plain`；若清屏标记后 1.5 秒内没有新绘制则取 `now`（按键被忽略、不会再画任何东西的情形）。
    pub(crate) fn seen(&self) -> String {
        let plain = self.plain();
        let quiet = self.plain.clearedAt.is_some_and(|t| t.elapsed() >= seenQuietAfterClear);
        if plain.trim().is_empty() && quiet { self.parser.screen().contents() } else { plain }
    }

    /// 快照字节：写入刚 `reset()` 且尺寸相同的 xterm.js 后，还原屏幕、属性、光标位置与可见性、输入模式。
    /// `state_formatted` 已含清屏、逐行内容、光标与属性、应用键盘/光标键、括号粘贴与鼠标模式；
    /// 备用屏幕时先进入备用屏幕（`vt100` 只提供当前活动网格，主屏内容与回滚不在快照内）。
    pub(crate) fn snapshotBytes(&self) -> Vec<u8> {
        let screen = self.parser.screen();
        let mut out = String::new();
        if screen.alternate_screen() {
            out.push_str("\x1b[?1049h");
        }
        out.push_str(&screen.state_formatted());
        out.into_bytes()
    }

    /// 受管 tmux 停在回滚模式（copy mode）：tmux 在首行贴最右端画出 `[当前行/历史行数]`。只对 tmux 终端有意义；
    /// 偶有程序自己在首行最右端写出同样形状的文字时会误判，后果只是少看一帧、多发一个无害的退出键。
    pub(crate) fn tmuxScrollback(&self) -> bool {
        let screen = self.parser.screen();
        let cols = screen.size().1.get();
        let flush = screen.cell(0, cols - 1).is_some_and(|cell| cell.contents() == "]");
        flush && screen.rows(0, cols).next().is_some_and(|row| isPositionMark(row.trim_end()))
    }

    /// 远端程序是否开启了 bracketed paste（`?2004`）。
    pub(crate) fn bracketedPaste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }

    /// 远端程序是否开启了应用光标键模式。
    pub(crate) fn applicationCursor(&self) -> bool {
        self.parser.screen().application_cursor()
    }

    /// 回滚区中最近 `rows` 行（自旧到新），不含当前屏；取完后恢复回滚偏移。
    pub(crate) fn scrollbackLines(&mut self, rows: usize) -> Vec<String> {
        let height = self.parser.screen().size().0.get() as usize;
        let screen = self.parser.screen_mut();
        let mut offset = rows.min(screen.scrollback_len());
        let mut out = Vec::new();
        while offset > 0 {
            screen.set_scrollback(offset);
            let page = offset.min(height);
            out.extend(screen.rows(0, u16::MAX).take(page).map(|r| r.trim_end().to_owned()));
            offset -= page;
        }
        screen.set_scrollback(0);
        out
    }

    /// 远端 TUI 正处在 DEC 同步输出帧（`CSI ? 2026 h` 与 `l` 之间）且尚未超过安全上限。
    pub(crate) fn inSyncUpdate(&self, maxAge: Duration) -> bool {
        self.plain.syncSince.is_some_and(|since| since.elapsed() < maxAge)
    }

    pub(crate) fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.parser.screen().size();
        (cols.get(), rows.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracksDecSyncUpdateFrames() {
        let mut screen = Screen::new(80, 24);
        let limit = Duration::from_secs(1);
        assert!(!screen.inSyncUpdate(limit));
        screen.process(b"\x1b[?2026hhello");
        assert!(screen.inSyncUpdate(limit));
        screen.process(b" world\x1b[?2026l");
        assert!(!screen.inSyncUpdate(limit));
        // 组合私有参数与全复位
        screen.process(b"\x1b[?2004;2026hpartial");
        assert!(screen.inSyncUpdate(limit));
        screen.process(b"\x1bc");
        assert!(!screen.inSyncUpdate(limit));
    }
}
