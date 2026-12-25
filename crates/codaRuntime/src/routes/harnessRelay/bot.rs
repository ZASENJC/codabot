//! 仅复用设备验签原语。Bot 的授权名单、票据、答卡来源和活动回合与 Harness 独立。
use super::*;
use crate::{
    interactions::parseAnswerBody,
    request::{BotPermit, RequestContext},
    turn::Entry,
};
use coda_core::desktopAccount::DesktopAccountSnapshot;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

pub(super) async fn dispatch(
    routes: &ControlRoutes,
    caller: &Caller,
    client: &Client,
    op: Op,
    snapshot: &DesktopAccountSnapshot,
    body: &str,
) -> Result<Out, Fail> {
    let control = &routes.control;
    if !control.botRelay.valid(snapshot, client) {
        return Err(denied());
    }
    if !client
        .watching
        .swap(true, std::sync::atomic::Ordering::AcqRel)
    {
        guardClient(control, client);
    }
    let mut input: Value = serde_json::from_str(body).map_err(|_| bad())?;
    let peer = crate::harnessAccess::hashToken(&format!(
        "{}:{}",
        crate::continuity::accountKey(snapshot),
        client.key
    ));
    let mut ctx =
        RequestContext::withSource(caller.source.clone(), true, None, routes.locale.clone());
    ctx.botPermit = Some(BotPermit {
        peer: peer.clone(),
        revoked: client.cancel.clone(),
    });
    match op {
        Op::BotKernelCatalog => {
            let permit = ctx.botPermit.as_ref().ok_or_else(denied)?;
            let catalog = control
                .desktopHost
                .botKernelCatalog(input, Some(permit))
                .await?;
            if !control.botRelay.valid(snapshot, client) {
                return Err(denied());
            }
            Ok(Out::Data(catalog))
        }
        Op::BotSnapshot => {
            let file = input["sessionFile"]
                .as_str()
                .filter(|s| crate::bot::registry::isValidBotFile(s))
                .ok_or_else(bad)?;
            let meta = control
                .desktopHost
                .readBotMeta(file)
                .map_err(|_| unavailable())?;
            if !meta.is_object() || meta["members"].is_array() {
                return Err(bad());
            }
            let mut value = crate::management::handle(
                control.desktopHost.clone(),
                crate::management::WorkAction::Get,
                &ctx,
                json!({"directory":control.bots,"sessionFile":file}),
            )
            .await?;
            if !control.botRelay.valid(snapshot, client) {
                return Err(denied());
            }
            let kernel = kernels(control)?
                .get(file)
                .and_then(Value::as_str)
                .unwrap_or("codacli")
                .to_owned();
            page(&mut value, &input, &kernel)?;
            Ok(Out::Data(value))
        }
        Op::BotEvents => events(routes, client, ctx, &input),
        Op::BotList => {
            let since = input
                .get("since")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let (mut list, revision) = listing(control, ctx).await?;
            if !control.botRelay.valid(snapshot, client) {
                return Err(denied());
            }
            if since.as_deref() == Some(revision.as_str()) {
                return Ok(Out::Data(json!({"revision":revision,"unchanged":true})));
            }
            list["revision"] = json!(revision);
            // 与 botState 相同的会话目录，手机打开远端会话时不必再单独请求。
            list["directory"] = json!(control.bots);
            Ok(Out::Data(list))
        }
        Op::BotKernel => {
            let fields = input.as_object().ok_or_else(bad)?;
            if !fields
                .keys()
                .all(|k| matches!(k.as_str(), "sessionFile" | "kernel"))
            {
                return Err(bad());
            }
            let file = input["sessionFile"].as_str().ok_or_else(bad)?;
            let kernel = input["kernel"].as_str().ok_or_else(bad)?;
            let choices = super::super::settings::saveBotKernel(control, file, kernel).await?;
            if !control.botRelay.valid(snapshot, client) {
                return Err(denied());
            }
            Ok(Out::Data(
                json!({"kernel": choices.get(file).cloned().unwrap_or_else(|| json!("codacli"))}),
            ))
        }
        Op::BotAnswer => {
            if control.desktopHost.interactions().finishDevice(&ctx, &input)? {
                return Ok(Out::Data(json!({})));
            }
            // 不接受手机提供的本机目录。仅能回答这台设备签发的回合卡片。
            input
                .as_object_mut()
                .ok_or_else(bad)?
                .insert("directory".into(), json!(control.bots));
            let (_, call, answer) = parseAnswerBody(&input)?;
            ctx.source = ctx.questionOrigin();
            let result =
                control
                    .desktopHost
                    .interactions()
                    .answer(&control.bots, &call, &ctx, &answer)?;
            Ok(Out::Data(json!({"answer":result})))
        }
        Op::BotTurn => {
            let file = input["sessionFile"]
                .as_str()
                .filter(|f| crate::bot::registry::isValidBotFile(f))
                .ok_or_else(bad)?;
            let role = control
                .desktopHost
                .readBotMeta(file)
                .map_err(|_| unavailable())?;
            let stopping = input["stop"] == true;
            // 内置内核沿用缺省值。签名通道只承载一条手动新消息或同设备的停止，不能夹带目标、重发或权限。
            let fields = input.as_object().ok_or_else(bad)?;
            let allowed = if stopping {
                fields
                    .keys()
                    .all(|k| matches!(k.as_str(), "sessionFile" | "stop"))
            } else {
                fields.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "sessionFile"
                            | "prompt"
                            | "clientRequestId"
                            | "attachments"
                            | "modelId"
                            | "thinkingLevel"
                            | "contextWindow"
                            | "maxOutputTokens"
                            | "localKernel"
                            | "kernelModel"
                            | "kernelEffort"
                            | "deviceTools"
                    )
                })
            };
            if !role.is_object()
                || role["members"].is_array()
                || !allowed
                || input
                    .get("localKernel")
                    .is_some_and(|v| !matches!(v.as_str(), Some("agy" | "codex" | "codexCoda")))
                || input["modelId"]
                    .as_str()
                    .is_some_and(|id| id.trim_start().starts_with("custom:"))
            {
                return Err(TurnError::forbidden(
                    "仅可在主工作机使用单聊，不能使用电脑自定义供应商",
                )
                .into());
            }
            let response = routes.dispatch.turns().handle(Entry::Bot, ctx, input).await;
            let (parts, body) = response.into_parts();
            let revoked = client.cancel.clone();
            let frames = body
                .into_data_stream()
                .take_until(revoked.cancelled_owned());
            Ok(Out::Raw(axum::response::Response::from_parts(
                parts,
                Body::from_stream(frames),
            )))
        }
        Op::BotSync => {
            let cancel = client.cancel.clone();
            tokio::select! {biased;
                _=cancel.cancelled()=>Err(denied()),
                result=crate::continuity::exchange(control.desktopHost.clone(),peer,cancel.clone(),input)=>{
                    let bytes=result?;
                    if !control.botRelay.valid(snapshot,client){return Err(denied());}
                    Ok(Out::Raw(axum::response::Response::builder().header("Content-Type","application/octet-stream").header("Cache-Control","no-store").body(Body::from(bytes)).map_err(|_|unavailable())?))
                }
            }
        }
        _ => Err(bad()),
    }
}

/// 与电脑本机相同的角色列表，单聊另带内核。修订只用于跳过未变化的列表，不参与授权或合并。
async fn listing(control: &Control, ctx: RequestContext) -> Result<(Value, String), Fail> {
    let host = control.desktopHost.clone();
    let mut list = tokio::task::spawn_blocking(move || host.botListSync(&ctx))
        .await
        .map_err(|_| unavailable())??;
    let kernels = kernels(control)?;
    if let Some(bots) = list["bots"].as_array_mut() {
        for bot in bots {
            if let Some(kernel) = bot["file"].as_str().and_then(|file| kernels.get(file)) {
                bot["kernel"] = kernel.clone();
            }
        }
    }
    let digest = Sha256::digest(serde_json::to_vec(&list).map_err(|_| unavailable())?);
    let revision = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Ok((list, revision))
}

/// 单聊当前的完整状态，附内核与该内核最近一次回复的原生模型。
async fn sessionState(
    control: &Arc<Control>,
    ctx: &RequestContext,
    file: &str,
) -> Result<Value, Fail> {
    let mut value = crate::management::handle(
        control.desktopHost.clone(),
        crate::management::WorkAction::Get,
        ctx,
        json!({"directory":control.bots,"sessionFile":file}),
    )
    .await?;
    let kernel = kernels(control)?
        .get(file)
        .and_then(Value::as_str)
        .unwrap_or("codacli")
        .to_owned();
    kernelFields(&mut value, &kernel);
    Ok(value)
}

/// 观看流首帧和历史被改写时只发最后这么多条，手机按 `offset` 接上已有的前缀或补齐。
const eventTail: usize = 40;

/// 单聊观看流的编号与上次发出的完整状态。`preserve` 是完整消息列表里的绝对位置。
#[derive(Default)]
struct BotFeed {
    seq: u64,
    last: Option<Value>,
}
impl BotFeed {
    fn running(&self) -> bool {
        self.last.as_ref().is_some_and(|v| v["running"] == true)
    }

    fn frame(&mut self, next: Value) -> Option<Value> {
        if self.last.as_ref() == Some(&next) {
            return None;
        }
        self.seq += 1;
        let messages = next["messages"].as_array().map_or(&[][..], Vec::as_slice);
        let common = self.last.as_ref().map(|last| {
            last["messages"].as_array().map_or(0, |a| {
                a.iter().zip(messages).take_while(|(x, y)| x == y).count()
            })
        });
        let mut session: serde_json::Map<String, Value> = next
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.as_str() != "messages")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let frame = match common {
            Some(preserve) if preserve > 0 => {
                session.insert("messages".into(), json!(messages[preserve..]));
                json!({"type":"sessionDelta","seq":self.seq,"preserve":preserve,"session":session})
            }
            _ => {
                let offset = messages.len().saturating_sub(eventTail);
                session.insert("messages".into(), json!(messages[offset..]));
                let mut frame = json!({
                    "type":"session","seq":self.seq,"offset":offset,"total":messages.len(),
                    "reset":self.last.is_some(),"session":session,
                });
                if let Some(anchor) = anchor(messages, offset) {
                    frame["anchor"] = anchor;
                }
                frame
            }
        };
        self.last = Some(next);
        Some(frame)
    }
}

/// 观看流。电脑在本机按间隔读取，经接力只推送变化：指定单聊时推送它的回合增量，
/// 带上 `revision` 时在角色列表修订变化后推送 `list` 通知，手机再按需取列表。
/// 设备撤销、账号变化或关闭接力时由 `guardClient` 取消，流随之结束。
fn events(
    routes: &ControlRoutes,
    client: &Client,
    ctx: RequestContext,
    input: &Value,
) -> Result<Out, Fail> {
    let control = &routes.control;
    let fields = input.as_object().ok_or_else(bad)?;
    if fields.is_empty()
        || !fields
            .keys()
            .all(|k| matches!(k.as_str(), "sessionFile" | "revision"))
    {
        return Err(bad());
    }
    let file = match input.get("sessionFile") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .filter(|f| crate::bot::registry::isValidBotFile(f))
                .ok_or_else(bad)?
                .to_owned(),
        ),
    };
    if let Some(file) = &file {
        let meta = control
            .desktopHost
            .readBotMeta(file)
            .map_err(|_| unavailable())?;
        if !meta.is_object() || meta["members"].is_array() {
            return Err(bad());
        }
    }
    let mut revision = match input.get("revision") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .filter(|r| r.len() <= 64)
                .ok_or_else(bad)?
                .to_owned(),
        ),
    };
    let stop = client.cancel.child_token();
    let onDrop = stop.clone();
    let (writer, response) = super::feed(&stop, move || onDrop.cancel());
    let source = Arc::downgrade(control);
    tokio::spawn(async move {
        let mut session = BotFeed::default();
        let mut fileStamp = None;
        let mut listStamp = None;
        let mut listDue = tokio::time::Instant::now();
        loop {
            let Some(control) = source.upgrade() else {
                break;
            };
            if let Some(file) = &file {
                let host = control.desktopHost.clone();
                let name = file.clone();
                let stamp = tokio::task::spawn_blocking(move || host.botSessionStamp(&name))
                    .await
                    .ok()
                    .flatten();
                // 文件未变且没有运行中的回合时跳过读取；内核选择另在设置里，一并比较。
                let kernel = kernels(&control).ok().and_then(|k| k.get(file).cloned());
                let current = stamp.map(|s| (s, kernel));
                if current.is_none() || current != fileStamp {
                    let Ok(next) = sessionState(&control, &ctx, file).await else {
                        break;
                    };
                    fileStamp = current;
                    if let Some(frame) = session.frame(next) {
                        writer.send(&frame).await;
                    }
                }
            }
            if revision.is_some() && tokio::time::Instant::now() >= listDue {
                listDue = tokio::time::Instant::now() + Duration::from_secs(3);
                let kernels = kernels(&control).ok().map(|k| Value::Object(k).to_string());
                let host = control.desktopHost.clone();
                let current = tokio::task::spawn_blocking(move || host.botListStamp())
                    .await
                    .ok()
                    .flatten()
                    .map(|s| (s, kernels));
                if current.is_none() || current != listStamp {
                    let Ok((_, next)) = listing(&control, ctx.clone()).await else {
                        break;
                    };
                    listStamp = current;
                    if revision.as_deref() != Some(next.as_str()) {
                        writer.send(&json!({"type":"list","revision":next})).await;
                        revision = Some(next);
                    }
                }
            }
            drop(control);
            let delay = match (&file, session.running()) {
                (Some(_), true) => 700,
                (Some(_), false) => 2200,
                (None, _) => 3000,
            };
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(delay)) => (),
            }
        }
    });
    Ok(Out::Raw(response))
}

/// 电脑为各单聊保存的内核选择。只读，不经接力返回其他设置。
fn kernels(control: &Control) -> Result<serde_json::Map<String, Value>, Fail> {
    let settings = control.desktopHost.settings().map_err(|_| unavailable())?;
    Ok(settings["settings"]["botLocalKernels"]
        .as_object()
        .cloned()
        .unwrap_or_default())
}

/// 旧客户端不带 `tail` 时仍返回完整历史。带 `tail` 时只返回 `before` 之前的最后若干条，
/// 并附上当前内核和该内核最近一次回复使用的原生模型。
fn page(value: &mut Value, input: &Value, kernel: &str) -> Result<(), Fail> {
    let Some(tail) = input.get("tail") else {
        return Ok(());
    };
    let tail = tail
        .as_u64()
        .filter(|n| (1..=5000).contains(n))
        .ok_or_else(bad)? as usize;
    let before = match input.get("before") {
        None => None,
        Some(v) => Some(v.as_u64().ok_or_else(bad)? as usize),
    };
    kernelFields(value, kernel);
    let Some(messages) = value["messages"].as_array_mut() else {
        return Ok(());
    };
    let total = messages.len();
    let end = before.map_or(total, |b| b.min(total));
    let start = end.saturating_sub(tail);
    let anchor = anchor(messages, start);
    let kept: Vec<Value> = messages.drain(start..end).collect();
    *messages = kept;
    value["offset"] = json!(start);
    value["total"] = json!(total);
    if let Some(anchor) = anchor {
        value["anchor"] = anchor;
    }
    Ok(())
}

/// `offset` 前一条消息的标识。手机只在本地这一条与之相同时才把已有前缀接上，否则重新补齐。
fn anchor(messages: &[Value], offset: usize) -> Option<Value> {
    offset
        .checked_sub(1)
        .and_then(|i| messages.get(i))
        .and_then(|m| m.get("id"))
        .cloned()
}

/// 当前内核，以及完整历史里该内核最近一次回复使用的原生模型。
fn kernelFields(value: &mut Value, kernel: &str) {
    let native = value["messages"].as_array().and_then(|messages| {
        messages
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant" && m["kernel"] == kernel)
            .and_then(|m| m["kernelModel"].as_str())
            .map(str::to_owned)
    });
    value["kernel"] = json!(kernel);
    if let Some(model) = native {
        value["kernelModel"] = json!(model);
    }
}

pub(super) fn guardClient(control: &std::sync::Arc<Control>, client: &Client) {
    let weak = std::sync::Arc::downgrade(control);
    let client = client.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _=client.cancel.cancelled()=>break,
                _=tokio::time::sleep(Duration::from_secs(12))=>{}
            }
            let Some(control) = weak.upgrade() else { break };
            let Some(authority) = control.account.as_ref() else {
                break;
            };
            if !control
                .mobileLink
                .as_ref()
                .is_some_and(|link| link.relayEnabled())
                || !authority
                    .currentAccount()
                    .await
                    .ok()
                    .and_then(|a| a.snapshot)
                    .is_some_and(|s| control.botRelay.valid(&s, &client))
            {
                client.cancel.cancel();
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{BotFeed, eventTail, page};
    use serde_json::json;

    fn session() -> serde_json::Value {
        json!({"messages":[
            {"id":"1","role":"user"},
            {"id":"2","role":"assistant","kernel":"codex","kernelModel":"gpt-a"},
            {"id":"3","role":"user"},
            {"id":"4","role":"assistant","kernel":"agy","kernelModel":"gemini-b"},
            {"id":"5","role":"user"}
        ]})
    }

    #[test]
    fn keepsFullHistoryWithoutTail() {
        let mut value = session();
        assert!(page(&mut value, &json!({"sessionFile":"a.jsonl"}), "codex").is_ok());
        assert_eq!(value["messages"].as_array().unwrap().len(), 5);
        assert!(value.get("offset").is_none() && value.get("kernel").is_none());
    }

    #[test]
    fn returnsTailWithKernelModel() {
        let mut value = session();
        assert!(page(&mut value, &json!({"tail":2}), "codex").is_ok());
        let ids: Vec<_> = value["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].clone())
            .collect();
        assert_eq!(ids, [json!("4"), json!("5")]);
        assert_eq!(
            (value["offset"].clone(), value["total"].clone()),
            (json!(3), json!(5))
        );
        // 只取当前内核最近一次回复的模型，不拿其他内核的。
        assert_eq!(value["kernel"], "codex");
        assert_eq!(value["kernelModel"], "gpt-a");
    }

    #[test]
    fn pagesBackwardsAndRejectsBadInput() {
        let mut value = session();
        assert!(page(&mut value, &json!({"tail":2,"before":3}), "codacli").is_ok());
        let ids: Vec<_> = value["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].clone())
            .collect();
        assert_eq!(ids, [json!("2"), json!("3")]);
        assert_eq!(value["offset"], 1);
        assert!(value.get("kernelModel").is_none());
        let mut beyond = session();
        assert!(page(&mut beyond, &json!({"tail":10,"before":99}), "agy").is_ok());
        assert_eq!(beyond["messages"].as_array().unwrap().len(), 5);
        assert_eq!(beyond["kernelModel"], "gemini-b");
        for input in [
            json!({"tail":0}),
            json!({"tail":5001}),
            json!({"tail":"2"}),
            json!({"tail":2,"before":-1}),
        ] {
            assert!(page(&mut session(), &input, "codex").is_err());
        }
    }

    fn turn(count: usize, running: bool) -> serde_json::Value {
        let messages: Vec<_> = (0..count).map(|i| json!({"id":i.to_string()})).collect();
        json!({"messages":messages,"running":running})
    }

    #[test]
    fn feedStartsWithTailThenSendsOnlyChanges() {
        let mut feed = BotFeed::default();
        let first = feed.frame(turn(eventTail + 5, true)).unwrap();
        assert_eq!(first["type"], "session");
        assert_eq!(first["offset"], 5);
        assert_eq!(first["anchor"], "4");
        assert_eq!(first["reset"], false);
        assert_eq!(
            first["session"]["messages"].as_array().unwrap().len(),
            eventTail
        );
        assert!(feed.frame(turn(eventTail + 5, true)).is_none());

        let mut next = turn(eventTail + 6, true);
        next["messages"][eventTail + 4]["text"] = json!("更新");
        let delta = feed.frame(next).unwrap();
        assert_eq!(delta["type"], "sessionDelta");
        assert_eq!(delta["seq"], 2);
        assert_eq!(delta["preserve"], eventTail + 4);
        assert_eq!(delta["session"]["messages"].as_array().unwrap().len(), 2);

        let mut done = feed.last.clone().unwrap();
        done["running"] = json!(false);
        let end = feed.frame(done).unwrap();
        assert_eq!(end["preserve"], eventTail + 6);
        assert!(end["session"]["messages"].as_array().unwrap().is_empty());
        assert!(!feed.running());
    }

    #[test]
    fn feedResetsWhenHistoryIsRewritten() {
        let mut feed = BotFeed::default();
        feed.frame(turn(3, false));
        let mut rewritten = turn(2, false);
        rewritten["messages"][0]["id"] = json!("x");
        let frame = feed.frame(rewritten).unwrap();
        assert_eq!(frame["type"], "session");
        assert_eq!(frame["offset"], 0);
        assert_eq!(frame["reset"], true);
    }
}
