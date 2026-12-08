//! Harness 对话的后台服务：bash 以 background 启动的命令挂在会话上，跨回合运行。
//! 进程组（Unix 守护群长 / Windows Job）一直由宿主持有，宿主退出时整组随之结束；
//! 会话删除或归档、顶栏停止、bashStop 时先请整组退出，宽限期过后强制结束整组。
//! 只在内存里登记，不落盘：宿主重启后不会按旧记录自动恢复。
use super::{
    ShellMode, ShellRequest,
    execute::clip,
    maxSessionServices,
    process::{readOutput, start as spawn, wait},
};
use coda_core::supervisor::processGroup::ShellChild;
use encoding_rs::{Decoder, UTF_8};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io,
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// 全机同时运行的上限，防止多个会话合计占满资源。
const maxTotalServices: usize = 20;
/// 每个服务保留的输出字节数（环形，超出丢最早的）。
const keepBytes: usize = 512 * 1024;
/// 页面查看输出时返回的最大字节数。
const viewBytes: usize = 64 * 1024;
const maxUrls: usize = 5;
const maxPendingChars: usize = 4096;
/// 启动后等这么久收集首屏输出；识别到本机地址后再多等一小会儿就返回。
const startupWindow: Duration = Duration::from_secs(3);
const urlSettle: Duration = Duration::from_millis(300);
/// 请整组退出后等主进程收尾的时间，过后强制结束。
const stopGrace: Duration = Duration::from_secs(3);
/// 会话文件存在性的检查间隔：文件被删（删除会话）就停掉本会话的服务。
const ownerCheck: Duration = Duration::from_secs(2);
/// 服务结束后继续读管道余量的时间。
const drainAfterEnd: Duration = Duration::from_secs(2);
const stopTailChars: usize = 2000;

/// 服务归属：规范化工作区与其下的会话文件名。
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Owner {
    pub workspace: PathBuf,
    pub file: String,
}

impl Owner {
    fn sessionPath(&self) -> PathBuf {
        self.workspace
            .join(".agent")
            .join("sessions")
            .join(&self.file)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Running,
    Exited,
    Stopped,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Exited => "exited",
            Self::Stopped => "stopped",
        }
    }
}

struct Output {
    decoder: Decoder,
    bytes: VecDeque<u8>,
    /// 累计写入的字节数；`bytes` 只保留其中最后 `keepBytes` 个。
    total: u64,
    /// bashOutput 已读到的位置。
    agentRead: u64,
    pending: String,
    urls: Vec<String>,
}

impl Output {
    fn new() -> Self {
        Self {
            decoder: UTF_8.new_decoder_without_bom_handling(),
            bytes: VecDeque::new(),
            total: 0,
            agentRead: 0,
            pending: String::new(),
            urls: Vec::new(),
        }
    }

    fn append(&mut self, data: &[u8]) {
        self.total += data.len() as u64;
        self.bytes.extend(data);
        let excess = self.bytes.len().saturating_sub(keepBytes);
        self.bytes.drain(..excess);
        if self.urls.len() >= maxUrls {
            return;
        }
        let mut text = String::with_capacity(
            self.decoder
                .max_utf8_buffer_length(data.len())
                .unwrap_or(data.len() * 3),
        );
        let _ = self.decoder.decode_to_string(data, &mut text, false);
        self.pending.push_str(&plain(&text));
        if let Some(end) = self.pending.rfind('\n') {
            let lines: String = self.pending.drain(..=end).collect();
            for line in lines.lines() {
                localUrls(line, &mut self.urls);
            }
        }
        if self.pending.chars().count() > maxPendingChars {
            let line = std::mem::take(&mut self.pending);
            localUrls(&line, &mut self.urls);
        }
    }

    /// 从累计位置 `from` 起仍保留着的输出；第二项表示更早的部分已被丢弃。
    fn since(&self, from: u64, limit: usize) -> (String, bool) {
        let kept = self.total - self.bytes.len() as u64;
        let start = from.max(kept);
        let skip = (start - kept) as usize;
        let available = self.bytes.len() - skip;
        let take = available.min(limit);
        let bytes: Vec<u8> = self
            .bytes
            .range(self.bytes.len() - take..)
            .copied()
            .collect();
        (decodeTail(&bytes), from < kept || take < available)
    }
}

struct State {
    status: Status,
    exitCode: Option<i32>,
    endedAt: Option<u64>,
    output: Output,
}

pub struct Service {
    id: String,
    owner: Owner,
    command: String,
    cwd: String,
    pid: u32,
    startedAt: u64,
    state: Mutex<State>,
    child: Mutex<Option<ShellChild>>,
}

static registry: LazyLock<Mutex<HashMap<Owner, Vec<Arc<Service>>>>> =
    LazyLock::new(Default::default);
static nextId: AtomicU64 = AtomicU64::new(1);
/// 远程联调触发的本机命令（设计 harnessRemoteLinkDesign §8）：同样计入全机后台进程上限。
static externalRuns: AtomicUsize = AtomicUsize::new(0);

/// 远程联调命令的占位：结束（含出错、取消）时释放。
pub struct ExternalRun(());

impl Drop for ExternalRun {
    fn drop(&mut self) {
        externalRuns.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 为一条远程联调命令占一个全机后台进程名额；已满时返回说明。
pub fn reserveExternal() -> Result<ExternalRun, String> {
    let map = registry.lock();
    let services: usize = map.values().map(|list| list.iter().filter(|s| s.running()).count()).sum();
    if services + externalRuns.load(Ordering::SeqCst) >= maxTotalServices {
        return Err(format!("这台电脑上已有 {maxTotalServices} 个后台进程在运行（含联调命令），请主人先停掉不再需要的"));
    }
    externalRuns.fetch_add(1, Ordering::SeqCst);
    Ok(ExternalRun(()))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn exitCode(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
    }
    #[cfg(windows)]
    {
        status.code().unwrap_or(1)
    }
}

impl Service {
    fn running(&self) -> bool {
        self.state.lock().status == Status::Running
    }

    fn settle(&self, status: Status, result: io::Result<ExitStatus>) {
        let mut state = self.state.lock();
        state.status = status;
        state.exitCode = result.ok().map(exitCode);
        state.endedAt = Some(now());
    }

    /// 主进程已自行退出：结束仍留在组里的后代并记下退出码。
    fn reap(&self) {
        let Some(child) = self.child.lock().take() else {
            return;
        };
        self.settle(Status::Exited, child.finish());
    }

    /// 先请整组退出，宽限期内主进程没退就强制结束整组。只有取得进程句柄的一方负责收尾。
    fn halt(&self) {
        let Some(mut child) = self.child.lock().take() else {
            return;
        };
        let _ = child.interrupt();
        // Windows 没有可请求整组退出的信号（interrupt 什么也不发），不空等宽限期，直接由 finish 结束 Job。
        if cfg!(unix) {
            let until = Instant::now() + stopGrace;
            while Instant::now() < until && !child.exited().unwrap_or(true) {
                thread::sleep(Duration::from_millis(50));
            }
        }
        self.settle(Status::Stopped, child.finish());
    }

    fn summary(&self) -> Value {
        let state = self.state.lock();
        json!({
            "id": self.id,
            "command": self.command,
            "cwd": self.cwd,
            "pid": self.pid,
            "startedAt": self.startedAt,
            "status": state.status.name(),
            "exitCode": state.exitCode,
            "endedAt": state.endedAt,
            "urls": state.output.urls,
        })
    }

    fn describe(&self) -> String {
        let state = self.state.lock();
        let mut line = format!(
            "{} {} · {}",
            self.id,
            statusText(state.status, state.exitCode, self.startedAt, state.endedAt),
            oneLine(&self.command),
        );
        if !state.output.urls.is_empty() {
            line.push_str(&format!(" · {}", state.output.urls.join(" ")));
        }
        line
    }
}

fn statusText(status: Status, code: Option<i32>, startedAt: u64, endedAt: Option<u64>) -> String {
    let code = code.map_or_else(|| "未知".to_owned(), |c| c.to_string());
    match status {
        Status::Running => format!(
            "运行中（已运行 {}）",
            duration(now().saturating_sub(startedAt))
        ),
        Status::Exited => format!(
            "已退出（退出码 {code}，运行了 {}）",
            duration(endedAt.unwrap_or(startedAt).saturating_sub(startedAt))
        ),
        Status::Stopped => format!("已停止（退出码 {code}）"),
    }
}

fn duration(millis: u64) -> String {
    let seconds = millis / 1000;
    match seconds {
        0..60 => format!("{seconds} 秒"),
        60..3600 => format!("{} 分 {} 秒", seconds / 60, seconds % 60),
        _ => format!("{} 小时 {} 分", seconds / 3600, seconds % 3600 / 60),
    }
}

fn oneLine(command: &str) -> String {
    let flat: String = command
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() > 120 {
        format!("{}…", flat.chars().take(120).collect::<String>())
    } else {
        flat.to_owned()
    }
}

/// 去掉终端控制序列，回车按覆盖当前行处理（进度条只留最后一版）。
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    for n in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    while let Some(n) = chars.next() {
                        if n == '\u{7}' {
                            break;
                        }
                        if n == '\u{1b}' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    let start = out.rfind('\n').map_or(0, |i| i + 1);
                    out.truncate(start);
                }
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// 环形缓冲截下的字节可能从多字节字符中间开始，先跳过开头的续字节。
fn decodeTail(bytes: &[u8]) -> String {
    let start = bytes
        .iter()
        .take(3)
        .take_while(|&&b| b & 0xC0 == 0x80)
        .count();
    plain(&String::from_utf8_lossy(&bytes[start..]))
}

/// 只认本机回环地址；0.0.0.0 与 [::] 换成 localhost 才能直接打开。不带账号密码。
fn localUrls(line: &str, found: &mut Vec<String>) {
    for (index, _) in line.match_indices("http") {
        if found.len() >= maxUrls {
            return;
        }
        let rest = &line[index..];
        if !(rest.starts_with("http://") || rest.starts_with("https://")) {
            continue;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`' | '|'))
            .unwrap_or(rest.len());
        let raw = rest[..end].trim_end_matches(|c: char| {
            matches!(c, '.' | ',' | ';' | ':' | ')' | ']' | '}' | '!' | '?')
        });
        let Ok(mut url) = url::Url::parse(raw) else {
            continue;
        };
        if !url.username().is_empty() || url.password().is_some() {
            continue;
        }
        let (local, unspecified) = match url.host() {
            Some(url::Host::Domain(name)) => (name.eq_ignore_ascii_case("localhost"), false),
            Some(url::Host::Ipv4(ip)) => {
                (ip.is_loopback() || ip.is_unspecified(), ip.is_unspecified())
            }
            Some(url::Host::Ipv6(ip)) => {
                (ip.is_loopback() || ip.is_unspecified(), ip.is_unspecified())
            }
            None => (false, false),
        };
        if !local || unspecified && url.set_host(Some("localhost")).is_err() {
            continue;
        }
        let text = url.to_string();
        if !found.contains(&text) {
            found.push(text);
        }
    }
}

fn monitor(service: Arc<Service>, mut reader: io::PipeReader) {
    let mut buffer = [0u8; 16 * 1024];
    let mut eof = false;
    let session = service.owner.sessionPath();
    let mut seen = session.exists();
    let mut lastCheck = Instant::now();
    let mut endedAt: Option<Instant> = None;
    loop {
        if !eof {
            match readOutput(&mut reader, &mut buffer) {
                Ok(0) => eof = true,
                Ok(n) => service.state.lock().output.append(&buffer[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => eof = true,
            }
        }
        let exited = service
            .child
            .lock()
            .as_mut()
            .is_some_and(|child| child.exited().unwrap_or(true));
        if exited {
            service.reap();
        }
        if service.running() && lastCheck.elapsed() >= ownerCheck {
            lastCheck = Instant::now();
            let exists = session.exists();
            if seen && !exists {
                remove(&service);
                service.halt();
            }
            seen |= exists;
        }
        if !service.running() {
            let since = *endedAt.get_or_insert_with(Instant::now);
            if eof || since.elapsed() >= drainAfterEnd {
                return;
            }
        }
        let _ = wait(&reader, eof, if eof { 250 } else { 200 });
    }
}

fn remove(service: &Arc<Service>) {
    let mut map = registry.lock();
    if let Some(list) = map.get_mut(&service.owner) {
        list.retain(|s| !Arc::ptr_eq(s, service));
        if list.is_empty() {
            map.remove(&service.owner);
        }
    }
}

fn find(owner: &Owner, id: &str) -> Option<Arc<Service>> {
    registry
        .lock()
        .get(owner)?
        .iter()
        .find(|s| s.id == id)
        .cloned()
}

fn textResult(text: String, error: bool) -> Value {
    let mut value = json!({"content":[{"type":"text","text":text}]});
    if error {
        value["isError"] = json!(true);
    }
    value
}

/// bash background：启动并登记服务，收集首屏输出后返回。启动窗口内取消则停掉服务。
pub fn start(
    owner: &Owner,
    command: &str,
    cwd: &Path,
    shellPath: Option<&Path>,
    cancelled: impl Fn() -> bool,
) -> io::Result<Value> {
    let service = {
        let mut map = registry.lock();
        let running = |list: &Vec<Arc<Service>>| list.iter().filter(|s| s.running()).count();
        if map.get(owner).map_or(0, running) >= maxSessionServices {
            return Err(io::Error::other(format!(
                "本会话已有 {maxSessionServices} 个后台服务在运行；先用 bashOutput 查看，再用 bashStop 停掉不再需要的。"
            )));
        }
        if map.values().map(running).sum::<usize>() + externalRuns.load(Ordering::SeqCst) >= maxTotalServices {
            return Err(io::Error::other(format!(
                "这台电脑上已有 {maxTotalServices} 个后台服务在运行，请先停掉不再需要的。"
            )));
        }
        let (child, reader) = spawn(&ShellRequest {
            command,
            cwd,
            shellPath,
            timeout: None,
            mode: ShellMode::Work,
        })?;
        let service = Arc::new(Service {
            id: format!("s{}", nextId.fetch_add(1, Ordering::Relaxed)),
            owner: owner.clone(),
            command: command.to_owned(),
            cwd: cwd.to_string_lossy().into_owned(),
            pid: child.id(),
            startedAt: now(),
            state: Mutex::new(State {
                status: Status::Running,
                exitCode: None,
                endedAt: None,
                output: Output::new(),
            }),
            child: Mutex::new(Some(child)),
        });
        let watched = service.clone();
        if let Err(error) = thread::Builder::new()
            .name("coda-service".into())
            .spawn(move || monitor(watched, reader))
        {
            drop(map);
            service.halt();
            return Err(error);
        }
        map.entry(owner.clone()).or_default().push(service.clone());
        service
    };
    let begin = Instant::now();
    let mut urlSeen: Option<Instant> = None;
    loop {
        if cancelled() {
            remove(&service);
            service.halt();
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Command aborted",
            ));
        }
        let (running, hasUrl) = {
            let state = service.state.lock();
            (
                state.status == Status::Running,
                !state.output.urls.is_empty(),
            )
        };
        if !running {
            // 结束后给监视线程一点时间读完管道余量。
            thread::sleep(Duration::from_millis(150));
            break;
        }
        if hasUrl {
            let seen = *urlSeen.get_or_insert_with(Instant::now);
            if seen.elapsed() >= urlSettle {
                break;
            }
        }
        if begin.elapsed() >= startupWindow {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let mut state = service.state.lock();
    let (output, dropped) = state.output.since(0, keepBytes);
    state.output.agentRead = state.output.total;
    let output = output.trim_end();
    let mut early = if output.is_empty() {
        "(no output)".to_owned()
    } else {
        output.to_owned()
    };
    if dropped {
        early.insert_str(0, "[较早的输出已丢弃]\n");
    }
    if state.status != Status::Running {
        let code = state.exitCode;
        drop(state);
        remove(&service);
        let code = code.map_or_else(|| "未知".to_owned(), |c| c.to_string());
        return Ok(textResult(
            clip(format!(
                "{early}\n\n命令在启动阶段就已结束（退出码 {code}），没有留在后台。"
            )),
            code != "0",
        ));
    }
    let urls = state.output.urls.clone();
    drop(state);
    let mut text = format!(
        "已在后台启动服务 {}（PID {}）。它会跨回合持续运行，直到 bashStop、会话被删除或退出 Coda；主人可在会话顶栏看到并停止它。",
        service.id, service.pid
    );
    if !urls.is_empty() {
        text.push_str(&format!("\n本机地址：{}", urls.join(" ")));
    }
    text.push_str(&format!(
        "\n启动输出（前 {} 秒）：\n{early}\n\n用 bashOutput {{\"id\":\"{}\"}} 查看后续输出。",
        begin.elapsed().as_secs().max(1),
        service.id
    ));
    let mut value = textResult(clip(text), false);
    value["details"] = json!({"service": service.summary()});
    Ok(value)
}

/// bashOutput：带 id 时返回该服务自上次读取以来的新输出，不带时列出本会话全部服务。
pub fn read(owner: &Owner, id: Option<&str>) -> Value {
    let Some(id) = id.filter(|s| !s.is_empty()) else {
        let list = registry.lock().get(owner).cloned().unwrap_or_default();
        if list.is_empty() {
            return textResult("本会话没有后台服务。".into(), false);
        }
        let lines: Vec<String> = list.iter().map(|s| format!("- {}", s.describe())).collect();
        return textResult(format!("本会话的后台服务：\n{}", lines.join("\n")), false);
    };
    let Some(service) = find(owner, id) else {
        return textResult(
            format!("本会话没有编号为 {id} 的后台服务；不带 id 调用可列出全部。"),
            true,
        );
    };
    let head = service.describe();
    let mut state = service.state.lock();
    let (output, dropped) = state.output.since(state.output.agentRead, keepBytes);
    state.output.agentRead = state.output.total;
    drop(state);
    let output = output.trim_end();
    let mut text = format!("{head}\n");
    if output.is_empty() {
        text.push_str("（上次读取以来没有新输出）");
    } else {
        if dropped {
            text.push_str("[其间部分输出已被丢弃]\n");
        }
        text.push_str("新输出：\n");
        text.push_str(output);
    }
    textResult(clip(text), false)
}

/// 停止并移出登记表，返回最终摘要与最后几行输出；服务不存在时返回 `None`。
pub fn stop(owner: &Owner, id: &str) -> Option<Value> {
    let service = find(owner, id)?;
    remove(&service);
    service.halt();
    let mut value = service.summary();
    let (tail, _) = service.state.lock().output.since(0, keepBytes);
    let tail = tail.trim_end();
    let start = tail
        .char_indices()
        .rev()
        .nth(stopTailChars)
        .map_or(0, |(i, _)| i);
    value["tail"] = json!(&tail[start..]);
    Some(value)
}

/// bashStop 的工具结果。
pub fn stopTool(owner: &Owner, id: &str) -> Value {
    let Some(value) = stop(owner, id) else {
        return textResult(
            format!("本会话没有编号为 {id} 的后台服务；不带 id 调用 bashOutput 可列出全部。"),
            true,
        );
    };
    let code = value["exitCode"]
        .as_i64()
        .map_or_else(|| "未知".to_owned(), |c| c.to_string());
    let status = if value["status"] == "exited" {
        format!("服务 {id} 先前已退出（退出码 {code}），已从列表移除。")
    } else {
        format!("已停止服务 {id}（退出码 {code}）并从列表移除。")
    };
    let tail = value["tail"].as_str().unwrap_or_default();
    let text = if tail.is_empty() {
        status
    } else {
        format!("{status}\n最后的输出：\n{tail}")
    };
    textResult(text, false)
}

/// 会话删除或归档：停掉该会话的全部服务（各自并行收尾）。
pub fn stopAll(owner: &Owner) {
    let list = registry.lock().remove(owner).unwrap_or_default();
    let workers: Vec<_> = list
        .into_iter()
        .map(|service| thread::spawn(move || service.halt()))
        .collect();
    for worker in workers {
        let _ = worker.join();
    }
}

/// 页面顶栏用的服务列表。
pub fn list(owner: &Owner) -> Value {
    let list = registry.lock().get(owner).cloned().unwrap_or_default();
    Value::Array(list.iter().map(|s| s.summary()).collect())
}

/// Harness 左栏用：本工作区内挂着运行中服务的会话文件名。
pub fn runningSessions(workspace: &Path) -> Vec<String> {
    registry
        .lock()
        .iter()
        .filter(|(owner, list)| owner.workspace == workspace && list.iter().any(|s| s.running()))
        .map(|(owner, _)| owner.file.clone())
        .collect()
}

/// 页面查看输出：最后至多 64 KiB 的纯文本，不移动 bashOutput 的读取位置。
pub fn view(owner: &Owner, id: &str) -> Option<Value> {
    let service = find(owner, id)?;
    let mut value = service.summary();
    let (output, dropped) = service.state.lock().output.since(0, viewBytes);
    value["output"] = json!(output);
    value["truncated"] = json!(dropped);
    Some(value)
}
