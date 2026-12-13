use super::*;
use crate::routes::harnessRemote::remoteFail;
use coda_harness::remote::{
    RemoteHub,
    api::{ConnectRequest, ConnectResult, OpenTerminal, Resize, Subscribe, TerminalInput},
    convApi::CcCreate,
};
use std::sync::Arc;

pub(in crate::routes) fn key(id: &str) -> String {
    format!("terminal:{id}")
}

pub(super) async fn handle(
    routes: &ControlRoutes,
    client: &Client,
    req: &Command,
) -> Result<Out, Fail> {
    let control = &routes.control;
    let hub = control.harnessHub();
    let id = &req.sessionId;
    let hosts = || async { hub.listHosts().await.map_err(remoteFail) };
    match req.action.as_str() {
        "hosts" => {
            let all = hosts().await?;
            let items: Vec<_> = all.hosts.iter().map(|host| json!({
                "hostId": host.hostId,"alias":host.alias,
                "status":all.states.iter().find(|s| s.hostId == host.hostId).map(|s| s.status),
            })).collect();
            return Ok(Out::Data(json!({"hosts":items})));
        }
        "connect" | "open" | "terminals" => {
            let hostId = req.input["hostId"].as_str().ok_or_else(bad)?;
            if !hosts().await?.hosts.iter().any(|h| h.hostId == hostId) {
                return Err(denied());
            }
            if req.action == "connect" {
                match hub
                    .connect(
                        hostId,
                        ConnectRequest {
                            verify: true,
                            ..Default::default()
                        },
                    )
                    .await
                    .map_err(remoteFail)?
                {
                    ConnectResult::Connected { .. } => {
                        return Ok(Out::Data(json!({"connected":true})));
                    }
                    _ => {
                        return Err(
                            TurnError::forbidden("请在电脑上确认主机指纹或完成登录验证").into()
                        );
                    }
                }
            }
            if req.action == "open" {
                // 续接 CLI 历史时，主机、工作目录、内核和真实会话标识都取自电脑已有索引。
                if let Some(historyId) = req.input["historyId"].as_str() {
                    let saved = hub
                        .ccSessions()
                        .map_err(remoteFail)?
                        .sessions
                        .into_iter()
                        .find(|s| {
                            s.hostId == hostId
                                && s.sessionId == historyId
                                && s.hasHistory != Some(false)
                        })
                        .ok_or_else(denied)?;
                    if let Some(current) = saved.terminalId {
                        return Ok(Out::Data(json!({"terminalId":current,"title":saved.title})));
                    }
                    if let Some(name) = saved.tmuxSession.as_ref()
                        && hub
                            .probe(hostId)
                            .await
                            .map_err(remoteFail)?
                            .sessions
                            .iter()
                            .any(|s| &s.name == name)
                    {
                        return Err(TurnError::busy(
                            "远程终端仍在运行，请从可接续的 tmux 会话进入",
                        )
                        .into());
                    }
                    let resumed = hub
                        .ccCreate(CcCreate {
                            hostId: saved.hostId,
                            adapter: saved.adapter,
                            cwd: saved.cwd,
                            project: saved.project,
                            cols: Some(80),
                            rows: Some(26),
                            model: None,
                            effort: None,
                            resume: Some(saved.lastSessionId.unwrap_or(saved.sessionId)),
                        })
                        .await
                        .map_err(remoteFail)?;
                    return Ok(Out::Data(
                        json!({"terminalId":resumed.terminalId,"title":resumed.title}),
                    ));
                }
                let input: OpenTerminal =
                    serde_json::from_value(req.input.clone()).map_err(|_| bad())?;
                if input.cwd.is_some()
                    || input.resumeSession.is_some()
                    || input.model.is_some()
                    || input.effort.is_some()
                {
                    return Err(bad());
                }
                if let Some(name) = &input.attachSession
                    && !hub
                        .probe(hostId)
                        .await
                        .map_err(remoteFail)?
                        .sessions
                        .iter()
                        .any(|s| &s.name == name)
                {
                    return Err(denied());
                }
                let term = hub.openTerminal(input).await.map_err(remoteFail)?;
                return Ok(Out::Data(
                    json!({"terminalId":term.terminalId,"title":term.title}),
                ));
            }
            let terminals: Vec<_> = hub.listTerminals().await.terminals.into_iter().filter(|v| v.hostId == hostId)
                .map(|v| json!({"terminalId":v.terminalId, "title":v.title, "launch":v.launch, "status":v.status, "sessionName":v.sessionName})).collect();
            let sessions = hub
                .probe(hostId)
                .await
                .ok()
                .map(|s| s.sessions)
                .unwrap_or_default();
            let histories: Vec<_> = hub.ccSessions().map_err(remoteFail)?.sessions.into_iter()
                .filter(|s| s.hostId == hostId && s.terminalId.is_none() && s.hasHistory != Some(false)
                    && !sessions.iter().any(|term| Some(&term.name) == s.tmuxSession.as_ref()))
                .map(|s| json!({"id":s.sessionId,"title":s.title,"adapter":s.adapter,"updatedAt":s.updatedAt})).collect();
            return Ok(Out::Data(
                json!({"terminals":terminals,"sessions":sessions,"histories":histories}),
            ));
        }
        _ => {}
    }
    let resource = req.resource()?;
    let result = match req.action.as_str() {
        "take" => {
            let term = hub
                .listTerminals()
                .await
                .terminals
                .into_iter()
                .find(|term| &term.terminalId == id)
                .ok_or_else(expired)?;
            control
                .harnessRelay
                .take(client, resource, term.title, None)?
        }
        "events" => return stream(routes, hub, client, id),
        "history" => json!(hub.history(id).await.map_err(remoteFail)?),
        "conversation" => {
            let page = hub
                .conversationPage(id, None, Some(150))
                .await
                .map_err(remoteFail)?;
            json!({"entries":page.entries, "hasMore":page.hasMore})
        }
        "input" => {
            let input: TerminalInput =
                serde_json::from_value(req.input.clone()).map_err(|_| bad())?;
            if !matches!(
                input.origin,
                coda_harness::remote::api::InputOrigin::Key
                    | coda_harness::remote::api::InputOrigin::Paste
            ) {
                return Err(bad());
            }
            let epoch = req.epoch.ok_or_else(expired)?;
            json!(
                hub.deviceInput(id, epoch, input, || {
                    control.harnessRelay.inputPermit(client, &resource, epoch)
                })
                .await
                .map_err(remoteFail)?
            )
        }
        "resize" => {
            let size: Resize = serde_json::from_value(req.input.clone()).map_err(|_| bad())?;
            hub.resize(id, size).await.map_err(remoteFail)?;
            json!({"ok":true})
        }
        _ => return Err(bad()),
    };
    Ok(Out::Data(result))
}

fn stream(
    routes: &ControlRoutes,
    hub: Arc<RemoteHub>,
    client: &Client,
    id: &str,
) -> Result<Out, Fail> {
    let mut stream = hub.openStream();
    let streamId = stream.streamId;
    let stop = client.cancel.child_token();
    let onDrop = stop.clone();
    let closer = hub.clone();
    let closeId = streamId.clone();
    let (writer, response) = feed(&stop, move || {
        onDrop.cancel();
        closer.closeStream(&closeId);
    });
    hub.subscribe(
        &streamId,
        Subscribe {
            terminals: vec![id.to_string()],
            sync: false,
            conversation: vec![],
            resync: vec![],
            seq: Some(1),
        },
    )
    .map_err(remoteFail)?;
    let id = id.to_owned();
    let source = Arc::downgrade(&routes.control);
    let client = client.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            tokio::select! {
                biased;
                _=stop.cancelled()=>break,
                _=ticker.tick()=>{
                    let Some(control) = source.upgrade() else { break };
                    if !stillValid(&control,&client).await { break; }
                }
                line = stream.lines.recv()=>{
                    let Some(line) = line else { break };
                    let Ok(frame) = serde_json::from_slice::<Value>(&line) else { continue };
                    match frame["type"].as_str() {
                        Some("term.snapshot"|"term.output"|"term.removed") if frame["terminalId"] == id => writer.send(&frame).await,
                        Some("term.state") if frame["terminal"]["terminalId"] == id =>
                            writer.send(&json!({"type":"state","status":frame["terminal"]["status"]})).await,
                        _=>{}
                    }
                }
            }
        }
    });
    Ok(Out::Raw(response))
}
