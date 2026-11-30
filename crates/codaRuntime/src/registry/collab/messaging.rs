//! Coda 协作消息类工具：`listBots`、`readBotChat`、`messageBot`、`postToGroup`、`waitGroup`，
//! 以及 `messageBot` 与 `desktop/direct.rs` 共用的原生后台回合启动器 `runNativeBotTurn`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    CollabCloudRelay, CollabContext, botMembers, ensureStrictKeys, extractEmbeddedStoreId,
    findBotInList, isGroupBot, jsonUpdate, listAllBots, maxCollabDepth, normalizeBotLookupName,
    reqTrimmedString,
};
use crate::{
    approval::Asker,
    bridge::UpdateSink,
    delegation::background::{BackgroundRequest, BackgroundTurn, CloudRelay, Relay, RelayKind},
    dispatch::NativeDispatch,
    history::HistoryDirectory,
    policy::{BotPolicy, PolicyInput, PolicyOutput, RelayKind as PolicyRelayKind, RelaySource},
    registry::groupBus::{GroupMember, groupTurnLimitsMaxWaitSeconds, groupTurnLimitsWaitSeconds},
};
use anyhow::{Context, Result, anyhow, bail};
use chrono::{SecondsFormat, Utc};
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
use http_body_util::BodyExt;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;

pub(crate) struct NativeBotTurnOptions {
    pub host: crate::desktop::DesktopHost,
    pub home: std::path::PathBuf,
    pub requestId: Uuid,
    pub targetFile: String,
    pub relay: Relay,
    pub modelId: String,
    pub localClient: bool,
    pub restricted: bool,
    pub depth: u32,
    pub cloudRelay: Option<CollabCloudRelay>,
}

fn formatRelayPrompt(relay: &Relay) -> String {
    let fallback = || relay.content.clone();
    let Ok(policy) = BotPolicy::start() else {
        return fallback();
    };
    let kind = match relay.kind {
        RelayKind::Bot => PolicyRelayKind::Bot,
        RelayKind::Group => PolicyRelayKind::Group,
        RelayKind::Timer => PolicyRelayKind::Timer,
    };
    match policy.callBot(
        PolicyInput::FormatRelayMessage {
            source: RelaySource {
                kind,
                name: relay.name.clone(),
                monitor: relay.monitor,
                direct: relay.direct,
                connector: false,
            },
            content: relay.content.clone(),
        },
        Cancellation::new(),
    ) {
        Ok(PolicyOutput::FormatRelayMessage(text)) if !text.trim().is_empty() => text,
        _ => fallback(),
    }
}

pub(crate) fn stripThinkingViaPolicy(text: &str) -> String {
    let Ok(policy) = BotPolicy::start() else {
        return text.trim().to_owned();
    };
    match policy.callBot(
        PolicyInput::StripThinkingChain {
            text: text.to_owned(),
        },
        Cancellation::new(),
    ) {
        Ok(PolicyOutput::StripThinkingChain(cleaned)) => cleaned.trim().to_owned(),
        _ => text.trim().to_owned(),
    }
}

fn summarizeProgressViaPolicy(text: &str) -> Option<String> {
    let policy = BotPolicy::start().ok()?;
    match policy.callBot(
        PolicyInput::SummarizeBotProgress {
            text: text.to_owned(),
            explicitOnly: true,
        },
        Cancellation::new(),
    ) {
        Ok(PolicyOutput::SummarizeBotProgress(s)) if !s.trim().is_empty() => Some(s),
        _ => None,
    }
}

/// 进程内通过 `NativeDispatch::background` 驱动目标 Coda 回合，流式读取 NDJSON 事件。
pub(crate) async fn runNativeBotTurn<F>(
    dispatch: Arc<NativeDispatch>,
    opts: NativeBotTurnOptions,
    cancel: &CancellationToken,
    mut onEvent: F,
) -> Result<String>
where
    F: FnMut(&Value),
{
    if cancel.is_cancelled() {
        bail!("已中断");
    }
    let thread = if opts.relay.kind == RelayKind::Group {
        let groupFile = opts
            .relay
            .file
            .as_deref()
            .context("群聊成员回合缺少群标识")?
            .to_owned();
        let groupName = opts.relay.name.clone();
        let hostForThread = opts.host.clone();
        let homeForThread = opts.home.clone();
        let targetForThread = opts.targetFile.clone();
        tokio::task::spawn_blocking(move || {
            hostForThread.ensureGroupThreadSync(
                &homeForThread,
                &groupFile,
                &groupName,
                &targetForThread,
            )
        })
        .await
        .context("初始化群成员线程失败")?
        .map_err(|e| anyhow!("{}", e.message))?
    } else {
        opts.targetFile.clone()
    };
    let relayForPrompt = opts.relay.clone();
    let prompt = tokio::task::spawn_blocking(move || formatRelayPrompt(&relayForPrompt))
        .await
        .unwrap_or_else(|_| opts.relay.content.clone());

    let requestId = opts.requestId;
    let bgTurn = BackgroundTurn {
        requestId,
        file: opts.targetFile,
        thread,
        relay: opts.relay.clone(),
        prompt,
        modelId: opts.modelId,
        thinkingLevel: None,
        contextWindow: None,
        maxOutputTokens: None,
        localClient: opts.localClient,
        restricted: opts.restricted,
        externalConnector: false,
        sender: None,
        cloudRelay: opts.cloudRelay.map(|c| CloudRelay {
            userId: c.userId,
            tenant: c.tenant,
        }),
        qqGroup: None,
        depth: Some(opts.depth),
        intent: Some(opts.relay.content),
        queryText: None,
    };

    let response = dispatch
        .background(BackgroundRequest::Run(Box::new(bgTurn)))
        .await;
    let status = response.status();
    if !status.is_success() {
        let bytes = response
            .into_body()
            .collect()
            .await
            .map(|c| c.to_bytes())
            .unwrap_or_default();
        let msg = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "没能传给对方".into());
        bail!("{msg}");
    }

    let mut body = response.into_body();
    let mut buffer = String::new();
    let mut finalText = String::new();
    let mut streamError: Option<String> = None;

    let mut processLine = |line: &str| {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(ev) = serde_json::from_str::<Value>(trimmed) else {
            return;
        };
        match ev["type"].as_str().unwrap_or_default() {
            "text" => {
                if let Some(delta) = ev["delta"].as_str() {
                    finalText.push_str(delta);
                } else if let Some(content) = ev["content"].as_str() {
                    finalText = content.to_owned();
                }
            }
            "error" => {
                streamError = Some(
                    ev["message"]
                        .as_str()
                        .unwrap_or("对方执行出错")
                        .to_owned(),
                );
            }
            _ => {}
        }
        onEvent(&ev);
    };

    loop {
        let frame = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                let _ = dispatch.background(BackgroundRequest::Cancel { requestId }).await;
                bail!("已中断");
            }
            next = body.frame() => next,
        };
        let Some(frame) = frame else {
            break;
        };
        let frame = frame.map_err(|e| anyhow!("读取对方回复流失败：{e}"))?;
        if let Ok(data) = frame.into_data() {
            buffer.push_str(&String::from_utf8_lossy(&data));
            while let Some(pos) = buffer.find('\n') {
                let line: String = buffer.drain(..=pos).collect();
                processLine(&line);
            }
        }
    }
    if !buffer.trim().is_empty() {
        processLine(&buffer);
    }
    if cancel.is_cancelled() {
        bail!("已中断");
    }
    if let Some(err) = streamError {
        bail!("{err}");
    }
    Ok(finalText)
}

pub(super) async fn execListBots(ctx: &CollabContext) -> Result<Value> {
    let all = listAllBots(ctx).await?;
    let selfBot = all.iter().find(|b| b["file"].as_str() == Some(&ctx.selfFile));
    let isDefault = selfBot.is_some_and(|b| b["isDefault"] == true);
    let mut bots = Vec::new();
    for bot in &all {
        if bot["file"].as_str() == Some(&ctx.selfFile) {
            continue;
        }
        let mut entry = Map::new();
        entry.insert("name".into(), bot["name"].clone());
        entry.insert("file".into(), bot["file"].clone());
        entry.insert("storeId".into(), bot["storeId"].clone());
        if let Some(ws) = bot.get("workspace").filter(|v| v.is_string()) {
            entry.insert("workspace".into(), ws.clone());
        }
        entry.insert("group".into(), json!(isGroupBot(bot)));
        entry.insert("preview".into(), bot["preview"].clone());
        entry.insert("modified".into(), bot["modified"].clone());
        entry.insert("running".into(), bot["running"].clone());
        if isDefault {
            if let Some(members) = bot.get("members").and_then(Value::as_array) {
                let names: Vec<Value> = all
                    .iter()
                    .filter(|item| {
                        item["file"]
                            .as_str()
                            .is_some_and(|f| members.iter().any(|m| m.as_str() == Some(f)))
                    })
                    .map(|item| item["name"].clone())
                    .collect();
                entry.insert("members".into(), json!(names));
            }
            let routines: Vec<Value> = bot
                .get("timers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|t| {
                    json!({
                        "title": t["title"],
                        "schedule": t["schedule"],
                        "enabled": t["enabled"],
                        "lastRunAt": t.get("lastRunAt").cloned().unwrap_or(Value::Null),
                    })
                })
                .collect();
            entry.insert("routines".into(), json!(routines));
            entry.insert(
                "plugins".into(),
                bot.get("plugins")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .unwrap_or_else(|| json!("all")),
            );
            let personaState = if let Some(preset) = bot.get("preset").and_then(Value::as_str) {
                json!(preset)
            } else if bot.get("persona").and_then(Value::as_str).is_some() {
                json!("custom")
            } else {
                json!("default")
            };
            entry.insert("persona".into(), personaState);
            entry.insert(
                "workspace".into(),
                bot.get("workspace").cloned().unwrap_or(Value::Null),
            );
        }
        bots.push(Value::Object(entry));
    }
    Ok(json!({ "bots": bots }))
}

pub(super) async fn execReadBotChat(
    ctx: &CollabContext,
    args: &Value,
    cancel: &CancellationToken,
) -> Result<Value> {
    ensureStrictKeys(args, &["bot", "limit", "before"])?;
    let targetRef = reqTrimmedString(args, "bot", 128)?;
    let limitArg = match args.get("limit") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v.as_u64().filter(|&n| (1..=200).contains(&n)).context("limit 无效")?;
            Some(n as usize)
        }
    };
    let beforeArg = match args.get("before") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().context("before 无效")? as usize),
    };

    let all = listAllBots(ctx).await?;
    let isDefault = all
        .iter()
        .find(|b| b["file"].as_str() == Some(&ctx.selfFile))
        .is_some_and(|b| b["isDefault"] == true);
    let target = findBotInList(&all, &ctx.selfFile, &targetRef)?;
    if cancel.is_cancelled() {
        bail!("已中断");
    }
    let botFile = target["file"].as_str().context("目标缺少 file")?.to_owned();
    let botName = target["name"].as_str().unwrap_or_default().to_owned();

    let host = ctx.host.clone();
    let home = ctx.home.clone();
    let fileClone = botFile.clone();
    let detail = tokio::task::spawn_blocking(move || -> Result<Value> {
        let dir = HistoryDirectory::open(
            home.to_str().context("工作目录无效")?,
            ".agent/sessions",
            host.internalClient(),
        )?;
        let loaded = dir.read(&fileClone)?;
        let leaf = loaded.work.lastLeaf().map(str::to_owned);
        Ok(loaded.work.detail(&fileClone, leaf.as_deref())?)
    })
    .await
    .context("读取对话记录失败")??;

    let mut items: Vec<Value> = Vec::new();
    for msg in detail["messages"].as_array().into_iter().flatten() {
        extractChatItems(msg, &mut items);
    }

    let (maxMessages, maxLen, maxTotal) = if isDefault {
        (200usize, 4000usize, 30000usize)
    } else {
        (50usize, 2000usize, 12000usize)
    };
    let count = limitArg.unwrap_or(20).min(maxMessages);
    let mut start = beforeArg.unwrap_or(items.len()).min(items.len());
    let mut messages: Vec<Value> = Vec::new();
    let mut total = 0usize;
    while start > 0 && messages.len() < count {
        let item = &items[start - 1];
        let rawContent = item["content"].as_str().unwrap_or_default();
        let clipped: String = rawContent.chars().take(maxLen).collect();
        let clippedLen = clipped.encode_utf16().count();
        if !messages.is_empty() && total + clippedLen > maxTotal {
            break;
        }
        let mut entry = item.clone();
        entry["content"] = json!(clipped);
        messages.push(entry);
        total += clippedLen;
        start -= 1;
    }
    messages.reverse();

    let mut out = json!({
        "name": botName,
        "file": botFile,
        "messages": messages,
    });
    if start > 0 {
        out["before"] = json!(start);
    }
    Ok(out)
}

fn extractChatItems(msg: &Value, out: &mut Vec<Value>) {
    let at = msg.get("at").and_then(Value::as_str);
    let content = msg.get("content").and_then(Value::as_str).unwrap_or("");
    if let Some(speakerName) = msg.pointer("/memberSpeaker/name").and_then(Value::as_str)
        && !content.is_empty()
    {
        let mut item = json!({ "role": "member", "from": speakerName, "content": content });
        if let Some(at) = at {
            item["at"] = json!(at);
        }
        out.push(item);
        return;
    }
    if msg["role"].as_str() == Some("assistant") {
        for part in msg["parts"].as_array().into_iter().flatten() {
            if part["type"].as_str() != Some("tool") {
                continue;
            }
            let tool = &part["tool"];
            if tool["name"].as_str() != Some("messageBot")
                || tool["status"].as_str() != Some("success")
            {
                continue;
            }
            if let Some(raw) = tool["result"].as_str()
                && let Ok(parsed) = serde_json::from_str::<Value>(raw)
                && let Some(reply) = parsed["reply"].as_str().filter(|s| !s.is_empty())
            {
                let mut item = json!({ "role": "member", "content": reply });
                if let Some(bot) = parsed["bot"].as_str() {
                    item["from"] = json!(bot);
                }
                if let Some(at) = at {
                    item["at"] = json!(at);
                }
                out.push(item);
            }
        }
    }
    if !content.is_empty() {
        let from = msg
            .pointer("/relay/name")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                let report = msg.get("report")?;
                let name = report.get("name")?.as_str()?;
                if report.get("kind").and_then(Value::as_str) == Some("group") {
                    Some(format!("群聊「{name}」"))
                } else {
                    Some(name.to_owned())
                }
            });
        let mut item = json!({
            "role": msg["role"].as_str().unwrap_or("assistant"),
            "content": content,
        });
        if let Some(from) = from {
            item["from"] = json!(from);
        }
        if let Some(at) = at {
            item["at"] = json!(at);
        }
        out.push(item);
    }
}

fn buildBotChoiceOptions(candidates: &[Value], cleanQuery: &str) -> Vec<(String, String, String)> {
    let rank = |item: &Value| -> u8 {
        let lower = item["name"].as_str().unwrap_or_default().trim().to_lowercase();
        if cleanQuery.is_empty() {
            return 2;
        }
        if lower == cleanQuery {
            return 0;
        }
        if lower.contains(cleanQuery)
            || (cleanQuery.chars().count() >= 2 && cleanQuery.contains(&lower))
        {
            return 1;
        }
        2
    };
    let mut sorted: Vec<&Value> = candidates.iter().collect();
    sorted.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a["file"].as_str().cmp(&b["file"].as_str()))
    });
    let mut nameCounts: HashMap<&str, usize> = HashMap::new();
    for item in &sorted {
        *nameCounts
            .entry(item["name"].as_str().unwrap_or_default())
            .or_insert(0) += 1;
    }
    let mut usedLabels = HashSet::new();
    sorted
        .into_iter()
        .map(|item| {
            let name = item["name"].as_str().unwrap_or_default().to_owned();
            let file = item["file"].as_str().unwrap_or_default().to_owned();
            let storeId = item["storeId"].as_str().unwrap_or_default();
            let mut label = if nameCounts.get(name.as_str()).copied().unwrap_or(0) > 1 {
                format!("{name}（{storeId}）")
            } else {
                name.clone()
            };
            if !usedLabels.insert(label.clone()) {
                label = format!("{name}（{file}）");
                usedLabels.insert(label.clone());
            }
            (label, file, name)
        })
        .collect()
}

async fn resolveMessageTarget(
    ctx: &CollabContext,
    selfBot: &Value,
    all: &[Value],
    toolCallId: &str,
    rawRef: &str,
    message: &str,
    cancel: &CancellationToken,
) -> Result<(Value, Option<String>)> {
    let trimmed = rawRef.trim();
    let cleanName = normalizeBotLookupName(trimmed);
    let embedded = extractEmbeddedStoreId(trimmed);
    let matchesId = |item: &Value| -> bool {
        let file = item["file"].as_str().unwrap_or_default();
        let store = item["storeId"].as_str().unwrap_or_default().to_lowercase();
        file == trimmed
            || store == cleanName
            || embedded.as_deref().is_some_and(|e| store == e)
    };
    let selfIsGroup = isGroupBot(selfBot);
    let memberSet: Option<HashSet<String>> = selfIsGroup.then(|| botMembers(selfBot).into_iter().collect());
    let candidates: Vec<Value> = all
        .iter()
        .filter(|item| {
            let f = item["file"].as_str().unwrap_or_default();
            f != ctx.selfFile
                && !isGroupBot(item)
                && memberSet.as_ref().is_none_or(|set| set.contains(f))
        })
        .cloned()
        .collect();
    if candidates.is_empty() {
        if selfIsGroup {
            bail!("当前群聊没有可用的成员，请先在群聊详情里新增成员");
        }
        bail!("当前没有其他可用的 Coda，请先新建一个 Coda");
    }
    if matchesId(selfBot) {
        bail!("不能给自己发消息");
    }
    if let Some(found) = candidates.iter().find(|item| matchesId(item)) {
        return Ok((found.clone(), None));
    }
    if let Some(other) = all.iter().find(|item| matchesId(item)) {
        if isGroupBot(other) {
            bail!("不能给群聊发消息，请直接发给具体的单个 Coda");
        }
        if let Some(set) = &memberSet
            && !set.contains(other["file"].as_str().unwrap_or_default())
        {
            bail!("只能交给本群里的成员");
        }
    }
    let exactByName: Vec<&Value> = candidates
        .iter()
        .filter(|item| {
            item["name"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_lowercase()
                == cleanName
        })
        .collect();
    if exactByName.len() == 1 {
        return Ok((exactByName[0].clone(), None));
    }
    if exactByName.is_empty()
        && !selfIsGroup
        && selfBot["name"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase()
            == cleanName
    {
        bail!("不能给自己发消息");
    }

    let choiceOptions = buildBotChoiceOptions(&candidates, &cleanName);
    let Some(question) = &ctx.question else {
        let reason = if exactByName.len() > 1 {
            format!("存在多个名为「{trimmed}」的 Coda")
        } else {
            format!("未找到名为「{trimmed}」的 Coda")
        };
        let labels: Vec<&str> = choiceOptions.iter().map(|(l, _, _)| l.as_str()).collect();
        bail!(
            "{reason}。当前可选的 Coda：{}；请在回复中列出这些名称让主人选择。",
            labels.join("、")
        );
    };

    let promptText = if exactByName.len() > 1 {
        format!("存在多个名为「{trimmed}」的 Coda，请选择要发给哪位：")
    } else {
        format!("未找到名为「{trimmed}」的 Coda，请选择要发给哪位 Coda：")
    };
    let botChoice: Vec<Value> = choiceOptions
        .iter()
        .map(|(label, file, name)| json!({ "label": label, "file": file, "name": name }))
        .collect();
    let labels: Vec<&str> = choiceOptions.iter().map(|(l, _, _)| l.as_str()).collect();
    let answer = question
        .ask(
            toolCallId,
            json!({
                "title": "选择目标 Coda",
                "question": promptText,
                "options": labels,
                "botChoice": botChoice,
                "toolArgs": { "bot": trimmed, "message": message },
            }),
            cancel,
        )
        .await
        .map_err(|e| anyhow!("{e}"))?;
    let skipped = answer.get("skipped") == Some(&Value::Bool(true));
    let picked = if skipped {
        None
    } else {
        answer["answer"]
            .as_str()
            .and_then(|ans| choiceOptions.iter().find(|(l, _, _)| l == ans))
    };
    let Some((_, pickedFile, _)) = picked else {
        bail!("主人取消了选择目标 Coda。请先询问主人想发给谁或如何处理，不要自行猜测发给其他 Coda。");
    };
    let freshAll = listAllBots(ctx).await?;
    let freshBot = freshAll
        .into_iter()
        .find(|item| item["file"].as_str() == Some(pickedFile.as_str()) && !isGroupBot(item))
        .context("所选的 Coda 已不存在，请刷新后重试")?;
    if let Some(set) = &memberSet
        && !set.contains(freshBot["file"].as_str().unwrap_or_default())
    {
        bail!("只能交给本群里的成员");
    }
    let freshName = freshBot["name"].as_str().unwrap_or_default();
    let note = format!(
        "主人在列表中选择了发给「{freshName}」（file: {pickedFile}），后续继续找它配合时可直接传此名称或 file"
    );
    Ok((freshBot, Some(note)))
}

fn spawnGroupStatusPublish(
    dispatchWeak: std::sync::Weak<NativeDispatch>,
    groupFile: String,
    sessionId: String,
    runId: String,
    member: GroupMember,
    content: String,
    at: String,
) {
    tokio::spawn(async move {
        let Some(dispatch) = dispatchWeak.upgrade() else {
            return;
        };
        let cleaned = tokio::task::spawn_blocking(move || stripThinkingViaPolicy(&content))
            .await
            .unwrap_or_default();
        if cleaned.is_empty() {
            return;
        }
        let _ = dispatch
            .background(BackgroundRequest::GroupStatus {
                thread: groupFile,
                session: sessionId,
                run: runId,
                data: json!({
                    "content": cleaned,
                    "speaker": member.name,
                    "speakerFile": member.file,
                    "timestamp": at,
                }),
            })
            .await;
    });
}

pub(super) async fn execMessageBot(
    ctx: &CollabContext,
    toolCallId: &str,
    args: &Value,
    cancel: &CancellationToken,
    update: UpdateSink,
) -> Result<Value> {
    ensureStrictKeys(args, &["bot", "message"])?;
    let targetRef = reqTrimmedString(args, "bot", 128)?;
    let message = reqTrimmedString(args, "message", 8000)?;
    if ctx.depth >= maxCollabDepth {
        bail!("协作链已经转了太多手，请直接回复或让主人决定");
    }

    let all = listAllBots(ctx).await?;
    let selfBot = all
        .iter()
        .find(|b| b["file"].as_str() == Some(&ctx.selfFile))
        .cloned()
        .context("找不到当前 Coda 身份")?;
    let selfName = selfBot["name"].as_str().unwrap_or_default().to_owned();
    let group = isGroupBot(&selfBot);

    let (target, note) =
        resolveMessageTarget(ctx, &selfBot, &all, toolCallId, &targetRef, &message, cancel)
            .await?;
    let targetFile = target["file"].as_str().context("目标缺少 file")?.to_owned();
    let targetName = target["name"].as_str().unwrap_or_default().to_owned();
    let dispatch = ctx
        .dispatch
        .upgrade()
        .context("对话调度器不可用，无法转达消息")?;
    let requestId = Uuid::new_v4();

    let _groupGuard = if group {
        let dispatchWeak = ctx.dispatch.clone();
        let groupFile = ctx.selfFile.clone();
        let sessionId = ctx.sessionId.clone();
        let runId = ctx.runId.clone();
        let publish: crate::registry::groupBus::PublishCallback =
            Arc::new(move |speaker: &GroupMember, content: &str| {
                let at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
                spawnGroupStatusPublish(
                    dispatchWeak.clone(),
                    groupFile.clone(),
                    sessionId.clone(),
                    runId.clone(),
                    speaker.clone(),
                    content.to_owned(),
                    at,
                );
            });
        Some(
            ctx.groupBus
                .join(
                    ctx.home.clone(),
                    ctx.selfFile.clone(),
                    GroupMember {
                        file: targetFile.clone(),
                        name: targetName.clone(),
                    },
                    publish,
                    requestId,
                    ctx.dispatch.clone(),
                )
                .map_err(|e| anyhow!("{e}"))?,
        )
    } else {
        None
    };

    let baseDetails = json!({
        "bot": targetName,
        "file": targetFile,
        "group": group,
    });
    jsonUpdate(&update, baseDetails.clone());

    let mut toolId = String::new();
    let mut status = String::new();
    let mut progress = String::new();
    let mut thinkingBlocks: HashMap<String, String> = HashMap::new();

    let relay = Relay {
        kind: if group {
            RelayKind::Group
        } else {
            RelayKind::Bot
        },
        name: selfName,
        content: message,
        file: Some(ctx.selfFile.clone()),
        direct: false,
        monitor: false,
    };

    let replyText = runNativeBotTurn(
        dispatch,
        NativeBotTurnOptions {
            host: ctx.host.clone(),
            home: ctx.home.clone(),
            requestId,
            targetFile: targetFile.clone(),
            relay,
            modelId: ctx.modelId.clone(),
            localClient: ctx.localClient,
            restricted: ctx.restricted,
            depth: ctx.depth + 1,
            cloudRelay: ctx.cloudRelay.clone(),
        },
        cancel,
        |ev| match ev["type"].as_str().unwrap_or_default() {
            "statusReply" if group => {
                if let Some(content) = ev["content"].as_str() {
                    let at = ev["at"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true));
                    spawnGroupStatusPublish(
                        ctx.dispatch.clone(),
                        ctx.selfFile.clone(),
                        ctx.sessionId.clone(),
                        ctx.runId.clone(),
                        GroupMember {
                            file: targetFile.clone(),
                            name: targetName.clone(),
                        },
                        content.to_owned(),
                        at,
                    );
                }
            }
            "thinking" => {
                let blockId = ev["blockId"].as_str().unwrap_or_default().to_owned();
                let current = if let Some(c) = ev["content"].as_str() {
                    c.to_owned()
                } else {
                    let prev = thinkingBlocks.get(&blockId).cloned().unwrap_or_default();
                    format!("{prev}{}", ev["delta"].as_str().unwrap_or_default())
                };
                thinkingBlocks.insert(blockId, current.clone());
                if let Some(nextProgress) = summarizeProgressViaPolicy(&current)
                    && nextProgress != progress
                {
                    progress = nextProgress;
                    let mut d = baseDetails.clone();
                    if !status.is_empty() {
                        d["status"] = json!(status);
                    }
                    d["progress"] = json!(progress);
                    jsonUpdate(&update, d);
                }
            }
            "tool" => {
                let toolObj = &ev["tool"];
                let tStatus = toolObj["status"].as_str().unwrap_or_default();
                let tName = toolObj["name"].as_str().unwrap_or_default();
                let tId = toolObj["id"].as_str().unwrap_or_default();
                if tStatus == "running" && !tName.is_empty() {
                    if tId != toolId || tName != status {
                        toolId = tId.to_owned();
                        status = tName.to_owned();
                        let mut d = baseDetails.clone();
                        d["status"] = json!(status);
                        if !progress.is_empty() {
                            d["progress"] = json!(progress);
                        }
                        jsonUpdate(&update, d);
                    }
                } else if tId == toolId && !status.is_empty() {
                    status.clear();
                    let mut d = baseDetails.clone();
                    if !progress.is_empty() {
                        d["progress"] = json!(progress);
                    }
                    jsonUpdate(&update, d);
                }
            }
            _ => {}
        },
    )
    .await?;

    let mut out = json!({
        "bot": targetName,
        "file": targetFile,
        "group": group,
        "reply": replyText,
    });
    if let Some(note) = note {
        out["note"] = json!(note);
    }
    Ok(out)
}

pub(super) fn execPostToGroup(ctx: &CollabContext, args: &Value) -> Result<Value> {
    ensureStrictKeys(args, &["content", "to"])?;
    let groupRun = ctx
        .groupRun
        .as_ref()
        .context("只有群聊主持交来的协作进行中才能在群里发言或等待")?;
    let content = reqTrimmedString(args, "content", 1000)?;
    let to: Option<Vec<GroupMember>> = match args.get("to") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let arr = v.as_array().context("to 必须是数组")?;
            if arr.len() > 12 {
                bail!("to 最多指定 12 位成员");
            }
            let mut seen = HashSet::new();
            let mut list = Vec::new();
            for item in arr {
                let file = item.as_str().context("to 项必须是字符串")?;
                if !crate::routes::bot::registry::isValidBotFile(file) {
                    bail!("只能 @ 群里的其他成员，file 取自提示词里列出的群成员");
                }
                if !seen.insert(file.to_owned()) {
                    continue;
                }
                if file == ctx.selfFile {
                    bail!("只能 @ 群里的其他成员，file 取自提示词里列出的群成员");
                }
                let member = groupRun
                    .members
                    .iter()
                    .find(|m| m.file == file)
                    .context("只能 @ 群里的其他成员，file 取自提示词里列出的群成员")?;
                list.push(member.clone());
            }
            Some(list)
        }
    };
    ctx.groupBus
        .postMessage(&groupRun.file, &ctx.selfFile, &content, to.as_deref())
        .map_err(|e| anyhow!("{e}"))
}

pub(super) async fn execWaitGroup(
    ctx: &CollabContext,
    args: &Value,
    cancel: &CancellationToken,
) -> Result<Value> {
    ensureStrictKeys(args, &["seconds"])?;
    let groupRun = ctx
        .groupRun
        .as_ref()
        .context("只有群聊主持交来的协作进行中才能在群里发言或等待")?;
    let seconds = match args.get("seconds") {
        None | Some(Value::Null) => groupTurnLimitsWaitSeconds,
        Some(v) => v
            .as_u64()
            .filter(|&n| (10..=groupTurnLimitsMaxWaitSeconds).contains(&n))
            .context("seconds 无效")?,
    };
    ctx.groupBus
        .waitMessages(&groupRun.file, &ctx.selfFile, seconds, cancel)
        .await
        .map_err(|e| anyhow!("{e}"))
}

