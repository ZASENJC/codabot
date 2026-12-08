//! 中栏 CC 内核的端到端验证（设计 harnessTermViewDesign §11 TV2–TV4）：经真实 SSH 连到测试 sshd，在受管 tmux 里运行
//! 模拟 Claude Code TUI 的脚本（`tests/fixtures/fakeClaude.sh`，按 TV0 实测格式写会话记录、画输入框与转圈行），
//! 走一遍新建会话、中栏发送、工作中原生排队、清空半句输入框、`tail -F` 增量推送、分页与 `/clear` 换文件。
//!
//! 默认忽略。运行前把脚本装进测试机（`~/.local/bin/claude` 以 `exec -a claude` 调用它），再：
//! `CODA_HARNESS_E2E_SSH=127.0.0.1:22922 CODA_HARNESS_E2E_USER=coda CODA_HARNESS_E2E_KEY=<私钥路径> cargo test -p coda-harness --test termViewE2e -- --ignored --nocapture`
#![allow(non_snake_case)]

use coda_harness::remote::api::{ConnectResult, Subscribe, TerminalInput};
use coda_harness::remote::convApi::{CcCreate, ComposeRequest};
use coda_harness::remote::{RemoteError, RemoteHub, SecretStore};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

#[derive(Default)]
struct MemSecrets(Mutex<HashMap<String, String>>);

impl SecretStore for MemSecrets {
    fn store(&self, secret: &str) -> Result<String, RemoteError> {
        let handle = uuid::Uuid::new_v4().simple().to_string();
        self.0.lock().insert(handle.clone(), secret.to_owned());
        Ok(handle)
    }
    fn load(&self, handle: &str) -> Result<Zeroizing<String>, RemoteError> {
        self.0.lock().get(handle).cloned().map(Zeroizing::new).ok_or_else(|| RemoteError::bad("no secret"))
    }
    fn remove(&self, handle: &str) -> Result<(), RemoteError> {
        self.0.lock().remove(handle);
        Ok(())
    }
}

type Events = Arc<Mutex<Vec<Value>>>;

async fn waitEvent(events: &Events, timeout: Duration, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        let snapshot = events.lock().clone();
        if let Some(found) = snapshot.into_iter().find(|e| pred(e)) {
            return found;
        }
        assert!(Instant::now() < deadline, "等待超时：{what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn entriesOf(events: &Events, terminalId: &str) -> Vec<Value> {
    events
        .lock()
        .iter()
        .filter(|e| e["type"] == "term.transcript" && e["terminalId"] == terminalId)
        .flat_map(|e| e["entries"].as_array().cloned().unwrap_or_default())
        .collect()
}

fn hasEntry(events: &Events, terminalId: &str, kind: &str, text: &str) -> bool {
    entriesOf(events, terminalId).iter().any(|e| e["kind"] == kind && e["text"].as_str().is_some_and(|t| t.contains(text)))
}

async fn waitState(hub: &Arc<RemoteHub>, terminalId: &str, state: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        let list = hub.listTerminals().await;
        let found = list.terminals.iter().find(|t| t.terminalId == terminalId).map(|t| serde_json::to_value(t.agent).unwrap()["state"].clone());
        if found.as_ref().is_some_and(|s| s == state) {
            return;
        }
        assert!(Instant::now() < deadline, "终端没有进入 {state}（当前 {found:?}）");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

fn step(name: &str) {
    eprintln!("[e2e] {name}");
}

fn compose(value: Value) -> ComposeRequest {
    serde_json::from_value(value).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "需要测试 sshd 与模拟 CLI，见文件头"]
async fn ccConversationEndToEnd() {
    let Ok(addr) = std::env::var("CODA_HARNESS_E2E_SSH") else { return };
    let (host, port) = addr.rsplit_once(':').unwrap();
    let user = std::env::var("CODA_HARNESS_E2E_USER").unwrap_or_else(|_| "coda".into());
    let key = std::env::var("CODA_HARNESS_E2E_KEY").expect("CODA_HARNESS_E2E_KEY");
    let dir = std::env::temp_dir().join(format!("ccE2e-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let hub = RemoteHub::new(dir.clone(), Arc::new(MemSecrets::default()));

    let input = serde_json::from_value(json!({"alias": "e2e", "host": host, "port": port.parse::<u16>().unwrap(), "username": user, "authKind": "keyFile", "keyPath": key})).unwrap();
    let hostId = hub.createHost(input).await.unwrap().hostId;
    step("connect");
    let first = hub.connect(&hostId, serde_json::from_value(json!({})).unwrap()).await.unwrap();
    if let ConnectResult::HostKeyUntrusted { fingerprint, .. } = first {
        let trusted = hub.connect(&hostId, serde_json::from_value(json!({"trustFingerprint": fingerprint})).unwrap()).await.unwrap();
        assert!(matches!(trusted, ConnectResult::Connected { .. }));
    }

    // 事件流：收集全部事件
    step("stream");
    let stream = hub.openStream();
    let streamId = stream.streamId.clone();
    let events: Events = Arc::default();
    let sink = events.clone();
    let mut lines = stream.lines;
    tokio::spawn(async move {
        while let Some(line) = lines.recv().await {
            if let Ok(value) = serde_json::from_slice::<Value>(&line) {
                sink.lock().push(value);
            }
        }
    });

    // 新建：受管 tmux 终端里运行（模拟的）CC TUI
    step("create");
    let created = hub.ccCreate(serde_json::from_value::<CcCreate>(json!({"hostId": hostId, "cwd": "/home/coda/proj", "project": "/tmp/e2eProject"})).unwrap()).await.unwrap();
    let terminalId = created.terminalId.clone().unwrap();
    assert_eq!(created.sessionId.len(), 36);
    let subscribe: Subscribe = serde_json::from_value(json!({"terminals": [], "conversation": [terminalId]})).unwrap();
    hub.subscribe(&streamId, subscribe).unwrap();
    waitState(&hub, &terminalId, "idle", Duration::from_secs(20)).await;
    step("compose");

    // 中栏发送：空闲时直接发，会话记录核对到用户消息
    let outcome = hub.compose(&terminalId, compose(json!({"message": "hello e2e"}))).await.unwrap();
    assert!(!outcome.queued && !outcome.tookControl);
    waitEvent(&events, Duration::from_secs(15), "用户消息与回复推送", |_| hasEntry(&events, &terminalId, "text", "Echo: hello e2e")).await;
    // 新会话的记录文件在首条消息后才出现：跟读从开头读起，首条用户消息也在推送里
    assert!(hasEntry(&events, &terminalId, "user", "hello e2e"));
    let page = hub.conversationPage(&terminalId, None, None).await.unwrap();
    assert_eq!(page.sessionId, created.sessionId);
    assert!(page.entries.iter().any(|e| serde_json::to_value(e).unwrap()["text"] == "Echo: hello e2e"));
    assert_eq!(page.meta.model.as_deref(), Some("claude-fake-1"));

    // 推送不丢不重：事件的偏移首尾相接
    step("offsets");
    let offsets: Vec<(u64, u64)> = events.lock().iter().filter(|e| e["type"] == "term.transcript").map(|e| (e["fromOffset"].as_u64().unwrap(), e["nextOffset"].as_u64().unwrap())).collect();
    for pair in offsets.windows(2) {
        assert_eq!(pair[0].1, pair[1].0, "推送偏移不连续：{offsets:?}");
    }

    // 工作中原生排队；实时层推转圈行与屏幕上正在生成的正文，空闲后推 null 清掉
    step("queue");
    hub.compose(&terminalId, compose(json!({"message": "busy turn"}))).await.unwrap();
    waitState(&hub, &terminalId, "working", Duration::from_secs(5)).await;
    waitEvent(&events, Duration::from_secs(5), "实时层转圈行", |e| e["type"] == "term.live" && e["live"]["spinner"]["verb"] == "Fakeing").await;
    let queued = hub.compose(&terminalId, compose(json!({"message": "queued one", "queue": true}))).await.unwrap();
    assert!(queued.queued);
    waitEvent(&events, Duration::from_secs(20), "排队消息送达并回复", |_| hasEntry(&events, &terminalId, "text", "Echo: queued one")).await;
    assert!(entriesOf(&events, &terminalId).iter().any(|e| e["kind"] == "queue" && e["op"] == "enqueue"));
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;
    let lives: Vec<Value> = events.lock().iter().filter(|e| e["type"] == "term.live").cloned().collect();
    assert!(lives.iter().any(|e| e["live"]["text"] == "Echo: busy turn"), "实时层没有正在生成的正文");
    assert!(lives.iter().any(|e| e["live"]["queued"].as_array().is_some_and(|q| q.iter().any(|t| t == "queued one"))), "实时层没有排队消息");
    waitEvent(&events, Duration::from_secs(5), "空闲后清掉实时块", |e| e["type"] == "term.live" && e["live"].is_null()).await;
    let seqs: Vec<u64> = events.lock().iter().filter(|e| e["type"] == "term.live").map(|e| e["seq"].as_u64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "实时层序号不递增：{seqs:?}");

    // 终端输入框有半句：拒绝，确认清空后发送
    step("draft");
    hub.input(&terminalId, serde_json::from_value::<TerminalInput>(json!({"inputSeq": 1, "origin": "key", "data": "draft words"})).unwrap()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let refused = hub.compose(&terminalId, compose(json!({"message": "after draft"}))).await.unwrap_err();
    assert_eq!(refused.code, Some("PROMPT_NOT_EMPTY"));
    hub.compose(&terminalId, compose(json!({"message": "after draft", "clearPrompt": true}))).await.unwrap();
    waitEvent(&events, Duration::from_secs(15), "清空后发送", |_| hasEntry(&events, &terminalId, "text", "Echo: after draft")).await;
    assert!(!hasEntry(&events, &terminalId, "user", "draft words"));
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;

    // /clear 换文件：跟读按进程登记重新定位，从新文件开头读并带 reset
    step("clear");
    hub.compose(&terminalId, compose(json!({"command": "/clear"}))).await.unwrap();
    let reset = waitEvent(&events, Duration::from_secs(15), "换文件的 reset 事件", |e| e["type"] == "term.transcript" && e["reset"] == true).await;
    let newPath = reset["path"].as_str().unwrap().to_owned();
    assert!(!newPath.ends_with(&format!("{}.jsonl", created.sessionId)));
    hub.compose(&terminalId, compose(json!({"message": "after clear"}))).await.unwrap();
    waitEvent(&events, Duration::from_secs(15), "换文件后的回复", |e| {
        e["type"] == "term.transcript" && e["path"] == newPath.as_str() && e["entries"].as_array().is_some_and(|list| list.iter().any(|x| x["text"] == "Echo: after clear"))
    })
    .await;
    let page = hub.conversationPage(&terminalId, None, None).await.unwrap();
    assert_eq!(page.path, newPath);
    assert_eq!(page.meta.title.as_deref(), Some("Fake after clear"));

    // 索引：列出并认领终端
    step("index");
    let list = hub.ccSessions().unwrap();
    assert!(list.sessions.iter().any(|s| s.sessionId == created.sessionId && s.terminalId.as_deref() == Some(terminalId.as_str())));

    // 「重启」：同一数据目录新起一个中枢，按索引里的受管 tmux 会话名接回后认领，并能读到换文件后的会话记录
    step("restart");
    let tmuxName = created.tmuxSession.clone().expect("受管 tmux 会话名");
    let hub2 = RemoteHub::new(dir.clone(), Arc::new(MemSecrets::default()));
    let reconnected = hub2.connect(&hostId, serde_json::from_value(json!({})).unwrap()).await.unwrap();
    assert!(matches!(reconnected, ConnectResult::Connected { .. }), "指纹已信任，应直接连上");
    let before = hub2.ccSessions().unwrap();
    assert!(before.sessions.iter().all(|s| s.terminalId.is_none()), "重启后终端编号不应沿用");
    let attached = hub2
        .openTerminal(serde_json::from_value(json!({"hostId": hostId, "launch": "claudeCode", "persistence": "tmux", "cols": 120, "rows": 36, "attachSession": tmuxName})).unwrap())
        .await
        .unwrap();
    let claimed = hub2.ccSessions().unwrap();
    assert!(claimed.sessions.iter().any(|s| s.sessionId == created.sessionId && s.terminalId.as_deref() == Some(attached.terminalId.as_str())), "接回后没有认领");
    let deadline = Instant::now() + Duration::from_secs(20);
    let page = loop {
        match hub2.conversationPage(&attached.terminalId, None, None).await {
            Ok(page) => break page,
            Err(error) => {
                assert!(Instant::now() < deadline, "接回后读不到会话记录：{}", error.message);
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    };
    assert_eq!(page.path, newPath);
    hub2.closeTerminal(&attached.terminalId, Some(coda_harness::remote::api::CloseMode::Detach)).await.unwrap();
    drop(hub2);

    // 删除时结束远端会话
    hub.ccDelete(&created.sessionId, Some(coda_harness::remote::api::CloseMode::Kill)).await.unwrap();
    assert!(hub.ccSessions().unwrap().sessions.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
