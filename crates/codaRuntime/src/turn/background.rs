use super::*;
use crate::delegation::background::{BackgroundRequest, BackgroundTurn, RelayKind};

fn threadMatches(turn: &BackgroundTurn) -> bool {
    if turn.restricted {
        return turn.thread == format!("devices/{}", turn.file) && turn.connector.is_none();
    }
    if let Some(connector) = &turn.connector {
        let Some(stem) = turn.file.strip_suffix(".jsonl") else {
            return false;
        };
        if connector.plugin.is_empty()
            || !connector.plugin.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            return false;
        }
        let prefix = format!("qq/{stem}/{}-", connector.plugin);
        return !turn.localClient
            && turn.sender.is_some()
            && turn
                .thread
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(".jsonl"))
                .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    if turn.relay.kind == RelayKind::Group {
        return turn
            .relay
            .file
            .as_deref()
            .and_then(|name| name.strip_suffix(".jsonl"))
            .filter(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
            .is_some_and(|group| turn.thread == format!("groups/{group}/{}", turn.file));
    }
    turn.thread == turn.file
}
impl Turns {
    pub(crate) async fn background(
        &self,
        mut context: RequestContext,
        request: BackgroundRequest,
    ) -> Response {
        let turn = match request {
            BackgroundRequest::Run(turn) => *turn,
            BackgroundRequest::GroupStatus {
                thread,
                session,
                run,
                data,
            } => {
                let active = self.runs.lock().unwrap().get(&Key::bot(&thread)).cloned();
                let Some(active) = active.filter(|a| !a.ending.is_cancelled()) else {
                    return context.error(TurnError::ended());
                };
                return match active.execution.groupStatus(&session, &run, &data) {
                    Ok(()) => Json(json!({"code":200,"data":null})).into_response(),
                    Err(e) => context.error(e),
                };
            }
            BackgroundRequest::GroupPost {
                requestId,
                thread,
                text,
                details,
            } => {
                let active = self.runs.lock().unwrap().get(&Key::bot(&thread)).cloned();
                if !thread.starts_with("groups/") || text.trim().is_empty() || text.len() > 131072 {
                    return context.error(TurnError::bad("群消息无效"));
                }
                let Some(active) = active.filter(|r| r.backgroundId == Some(requestId)) else {
                    return context.error(crate::steering::relayBusy());
                };
                let _lock = active.admission.lock().await;
                if active.ending.is_cancelled() || active.signals.cancelled.is_cancelled() {
                    return context.error(TurnError::ended());
                }
                let Some(queue) = active.execution.steering() else {
                    return context.error(crate::steering::relayBusy());
                };
                return match queue.groupPost(text, details).await {
                    Ok(()) => Json(json!({"code":200,"data":null})).into_response(),
                    Err(e) => context.error(e),
                };
            }
            BackgroundRequest::Cancel { requestId } => {
                if let Some(p) = self.pending.lock().unwrap().get(&requestId) {
                    p.signals.stop();
                }
                return Json(json!({"code":200,"data":null})).into_response();
            }
        };
        if !threadMatches(&turn)
            || turn.prompt.trim().is_empty()
            || turn.relay.name.trim().is_empty()
            || turn.relay.content.trim().is_empty()
        {
            return context.error(TurnError::bad("后台来源与目标线程不匹配"));
        }
        if let Some(relay) = &turn.cloudRelay {
            if relay.userId.is_empty()
                || !matches!(relay.tenant.as_str(), "coda" | "siteA" | "siteB")
            {
                return context.error(TurnError::bad("接力身份无效"));
            }
            context.source = RequestSource::Relay(format!("{}:{}", relay.tenant, relay.userId));
        }
        context.localOwner = turn.localClient && !turn.restricted && turn.connector.is_none();
        let mut body = json!({"sessionFile":turn.file,"prompt":turn.prompt,"modelId":turn.modelId,"clientRequestId":turn.requestId,"maxOutputTokens":turn.maxOutputTokens,"contextWindow":turn.contextWindow,"thinkingLevel":turn.thinkingLevel});
        body.as_object_mut()
            .expect("object")
            .retain(|_, v| !v.is_null());
        let input = match TurnInput::parse(Entry::Bot, body) {
            Ok(input) => input,
            Err(error) => return context.error(error),
        };
        let signals = self.signals();
        let id = turn.requestId;
        {
            let mut pending = self.pending.lock().unwrap();
            if pending.contains_key(&id) {
                return context.error(crate::steering::relayBusy());
            }
            pending.insert(
                id,
                Pending {
                    key: Key::bot(&turn.thread),
                    source: context.source.clone(),
                    localOwner: context.localOwner,
                    lease: None,
                    signals: signals.clone(),
                },
            );
        }
        let request = TurnRequest {
            entry: Entry::Bot,
            context,
            botThread: Some(turn.thread.clone()),
            input,
            background: Some(turn),
        };
        self.start(
            request,
            signals,
            Some(Registration(self.pending.clone(), id)),
            None,
            None,
        )
        .await
    }
}
