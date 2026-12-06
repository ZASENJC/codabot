//! 递归 inotify 监听：按规则集只监听被纳入同步的目录，批量输出变化的相对路径；
//! 队列溢出报「rescan」信号；监听数不足时不做部分监听，直接报降级（由本地回退到无代理检测）。

use crate::paths::{openRoot, validRel};
use crate::rules::{Rules, Verdict};
use crate::{Fail, Reply, Request, Session, wire};
use inotify::{Inotify, WatchDescriptor, WatchMask, Watches};
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const batchQuiet: Duration = Duration::from_millis(80);
const batchMax: Duration = Duration::from_millis(500);
const eventChunk: usize = 2000;

enum Msg {
    Path(String),
    Rescan,
}

fn mask() -> WatchMask {
    WatchMask::CREATE | WatchMask::DELETE | WatchMask::MODIFY | WatchMask::CLOSE_WRITE | WatchMask::ATTRIB | WatchMask::MOVED_FROM | WatchMask::MOVED_TO | WatchMask::DONT_FOLLOW | WatchMask::ONLYDIR
}

fn maxWatches() -> u64 {
    std::fs::read_to_string("/proc/sys/fs/inotify/max_user_watches").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

fn childRel(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") }
}

/// 遍历出所有应监听的目录（读取各级 `.gitignore` 以剪枝）。
fn collectDirs(root: &Path, rules: &mut Rules, from: &str) -> Vec<String> {
    let mut dirs = Vec::new();
    let mut stack = vec![from.to_owned()];
    while let Some(dir) = stack.pop() {
        let abs = if dir.is_empty() { root.to_path_buf() } else { root.join(&dir) };
        if rules.gitignoreMode()
            && let Ok(text) = std::fs::read_to_string(abs.join(".gitignore"))
        {
            rules.addLevel(&dir, &text);
        }
        dirs.push(dir.clone());
        let Ok(reader) = std::fs::read_dir(&abs) else { continue };
        for item in reader.flatten() {
            let Some(name) = item.file_name().to_str().map(str::to_owned) else { continue };
            let rel = childRel(&dir, &name);
            if validRel(&rel) && item.file_type().is_ok_and(|t| t.is_dir()) && rules.decide(&rel, true) == Verdict::Include {
                stack.push(rel);
            }
        }
    }
    dirs
}

struct State {
    root: PathBuf,
    rules: Rules,
    watches: Watches,
    dirs: HashMap<WatchDescriptor, String>,
}

impl State {
    fn add(&mut self, rel: &str) -> std::io::Result<()> {
        let abs = if rel.is_empty() { self.root.clone() } else { self.root.join(rel) };
        let wd = self.watches.add(&abs, mask())?;
        self.dirs.insert(wd, rel.to_owned());
        Ok(())
    }

    /// 新出现的目录（或规则变化后新纳入的目录）补上监听；失败时请求重扫。
    fn addTree(&mut self, rel: &str, tx: &mpsc::Sender<Msg>) {
        let already: BTreeSet<&String> = self.dirs.values().collect();
        let fresh: Vec<String> = collectDirs(&self.root.clone(), &mut self.rules, rel).into_iter().filter(|d| !already.contains(d)).collect();
        for dir in fresh {
            if self.add(&dir).is_err() {
                let _ = tx.send(Msg::Rescan);
            }
        }
    }
}

fn handle(state: &mut State, event: inotify::Event<&std::ffi::OsStr>, tx: &mpsc::Sender<Msg>) {
    if event.mask.contains(inotify::EventMask::Q_OVERFLOW) {
        let _ = tx.send(Msg::Rescan);
        return;
    }
    if event.mask.contains(inotify::EventMask::IGNORED) {
        state.dirs.remove(&event.wd);
        return;
    }
    let Some(dir) = state.dirs.get(&event.wd).cloned() else { return };
    let Some(name) = event.name.and_then(|n| n.to_str()) else { return };
    let rel = childRel(&dir, name);
    if rel == ".git/info/exclude" {
        // 仓库本地排除规则变化：重新读取并通知本地重新计算规则集
        if let Ok(text) = std::fs::read_to_string(state.root.join(&rel)) {
            state.rules.setInfo(&text);
        }
        let _ = tx.send(Msg::Path(rel));
        return;
    }
    if !validRel(&rel) {
        return;
    }
    let isDir = event.mask.contains(inotify::EventMask::ISDIR);
    let ruleFile = name == ".gitignore";
    if !ruleFile && state.rules.decide(&rel, isDir) != Verdict::Include {
        return;
    }
    if isDir && event.mask.intersects(inotify::EventMask::CREATE | inotify::EventMask::MOVED_TO) {
        state.addTree(&rel, tx);
    }
    if ruleFile {
        // 规则文件变化可能让原先被忽略的目录被纳入，重新读取并补监听
        if let Ok(text) = std::fs::read_to_string(state.root.join(&rel)) {
            state.rules.addLevel(&dir, &text);
        }
        state.addTree(&dir, tx);
    }
    let _ = tx.send(Msg::Path(rel));
}

fn readerLoop(id: u64, mut inotify: Inotify, mut state: State, tx: mpsc::Sender<Msg>) {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match inotify.read_events_blocking(&mut buffer) {
            Ok(events) => {
                for event in events {
                    handle(&mut state, event, &tx);
                }
            }
            Err(_) => {
                wire::event(json!({"event": "degraded", "watchId": id, "reason": "readFailed"}));
                std::process::exit(1);
            }
        }
    }
}

/// 批量输出：先等到第一条，再合并 80ms 内（最长 500ms）到达的路径。
fn emitterLoop(id: u64, rx: mpsc::Receiver<Msg>) {
    while let Ok(first) = rx.recv() {
        let mut paths = BTreeSet::new();
        let mut rescan = false;
        let started = Instant::now();
        let mut next = Some(first);
        while let Some(msg) = next.take() {
            match msg {
                Msg::Path(p) => {
                    paths.insert(p);
                }
                Msg::Rescan => rescan = true,
            }
            if started.elapsed() < batchMax {
                next = rx.recv_timeout(batchQuiet).ok();
            }
        }
        let all: Vec<String> = paths.into_iter().collect();
        for (i, chunk) in all.chunks(eventChunk).enumerate() {
            wire::event(json!({"event": "watch", "watchId": id, "paths": chunk, "rescan": rescan && i == 0}));
        }
        if all.is_empty() && rescan {
            wire::event(json!({"event": "watch", "watchId": id, "paths": Vec::<String>::new(), "rescan": true}));
        }
    }
}

/// `watch {root, rules}`：回复监听的目录数与系统上限；`degraded` 为真时不会有任何监听在运行。
pub fn start(session: &mut Session, request: &Request) -> Result<Reply, Fail> {
    if let Some(dirs) = session.watches.get(&request.watchId) {
        return Ok(Reply::json(json!({"dirs": dirs, "limit": maxWatches(), "degraded": false, "existing": true})));
    }
    let root = openRoot(&request.root)?;
    let mut rules = Rules::new(&request.rules);
    if rules.gitignoreMode()
        && let Ok(text) = std::fs::read_to_string(root.join(".git/info/exclude"))
    {
        rules.setInfo(&text);
    }
    let dirs = collectDirs(&root, &mut rules, "");
    let limit = maxWatches();
    if limit != 0 && (dirs.len() as u64) * 12 / 10 + 64 > limit {
        return Ok(Reply::json(json!({"dirs": dirs.len(), "limit": limit, "degraded": true, "reason": "watchLimit"})));
    }
    let inotify = Inotify::init().map_err(|_| Fail::new("watchFailed", "无法初始化 inotify"))?;
    let mut state = State { root: root.clone(), rules, watches: inotify.watches(), dirs: HashMap::new() };
    for dir in &dirs {
        if state.add(dir).is_err() {
            return Ok(Reply::json(json!({"dirs": dirs.len(), "limit": limit, "degraded": true, "reason": "watchLimit"})));
        }
    }
    if state.root.join(".git/info").is_dir() {
        let _ = state.add(".git/info");
    }
    let (tx, rx) = mpsc::channel();
    let id = request.watchId;
    std::thread::spawn(move || emitterLoop(id, rx));
    std::thread::spawn(move || readerLoop(id, inotify, state, tx));
    session.watches.insert(id, dirs.len() as u64);
    Ok(Reply::json(json!({"dirs": dirs.len(), "limit": limit, "degraded": false})))
}
