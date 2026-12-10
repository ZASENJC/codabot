//! 客户端诊断日志（设计见 `docs/diagnosticLogDesign.md`）。
//!
//! - 主进程 `init()`：`tracing` 事件与三方 `log` 记录统一脱敏后进有界队列，由单独的写盘线程写入
//!   `<data>/logs/<日期>.log`；队列满时丢弃并计数，绝不阻塞调用方。每个日志文件只有一个写入进程。
//! - worker 子进程 `initStderr()`：同格式的行只写 stderr，由父进程 `forwardStderr()` 接管写入主日志。
//! - 更新助手 `appendUpdateLog()`：按外壳传入的路径直接追加 `update.log`。
//!
//! 只把 `coda_` 开头的模块视为自有模块（`info` 起记录）；三方库只记 `warn` 以上，避免对话内容经三方库进日志。
#![allow(non_snake_case, non_upper_case_globals)]

use std::{
    fmt::{self, Write as _},
    fs,
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicI64, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    time::{Duration, Instant},
};
use tracing::{
    Event, Id, Metadata, Subscriber,
    field::{Field, Visit},
    level_filters::LevelFilter,
    span,
    subscriber::Interest,
};

const queueCapacity: usize = 8192;
const maxFileBytes: u64 = 10 * 1024 * 1024;
const keepDays: i64 = 7;
const maxLineBytes: usize = 8 * 1024;
const verboseMs: i64 = 24 * 60 * 60 * 1000;
const updateLogBytes: u64 = 1024 * 1024;
const workerLinesPerMinute: u32 = 200;
const workerLineBytes: usize = 4 * 1024;
const panicPayloadChars: usize = 160;
const reopenDelay: Duration = Duration::from_secs(30);
/// 桌面日志总量上限。
pub const desktopTotalBytes: u64 = 50 * 1024 * 1024;
/// Android 日志总量上限。
pub const mobileTotalBytes: u64 = 20 * 1024 * 1024;
/// 外壳传给更新助手的 `update.log` 绝对路径。
pub const updateLogEnv: &str = "CODA_UPDATE_LOG";
const updateLogName: &str = "update.log";
const updateLogOldName: &str = "update.1.log";
const runningName: &str = "running.json";
const verboseName: &str = "verbose.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "ERROR" => Self::Error,
            "WARN" => Self::Warn,
            "INFO" => Self::Info,
            "DEBUG" => Self::Debug,
            _ => return None,
        })
    }

    fn fromTracing(level: &tracing::Level) -> Self {
        match *level {
            tracing::Level::ERROR => Self::Error,
            tracing::Level::WARN => Self::Warn,
            tracing::Level::INFO => Self::Info,
            _ => Self::Debug,
        }
    }
}

pub struct Options {
    /// 日志目录（`<data>/logs`）。
    pub dir: PathBuf,
    /// 用户主目录：导出与随反馈发送时替换为 `~`。
    pub home: Option<PathBuf>,
    pub totalBytes: u64,
    /// 开发构建：自有模块默认 `debug`，并同时输出到终端。
    pub development: bool,
    /// 记录运行中标记，用于发现上次异常退出（Android 进程常被系统回收，不启用）。
    pub trackExit: bool,
    pub version: String,
}

#[derive(Clone, Debug)]
pub struct PreviousRun {
    pub version: String,
    pub startedAt: i64,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub at: i64,
    pub level: Level,
    pub source: String,
    pub target: String,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub bytes: u64,
    pub files: usize,
    pub verboseUntil: Option<i64>,
}

struct FileMode {
    dir: PathBuf,
    home: Option<PathBuf>,
    sender: SyncSender<Msg>,
    mirror: bool,
    trackExit: bool,
    previous: Mutex<Option<PreviousRun>>,
}

enum Mode {
    File(FileMode),
    Stderr,
}

struct Shared {
    mode: Mode,
    baseDebug: bool,
    verboseUntil: AtomicI64,
    dropped: AtomicU64,
}

enum Msg {
    Line(String),
    Flush(SyncSender<()>),
    Clear(SyncSender<io::Result<()>>),
}

static shared: OnceLock<Shared> = OnceLock::new();
static nextSpan: AtomicU64 = AtomicU64::new(1);

fn nowMs() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn ownTarget(target: &str) -> bool {
    target.starts_with("coda_")
}

fn allows(level: Level, own: bool) -> bool {
    match level {
        Level::Error | Level::Warn => true,
        Level::Info => own,
        Level::Debug => own && debugEnabled(),
    }
}

fn debugEnabled() -> bool {
    shared
        .get()
        .is_some_and(|s| s.baseDebug || s.verboseUntil.load(Ordering::Relaxed) > nowMs())
}

/// 主进程初始化：建日志目录与写盘线程，接管 `tracing` 与 `log`，装 panic 钩子；重复调用返回错误。
pub fn init(options: Options) -> io::Result<()> {
    fs::create_dir_all(&options.dir)?;
    let (sender, receiver) = mpsc::sync_channel(queueCapacity);
    let verboseUntil = readVerbose(&options.dir).unwrap_or(0);
    let state = Shared {
        mode: Mode::File(FileMode {
            dir: options.dir.clone(),
            home: options.home,
            sender,
            mirror: options.development,
            trackExit: options.trackExit,
            previous: Mutex::new(None),
        }),
        baseDebug: options.development
            || std::env::var("CODA_LOG").is_ok_and(|v| v.trim().eq_ignore_ascii_case("debug")),
        verboseUntil: AtomicI64::new(verboseUntil),
        dropped: AtomicU64::new(0),
    };
    if shared.set(state).is_err() {
        return Err(io::Error::other("诊断日志已初始化"));
    }
    let dir = options.dir.clone();
    let totalBytes = options.totalBytes;
    std::thread::Builder::new()
        .name("codaLogWriter".into())
        .spawn(move || writerLoop(dir, totalBytes, receiver))?;
    install();
    if options.trackExit {
        let marker = options.dir.join(runningName);
        if let Some(previous) = readPrevious(&marker) {
            submit(
                Level::Warn,
                "rust",
                "coda_core::diagnostics",
                &format!(
                    "上次没有正常退出 version={} startedAt={}",
                    previous.version,
                    formatTime(previous.startedAt)
                ),
            );
            if let Some(Mode::File(file)) = shared.get().map(|s| &s.mode) {
                *file.previous.lock().unwrap() = Some(previous);
            }
        }
        let body = serde_json::json!({
            "pid": std::process::id(),
            "version": options.version,
            "startedAt": nowMs(),
        });
        let _ = fs::write(&marker, body.to_string());
    }
    Ok(())
}

/// worker 子进程：只把日志行写到 stderr，交给父进程的 `forwardStderr()`。
pub fn initStderr() {
    let state = Shared {
        mode: Mode::Stderr,
        baseDebug: false,
        verboseUntil: AtomicI64::new(0),
        dropped: AtomicU64::new(0),
    };
    if shared.set(state).is_ok() {
        install();
    }
}

fn install() {
    let _ = tracing::subscriber::set_global_default(Sink);
    if log::set_logger(&logBridge).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("（非文字 panic）");
        let payload = panicSummary(payload);
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let mut message = format!(
            "线程 {} panic：{payload} at {location}",
            thread.name().unwrap_or("未命名")
        );
        if debugEnabled() {
            let _ = write!(message, "\n{}", std::backtrace::Backtrace::force_capture());
        }
        submitPanic(&message);
        // worker 的 stderr 由父进程转写；默认钩子会再打一遍同样的内容，worker 里不再调用。
        if fileMode().is_some() {
            flushWithin(Duration::from_secs(1));
            previous(info);
        }
    }));
}

/// panic 消息只留开头：切片越界的消息会带上被切的字符串（`… of `<原文>``），
/// `unwrap()` 会带上错误的 Debug 输出，都可能含文档内容（§5.2）。详细日志开启时保留全文。
fn panicSummary(payload: &str) -> String {
    if debugEnabled() {
        return payload.to_owned();
    }
    let head = payload.split(" of `").next().unwrap_or(payload);
    let mut summary: String = head.chars().take(panicPayloadChars).collect();
    if summary.len() < payload.len() {
        summary.push('…');
    }
    summary
}

/// panic 行最重要：队列满时最多等 1 秒（panic 发生在写盘线程时到时放弃）。
fn submitPanic(message: &str) {
    let Some(file) = fileMode() else {
        return submit(Level::Error, "rust", "panic", message);
    };
    let mut line = compose(Level::Error, "rust", "panic", message);
    if file.mirror {
        let _ = io::stderr().write_all(format!("{line}\n").as_bytes());
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match file.sender.try_send(Msg::Line(line)) {
            Err(TrySendError::Full(Msg::Line(back))) if Instant::now() < deadline => {
                line = back;
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => return,
        }
    }
}

/// 写入一条来自前端、worker 或其他非 `tracing` 来源的日志。
pub fn record(level: Level, source: &str, target: &str, message: &str) {
    submit(level, source, target, message);
}

fn submit(level: Level, source: &str, target: &str, message: &str) {
    let Some(state) = shared.get() else {
        return;
    };
    match &state.mode {
        Mode::Stderr => {
            let mut line = format!("{} {} ", level.label(), token(target));
            pushEscaped(&mut line, message);
            let mut line = clipBytes(&redactLine(&line), maxLineBytes);
            line.push('\n');
            let _ = io::stderr().write_all(line.as_bytes());
        }
        Mode::File(file) => {
            let line = compose(level, source, target, message);
            if file.mirror {
                let _ = io::stderr().write_all(format!("{line}\n").as_bytes());
            }
            if let Err(TrySendError::Full(_)) = file.sender.try_send(Msg::Line(line)) {
                state.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn token(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_whitespace() || c.is_control() { '_' } else { c })
        .collect();
    if cleaned.is_empty() { "-".into() } else { cleaned }
}

fn formatTime(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
                .to_string()
        })
        .unwrap_or_else(|| ms.to_string())
}

fn compose(level: Level, source: &str, target: &str, message: &str) -> String {
    let mut line = format!(
        "{} {} {} {} ",
        formatTime(nowMs()),
        level.label(),
        token(source),
        token(target)
    );
    pushEscaped(&mut line, message);
    // 先脱敏再截断：截断会把令牌切到低于匹配所需的长度。
    clipBytes(&redactLine(&line), maxLineBytes)
}

/// 一条事件恒为一行：换行转义为 `\n`，其余控制字符换成空格。
fn pushEscaped(out: &mut String, text: &str) {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            '\n' => out.push_str("\\n"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
}

fn clipBytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// 写盘前统一脱敏：凭据形态、URL 账密与查询串、敏感键名的值。规则匹配不保证覆盖所有写法。
pub fn redactLine(line: &str) -> String {
    redactKeyValues(&redactUrls(&crate::redact::redactTokens(line)))
}

fn redactUrls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(index) = ["http://", "https://"]
        .iter()
        .filter_map(|p| rest.find(p))
        .min()
    {
        out.push_str(&rest[..index]);
        let url = &rest[index..];
        let end = url
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`' | ')' | ']' | '}'))
            .unwrap_or(url.len());
        let (link, tail) = url.split_at(end);
        let scheme = link.find("://").map_or(0, |i| i + 3);
        let authorityEnd = link[scheme..]
            .find(['/', '?', '#'])
            .map_or(link.len(), |i| scheme + i);
        out.push_str(&link[..scheme]);
        let authority = &link[scheme..authorityEnd];
        out.push_str(authority.rsplit_once('@').map_or(authority, |(_, host)| host));
        let path = &link[authorityEnd..];
        match path.find('?') {
            Some(q) => {
                out.push_str(&path[..q]);
                out.push_str("?[REDACTED]");
            }
            None => out.push_str(path),
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

// 与白皮书 §4.4 的敏感键名规则一致：按后缀匹配，`token` 只整词匹配。
const sensitiveSuffixes: &[&str] = &[
    "apikey", "api_key", "api-key", "api.key", "accesstoken", "access_token", "access-token",
    "access.token", "refreshtoken", "refresh_token", "refresh-token", "refresh.token", "password",
    "passwd", "secret", "authorization", "cookie",
];

fn sensitiveKey(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key == "token" || sensitiveSuffixes.iter().any(|suffix| key.ends_with(suffix))
}

fn redactKeyValues(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        if !matches!(bytes[i], b'=' | b':') {
            i += 1;
            continue;
        }
        let mut keyEnd = i;
        if keyEnd > 0 && matches!(bytes[keyEnd - 1], b'"' | b'\'') {
            keyEnd -= 1;
        }
        let mut keyStart = keyEnd;
        while keyStart > 0
            && (bytes[keyStart - 1].is_ascii_alphanumeric()
                || matches!(bytes[keyStart - 1], b'_' | b'-' | b'.'))
        {
            keyStart -= 1;
        }
        if keyStart == keyEnd || !sensitiveKey(&input[keyStart..keyEnd]) {
            i += 1;
            continue;
        }
        let headerLike = bytes[i] == b':' && {
            let key = input[keyStart..keyEnd].to_ascii_lowercase();
            key.ends_with("authorization") || key.ends_with("cookie")
        };
        let mut start = i + 1;
        while start < bytes.len() && bytes[start] == b' ' {
            start += 1;
        }
        let quote = bytes.get(start).copied().filter(|b| matches!(b, b'"' | b'\''));
        let valueStart = if quote.is_some() { start + 1 } else { start };
        let valueEnd = match quote {
            Some(q) => input[valueStart..]
                .find(q as char)
                .map_or(bytes.len(), |p| valueStart + p),
            None if headerLike => bytes.len(),
            None => input[valueStart..]
                .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '&' | '}' | ']' | ')'))
                .map_or(bytes.len(), |p| valueStart + p),
        };
        let value = &input[valueStart..valueEnd];
        if value.is_empty() || value == crate::redact::redactedMarker {
            i = valueEnd.max(i + 1);
            continue;
        }
        out.push_str(&input[copied..valueStart]);
        out.push_str(crate::redact::redactedMarker);
        copied = valueEnd;
        i = valueEnd.max(i + 1);
    }
    out.push_str(&input[copied..]);
    out
}

struct Writer {
    dir: PathBuf,
    totalBytes: u64,
    file: Option<BufWriter<fs::File>>,
    current: Option<PathBuf>,
    day: String,
    part: u32,
    size: u64,
    retryAt: Option<Instant>,
}

fn today() -> String {
    chrono::Local::now().format("%Y%m%d").to_string()
}

fn fileName(day: &str, part: u32) -> String {
    if part == 0 {
        format!("{day}.log")
    } else {
        format!("{day}.{part}.log")
    }
}

/// 解析 `<日期>.log` 与 `<日期>.<序号>.log`。
fn parseName(name: &str) -> Option<(String, u32)> {
    let stem = name.strip_suffix(".log")?;
    let (day, part) = match stem.split_once('.') {
        Some((day, part)) => (day, part.parse().ok().filter(|p| *p > 0)?),
        None => (stem, 0),
    };
    (day.len() == 8 && day.bytes().all(|b| b.is_ascii_digit())).then(|| (day.to_owned(), part))
}

/// 按（日期，序号）从旧到新列出主日志文件。
fn dayFiles(dir: &Path) -> Vec<(String, u32, PathBuf, u64)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (day, part) = parseName(&name)?;
            let meta = entry.metadata().ok().filter(fs::Metadata::is_file)?;
            Some((day, part, entry.path(), meta.len()))
        })
        .collect();
    files.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    files
}

fn updateFiles(dir: &Path) -> Vec<(PathBuf, u64)> {
    [updateLogOldName, updateLogName]
        .iter()
        .filter_map(|name| {
            let path = dir.join(name);
            let meta = fs::metadata(&path).ok().filter(fs::Metadata::is_file)?;
            Some((path, meta.len()))
        })
        .collect()
}

impl Writer {
    fn write(&mut self, line: &str) {
        let day = today();
        if self.file.is_none() || day != self.day || self.size >= maxFileBytes {
            if self.retryAt.is_some_and(|at| Instant::now() < at) && day == self.day {
                return;
            }
            self.rotate(day);
        }
        if let Some(file) = &mut self.file
            && file
                .write_all(line.as_bytes())
                .and_then(|_| file.write_all(b"\n"))
                .is_ok()
        {
            self.size += line.len() as u64 + 1;
        }
    }

    fn rotate(&mut self, day: String) {
        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
        }
        // 当天重启或总量清理删掉了前面的分片时，接着当天最大的分片号写，保持文件名顺序与时间一致。
        let mut part = if day == self.day && self.current.is_some() {
            self.part + 1
        } else {
            dayFiles(&self.dir)
                .into_iter()
                .filter(|(fileDay, ..)| *fileDay == day)
                .map(|(_, part, ..)| part)
                .max()
                .unwrap_or(0)
        };
        self.day = day;
        // 日志目录可能在运行中被删（主人从「打开文件夹」里删、数据重置）。
        let _ = fs::create_dir_all(&self.dir);
        loop {
            let path = self.dir.join(fileName(&self.day, part));
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if size >= maxFileBytes {
                part += 1;
                continue;
            }
            match fs::OpenOptions::new().create(true).append(true).open(&path) {
                Ok(file) => {
                    self.file = Some(BufWriter::new(file));
                    self.current = Some(path);
                    self.part = part;
                    self.size = size;
                    self.retryAt = None;
                }
                Err(_) => {
                    self.current = None;
                    self.retryAt = Some(Instant::now() + reopenDelay);
                }
            }
            break;
        }
        self.prune();
    }

    /// 删掉 7 天前的文件，再从旧到新删到总量不超过上限；当前文件不删。
    fn prune(&self) {
        let cutoff = (chrono::Local::now() - chrono::Duration::days(keepDays - 1))
            .format("%Y%m%d")
            .to_string();
        let mut total: u64 = updateFiles(&self.dir).iter().map(|(_, size)| size).sum();
        let mut kept = Vec::new();
        for (day, _, path, size) in dayFiles(&self.dir) {
            if day < cutoff && self.current.as_ref() != Some(&path) {
                let _ = fs::remove_file(&path);
            } else {
                total += size;
                kept.push((path, size));
            }
        }
        for (path, size) in kept {
            if total <= self.totalBytes {
                break;
            }
            if self.current.as_ref() == Some(&path) {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }

    fn flush(&mut self) {
        if let Some(file) = &mut self.file {
            let _ = file.flush();
        }
    }

    fn clear(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
        }
        self.current = None;
        self.size = 0;
        let mut failure = None;
        let paths = dayFiles(&self.dir)
            .into_iter()
            .map(|(_, _, path, _)| path)
            .chain(updateFiles(&self.dir).into_iter().map(|(path, _)| path));
        for path in paths {
            if let Err(error) = fs::remove_file(&path)
                && error.kind() != io::ErrorKind::NotFound
            {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

fn writerLoop(dir: PathBuf, totalBytes: u64, receiver: Receiver<Msg>) {
    let mut writer = Writer {
        dir,
        totalBytes,
        file: None,
        current: None,
        day: String::new(),
        part: 0,
        size: 0,
        retryAt: None,
    };
    while let Ok(first) = receiver.recv() {
        let mut next = Some(first);
        while let Some(message) = next {
            if let Some(state) = shared.get() {
                let dropped = state.dropped.swap(0, Ordering::Relaxed);
                if dropped > 0 {
                    writer.write(&compose(
                        Level::Warn,
                        "rust",
                        "coda_core::diagnostics",
                        &format!("日志队列已满，丢弃 {dropped} 条"),
                    ));
                }
            }
            match message {
                Msg::Line(line) => writer.write(&line),
                Msg::Flush(done) => {
                    writer.flush();
                    let _ = done.send(());
                }
                Msg::Clear(done) => {
                    let _ = done.send(writer.clear());
                }
            }
            next = receiver.try_recv().ok();
        }
        writer.flush();
    }
}

fn fileMode() -> Option<&'static FileMode> {
    match &shared.get()?.mode {
        Mode::File(file) => Some(file),
        Mode::Stderr => None,
    }
}

/// 等写盘线程把已排队的日志写完；超时直接返回（panic 发生在写盘线程时不会互等）。
pub fn flushWithin(timeout: Duration) {
    let Some(file) = fileMode() else {
        return;
    };
    let (done, wait) = mpsc::sync_channel(1);
    if file.sender.try_send(Msg::Flush(done)).is_ok() {
        let _ = wait.recv_timeout(timeout);
    }
}

pub fn flush() {
    flushWithin(Duration::from_secs(5));
}

pub fn logsDir() -> Option<PathBuf> {
    fileMode().map(|file| file.dir.clone())
}

/// 更新助手的日志路径，外壳经 `updateLogEnv` 传给助手。
pub fn updateLogPath() -> Option<PathBuf> {
    logsDir().map(|dir| dir.join(updateLogName))
}

pub fn status() -> Option<Status> {
    let file = fileMode()?;
    let days = dayFiles(&file.dir);
    let updates = updateFiles(&file.dir);
    Some(Status {
        bytes: days.iter().map(|f| f.3).sum::<u64>() + updates.iter().map(|f| f.1).sum::<u64>(),
        files: days.len() + updates.len(),
        verboseUntil: verboseUntil(),
    })
}

pub fn verboseUntil() -> Option<i64> {
    let until = shared.get()?.verboseUntil.load(Ordering::Relaxed);
    (until > nowMs()).then_some(until)
}

fn readVerbose(dir: &Path) -> Option<i64> {
    let raw = fs::read(dir.join(verboseName)).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    value["until"].as_i64().filter(|until| *until > nowMs())
}

/// 开启时 24 小时后自动恢复；截止时间写进日志目录，跨重启有效。
pub fn setVerbose(enabled: bool) -> io::Result<Option<i64>> {
    let file = fileMode().ok_or_else(|| io::Error::other("诊断日志未初始化"))?;
    let state = shared.get().expect("file mode implies state");
    let path = file.dir.join(verboseName);
    if enabled {
        let until = nowMs() + verboseMs;
        fs::write(&path, serde_json::json!({ "until": until }).to_string())?;
        state.verboseUntil.store(until, Ordering::Relaxed);
        tracing::info!("已开启详细日志，24 小时后自动关闭");
        Ok(Some(until))
    } else {
        state.verboseUntil.store(0, Ordering::Relaxed);
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        tracing::info!("已关闭详细日志");
        Ok(None)
    }
}

/// 清空全部日志文件（含更新助手日志），之后继续写新文件。
pub fn clear() -> io::Result<()> {
    let file = fileMode().ok_or_else(|| io::Error::other("诊断日志未初始化"))?;
    let (done, wait) = mpsc::sync_channel(1);
    file.sender
        .send(Msg::Clear(done))
        .map_err(|_| io::Error::other("日志写入线程已退出"))?;
    wait.recv_timeout(Duration::from_secs(10))
        .map_err(|_| io::Error::other("清空日志超时"))?
}

fn readPrevious(marker: &Path) -> Option<PreviousRun> {
    let raw = fs::read(marker).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_default();
    Some(PreviousRun {
        version: value["version"].as_str().unwrap_or("unknown").chars().take(40).collect(),
        startedAt: value["startedAt"].as_i64().unwrap_or(0),
    })
}

/// 正常退出：删除运行中标记。
pub fn markCleanExit() {
    if let Some(file) = fileMode()
        && file.trackExit
    {
        tracing::info!("正常退出");
        flush();
        let _ = fs::remove_file(file.dir.join(runningName));
    }
}

/// 取走「上次没有正常退出」的记录；同一次只返回一次。
pub fn takePreviousExit() -> Option<PreviousRun> {
    fileMode()?.previous.lock().unwrap().take()
}

fn redactHome(text: &str, home: Option<&Path>) -> String {
    let Some(home) = home.and_then(Path::to_str).filter(|h| h.len() > 1) else {
        return text.to_owned();
    };
    let mut variants = vec![
        home.replace('\\', "\\\\"),
        home.to_owned(),
        home.replace('\\', "/"),
    ];
    variants.dedup();
    variants
        .iter()
        .fold(text.to_owned(), |acc, variant| acc.replace(variant.as_str(), "~"))
}

fn parseLine(line: &str) -> Option<Entry> {
    let mut parts = line.splitn(5, ' ');
    let at = chrono::DateTime::parse_from_rfc3339(parts.next()?)
        .ok()?
        .timestamp_millis();
    let level = Level::parse(parts.next()?)?;
    Some(Entry {
        at,
        level,
        source: parts.next()?.to_owned(),
        target: parts.next()?.to_owned(),
        message: parts.next().unwrap_or_default().to_owned(),
    })
}

/// 最近的后端 `error` / `warn`（不含前端汇入的条目，前端自带一份），从新到旧，主目录已替换为 `~`。
pub fn recentProblems(limit: usize) -> Vec<Entry> {
    let Some(file) = fileMode() else {
        return Vec::new();
    };
    flush();
    let mut entries = Vec::new();
    for (_, _, path, _) in dayFiles(&file.dir).into_iter().rev() {
        let Ok(raw) = fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&raw);
        for line in text.lines().rev() {
            let Some(mut entry) = parseLine(line) else {
                continue;
            };
            if entry.source == "web" || entry.level > Level::Warn {
                continue;
            }
            entry.message = redactHome(&entry.message, file.home.as_deref());
            entries.push(entry);
            if entries.len() >= limit {
                return entries;
            }
        }
    }
    entries
}

/// 导出全部日志为一份文本（按时间先后拼接，主目录已替换为 `~`）。
pub fn export() -> io::Result<Vec<u8>> {
    let file = fileMode().ok_or_else(|| io::Error::other("诊断日志未初始化"))?;
    flush();
    let mut out = String::new();
    let paths = updateFiles(&file.dir)
        .into_iter()
        .map(|(path, _)| path)
        .chain(dayFiles(&file.dir).into_iter().map(|(_, _, path, _)| path));
    for path in paths {
        let Ok(raw) = fs::read(&path) else {
            continue;
        };
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let _ = writeln!(out, "===== {name} =====");
        out.push_str(&redactHome(&String::from_utf8_lossy(&raw), file.home.as_deref()));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    Ok(out.into_bytes())
}

/// 接管 worker 子进程的 stderr：逐行写入主日志（单行截断、每分钟限量），读到 EOF 结束。
pub fn forwardStderr<R: Read + Send + 'static>(name: &'static str, reader: R) {
    let source = format!("worker:{name}");
    let _ = std::thread::Builder::new()
        .name(format!("codaLog-{name}"))
        .spawn(move || {
            let mut reader = BufReader::new(reader);
            let mut buffer = Vec::new();
            let mut window = Instant::now();
            let mut count = 0u32;
            let mut skipped = 0u64;
            let reportSkipped = |skipped: u64| {
                if skipped > 0 {
                    submit(Level::Warn, &source, "stderr", &format!("超出每分钟 {workerLinesPerMinute} 行上限，跳过 {skipped} 行"));
                }
            };
            loop {
                buffer.clear();
                // 读入时就限长：不换行的超长输出只留开头，余下部分丢到行尾，不整段进内存。
                let limit = (workerLineBytes * 2) as u64;
                match (&mut reader).take(limit).read_until(b'\n', &mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if buffer.last() != Some(&b'\n') && buffer.len() as u64 >= limit && reader.skip_until(b'\n').is_err() {
                    break;
                }
                if window.elapsed() >= Duration::from_secs(60) {
                    reportSkipped(skipped);
                    window = Instant::now();
                    count = 0;
                    skipped = 0;
                }
                if count >= workerLinesPerMinute {
                    skipped += 1;
                    continue;
                }
                let text = String::from_utf8_lossy(&buffer);
                let text = clipBytes(&redactLine(text.trim_end()), workerLineBytes);
                if text.is_empty() {
                    continue;
                }
                count += 1;
                let mut parts = text.splitn(3, ' ');
                match parts.next().and_then(Level::parse) {
                    Some(level) => submit(
                        level,
                        &source,
                        parts.next().unwrap_or("-"),
                        parts.next().unwrap_or_default(),
                    ),
                    None => submit(Level::Warn, &source, "stderr", &text),
                }
            }
            reportSkipped(skipped);
        });
}

/// 更新助手追加一行到外壳传入的 `update.log`（≤ 1 MB，满了轮换一次）；未传路径时不记录。
pub fn appendUpdateLog(level: Level, message: &str) {
    let Some(path) = std::env::var_os(updateLogEnv).map(PathBuf::from) else {
        return;
    };
    if !path.is_absolute() || path.file_name() != Some(updateLogName.as_ref()) {
        return;
    }
    if fs::metadata(&path).is_ok_and(|m| m.len() >= updateLogBytes) {
        let _ = fs::rename(&path, path.with_file_name(updateLogOldName));
    }
    let line = compose(level, "update", "codaUpdate", message);
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

struct Sink;

#[derive(Default)]
struct Fields {
    message: String,
    extra: String,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            let _ = write!(self.extra, " {}={value:?}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.extra, " {}={value:?}", field.name());
        }
    }
}

impl Subscriber for Sink {
    fn register_callsite(&self, meta: &'static Metadata<'static>) -> Interest {
        let level = *meta.level();
        if level == tracing::Level::TRACE {
            Interest::never()
        } else if ownTarget(meta.target()) {
            if level == tracing::Level::DEBUG {
                Interest::sometimes()
            } else {
                Interest::always()
            }
        } else if level <= tracing::Level::WARN {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        allows(Level::fromTracing(meta.level()), ownTarget(meta.target()))
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::DEBUG)
    }

    fn new_span(&self, _: &span::Attributes<'_>) -> Id {
        Id::from_u64(nextSpan.fetch_add(1, Ordering::Relaxed))
    }

    fn record(&self, _: &Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let meta = event.metadata();
        let mut fields = Fields::default();
        event.record(&mut fields);
        fields.message.push_str(&fields.extra);
        submit(
            Level::fromTracing(meta.level()),
            "rust",
            meta.target(),
            &fields.message,
        );
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

struct LogBridge;
static logBridge: LogBridge = LogBridge;

impl log::Log for LogBridge {
    fn enabled(&self, meta: &log::Metadata<'_>) -> bool {
        meta.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        let level = match record.level() {
            log::Level::Error => Level::Error,
            log::Level::Warn => Level::Warn,
            _ => return,
        };
        submit(level, "rust", record.target(), &record.args().to_string());
    }

    fn flush(&self) {}
}
