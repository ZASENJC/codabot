//! 中栏 CC 内核的端到端验证（设计 harnessTermViewDesign §11 TV2–TV5）：经真实 SSH 连到测试 sshd，在受管 tmux 里运行
//! 模拟 Claude Code TUI 的脚本（`tests/fixtures/fakeClaude.sh`，按 TV0 实测格式写会话记录、画输入框与转圈行），
//! 走一遍新建会话、中栏发送、工作中原生排队、清空半句输入框、`tail -F` 增量推送、分页与 `/clear` 换文件、实时层、
//! 重启接回（并发接回同一个会话只开一个终端），TV5 的权限卡、权限模式、模型选择器、子代理记录、接入已有终端与远端历史续接，
//! 以及直接切换模型与思考强度、新建时的启动参数、终端结束后按索引读记录并续接。不动用真实 CC。
//!
//! 默认忽略。运行前把脚本装进测试机（`~/.local/bin/claude` 以 `exec -a claude` 调用它），再：
//! `CODA_HARNESS_E2E_SSH=127.0.0.1:22922 CODA_HARNESS_E2E_USER=coda CODA_HARNESS_E2E_KEY=<私钥路径> cargo test -p coda-harness --test termViewE2e -- --ignored --nocapture`
#![allow(non_snake_case)]
// 端到端验证直接把进度打到终端。
#![allow(clippy::disallowed_macros)]

use coda_harness::remote::api::{ConnectResult, Subscribe, TerminalInput};
use coda_harness::remote::agentApi::ExecRequest;
use coda_harness::remote::api::CloseMode;
use coda_harness::remote::convApi::{CcAttach, CcCreate, ComposeRequest};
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
    waitEventFrom(events, 0, timeout, what, pred).await
}

/// 只看第 `from` 个事件之后的。
async fn waitEventFrom(events: &Events, from: usize, timeout: Duration, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        let snapshot = events.lock().clone();
        if let Some(found) = snapshot.into_iter().skip(from).find(|e| pred(e)) {
            return found;
        }
        assert!(Instant::now() < deadline, "等待超时：{what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 画面稳定后（重画中途的半帧过去）最新的一个满足条件的实时层事件，像前端一样以最新的为准。
async fn settledLive(events: &Events, pred: impl Fn(&Value) -> bool) -> Value {
    tokio::time::sleep(Duration::from_millis(600)).await;
    events.lock().iter().rev().find(|e| e["type"] == "term.live" && pred(e)).cloned().expect("实时层事件")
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

    // 上次失败的运行可能留下模拟 CC 的 tmux 会话与会话记录：先清掉（只动测试目录里的）
    let _ = hub
        .remoteExec(ExecRequest {
            hostId: hostId.clone(),
            command: "tmux -L coda-harness list-panes -a -F '#{session_name} #{pane_current_path}' 2>/dev/null | awk '$2 == \"/home/coda/proj\" {print $1}' | xargs -r -n1 tmux -L coda-harness kill-session -t; rm -rf ~/.claude/projects/-home-coda-proj ~/.claude/fakeDefaultSaved ~/.claude/fakeLaunch".into(),
            cwd: None,
            timeoutMs: None,
        })
        .await;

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

    // 中栏发送：空闲时直接发，会话记录核对到用户消息；Harness 接管中则先收回（TV3）
    hub.takeover(&terminalId, "e2eRun", "端到端测试接管").await.unwrap();
    let outcome = hub.compose(&terminalId, compose(json!({"message": "hello e2e"}))).await.unwrap();
    assert!(!outcome.queued && outcome.tookControl, "接管中发送应先收回控制权");
    let control = hub.listTerminals().await.terminals.iter().find(|t| t.terminalId == terminalId).map(|t| serde_json::to_value(&t.control).unwrap());
    assert_eq!(control.as_ref().map(|c| c["kind"].clone()), Some(json!("human")), "收回后应由真人控制：{control:?}");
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
    assert!(lives.iter().all(|e| !e["live"].to_string().contains("Tip:")), "转圈行下的提示进了实时层");
    // 空闲后实时层只剩页脚模式：最后一个带转圈行或正文的事件之后，要有一个两者都没有的
    let lastBusy = events.lock().iter().rposition(|e| e["type"] == "term.live" && (!e["live"]["spinner"].is_null() || !e["live"]["text"].is_null())).unwrap();
    let idleLive = waitEventFrom(&events, lastBusy + 1, Duration::from_secs(5), "空闲后清掉实时块", |e| e["type"] == "term.live").await;
    assert!(idleLive["live"]["spinner"].is_null() && idleLive["live"]["text"].is_null() && idleLive["live"]["queued"].is_null(), "{idleLive}");
    assert_eq!(idleLive["live"]["mode"], "default");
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
    // 换会话后索引拆成两条：终端交给新会话，原会话留作已结束的历史（§6.2）
    let newId = newPath.rsplit('/').next().unwrap().trim_end_matches(".jsonl").to_owned();
    let split = hub.ccSessions().unwrap();
    assert!(split.sessions.iter().any(|s| s.sessionId == newId && s.terminalId.as_deref() == Some(terminalId.as_str())), "换会话后终端应归新会话");
    assert!(split.sessions.iter().any(|s| s.sessionId == created.sessionId && s.terminalId.is_none() && s.tmuxSession.is_none()), "原会话应留作已结束的历史");

    // TV5 权限模式：Shift+Tab 循环到目标并核对页脚，实时层带页脚模式；转一圈没有的模式拒绝并转回原来的
    step("mode");
    let switched = hub.compose(&terminalId, compose(json!({"mode": "plan"}))).await.unwrap();
    assert_eq!(switched.mode.as_deref(), Some("plan"));
    waitEvent(&events, Duration::from_secs(5), "实时层页脚模式 plan", |e| e["type"] == "term.live" && e["live"]["mode"] == "plan").await;
    let refused = hub.compose(&terminalId, compose(json!({"mode": "bypassPermissions"}))).await.unwrap_err();
    assert_eq!(refused.code, Some("MODE_UNAVAILABLE"));
    let back = hub.compose(&terminalId, compose(json!({"mode": "default"}))).await.unwrap();
    assert_eq!(back.mode.as_deref(), Some("default"));

    // TV5 权限菜单：实时层带卡片（选项与指纹），指纹不符拒绝、等待作答时不收消息，带对的指纹按数字作答
    step("permission");
    let mark = events.lock().len();
    hub.compose(&terminalId, compose(json!({"message": "perm:echo hi"}))).await.unwrap();
    waitEventFrom(&events, mark, Duration::from_secs(10), "权限卡", |e| e["type"] == "term.live" && e["live"]["dialog"]["kind"] == "permission").await;
    let asked = settledLive(&events, |e| e["live"]["dialog"]["kind"] == "permission").await;
    let dialog = &asked["live"]["dialog"];
    assert_eq!(dialog["options"][0], "Yes");
    assert_eq!(dialog["options"][2], "No");
    assert!(dialog["title"].as_str().unwrap().contains("Do you want to proceed?"), "{dialog}");
    let fingerprint = dialog["fingerprint"].as_str().unwrap().to_owned();
    let stale = hub.compose(&terminalId, compose(json!({"key": "1", "dialogFingerprint": "stale"}))).await.unwrap_err();
    assert_eq!(stale.code, Some("DIALOG_CHANGED"));
    let blocked = hub.compose(&terminalId, compose(json!({"message": "while asking"}))).await.unwrap_err();
    assert_eq!(blocked.code, Some("AWAITING_HUMAN"));
    hub.compose(&terminalId, compose(json!({"key": "1", "dialogFingerprint": fingerprint}))).await.unwrap();
    waitEvent(&events, Duration::from_secs(15), "授权后执行并回复", |_| hasEntry(&events, &terminalId, "text", "Echo: ran echo hi")).await;
    assert!(hasEntry(&events, &terminalId, "toolResult", "ran echo hi"));
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;
    // 拒绝：选「No」后回合被打断
    let mark = events.lock().len();
    hub.compose(&terminalId, compose(json!({"message": "perm:touch nope"}))).await.unwrap();
    waitEventFrom(&events, mark, Duration::from_secs(10), "第二张权限卡", |e| e["type"] == "term.live" && e["live"]["dialog"]["kind"] == "permission").await;
    let asked = settledLive(&events, |e| e["live"]["dialog"]["kind"] == "permission").await;
    let fingerprint = asked["live"]["dialog"]["fingerprint"].as_str().unwrap().to_owned();
    hub.compose(&terminalId, compose(json!({"key": "3", "dialogFingerprint": fingerprint}))).await.unwrap();
    waitEventFrom(&events, mark, Duration::from_secs(10), "拒绝后打断", |e| e["type"] == "term.transcript" && e["entries"].as_array().is_some_and(|list| list.iter().any(|x| x["kind"] == "interrupted"))).await;
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;

    // TV5 模型：`/model` 打开选择器 → 实时层标成 model 选择器 → 方向键移到所选项再按 s（只改本会话），绝不回车
    step("model");
    let mark = events.lock().len();
    hub.compose(&terminalId, compose(json!({"command": "/model"}))).await.unwrap();
    waitEventFrom(&events, mark, Duration::from_secs(10), "模型选择器", |e| e["type"] == "term.live" && e["live"]["dialog"]["picker"] == "model").await;
    let picker = settledLive(&events, |e| e["live"]["dialog"]["picker"] == "model").await;
    let dialog = &picker["live"]["dialog"];
    assert_eq!(dialog["selected"], 1);
    assert!(dialog["options"][2].as_str().unwrap().starts_with("Fake Haiku"), "{dialog}");
    let fingerprint = dialog["fingerprint"].as_str().unwrap().to_owned();
    let stale = hub.compose(&terminalId, compose(json!({"modelPick": 2, "dialogFingerprint": "stale"}))).await.unwrap_err();
    assert_eq!(stale.code, Some("DIALOG_CHANGED"));
    // 不需主人授权的对话框，中栏卡片带了指纹也核对
    let stale = hub.compose(&terminalId, compose(json!({"key": "1", "dialogFingerprint": "stale"}))).await.unwrap_err();
    assert_eq!(stale.code, Some("DIALOG_CHANGED"));
    hub.compose(&terminalId, compose(json!({"modelPick": 2, "dialogFingerprint": fingerprint}))).await.unwrap();
    waitEvent(&events, Duration::from_secs(10), "切模型的命令输出", |_| hasEntry(&events, &terminalId, "commandOutput", "Set model to Fake Haiku for this session only")).await;
    let saved = hub.remoteExec(ExecRequest { hostId: hostId.clone(), command: "test -e ~/.claude/fakeDefaultSaved && echo SAVED || echo CLEAN".into(), cwd: None, timeoutMs: None }).await.unwrap();
    assert_eq!(saved.stdout.trim(), "CLEAN", "选择器里按过回车（改了默认模型）");
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;
    hub.compose(&terminalId, compose(json!({"message": "after model"}))).await.unwrap();
    waitEvent(&events, Duration::from_secs(15), "换模型后的回复", |_| hasEntry(&events, &terminalId, "text", "Echo: after model")).await;
    assert_eq!(hub.conversationPage(&terminalId, None, None).await.unwrap().meta.model.as_deref(), Some("claude-fake-haiku"));
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;

    // 直接切换模型与思考强度（§6.6）：后端自己开 `/model`、按名称移到目标、`←` / `→` 调强度、按 `s`，从不回车
    step("switchModel");
    let switched = hub.compose(&terminalId, compose(json!({"switchModel": {"model": "opus", "effort": "max"}}))).await.unwrap();
    assert_eq!((switched.model.as_deref(), switched.effort.as_deref()), (Some("Fake Opus"), Some("max")), "{:?}", switched.models);
    assert_eq!(switched.models.len(), 3, "{:?}", switched.models);
    waitEvent(&events, Duration::from_secs(10), "直接切换的命令输出", |_| hasEntry(&events, &terminalId, "commandOutput", "Set model to Fake Opus for this session only with max effort")).await;
    let meta = hub.conversationPage(&terminalId, None, None).await.unwrap().meta;
    assert_eq!((meta.model.as_deref(), meta.effort.as_deref()), (Some("Fake Opus"), Some("max")), "命令输出应折进状态");
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;
    let lowered = hub.compose(&terminalId, compose(json!({"switchModel": {"effort": "low"}}))).await.unwrap();
    assert_eq!((lowered.model.as_deref(), lowered.effort.as_deref()), (Some("Fake Opus"), Some("low")));
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;
    // 选择器里没有的模型、所选模型不支持调强度：按 Esc 关掉选择器，原样保留
    let missing = hub.compose(&terminalId, compose(json!({"switchModel": {"model": "nope"}}))).await.unwrap_err();
    assert_eq!(missing.code, Some("MODEL_NOT_FOUND"));
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;
    let unsupported = hub.compose(&terminalId, compose(json!({"switchModel": {"model": "haiku", "effort": "high"}}))).await.unwrap_err();
    assert_eq!(unsupported.code, Some("EFFORT_UNAVAILABLE"));
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;
    waitEvent(&events, Duration::from_secs(10), "关掉选择器后保留原模型", |_| hasEntry(&events, &terminalId, "commandOutput", "Kept model as Fake Opus")).await;
    let bad = hub.compose(&terminalId, compose(json!({"switchModel": {"effort": "turbo"}}))).await.unwrap_err();
    assert_eq!(bad.status, 400);
    let saved = hub.remoteExec(ExecRequest { hostId: hostId.clone(), command: "test -e ~/.claude/fakeDefaultSaved && echo SAVED || echo CLEAN".into(), cwd: None, timeoutMs: None }).await.unwrap();
    assert_eq!(saved.stdout.trim(), "CLEAN", "直接切换时在选择器里按过回车（改了默认模型）");

    // TV5 子代理：工具结果带 agentId，按它读子代理自己的会话记录
    step("subagent");
    hub.compose(&terminalId, compose(json!({"message": "sub: go"}))).await.unwrap();
    waitEvent(&events, Duration::from_secs(15), "子代理回合", |_| hasEntry(&events, &terminalId, "text", "Echo: sub: go")).await;
    let agentId = entriesOf(&events, &terminalId).iter().find_map(|e| (e["kind"] == "toolResult").then(|| e["extra"]["agentId"].as_str().map(str::to_owned)).flatten()).expect("工具结果里的 agentId");
    let sub = hub.conversationSubagent(&terminalId, &agentId).await.unwrap();
    let subEntries: Vec<Value> = sub.entries.iter().map(|e| serde_json::to_value(e).unwrap()).collect();
    assert!(subEntries.iter().any(|e| e["kind"] == "user" && e["text"] == "say hi"), "{subEntries:?}");
    assert!(subEntries.iter().any(|e| e["kind"] == "text" && e["text"] == "Sub says hi"), "{subEntries:?}");
    assert!(!sub.truncated);
    assert!(hub.conversationSubagent(&terminalId, "../x").await.is_err());
    assert_eq!(hub.conversationSubagent(&terminalId, "anope").await.unwrap_err().code, Some("SUBAGENT_NOT_FOUND"));
    waitState(&hub, &terminalId, "idle", Duration::from_secs(10)).await;

    // 索引：列出并认领终端
    step("index");
    let list = hub.ccSessions().unwrap();
    assert!(list.sessions.iter().any(|s| s.sessionId == newId && s.terminalId.as_deref() == Some(terminalId.as_str())));

    // 会话还在跑时不另开 `--resume`（两个 CC 会写同一份会话记录，原 tmux 会话成孤儿）
    let resumeRequest = || serde_json::from_value::<CcCreate>(json!({"hostId": hostId, "cwd": "/home/coda/proj", "resume": newId})).unwrap();
    assert_eq!(hub.ccCreate(resumeRequest()).await.unwrap_err().code, Some("CC_SESSION_OPEN"));

    // 「重启」：同一数据目录新起一个中枢，按索引里的受管 tmux 会话名接回后认领，并能读到换文件后的会话记录
    step("restart");
    let tmuxName = created.tmuxSession.clone().expect("受管 tmux 会话名");
    let hub2 = RemoteHub::new(dir.clone(), Arc::new(MemSecrets::default()));
    let reconnected = hub2.connect(&hostId, serde_json::from_value(json!({})).unwrap()).await.unwrap();
    assert!(matches!(reconnected, ConnectResult::Connected { .. }), "指纹已信任，应直接连上");
    let before = hub2.ccSessions().unwrap();
    assert!(before.sessions.iter().all(|s| s.terminalId.is_none()), "重启后终端编号不应沿用");
    // 还没接回、远端受管会话仍在：同样不续接
    assert_eq!(hub2.ccCreate(resumeRequest()).await.unwrap_err().code, Some("CC_SESSION_ALIVE"));
    // 同时接回同一个会话两次（前端监听重入）：只开一个终端
    let attachRequest = || serde_json::from_value(json!({"hostId": hostId, "launch": "claudeCode", "persistence": "tmux", "cols": 120, "rows": 36, "attachSession": tmuxName})).unwrap();
    let (first, second) = tokio::join!(hub2.openTerminal(attachRequest()), hub2.openTerminal(attachRequest()));
    let attached = first.unwrap();
    assert_eq!(second.unwrap().terminalId, attached.terminalId, "同一个 tmux 会话接回成了两个终端");
    assert_eq!(hub2.listTerminals().await.terminals.len(), 1);
    let claimed = hub2.ccSessions().unwrap();
    assert!(claimed.sessions.iter().any(|s| s.sessionId == newId && s.terminalId.as_deref() == Some(attached.terminalId.as_str())), "接回后没有认领");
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
    hub2.closeTerminal(&attached.terminalId, Some(CloseMode::Detach)).await.unwrap();
    drop(hub2);

    // TV5 接入已有终端：右栏手动开的 CC 终端，接入后进索引
    step("attach");
    let manual = hub
        .openTerminal(serde_json::from_value(json!({"hostId": hostId, "launch": "claudeCode", "persistence": "tmux", "cols": 120, "rows": 36, "cwd": "/home/coda/proj"})).unwrap())
        .await
        .unwrap();
    waitState(&hub, &manual.terminalId, "idle", Duration::from_secs(20)).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let manualCc = loop {
        match hub.ccAttach(CcAttach { terminalId: manual.terminalId.clone(), project: Some("/tmp/e2eProject".into()) }).await {
            Ok(session) => break session,
            Err(error) => {
                assert!(Instant::now() < deadline, "接入已有终端失败：{}", error.message);
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    };
    assert!(hub.ccSessions().unwrap().sessions.iter().any(|s| s.sessionId == manualCc.sessionId && s.terminalId.as_deref() == Some(manual.terminalId.as_str())));
    hub.ccDelete(&manualCc.sessionId, Some(CloseMode::Kill)).await.unwrap();

    // 删除时结束远端会话（终端归换会话后的新条目；原会话只是历史，删除只移出索引）
    hub.ccDelete(&newId, Some(CloseMode::Kill)).await.unwrap();
    hub.ccDelete(&created.sessionId, Some(CloseMode::Kill)).await.unwrap();
    assert!(hub.ccSessions().unwrap().sessions.is_empty());

    // TV5 远端历史与续接：`/clear` 之后的那个文件在历史里，续接后读到原来的记录
    step("history");
    let history = hub.ccHistory(&hostId, "/home/coda/proj").await.unwrap();
    let item = history.items.iter().find(|i| i.sessionId == newId).expect("历史里有换文件后的会话");
    assert!(item.title.starts_with("Fake "), "{}", item.title);
    step("resume");
    let resumed = hub.ccCreate(serde_json::from_value::<CcCreate>(json!({"hostId": hostId, "cwd": "/home/coda/proj", "project": "/tmp/e2eProject", "resume": newId})).unwrap()).await.unwrap();
    assert_eq!(resumed.sessionId, newId);
    let resumedTerminal = resumed.terminalId.clone().unwrap();
    waitState(&hub, &resumedTerminal, "idle", Duration::from_secs(20)).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let page = hub.conversationPage(&resumedTerminal, None, None).await;
        if let Ok(page) = page
            && page.path == newPath
            && page.entries.iter().any(|e| serde_json::to_value(e).unwrap()["text"] == "Echo: after clear")
        {
            break;
        }
        assert!(Instant::now() < deadline, "续接后读不到原来的会话记录");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    // 终端结束后会话留在索引里（§6.2）：按索引只读会话记录；再续接同一个会话时换掉原条目，沿用创建时间
    step("ended");
    hub.closeTerminal(&resumedTerminal, Some(CloseMode::Kill)).await.unwrap();
    let kept = hub.ccSessions().unwrap();
    let entry = kept.sessions.iter().find(|s| s.sessionId == newId).expect("终端结束后会话仍在索引里");
    assert!(entry.terminalId.is_none());
    let page = hub.ccConversationPage(&newId, None, None).await.unwrap();
    assert_eq!(page.path, newPath);
    assert!(page.entries.iter().any(|e| serde_json::to_value(e).unwrap()["text"] == "Echo: after clear"));
    assert_eq!(hub.ccConversationPage("nope", None, None).await.unwrap_err().status, 404);
    let again = hub.ccCreate(serde_json::from_value::<CcCreate>(json!({"hostId": hostId, "cwd": "/home/coda/proj", "resume": newId})).unwrap()).await.unwrap();
    assert_eq!(again.createdAt, resumed.createdAt);
    assert_eq!(again.project.as_deref(), Some("/tmp/e2eProject"), "续接时沿用原条目的工程");
    assert_eq!(hub.ccSessions().unwrap().sessions.iter().filter(|s| s.sessionId == newId).count(), 1);
    hub.ccDelete(&again.sessionId, Some(CloseMode::Kill)).await.unwrap();

    // 新建时选的模型与思考强度：作为启动参数（`--model` / `--effort`）交给 CC，并记进索引
    step("launch");
    let launched = hub.ccCreate(serde_json::from_value::<CcCreate>(json!({"hostId": hostId, "cwd": "/home/coda/proj", "project": "/tmp/e2eProject", "model": "haiku", "effort": "low"})).unwrap()).await.unwrap();
    assert_eq!((launched.model.as_deref(), launched.effort.as_deref()), (Some("haiku"), Some("low")));
    waitState(&hub, launched.terminalId.as_deref().unwrap(), "idle", Duration::from_secs(20)).await;
    let flags = hub.remoteExec(ExecRequest { hostId: hostId.clone(), command: "cat ~/.claude/fakeLaunch".into(), cwd: None, timeoutMs: None }).await.unwrap();
    assert_eq!(flags.stdout.trim(), "model=haiku effort=low");
    hub.ccDelete(&launched.sessionId, Some(CloseMode::Kill)).await.unwrap();
    let refused = hub.ccCreate(serde_json::from_value::<CcCreate>(json!({"hostId": hostId, "cwd": "/home/coda/proj", "effort": "turbo"})).unwrap()).await.unwrap_err();
    assert_eq!(refused.status, 400);
    let refused = hub.ccCreate(serde_json::from_value::<CcCreate>(json!({"hostId": hostId, "cwd": "/home/coda/proj", "model": "opus; rm -rf ~"})).unwrap()).await.unwrap_err();
    assert_eq!(refused.status, 400);

    // 清掉测试机上这次留下的会话记录与标记
    let _ = hub.remoteExec(ExecRequest { hostId: hostId.clone(), command: "rm -rf ~/.claude/projects/-home-coda-proj ~/.claude/fakeDefaultSaved ~/.claude/fakeLaunch".into(), cwd: None, timeoutMs: None }).await;
    let _ = std::fs::remove_dir_all(&dir);
}
