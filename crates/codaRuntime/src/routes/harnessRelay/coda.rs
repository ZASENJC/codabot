use super::*;
use crate::{
    management::{self, WorkAction},
    request::RequestContext,
    routes::harnessGit,
    turn::Entry,
};
use axum::http::Request;
use http_body_util::BodyExt;
use std::{sync::Arc, time::Duration};

pub(in crate::routes) fn key(dir: &Path, file: &str) -> String {
    let value = format!("coda:{}\0{file}", dir.to_string_lossy());
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value
    }
}

fn context(routes: &ControlRoutes, caller: &Caller) -> RequestContext {
    RequestContext::withSource(caller.source.clone(), true, None, routes.locale.clone())
}

/// 助手的一轮按片段顺序拆成多行，正文、思考与工具保持生成时的先后；附件与错误跟在最后一行。
fn ordered(mut message: Value) -> Vec<Value> {
    let Some(parts) = message["parts"].as_array_mut().filter(|p| !p.is_empty()).map(std::mem::take) else {
        return vec![message];
    };
    if message["role"] != "assistant" {
        message["parts"] = Value::Array(parts);
        return vec![message];
    }
    let base = message["id"].as_str().unwrap_or_default().to_owned();
    let mut rows: Vec<Value> = vec![];
    for (index, part) in parts.into_iter().enumerate() {
        let id = part["id"].as_str().map_or_else(|| format!("{base}:{index}"), str::to_owned);
        let content = part["content"].as_str().unwrap_or_default();
        match part["type"].as_str() {
            Some("text") if content.is_empty() => {}
            Some("text") => rows.push(json!({"id":id,"role":"assistant","text":content})),
            Some("thinking") if content.trim().is_empty() => {}
            Some("thinking") => rows.push(json!({"id":id,"role":"assistant","text":"","parts":[{"type":"tool","tool":{
                "id":id,"name":"thinking","title":"思考","status":"success","detail":true,"loaded":true,
                "thinking":super::message::clip(content, 8000)}}]})),
            _ => rows.push(json!({"id":id,"role":"assistant","text":"","parts":[part]})),
        }
    }
    let rest: Vec<_> = ["attachments", "error"].into_iter()
        .filter(|key| !message[*key].is_null())
        .collect();
    // 从这条回复分叉时按它回答的那条消息定位。
    for row in &mut rows {
        row["replyTo"] = message["replyTo"].clone();
    }
    if rows.is_empty() || !rest.is_empty() {
        message["id"] = json!(format!("{base}:end"));
        if !rows.is_empty() {
            message["content"] = json!("");
        }
        if let Some(fields) = message.as_object_mut() {
            fields.remove("entryId");
        }
        rows.push(message);
    }
    rows
}

async fn state(
    control: &Control,
    ctx: &RequestContext,
    dir: &str,
    file: &str,
) -> Result<Value, Fail> {
    let mut detail = management::handle(
        control.desktopHost.clone(),
        WorkAction::Get,
        ctx,
        json!({"directory":dir,"sessionFile":file}),
    )
    .await?;
    // 子代理会话由父会话驱动，只读。自定义供应商模型与电脑本机同权（HD-D11）。
    let limited = detail.get("parentFile").is_some();
    detail["sessionId"] = json!(file);
    detail["title"] = detail["name"].clone();
    detail["readOnly"] = json!(limited);
    // 授权卡原样下发，含长期授权选项（HD-D11）；只有没有提问编号的卡无法答复。
    let projectCard = |card: &mut Value| {
        if card["permission"] == true && card["callId"].as_str().is_none() {
            *card = json!({"title":"仅限电脑审批","permission":true,"desktopOnly":true,
                "question":"请在电脑上核对并处理此请求。"});
        }
    };
    if let Some(messages) = detail["messages"].as_array_mut() {
        for message in messages {
            if let Some(parts) = message["parts"].as_array_mut() {
                for part in parts {
                    if let Some(card) = part.pointer_mut("/tool/question")
                        && card["answered"] != true
                    {
                        projectCard(card);
                    }
                }
            }
        }
    }
    if let Some(id) = detail["historyId"].as_str() {
        let cards: Vec<_> = control
            .desktopHost
            .interactions()
            .cardsForSessionWithOrigin(Path::new(dir), id)
            .into_iter()
            .filter(|(_, origin, _)| {
                matches!(origin, RequestSource::Local) || origin == &ctx.source
            })
            .map(|(mut card, _, _)| {
                projectCard(&mut card);
                crate::approval::redactSecrets(&card)
            })
            .collect();
        detail["cards"] = Value::Array(cards);
    }
    if let Some(messages) = detail["messages"].as_array_mut() {
        *messages = std::mem::take(messages).into_iter().flat_map(ordered).collect();
    }
    let usage = detail["contextUsage"].take();
    detail["contextUsage"] = json!({"used":usage["tokens"],"size":usage["contextWindow"]});
    let count = detail["messages"].as_array().map_or(0, Vec::len);
    detail["error"] = json!(control.harnessRelay.failure(&key(Path::new(dir), file), detail["running"] == true, count));
    if let Some(fields) = detail.as_object_mut() {
        fields.retain(|key, _| {
            matches!(
                key.as_str(),
                "historyId"
                    | "sessionId"
                    | "name"
                    | "title"
                    | "modelId"
                    | "readOnly"
                    | "messages"
                    | "running"
                    | "cards"
                    | "error"
                    | "contextUsage"
                    | "thinkingLevel"
                    | "subAgents"
            )
        });
    }
    Ok(detail)
}

/// 普通入口不接受接力自报的 Harness 身份。在手机持有控制权期间，电脑须先显式收回再操作。
pub(in crate::routes) fn checkDesktopInput(
    control: &Control,
    source: &RequestSource,
    body: &Value,
    answer: bool,
) -> Result<(), TurnError> {
    if matches!(source, RequestSource::Relay(_)) && body["harness"] == true {
        return Err(TurnError::forbidden("请在可信设备中打开 Harness"));
    }
    let controlled = if answer {
        let Some(id) = body["callId"].as_str() else {
            return Ok(());
        };
        control
            .desktopHost
            .interactions()
            .pendingQuestionsSnapshot()
            .iter()
            .any(|q| q.callId == id && control.harnessRelay.hasHistoryControl(&q.sessionId))
    } else if let (Some(dir), Some(file)) =
        (body["directory"].as_str(), body["sessionFile"].as_str())
    {
        coda_harness::validateCodingDirectory(dir)
            .ok()
            .is_some_and(|dir| control.harnessRelay.hasControl(&key(&dir, file)))
    } else {
        false
    };
    if controlled {
        return Err(TurnError::busy("手机正在控制此会话，请先收回控制权"));
    }
    Ok(())
}

/// Git 写操作（HD-D13）与桌面「变更」页走同一入口，路径、修订标记、钩子信任门与工程占用都由它核对。
/// 设备授权与工程登记已在 `dispatch` 核实，这里以电脑主人的身份转交。
async fn gitWrite(control: &Control, caller: &Caller, req: &Command) -> Result<Out, Fail> {
    let (op, path) = match req.action.as_str() {
        "gitStage" => (harnessGit::Op::Stage, "stage"),
        "gitUnstage" => (harnessGit::Op::Unstage, "unstage"),
        "gitDiscard" => (harnessGit::Op::Discard, "discard"),
        "gitCommit" => (harnessGit::Op::Commit, "commit"),
        "gitCheckout" => (harnessGit::Op::Checkout, "checkout"),
        _ => return Err(bad()),
    };
    let mut body = req.input.as_object().cloned().ok_or_else(bad)?;
    body.insert("directory".into(), json!(req.directory));
    let owner = Caller {
        source: RequestSource::Local,
        localOwner: true,
        localClient: true,
        appPage: true,
        workspacePage: true,
        ..caller.clone()
    };
    let (parts, body) = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/harness/git/{path}"))
        .header("content-type", "application/json")
        .header("x-coda-lease", control.desktopHost.internalClient())
        .body(Body::from(Value::Object(body).to_string()))
        .map_err(|_| bad())?
        .into_parts();
    harnessGit::handle(op, control, &owner, &parts, body).await
}

async fn git(control: &Control, caller: &Caller, req: &Command) -> Result<Out, Fail> {
    let (op, query) = {
        let mut fields = url::form_urlencoded::Serializer::new(String::new());
        fields.append_pair("directory", &req.directory);
        let op = if req.action == "gitDiff" {
            fields.append_pair("path", req.input["path"].as_str().ok_or_else(bad)?);
            if let Some(old) = req.input["oldPath"].as_str() {
                fields.append_pair("oldPath", old);
            }
            if let Some(scope) = req.input["scope"].as_str() {
                fields.append_pair("scope", scope);
            }
            harnessGit::Op::Diff
        } else if req.action == "files" {
            harnessGit::Op::Files
        } else if req.action == "gitBranches" {
            harnessGit::Op::Branches
        } else {
            harnessGit::Op::Status
        };
        (op, fields.finish())
    };
    let (parts, body) = Request::builder()
        .uri(format!("/api/harness/git/status?{query}"))
        .body(Body::empty())
        .map_err(|_| bad())?
        .into_parts();
    harnessGit::handle(op, control, caller, &parts, body).await
}

/// 工程会话一览（HD-D3），沿用桌面左栏规则：隐藏已归档与没有消息且未运行的会话。
pub(super) async fn sessions(
    routes: &ControlRoutes,
    caller: &Caller,
    dir: &str,
) -> Result<Vec<Value>, Fail> {
    let control = &routes.control;
    let ctx = context(routes, caller);
    let data = management::handle(
        control.desktopHost.clone(),
        WorkAction::List,
        &ctx,
        json!({"directory":dir}),
    )
    .await?;
    let running: Vec<String> = control
        .desktopHost
        .activeRunsSnapshot()
        .into_iter()
        .filter(|run| !run.isBot && run.workspace == Path::new(dir))
        .map(|run| run.file)
        .collect();
    let mut rows: Vec<Value> = data
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let file = item["file"].as_str()?;
            let live = running
                .iter()
                .any(|f| f == file || f.ends_with(&format!("/{file}")));
            if item["messageCount"].as_u64().unwrap_or(0) == 0 && !live {
                return None;
            }
            Some(json!({"kernel":"coda","sessionId":file,"title":item["name"],
                "modified":item["modified"],"running":live,"attention":false,
                "archived":item["archived"] == true}))
        })
        .collect();
    // 只有运行中的对话才可能在等授权或回答。
    for row in rows.iter_mut().filter(|row| row["running"] == true) {
        let file = row["sessionId"].as_str().unwrap_or_default().to_owned();
        if let Ok(detail) = state(control, &ctx, dir, &file).await {
            row["attention"] = json!(detail["cards"].as_array().is_some_and(|cards| !cards.is_empty()));
        }
    }
    Ok(rows)
}

/// 会话管理（HD-D10），与桌面左栏相同：重命名、归档 / 恢复，以及删除会话文件。进行中的对话不能归档或删除。
async fn manage(control: &Control, ctx: &RequestContext, req: &Command) -> Result<Out, Fail> {
    let (dir, file) = (&req.directory, &req.sessionId);
    req.resource()?;
    let detail = state(control, ctx, dir, file).await?;
    let running = detail["running"] == true;
    let host = control.desktopHost.clone();
    match req.action.as_str() {
        "rename" => {
            let name = req.input["name"].as_str().ok_or_else(bad)?;
            management::handle(host, WorkAction::Rename, ctx,
                json!({"directory":dir,"sessionFile":file,"name":name})).await?;
        }
        "archive" => {
            let archived = req.input["archived"].as_bool().ok_or_else(bad)?;
            if archived && running {
                return Err(TurnError::busy("对话正在进行中，请等待结束后再归档").into());
            }
            management::handle(host, WorkAction::Archive, ctx,
                json!({"directory":dir,"sessionFile":file,"archived":archived})).await?;
        }
        _ => {
            if running {
                return Err(TurnError::busy("对话正在进行中，请等待结束后再删除").into());
            }
            let root = coda_core::path::canonicalizePath(Path::new(dir)).map_err(|_| bad())?;
            let path = root.join(".agent/sessions").join(file);
            let _guard = super::super::files::fsPath::writeLock(&[&path])?;
            super::super::files::fsPath::assertLease(&root, Some(control.desktopHost.internalClient()))?;
            std::fs::remove_file(&path).map_err(|_| TurnError::bad("移除历史对话失败"))?;
        }
    }
    Ok(Out::Data(json!({"ok":true})))
}

pub(super) async fn handle(
    routes: &ControlRoutes,
    caller: &Caller,
    client: &Client,
    req: &Command,
) -> Result<Out, Fail> {
    let control = &routes.control;
    let mut ctx = context(routes, caller);
    let dir = &req.directory;
    let file = &req.sessionId;
    let action = req.action.as_str();
    if matches!(action, "gitStatus" | "gitDiff" | "gitBranches" | "files") {
        return git(control, caller, req).await;
    }
    if action.starts_with("git") {
        return gitWrite(control, caller, req).await;
    }
    if matches!(action, "permission" | "setPermission") {
        let mode = if action == "permission" {
            super::super::settings::permissionMode(control)?
        } else {
            let mode = req.input["mode"].as_str().ok_or_else(bad)?;
            super::super::settings::savePermissionMode(control, mode).await?
        };
        return Ok(Out::Data(json!({"mode":mode})));
    }
    if matches!(action, "list" | "create") {
        let list = action == "list";
        let op = if list {
            WorkAction::List
        } else {
            WorkAction::Create
        };
        let data = management::handle(
            control.desktopHost.clone(),
            op,
            &ctx,
            json!({"directory":dir}),
        )
        .await?;
        return Ok(Out::Data(if list {
            json!({"sessions":data})
        } else {
            json!({"sessionId":data["file"],"title":data["name"]})
        }));
    }
    if matches!(action, "rename" | "archive" | "remove") {
        return manage(control, &ctx, req).await;
    }
    if action == "commands" {
        // 与桌面技能菜单相同：工作区技能在前，再列未停用的全局技能，选中后以 `/skill:<名称>` 写入正文。
        let cwd = coda_core::path::canonicalizePath(Path::new(dir)).map_err(|_| bad())?;
        let skills = super::super::agent::skills::visible(control, cwd, true).await?;
        return Ok(Out::Data(json!({"skills":skills})));
    }
    let resource = req.resource()?;
    let detail = state(control, &ctx, dir, file).await?;
    if matches!(action, "snapshot" | "open") {
        return Ok(Out::Data(detail));
    }
    if action == "events" {
        return subscribe(control, client, ctx, dir.clone(), file.clone(), detail);
    }
    if detail["readOnly"] == true {
        return Err(denied());
    }
    if action == "take" {
        let title = detail["name"].as_str().unwrap_or("Coda").to_owned();
        return Ok(Out::Data(control.harnessRelay.take(
            client,
            resource,
            title,
            Some(detail["historyId"].as_str().ok_or_else(bad)?.to_owned()),
        )?));
    }
    // 回退与分叉沿用桌面同一实现；正在运行、子会话等情况由它拒绝。
    if matches!(action, "rewind" | "fork") {
        let mut body = json!({"directory":dir,"sessionFile":file});
        for key in ["entryId", "replyTo"] {
            if let Some(id) = req.input[key].as_str() {
                body[key] = json!(id);
            }
        }
        let op = if action == "rewind" { WorkAction::Rewind } else { WorkAction::Fork };
        let made = management::handle(control.desktopHost.clone(), op, &ctx, body).await?;
        if action == "fork" {
            return Ok(Out::Data(json!({"sessionId":made["file"],"title":made["name"]})));
        }
        control.harnessRelay.setFailure(&resource, None);
        return Ok(Out::Data(state(control, &ctx, dir, file).await?));
    }
    if !matches!(action, "prompt" | "answer" | "cancel") {
        return Err(bad());
    }
    let turns = routes.dispatch.turns();
    let attached = req.input["attachments"].as_array().is_some_and(|a| !a.is_empty());
    if action == "prompt" && detail["running"] == true && attached {
        return Err(TurnError::busy("回复进行中只能追加文字，附件请等这轮结束后再发").into());
    }
    // 追加只收文字，改写遇上电脑刚开始的回合时不能当成追加。
    if detail["running"] == true && req.input["resendFrom"].is_string() {
        return Err(TurnError::busy("对话正在进行中，请等待结束后再改写或重发").into());
    }
    if action != "prompt" || detail["running"] == true {
        turns
            .controlHarness(
                Path::new(dir),
                file,
                &ctx.source,
                action,
                &req.input,
                control.desktopHost.interactions(),
            )
            .await?;
        return Ok(Out::Data(json!({"ok":true})));
    }
    let model = req.input["modelId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(bad)?;
    let attachments = super::attach::parse(dir, &req.input)?;
    let text = req.input["text"]
        .as_str()
        .filter(|s| (!attachments.is_empty() || !s.trim().is_empty()) && s.len() <= 128000)
        .ok_or_else(bad)?;
    // 账号仍由原接力上下文约束。运行中另带宿主核验的控制代次，普通接力不能接续此回合。
    ctx.harnessEpoch = Some(req.epoch.ok_or_else(expired)?);
    let mut body = json!({
        "directory":dir,"sessionFile":file,"harness":true,"modelId":model,"prompt":text
    });
    if !attachments.is_empty() {
        body["attachments"] = attachments.iter().map(super::attach::Attached::work).collect();
    }
    // 改写或重发：从这条用户消息起重来，之后的对话由回合入口移除。
    if let Some(id) = req.input["resendFrom"].as_str().filter(|s| !s.is_empty()) {
        body["resendFrom"] = json!(id);
    }
    // 档位由回合入口统一校验。
    if let Some(level) = req.input["thinkingLevel"].as_str().filter(|s| !s.is_empty()) {
        body["thinkingLevel"] = json!(level);
    }
    let response = turns.handle(Entry::Work, ctx, body).await;
    if !response.status().is_success() {
        return Ok(Out::Raw(response));
    }
    // 电脑持有响应流。HTTP 200 后仍可能被并发准入拒绝，只有写入回执才允许手机清空草稿。
    let mut body = response.into_body();
    let (tx, accepted) = tokio::sync::oneshot::channel();
    let source = Arc::downgrade(control);
    control.harnessRelay.setFailure(&resource, None);
    tokio::spawn(async move {
        let mut receipt = Some(tx);
        while let Some(Ok(frame)) = body.frame().await {
            let Ok(bytes) = frame.into_data() else {
                continue;
            };
            // 进程内 EventWriter 的每个数据帧都是一行完整 JSON，空帧是心跳。
            let Ok(event) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            if receipt.is_none() {
                // 已经接收的回合失败时，原因记下来随快照给手机。
                if event["type"] == "error"
                    && let Some(control) = source.upgrade()
                {
                    let reason = event["message"].as_str().unwrap_or("本轮未完成").to_owned();
                    control.harnessRelay.setFailure(&resource, Some(reason));
                }
                continue;
            }
            let result = match event["type"].as_str() {
                Some("accepted" | "userMessage") => Ok(()),
                Some("error") => Err(TurnError {
                    status: StatusCode::CONFLICT,
                    code: event["code"].as_str().map(str::to_owned),
                    message: event["message"]
                        .as_str()
                        .unwrap_or("消息未进入会话")
                        .to_owned(),
                }),
                Some("done") => Err(TurnError::busy("此回合没有接收消息，请核对会话")),
                _ => continue,
            };
            if let Some(tx) = receipt.take() {
                let _ = tx.send(result);
            }
        }
    });
    accepted
        .await
        .map_err(|_| TurnError::busy("电脑未确认接收，草稿已保留，请核对会话"))??;
    Ok(Out::Data(json!({"ok":true})))
}

fn subscribe(
    control: &Arc<Control>,
    client: &Client,
    ctx: RequestContext,
    dir: String,
    file: String,
    first: Value,
) -> Result<Out, Fail> {
    let stop = client.cancel.child_token();
    let onDrop = stop.clone();
    let (writer, response) = feed(&stop, move || onDrop.cancel());
    let source = Arc::downgrade(control);
    let client = client.clone();
    tokio::spawn(async move {
        let mut feed = SessionFeed::default();
        feed.update(&writer, first).await;
        loop {
            let running = feed.last["running"] == true;
            let delay = Duration::from_millis(if running { 700 } else { 2200 });
            tokio::select! { _=stop.cancelled()=>break,_=tokio::time::sleep(delay)=>() }
            let Some(control) = source.upgrade() else {
                break;
            };
            if !stillValid(&control, &client).await {
                break;
            }
            let Ok(next) = state(&control, &ctx, &dir, &file).await else {
                break;
            };
            feed.update(&writer, next).await;
        }
    });
    Ok(Out::Raw(response))
}
