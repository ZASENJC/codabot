//! 仅复用设备验签原语。Bot 的授权名单、票据、答卡来源和活动回合与 Harness 独立。
use super::*;
use crate::{
    interactions::parseAnswerBody,
    request::{BotPermit, RequestContext},
    turn::Entry,
};
use coda_core::desktopAccount::DesktopAccountSnapshot;
use futures_util::StreamExt;
use std::time::Duration;

pub(super) async fn dispatch(
    routes: &ControlRoutes,
    caller: &Caller,
    client: &Client,
    op: Op,
    snapshot: &DesktopAccountSnapshot,
    body: &str,
) -> Result<Out, Fail> {
    let control = &routes.control;
    crate::continuity::claim(&control.data, snapshot)?;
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
            let catalog = control.desktopHost.botKernelCatalog(input, Some(permit)).await?;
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
            let value = crate::management::handle(
                control.desktopHost.clone(),
                crate::management::WorkAction::Get,
                &ctx,
                json!({"directory":control.bots,"sessionFile":file}),
            )
            .await?;
            if !control.botRelay.valid(snapshot, client) {
                return Err(denied());
            }
            Ok(Out::Data(value))
        }
        Op::BotAnswer => {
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
            let owner = crate::continuity::accountKey(snapshot);
            let cancel = client.cancel.clone();
            tokio::select! {biased;
                _=cancel.cancelled()=>Err(denied()),
                result=crate::continuity::exchange(control.desktopHost.clone(),owner,peer,cancel.clone(),input)=>{
                    let bytes=result?;
                    if !control.botRelay.valid(snapshot,client){return Err(denied());}
                    Ok(Out::Raw(axum::response::Response::builder().header("Content-Type","application/octet-stream").header("Cache-Control","no-store").body(Body::from(bytes)).map_err(|_|unavailable())?))
                }
            }
        }
        _ => Err(bad()),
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
