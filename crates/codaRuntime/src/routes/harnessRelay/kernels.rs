use super::*;
use crate::routes::harnessAcp::acpFail;
use coda_harness::acp::{
    KernelHub,
    api::{
        AcpAuthRequest, AcpCloseSessionRequest, AcpConfigOption, AcpCreateSessionRequest, AcpElicitReplyRequest,
        AcpListSessionsRequest, AcpOpenSessionRequest, AcpPermissionReplyRequest,
        AcpPromptAttachment, AcpPromptRequest,
        AcpSessionDetail, AcpSetConfigRequest, AcpSettingsUpdateRequest,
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
        json!({"vendor":vendor.asStr(),"available":status.available,"auth":status.authState,
            "authMethods":status.authMethods,"fork":status.vendorFeatures.fork})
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

/// 手机与电脑本机同权（HD-D11）：完全访问、自定义模型都可接力，只有 Codex 另一进程正在写入时只读。
fn readOnly(detail: &AcpSessionDetail) -> bool {
    detail.codexWriterBusy == Some(true)
}

fn snapshot(hub: &KernelHub, directory: &str, id: &str) -> Result<(AcpSessionDetail, bool), Fail> {
    let (detail, _) = hub.relayView(id).map_err(acpFail)?;
    if detail.directory != directory || detail.sessionId != id {
        return Err(denied());
    }
    let limited = readOnly(&detail);
    Ok((detail, limited))
}

/// 终端沙盒与完全访问是 agy 的进程启动参数，其他内核的权限走会话配置项。
async fn settings(hub: &KernelHub, vendor: AcpVendorId) -> Value {
    if vendor != AcpVendorId::Agy {
        return Value::Null;
    }
    let status = hub.status(false).await;
    json!({"sandbox":status.sandbox,"fullAccess":status.fullAccess})
}

fn view(mut detail: AcpSessionDetail, limited: bool) -> Value {
    let models: Vec<_> = detail
        .configOptions
        .iter()
        .filter(|o| model(o))
        .flat_map(|o| {
            o.options.iter().map(|c| {
                json!({
                    "id":c.value, "name":c.name, "selected":c.value == o.currentValue,
                })
            })
        })
        .collect();
    let permissions:Vec<_> = detail.pendingPermissions.iter().map(|p| json!({
        "requestId":p.requestId,"title":p.title,"toolName":p.toolName,"kind":p.kind,
        "options":p.options,"tainted":p.tainted,"diffs":p.diffs,"args":crate::approval::redactSecrets(&p.args)
    })).collect();
    let mut messages:Vec<_> = std::mem::take(&mut detail.messages).into_iter().map(|message| {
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
        "configOptions":detail.configOptions,"commands":detail.commands,
        "questions":detail.pendingElicitations,"plan":detail.plan,"writerBusy":detail.codexWriterBusy})
}

/// 工程会话一览（HD-D3）。规则同桌面左栏：已打开、未运行且没有消息的会话（含刚预建的草稿）不列出。
pub(super) async fn sessions(control: &Control, vendor: AcpVendorId, directory: &str) -> Vec<Value> {
    let hub = selected(control, vendor);
    if !hub.status(false).await.available {
        return vec![];
    }
    let Ok(list) = hub
        .listSessions(AcpListSessionsRequest {
            directory: directory.to_owned(),
            limit: Some(60),
        })
        .await
    else {
        return vec![];
    };
    list.sessions
        .into_iter()
        .filter_map(|item| {
            let open = hub.relayView(&item.sessionId).ok().map(|(detail, _)| detail);
            if open.as_ref().is_some_and(|d| {
                d.messages.is_empty() && !d.running && !d.background && !item.running && !item.background
            }) {
                return None;
            }
            let attention = open.as_ref().is_some_and(|d| {
                !d.pendingPermissions.is_empty() || !d.pendingElicitations.is_empty()
            });
            Some(json!({
                "kernel":vendor.asStr(),"sessionId":item.sessionId,"title":item.title,
                "modified":item.updatedAt,"running":item.running || item.background,"attention":attention
            }))
        })
        .collect()
}

/// 会话管理与内核登录（HD-D10、HD-D11），与桌面一致：
/// 归档写进电脑设置里两端共用的表；移除即关闭会话；重命名只有 Codex 支持；分叉要内核声明支持。
/// 登录在电脑上打开浏览器，设备码流程把验证码和网址交给手机。
async fn manage(control: &Control, hub: &KernelHub, vendor: AcpVendorId, req: &Command) -> Result<Out, Fail> {
    let id = &req.sessionId;
    let running = || hub.relayView(id).is_ok_and(|(detail, _)| detail.running);
    match req.action.as_str() {
        "login" => {
            let methodId = req.input["methodId"].as_str().filter(|s| !s.is_empty()).ok_or_else(bad)?;
            let response = hub
                .authenticate(AcpAuthRequest { methodId: methodId.to_owned() })
                .await
                .map_err(acpFail)?;
            let opened = response
                .authUrl
                .as_deref()
                .is_some_and(|url| super::super::files::openUrl(url).is_ok());
            return Ok(Out::Data(json!({
                "ok":response.ok,"auth":response.status.authState,"opened":opened,
                "userCode":response.userCode,"verificationUrl":response.verificationUrl
            })));
        }
        "archive" => {
            req.resource()?;
            let archived = req.input["archived"].as_bool().ok_or_else(bad)?;
            owned(hub, &req.directory, id).await?;
            if archived && running() {
                return Err(TurnError::busy("对话正在进行中，请等待结束后再归档").into());
            }
            let key = format!("acp:{}:{id}", vendor.asStr());
            super::super::settings::harnessArchive::set(control, &req.directory, vec![key], archived).await?;
        }
        "remove" => {
            req.resource()?;
            owned(hub, &req.directory, id).await?;
            if running() {
                return Err(TurnError::busy("对话正在进行中，请先停止").into());
            }
            hub.closeSession(AcpCloseSessionRequest { sessionId: id.clone() })
                .await
                .map_err(acpFail)?;
            let key = format!("acp:{}:{id}", vendor.asStr());
            super::super::settings::harnessArchive::set(control, &req.directory, vec![key], false).await?;
        }
        "rename" => {
            req.resource()?;
            let KernelHub::Codex(codex) = hub else {
                return Err(TurnError::forbidden("此内核不支持重命名").into());
            };
            let name = req.input["name"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(bad)?;
            ensureOpen(hub, &req.directory, id).await?;
            let action = serde_json::from_value(json!({"action":"rename","name":name})).map_err(|_| bad())?;
            codex.action(id, action).await.map_err(acpFail)?;
        }
        _ => {
            req.resource()?;
            if !hub.status(false).await.vendorFeatures.fork {
                return Err(TurnError::forbidden("此内核不支持分叉").into());
            }
            ensureOpen(hub, &req.directory, id).await?;
            let detail = hub.forkSession(id).await.map_err(acpFail)?;
            return Ok(Out::Data(json!({"sessionId":detail.sessionId,"title":detail.title})));
        }
    }
    Ok(Out::Data(json!({"ok":true})))
}

/// 会话须属于这个工程：已打开的看会话目录，未打开的看本工程的会话列表。
async fn owned(hub: &KernelHub, directory: &str, id: &str) -> Result<(), Fail> {
    if let Ok((detail, _)) = hub.relayView(id) {
        return if detail.directory == directory { Ok(()) } else { Err(denied()) };
    }
    let list = hub
        .listSessions(AcpListSessionsRequest { directory: directory.to_owned(), limit: None })
        .await
        .map_err(acpFail)?;
    if list.sessions.iter().any(|s| s.sessionId == id) { Ok(()) } else { Err(denied()) }
}

/// 列表里的会话可能还没在电脑上打开：先按工程打开，再做需要会话连接的操作。
async fn ensureOpen(hub: &KernelHub, directory: &str, id: &str) -> Result<(), Fail> {
    owned(hub, directory, id).await?;
    if hub.relayView(id).is_err() {
        hub.openSession(AcpOpenSessionRequest {
            directory: directory.to_owned(),
            sessionId: id.to_owned(),
            mode: None,
        })
        .await
        .map_err(acpFail)?;
    }
    let (detail, _) = hub.relayView(id).map_err(acpFail)?;
    if detail.directory != directory {
        return Err(denied());
    }
    Ok(())
}

/// Codex 原生操作（HD-D10「⋯」菜单）：审查、压缩与会话目标，与桌面面板同一白名单。
fn codexAction(input: &Value) -> Result<coda_harness::codex::hub::CodexAction, Fail> {
    let allowed = ["review", "compact", "goal", "setGoal", "changeGoal", "clearGoal"];
    if !input["action"].as_str().is_some_and(|a| allowed.contains(&a)) {
        return Err(bad());
    }
    serde_json::from_value(input.clone()).map_err(|_| bad())
}

/// 图片与音频按桌面粘贴的方式内联（不超过 16 MiB），其余文件以工程内路径引用，由内核按工作区规则读取。
fn promptAttachments(list: Vec<super::attach::Attached>) -> Result<Vec<AcpPromptAttachment>, Fail> {
    use base64::Engine;
    const inline: u64 = 16 * 1024 * 1024;
    list.into_iter()
        .map(|item| {
            let image = item.mime.starts_with("image/");
            let audio = item.mime.starts_with("audio/");
            if !(image || audio) || item.size > inline {
                return Ok(AcpPromptAttachment::File { path: item.rel });
            }
            let bytes = std::fs::read(&item.path).map_err(|_| bad())?;
            let data = base64::engine::general_purpose::STANDARD.encode(bytes);
            let (mimeType, name) = (item.mime, Some(item.name));
            Ok(if image {
                AcpPromptAttachment::Image { data, mimeType, name }
            } else {
                AcpPromptAttachment::Audio { data, mimeType, name }
            })
        })
        .collect()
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
            let detail = hub
                .createSession(AcpCreateSessionRequest { directory })
                .await
                .map_err(acpFail)?;
            control
                .harnessRelay
                .rememberDraft(client, key(vendor, &detail.sessionId));
            let limited = readOnly(&detail);
            let mut data = view(detail, limited);
            data["settings"] = settings(hub, vendor).await;
            return Ok(Out::Data(data));
        }
        "archive" | "remove" | "rename" | "fork" | "login" => {
            return manage(control, hub, vendor, req).await;
        }
        "discard" => {
            let resource = req.resource()?;
            let (detail, _) = snapshot(hub, &directory, id)?;
            if detail.running || !detail.messages.is_empty() {
                return Err(TurnError::busy("会话已有内容").into());
            }
            if !control.harnessRelay.takeDraft(client, &resource) {
                return Err(denied());
            }
            hub.closeSession(AcpCloseSessionRequest {
                sessionId: id.clone(),
            })
            .await
            .map_err(acpFail)?;
            return Ok(Out::Data(json!({"ok":true})));
        }
        "open" => {
            req.resource()?;
            if hub.relayView(id).is_err() {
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
        let mut data = view(detail, limited);
        data["settings"] = settings(hub, vendor).await;
        return Ok(Out::Data(data));
    }
    if req.action == "events" {
        return subscribe(routes, client, hub.clone(), directory, id.to_owned());
    }
    if limited {
        return Err(TurnError::busy("Codex 另一进程正在写入此会话，请稍后再试").into());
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
            // 与桌面相同，命令与技能（`/名称`、Codex 的 `$名称`）按正文原样交给内核。
            let attached = super::attach::parse(&directory, &req.input)?;
            let text = req.input["text"].as_str().unwrap_or_default().to_owned();
            if text.trim().is_empty() && attached.is_empty() {
                return Err(bad());
            }
            let attachments = tokio::task::spawn_blocking(move || promptAttachments(attached))
                .await
                .map_err(|_| unavailable())??;
            let prompt = AcpPromptRequest {
                text,
                promptId: Some(Uuid::new_v4().to_string()),
                attachments,
            };
            json!(hub.promptSession(id, prompt).await.map_err(acpFail)?)
        }
        "codex" => {
            let KernelHub::Codex(codex) = hub else {
                return Err(TurnError::forbidden("此操作只适用于本机 Codex").into());
            };
            codex.action(id, codexAction(&req.input)?).await.map_err(acpFail)?
        }
        "model" | "config" => {
            if req.action == "config" && !req.input["settings"].is_null() {
                return configure(hub, vendor, &directory, id, &req.input["settings"]).await;
            }
            let (configId, value) = if req.action == "model" {
                let value = string("modelId")?;
                let option = detail
                    .configOptions
                    .iter()
                    .find(|o| model(o) && o.options.iter().any(|c| c.value == value))
                    .ok_or_else(denied)?;
                (option.id.clone(), value)
            } else {
                (string("configId")?, string("value")?)
            };
            if !detail
                .configOptions
                .iter()
                .any(|o| o.id == configId && o.options.iter().any(|c| c.value == value))
            {
                return Err(denied());
            }
            hub.setConfigOption(id, AcpSetConfigRequest { configId, value })
                .await
                .map_err(acpFail)?;
            let (detail, limited) = snapshot(hub, &directory, id)?;
            view(detail, limited)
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
                Some(option) => card.options.iter().any(|o| &o.optionId == option),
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

/// 改 agy 的终端沙盒或完全访问会重启进程，随后把这个会话接回新进程再回快照。
async fn configure(
    hub: &KernelHub,
    vendor: AcpVendorId,
    directory: &str,
    id: &str,
    patch: &Value,
) -> Result<Out, Fail> {
    let sandbox = patch["sandbox"].as_bool();
    let fullAccess = patch["fullAccess"].as_bool();
    let known = patch
        .as_object()
        .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "sandbox" | "fullAccess")));
    if vendor != AcpVendorId::Agy || !known || (sandbox.is_none() && fullAccess.is_none()) {
        return Err(bad());
    }
    hub.updateSettings(AcpSettingsUpdateRequest {
        sandbox,
        fullAccess,
        ..Default::default()
    })
    .await
    .map_err(acpFail)?;
    if hub.relayView(id).is_err() {
        hub.openSession(AcpOpenSessionRequest {
            directory: directory.to_owned(),
            sessionId: id.to_owned(),
            mode: None,
        })
        .await
        .map_err(acpFail)?;
    }
    let (detail, limited) = snapshot(hub, directory, id)?;
    let mut data = view(detail, limited);
    data["settings"] = settings(hub, vendor).await;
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
