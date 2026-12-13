use super::*;
use crate::routes::harnessAcp::acpFail;
use coda_harness::acp::{
    KernelHub,
    api::{
        AcpConfigChoice, AcpConfigOption, AcpCreateSessionRequest, AcpElicitReplyRequest,
        AcpListSessionsRequest, AcpOpenSessionRequest, AcpPermissionReplyRequest, AcpPromptRequest,
        AcpSessionDetail, AcpSetConfigRequest,
    },
};

pub(in crate::routes) fn key(vendor: AcpVendorId, id: &str) -> String {
    format!("{}:{id}", vendor.asStr())
}

fn selected(control: &Control, vendor: AcpVendorId) -> &KernelHub {
    control.kernels.hub(
        vendor,
        &control.data,
        control.model.as_ref(),
        &control.toolkits,
    )
}

pub(super) async fn available(control: &Control) -> Result<Out, Fail> {
    let probe = |vendor: AcpVendorId| async move {
        let status = selected(control, vendor).status(false).await;
        json!({"vendor":vendor.asStr(),"available":status.available,"auth":status.authState})
    };
    let (agy, dsh, codex) = tokio::join!(
        probe(AcpVendorId::Agy),
        probe(AcpVendorId::Dsh),
        probe(AcpVendorId::Codex)
    );
    Ok(Out::Data(
        json!({"kernels":[{"vendor":"coda","available":true},agy,dsh,codex]}),
    ))
}

fn model(option: &AcpConfigOption) -> bool {
    option.category.as_deref() == Some("model") || option.id == "model"
}

fn permitted(choice: &AcpConfigChoice) -> bool {
    !choice.value.contains("coda-custom")
        && !choice.value.contains("custom:")
        && choice.group.as_deref() != Some("coda-custom")
}

fn readOnly(detail: &AcpSessionDetail, restricted: bool) -> bool {
    restricted
        || detail.codexWriterBusy == Some(true)
        || detail.configOptions.iter().any(|option| {
            let current = &option.currentValue;
            current == "danger-full-access"
                || current.contains("coda-custom")
                || current.contains("custom:")
                || model(option)
                    && option
                        .options
                        .iter()
                        .any(|c| &c.value == current && !permitted(c))
        })
}

fn snapshot(hub: &KernelHub, directory: &str, id: &str) -> Result<(AcpSessionDetail, bool), Fail> {
    let (detail, restricted) = hub.relayView(id).map_err(acpFail)?;
    if detail.directory != directory || detail.sessionId != id {
        return Err(denied());
    }
    let limited = readOnly(&detail, restricted);
    Ok((detail, limited))
}

fn view(mut detail: AcpSessionDetail, limited: bool) -> Value {
    let models: Vec<_> = detail
        .configOptions
        .iter()
        .filter(|o| model(o))
        .flat_map(|o| {
            o.options.iter().filter(|c| permitted(c)).map(|c| {
                json!({
                    "id":c.value, "name":c.name, "selected":c.value == o.currentValue,
                })
            })
        })
        .collect();
    for permission in &mut detail.pendingPermissions {
        permission
            .options
            .retain(|o| matches!(o.kind.as_str(), "allow_once" | "reject_once"));
    }
    let permissions:Vec<_> = detail.pendingPermissions.iter().map(|p| json!({
        "requestId":p.requestId,"title":p.title,"toolName":p.toolName,"kind":p.kind,
        "options":p.options,"tainted":p.tainted,"diffs":p.diffs,"args":crate::approval::redactSecrets(&p.args)
    })).collect();
    let mut messages:Vec<_> = detail.messages.into_iter().map(|message| {
        let tools:Vec<_> = message.parts.iter().filter_map(|p| match p {
            coda_harness::acp::api::AcpMessagePart::Tool {tool} =>
                Some(json!({"type":"tool","tool":{"title":tool.title,"name":tool.name,"status":tool.status}})),
            _=>None,
        }).collect();
        json!({"id":message.id,"role":message.role,"text":message.text,"parts":tools})
    }).collect();
    if let Some(live) = &detail.live {
        for block in &live.blocks {
            use coda_harness::acp::api::AcpLiveKind;
            let key = format!("{}:{}", live.attempt, block.block);
            match block.kind {
                AcpLiveKind::Text if !block.text.is_empty() => messages.push(json!({
                    "id":key,"role":"assistant","text":block.text
                })),
                AcpLiveKind::Tool => messages.push(json!({
                    "id":key,"role":"tool","text":block.toolName.as_deref().unwrap_or("正在执行工具")
                })),
                _ => {}
            }
        }
    }
    json!({"sessionId":detail.sessionId,"title":detail.title,"running":detail.running,
        "readOnly":limited,"messages":messages,"models":models,"permissions":permissions,
        "questions":detail.pendingElicitations,"plan":detail.plan,"writerBusy":detail.codexWriterBusy})
}

pub(super) async fn handle(
    routes: &ControlRoutes,
    client: &Client,
    vendor: AcpVendorId,
    req: &Command,
) -> Result<Out, Fail> {
    let control = &routes.control;
    let hub = selected(control, vendor);
    let directory = req.directory.clone();
    let id = &req.sessionId;
    match req.action.as_str() {
        "list" => {
            let response = hub
                .listSessions(AcpListSessionsRequest {
                    directory,
                    limit: None,
                })
                .await
                .map_err(acpFail)?;
            return Ok(Out::Data(json!(response)));
        }
        "create" => {
            if hub.status(false).await.fullAccess {
                return Err(denied());
            }
            let detail = hub
                .createSession(AcpCreateSessionRequest { directory })
                .await
                .map_err(acpFail)?;
            return Ok(Out::Data(
                json!({"sessionId":detail.sessionId,"title":detail.title}),
            ));
        }
        "open" => {
            req.resource()?;
            if hub.relayView(id).is_err() {
                if hub.status(false).await.fullAccess {
                    return Err(denied());
                }
                hub.openSession(AcpOpenSessionRequest {
                    directory: directory.clone(),
                    sessionId: id.clone(),
                    mode: None,
                })
                .await
                .map_err(acpFail)?;
            }
        }
        _ => {}
    }
    let (detail, limited) = snapshot(hub, &directory, id)?;
    if matches!(req.action.as_str(), "open" | "snapshot") {
        return Ok(Out::Data(view(detail, limited)));
    }
    if req.action == "events" {
        return subscribe(routes, client, hub.clone(), directory, id.to_owned());
    }
    if limited {
        return Err(TurnError::forbidden("完全访问或自定义模型会话只可在电脑操作").into());
    }
    let string = |key: &str| {
        req.input[key]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(bad)
    };
    let data = match req.action.as_str() {
        "take" => control
            .harnessRelay
            .take(client, req.resource()?, detail.title, None)?,
        "prompt" => {
            let text = string("text")?;
            if text.trim_start().starts_with('/') {
                return Err(TurnError::forbidden("请在电脑上使用内核命令").into());
            }
            let prompt = AcpPromptRequest {
                text,
                promptId: Some(Uuid::new_v4().to_string()),
                attachments: vec![],
            };
            json!(hub.promptSession(id, prompt).await.map_err(acpFail)?)
        }
        "model" => {
            let value = string("modelId")?;
            let option = detail
                .configOptions
                .iter()
                .find(|o| model(o) && o.options.iter().any(|c| permitted(c) && c.value == value))
                .ok_or_else(denied)?;
            hub.setConfigOption(
                id,
                AcpSetConfigRequest {
                    configId: option.id.clone(),
                    value,
                },
            )
            .await
            .map_err(acpFail)?;
            json!({"ok":true})
        }
        "cancel" => {
            hub.cancelSession(id).await.map_err(acpFail)?;
            json!({"ok":true})
        }
        "answer" => {
            let reply: AcpPermissionReplyRequest =
                serde_json::from_value(req.input.clone()).map_err(|_| bad())?;
            let card = detail
                .pendingPermissions
                .iter()
                .find(|p| p.requestId == reply.requestId)
                .ok_or_else(expired)?;
            let allowed = match &reply.optionId {
                Some(option) => card.options.iter().any(|o| {
                    &o.optionId == option && matches!(o.kind.as_str(), "allow_once" | "reject_once")
                }),
                None => reply.cancelled == Some(true),
            };
            if !allowed {
                return Err(denied());
            }
            hub.replyPermission(id, reply).map_err(acpFail)?;
            json!({"ok":true})
        }
        "elicit" => {
            let reply: AcpElicitReplyRequest =
                serde_json::from_value(req.input.clone()).map_err(|_| bad())?;
            if !detail
                .pendingElicitations
                .iter()
                .any(|q| q.requestId == reply.requestId)
                || !matches!(reply.action.as_str(), "accept" | "cancel" | "decline")
            {
                return Err(denied());
            }
            hub.replyElicit(id, reply).map_err(acpFail)?;
            json!({"ok":true})
        }
        _ => return Err(bad()),
    };
    Ok(Out::Data(data))
}

/// 只订阅已核对的单会话。合并短时间内的同会话变更，绝不转发供应商全局流。
fn subscribe(
    routes: &ControlRoutes,
    client: &Client,
    hub: KernelHub,
    directory: String,
    id: String,
) -> Result<Out, Fail> {
    let mut opened = hub.openStream();
    let stop = client.cancel.child_token();
    let onDrop = stop.clone();
    let closer = hub.clone();
    let (writer, response) = feed(&stop, move || {
        onDrop.cancel();
        closer.closeStream(&opened.streamId);
    });
    let source = std::sync::Arc::downgrade(&routes.control);
    let client = client.clone();
    tokio::spawn(async move {
        let mut feed = SessionFeed::default();
        let mut dirty = true;
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
        let mut verify = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            tokio::select! {
                biased;
                _=stop.cancelled()=>break,
                _=verify.tick()=>{
                    let Some(control) = source.upgrade() else {break};
                    if !stillValid(&control,&client).await { break; }
                }
                _=tick.tick(),if dirty=>{
                    let Ok((detail,limited)) = snapshot(&hub,&directory,&id) else {break};
                    feed.update(&writer,view(detail,limited)).await;
                    dirty=false;
                }
                line=opened.lines.recv()=>{
                    let Some(line) = line else {break};
                    let Ok(e)=serde_json::from_slice::<Value>(&line) else {continue};
                    if e["sessionId"] == id || e["permission"]["sessionId"] == id || e["elicit"]["sessionId"] == id {
                        dirty=true;
                    }
                }
            }
        }
    });
    Ok(Out::Raw(response))
}
