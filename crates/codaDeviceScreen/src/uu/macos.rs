use super::{Node, Observation, Role, controllerNames, maxDepth, maxNodes};
use crate::window::{Element, Unresponsive};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_core_foundation::{CFArray, CFDictionary, CFRetained, CFString, CFType};
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowOwnerName};
use objc2_foundation::ns_string;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

/// 被控时负责推流、注入鼠标并显示提示窗口的后台进程。
const serverProcess: &str = "UURemoteServer";
const logPredicate: &str = r#"process == "UURemoteServer" AND (eventMessage CONTAINS "SCDisplay initWithDict:" OR eventMessage CONTAINS "CaptureWithCompletionHandler:]" OR eventMessage CONTAINS "addStreamOutput:type:" OR eventMessage CONTAINS "SCStream dealloc]")"#;

/// 只剩推流一路信号时，隔这么久用系统保存的日志复核一次。
const recheckTime: Duration = Duration::from_secs(10);

/// 开始观测，每 0.5 秒回调一次。返回读取系统日志的子进程，退出前须由调用方结束。
pub fn watch(report: impl Fn(Observation) + Send + 'static) -> Option<Child> {
    let streams = Arc::new(Mutex::new(Streams::default()));
    let log = followLog(streams.clone())
        .inspect_err(|e| tracing::warn!("无法读取 UU 推流日志：{e}"))
        .ok();
    std::thread::spawn(move || {
        let mut slow = Observation::default();
        let mut signals = (false, false, false);
        for tick in (0..4u8).cycle() {
            let observation = autoreleasepool(|_| {
                // 遍历应用和界面较慢，每 2 秒一次。
                if tick == 0 {
                    let main = mainPid();
                    slow.running = main.is_some();
                    slow.injector = serverPid();
                    slow.controllers =
                        main.and_then(readTree).map(|tree| controllerNames(&tree)).unwrap_or_default();
                }
                let mut streams = streams.lock().unwrap_or_else(|e| e.into_inner());
                streams.dropDead();
                let now = (overlayVisible(), !slow.controllers.is_empty(), !streams.active.is_empty());
                streams.alone = now == (false, false, true);
                if now != signals {
                    signals = now;
                    tracing::info!("UU 连入信号：提示窗口 {}，控制设备 {}，推流 {}", now.0, now.1, now.2);
                }
                Observation {
                    present: now.0 || now.1 || now.2,
                    streaming: streams.current(),
                    ..slow.clone()
                }
            });
            report(observation);
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    log
}

fn mainPid() -> Option<i32> {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!("com.netease.uuremote"))
        .firstObject()
        .map(|app| app.processIdentifier())
}

/// 后台进程没有应用标识，按可执行文件名认。
fn serverPid() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .find(|app| {
            app.executableURL()
                .and_then(|url| url.lastPathComponent())
                .is_some_and(|name| name.to_string() == serverProcess)
        })
        .map(|app| app.processIdentifier())
}

fn overlayVisible() -> bool {
    let Some(windows) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, 0) else {
        return false;
    };
    // SAFETY: 系统约定数组元素为以字符串作键的字典。
    let windows: CFRetained<CFArray<CFDictionary<CFString, CFType>>> =
        unsafe { CFRetained::cast_unchecked(windows) };
    windows.iter().any(|window| {
        window
            .get(unsafe { kCGWindowOwnerName })
            .and_then(|name| name.downcast::<CFString>().ok())
            .is_some_and(|name| name.to_string() == serverProcess)
    })
}

fn readTree(pid: i32) -> Option<Vec<Node>> {
    let app = Element::application(pid);
    let mut windows = app.elements("AXWindows").ok()?;
    // 别的应用占着全屏桌面时窗口列表为空，主窗口仍读得到。
    if windows.is_empty() {
        windows.extend(app.element("AXMainWindow").ok()?);
    }
    let mut budget = maxNodes;
    let mut path = Vec::new();
    let nodes: Result<Vec<_>, _> =
        windows.into_iter().map(|window| readNode(window, &mut path, &mut budget)).collect();
    Some(nodes.ok()?.into_iter().flatten().collect())
}

/// 界面树可能有环，路径上重复出现的元素跳过。超出上限或应用无响应时整棵作废。
fn readNode(
    element: Element,
    path: &mut Vec<Element>,
    budget: &mut usize,
) -> Result<Option<Node>, Unresponsive> {
    if path.contains(&element) {
        return Ok(None);
    }
    if path.len() >= maxDepth || *budget == 0 {
        return Err(Unresponsive);
    }
    *budget -= 1;
    let name = element.text("AXRole")?.unwrap_or_default();
    let text = if name == "AXStaticText" { element.text("AXValue")? } else { None };
    let role = match name.as_str() {
        "AXTable" => Role::Table,
        "AXRow" => Role::Row,
        _ => Role::Other,
    };
    let elements = element.elements("AXChildren")?;
    path.push(element);
    let mut children = Vec::new();
    for child in elements {
        children.extend(readNode(child, path, budget)?);
    }
    path.pop();
    Ok(Some(Node { role, text, children }))
}

/// UU 当前的截屏流，以流对象地址为键。
#[derive(Default)]
struct Streams {
    process: Option<i32>,
    active: HashMap<String, Stream>,
    withSound: HashSet<String>,
    /// 最近描述过的屏幕：开推前最后描述的就是要推的那块
    described: Option<u32>,
    started: u64,
    /// 最近处理的日志时间
    latest: String,
    /// 回看到此为止，实时读取中更早的已经处理过
    replayed: String,
    /// 有流开着，但没有其他连入信号佐证
    alone: bool,
}

struct Stream {
    order: u64,
    /// 开流的日志时间
    since: String,
    display: Option<u32>,
    /// 声音另开一路并固定挂在主屏，不代表用户在看的屏
    sound: bool,
}

#[derive(Deserialize)]
struct LogEntry {
    timestamp: String,
    processID: i32,
    eventMessage: String,
}

impl Streams {
    fn current(&self) -> Option<u32> {
        self.active.values().filter(|s| !s.sound).max_by_key(|s| s.order)?.display
    }

    /// 后台进程崩溃时不留停流日志，进程不在了就全部清空。
    ///
    /// 直接问系统内核：应用列表更新较慢，会把刚启动的进程当成不在，丢掉只出现一次的开流日志。
    fn dropDead(&mut self) {
        let dead = |pid| {
            // SAFETY: 信号 0 只查询进程是否存在。
            let failed = unsafe { libc::kill(pid, 0) } != 0;
            failed && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        };
        if self.process.is_some_and(dead) {
            self.process = None;
            self.active.clear();
        }
    }

    fn apply(&mut self, line: &str) {
        // 首行是过滤条件的说明，不是 JSON。
        let Ok(entry) = serde_json::from_str::<LogEntry>(line) else { return };
        if entry.timestamp < self.replayed {
            return;
        }
        if self.process != Some(entry.processID) {
            self.active.clear();
            self.process = Some(entry.processID);
        }
        self.latest = entry.timestamp;
        let message = &entry.eventMessage;
        if message.contains("SCDisplay initWithDict:") {
            self.described = after(message, "displayID=", |c| c.is_ascii_digit())
                .and_then(|id| id.parse().ok());
            return;
        }
        let Some(stream) = after(message, " 0x", |c| c.is_ascii_hexdigit()) else { return };
        if message.contains("startCaptureWithCompletionHandler:]:") {
            self.started += 1;
            let sound = self.withSound.remove(&stream);
            let since = self.latest.clone();
            let entry = Stream { order: self.started, since, display: self.described, sound };
            self.active.insert(stream, entry);
        } else if isStop(message) {
            self.active.remove(&stream);
        } else if message.contains("addStreamOutput:type:")
            && after(message, " type=", |c| c.is_ascii_digit()).is_some_and(|kind| kind != "0")
        {
            self.withSound.insert(stream);
        }
    }

    /// 实时读取可能漏掉停流日志，用系统保存的日志补上。只认停流，不会重新开流。
    fn recheck(&mut self, line: &str) {
        let Ok(entry) = serde_json::from_str::<LogEntry>(line) else { return };
        if self.process != Some(entry.processID) || !isStop(&entry.eventMessage) {
            return;
        }
        let Some(stream) = after(&entry.eventMessage, " 0x", |c| c.is_ascii_hexdigit()) else { return };
        if self.active.get(&stream).is_some_and(|known| known.since <= entry.timestamp) {
            tracing::info!("实时日志漏掉了 UU 停止推流，已补上");
            self.active.remove(&stream);
        }
    }
}

fn isStop(message: &str) -> bool {
    message.contains("stopCaptureWithCompletionHandler:]:") || message.contains("SCStream dealloc]:")
}

fn after(message: &str, key: &str, keep: fn(char) -> bool) -> Option<String> {
    let rest = message.split_once(key)?.1;
    let value: String = rest.chars().take_while(|&c| keep(c)).collect();
    (!value.is_empty()).then_some(value)
}

/// 系统保存的最近一段日志。
fn readLog(last: &str) -> std::io::Result<String> {
    let output = Command::new("/usr/bin/log")
        .args(["show", "--last", last, "--style", "ndjson", "--predicate", logPredicate])
        .stdin(Stdio::null())
        .output()?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// 先开始实时读取，再回看近几小时的日志：一次连接可能只在开头推流一次。
fn followLog(streams: Arc<Mutex<Streams>>) -> Result<Child, String> {
    let mut child = Command::new("/usr/bin/log")
        .args(["stream", "--style", "ndjson", "--predicate", logPredicate])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("没有输出")?;
    let rechecked = streams.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(recheckTime);
            if !rechecked.lock().unwrap_or_else(|e| e.into_inner()).alone {
                continue;
            }
            if let Ok(text) = readLog("1m") {
                let mut streams = rechecked.lock().unwrap_or_else(|e| e.into_inner());
                text.lines().for_each(|line| streams.recheck(line));
            }
        }
    });
    std::thread::spawn(move || {
        let apply = |line: &str| streams.lock().unwrap_or_else(|e| e.into_inner()).apply(line);
        match readLog("4h") {
            Ok(text) => text.lines().for_each(apply),
            Err(e) => tracing::warn!("无法回看 UU 推流日志：{e}"),
        }
        {
            // 只在这里划一次界。实时日志不保证先后，逐条按时间去重会丢掉停流。
            let mut streams = streams.lock().unwrap_or_else(|e| e.into_inner());
            streams.replayed = streams.latest.clone();
        }
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            apply(&line);
        }
        tracing::warn!("UU 推流日志读取已停止");
        streams.lock().unwrap_or_else(|e| e.into_inner()).active.clear();
    });
    Ok(child)
}
