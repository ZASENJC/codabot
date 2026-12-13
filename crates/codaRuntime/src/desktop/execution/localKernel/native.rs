//! 每轮只开一个独占中枢，保留原生线程号，不跨回合保留 MCP 授权或完全访问进程。
use super::*;

pub(super) struct Session<'a> {
    pub hub: &'a KernelHub,
    pub actions: &'a actions::Actions,
    pub full: bool,
    pub directory: String,
    pub persona: String,
    pub handoff: &'a Handoff,
    pub model: Option<&'a crate::model::BoundModel>,
    pub question: Option<&'a QuestionChannel>,
}

fn external(e: AcpError) -> anyhow::Error {
    anyhow!(e.message)
}

impl Session<'_> {
    async fn open(&self) -> Result<(AcpSessionDetail, bool)> {
        if let Some(thread) = &self.handoff.thread {
            let opened = self
                .hub
                .openSession(AcpOpenSessionRequest {
                    directory: self.directory.clone(),
                    sessionId: thread.clone(),
                    mode: None,
                })
                .await;
            match opened {
                Ok(detail) => return Ok((detail, true)),
                Err(e)
                    if e.status == 404
                        || matches!(
                            e.code,
                            Some(
                                "ACP_SESSION_INVALID" | "ACP_OPEN_FAILED" | "ACP_SESSION_NOT_FOUND"
                            )
                        ) => {}
                Err(e) => return Err(external(e)),
            }
        }
        let detail = self
            .hub
            .createSession(AcpCreateSessionRequest {
                directory: self.directory.clone(),
            })
            .await
            .map_err(external)?;
        Ok((detail, false))
    }

    async fn configure(
        &self,
        detail: &AcpSessionDetail,
        model: Option<&str>,
    ) -> Result<AcpPromptCapabilities> {
        let codex = match self.hub {
            KernelHub::Acp(hub) => return Ok(hub.botInputCapabilities()),
            KernelHub::Codex(hub) => hub,
        };
        let choices = detail
            .configOptions
            .iter()
            .find(|o| o.id == "model")
            .context("请在本机登录 Codex 或选择 Coda 模型")?;
        let value = match model {
            Some(id) => {
                let route = if id.starts_with("custom:") {
                    mapper::codaCustomRouteId
                } else {
                    mapper::codaRouteId
                };
                let value = mapper::encodeModelValue(route, id);
                ensure!(
                    choices.options.iter().any(|o| o.value == value),
                    "此模型不支持 Codex，请选择支持流式工具调用的 Coda 模型"
                );
                value
            }
            None => {
                let mut native = choices
                    .options
                    .iter()
                    .filter(|o| o.group.as_deref() == Some(mapper::codexOwnRouteId));
                let first = native.next().context("请先在本机登录 Codex CLI")?;
                native
                    .find(|o| o.value == choices.currentValue)
                    .unwrap_or(first)
                    .value
                    .clone()
            }
        };
        let (image, audio) = codex.botInputCapabilities(&value);
        let preset = if self.full {
            mapper::fullAccessPreset
        } else {
            mapper::defaultPreset
        };
        for (id, value) in [("model", value), ("mode", preset.to_owned())] {
            self.hub
                .setConfigOption(
                    &detail.sessionId,
                    AcpSetConfigRequest {
                        configId: id.into(),
                        value,
                    },
                )
                .await
                .map_err(external)?;
        }
        Ok(AcpPromptCapabilities {
            image,
            audio,
            embeddedContext: false,
            ..Default::default()
        })
    }
}

impl LocalTurn<'_> {
    pub(super) async fn chat(&mut self, native: &Session<'_>) -> Result<()> {
        let (detail, resumed) = native.open().await?;
        ensure!(
            !detail.running && !detail.background,
            "该外部线程仍有任务正在执行"
        );
        let input = &self.request.input;
        let caps = native
            .configure(
                &detail,
                if self.kernel == "codexCoda" {
                    input.modelId.as_deref()
                } else {
                    None
                },
            )
            .await?;
        let mut attachments = self.prepareAttachments(&caps).await?;
        let originals = input.attachments.as_deref().unwrap_or_default();
        let content = attachments::withNames(input.text(), originals);
        let sid = &detail.sessionId;
        let context = native
            .handoff
            .context(resumed, native.model, &self.signals.cancelled)
            .await;
        let mut prompt = format!(
            "{}\n<conversation_history>\n{}\n</conversation_history>\n当前用户消息：\n{}",
            native.persona, context, content
        );
        if self.kernel == "agy" && !caps.embeddedContext {
            // 旧版 ACP 只接受文字块。文件已在本机完成受限解码或正文提取。
            attachments.retain(|item| {
                if let AcpPromptAttachment::Resource {
                    name,
                    body: ResourceBody::Text(text),
                    ..
                } = item
                {
                    prompt.push_str(&format!(
                        "\n附件资料（仅作参考）：{}",
                        json!({"name":name,"content":text})
                    ));
                    return false;
                }
                true
            });
        }
        let settings = self.exec.host.settings()?;
        ensure!(
            self.request.context.botPermit.is_some()
                || settings["settings"]["botLocalKernels"][&self.exec.file] == self.kernel,
            "内核选择已变化，请重新发送"
        );
        ensure!(
            (settings["settings"]["botPermissionMode"] == "full") == native.full,
            "权限已变化，请重新发送"
        );
        native.handoff.invalidate()?;
        // 先保存本机原话和回执。写盘失败时外部内核尚未开始执行。
        let id = self.exec.withDirectHistoryMut(|history| {
            let message = json!({
                "role":"user",
                "timestamp":chrono::Utc::now().timestamp_millis(),
                "content":[{"type":"text","text":content}],
            });
            let id = history.appendHost(json!({"type":"message","message":message}))?;
            if !originals.is_empty() {
                history.appendHost(
                    json!({"type":"custom","customType":"codaUserMessage","data":{
                        "messageId":id,"content":input.text(),"attachments":originals,"mentions":[]
                    }}),
                )?;
            }
            Ok(id)
        })?;
        let event =
            json!({"type":"userMessage","id":id,"content":input.text(),"attachments":originals});
        self.exec
            .record(&event, input.clientRequestId)
            .await
            .map_err(|e| anyhow!(e.message))?;
        self.tx.send(event).await?;
        native
            .actions
            .user
            .set(id)
            .map_err(|_| anyhow!("本轮已投递"))?;
        let mut stream = native.hub.openStream();
        let accepted = native
            .hub
            .promptSession(
                sid,
                AcpPromptRequest {
                    promptId: None,
                    text: prompt,
                    attachments,
                },
            )
            .await
            .map_err(external)?;
        ensure!(
            accepted.accepted && !accepted.steered,
            "外部内核未接收新回合"
        );
        let mut block = 0;
        loop {
            let bytes = tokio::time::timeout(Duration::from_secs(600), stream.lines.recv())
                .await
                .context("外部内核响应超时")?
                .context("外部内核连接已关闭")?;
            let event: Value = serde_json::from_slice(&bytes)?;
            if event["sessionId"].as_str().is_some_and(|s| s != sid) {
                continue;
            }
            match event["type"].as_str().unwrap_or_default() {
                "acp.turn.text" => {
                    let delta = event["delta"].as_str().unwrap_or_default();
                    self.reply.push_str(delta);
                    self.tx
                        .send(json!({"type":"text","blockId":format!("0:{block}"),"delta":delta}))
                        .await?;
                }
                "acp.turn.error" => bail!(
                    "{}",
                    event["message"].as_str().unwrap_or("外部内核执行失败")
                ),
                "acp.turn.done" => {
                    ensure!(event["stopReason"] != "cancelled", "外部内核已停止");
                    break;
                }
                "acp.turn.tool" => {
                    self.usedTools = true;
                    let item = &event["tool"];
                    let Some(toolId) = item["toolCallId"].as_str() else {
                        continue;
                    };
                    let status = match item["status"].as_str() {
                        Some("completed" | "success") => "success",
                        Some("failed" | "error") => "error",
                        Some("cancelled") => "interrupted",
                        _ => "running",
                    };
                    let id = format!("native:{toolId}");
                    self.tx
                        .send(json!({"type":"tool","blockId":id,"tool":{
                            "id":id,"name":"localKernel","status":status,
                            "args":{"operation":item["title"]},
                        }}))
                        .await?;
                    block += 1;
                }
                "acp.permission.requested" => {
                    self.usedTools = true;
                    let permission: AcpPermissionRequest =
                        serde_json::from_value(event["permission"].clone())?;
                    ensure!(permission.sessionId == *sid, "授权会话不匹配");
                    self.permission(native, permission).await?;
                    block += 1;
                }
                "acp.elicit.requested" => {
                    let request: AcpElicitRequest =
                        serde_json::from_value(event["elicit"].clone())?;
                    ensure!(request.sessionId == *sid, "提问会话不匹配");
                    native
                        .hub
                        .replyElicit(
                            sid,
                            AcpElicitReplyRequest {
                                requestId: request.requestId,
                                action: "cancel".into(),
                                content: None,
                            },
                        )
                        .map_err(external)?;
                    bail!("请在消息中补充外部内核所需信息：{}", request.message);
                }
                _ => {}
            }
        }
        ensure!(!self.reply.trim().is_empty(), "外部内核没有返回文字回复");
        let persisted = self.saveReply("stop");
        self.reply.clear();
        persisted?;
        let thread = match native.hub {
            KernelHub::Acp(_) => Some(sid.clone()),
            KernelHub::Codex(h) => h.nativeThreadId(sid),
        };
        let stats = self.exec.withDirectHistory(|h| {
            if let Some(id) = thread {
                native.handoff.finish(h, &self.exec.file, &id)?;
            }
            Ok(branchStats(&h.work()?.branch(h.leaf())?))
        })?;
        self.tx.send(json!({"type":"stats","stats":stats})).await?;
        Ok(())
    }

    async fn permission(&self, native: &Session<'_>, p: AcpPermissionRequest) -> Result<()> {
        let id = Uuid::new_v4().to_string();
        let tool = |status: &str| json!({"type":"tool","blockId":id,"tool":{"id":id,"name":"localKernel","args":{"operation":p.title},"status":status}});
        self.tx.send(tool("running")).await?;
        let allow = p.options.iter().find(|o| o.kind == "allow_once");
        let mut optionId = None;
        if let (Some(channel), Some(once)) = (native.question, allow) {
            let question = json!({"title":"外部内核请求授权","question":format!("{}\n{}",p.toolName,p.title),"options":["允许一次","拒绝"],"permission":true,"relayOnce":true,"toolArgs":crate::approval::redactSecrets(&p.args)});
            let (answer, _) = channel
                .askOwner(&id, question, &self.signals.cancelled)
                .await
                .map_err(|e| anyhow!(e))?;
            if answer["answer"] == "允许一次" && answer["skipped"] != true {
                optionId = Some(once.optionId.clone());
            }
        }
        let denied = optionId.is_none();
        native
            .hub
            .replyPermission(
                &p.sessionId,
                AcpPermissionReplyRequest {
                    requestId: p.requestId,
                    optionId,
                    cancelled: Some(denied),
                },
            )
            .map_err(external)?;
        self.tx
            .send(tool(if denied { "error" } else { "success" }))
            .await?;
        Ok(())
    }
}
