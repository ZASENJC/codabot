use crate::{
    embedded,
    kernel::{Kernel, KernelError, Operation, Result},
    media,
};
use coda_contracts::{
    CompactSession, CompactionResult, KernelEvent, KernelEventReason, KernelEventUsage, KernelJson,
    KernelModel, KernelRecord, KernelToolResult, RunOptions,
};
use coda_protocol::embedded::{DoneReason, Event, Model, ModelSettings, ToolResult, Usage};
use parking_lot::Mutex;
use std::{num::NonZeroU16, sync::Arc};
use tokio::sync::mpsc::{self, UnboundedReceiver};

pub(crate) fn modelKey(model: &KernelModel) -> Result<Model> {
    let upstream = model.model_id.as_str();
    let provider = model
        .custom_provider_id
        .as_ref()
        .map(|p| p.as_str().to_owned());
    let key = match &provider {
        Some(p)
            if p.encode_utf16().count() <= 64
                && !p.contains([':', ','])
                && !p.chars().any(char::is_whitespace)
                && !upstream.contains(',')
                && !upstream.chars().any(char::is_whitespace) =>
        {
            format!("custom:{p}:{upstream}")
        }
        None if !upstream.starts_with("custom:") => upstream.to_owned(),
        _ => return Err(KernelError("INVALID_MODEL_BINDING")),
    };
    Ok(Model { id: key, provider })
}
fn id<T: TryFrom<String>>(value: String) -> Result<T> {
    if value.encode_utf16().count() > 1024 {
        return Err(KernelError("INVALID_IDENTIFIER"));
    }
    value
        .try_into()
        .map_err(|_| KernelError("INVALID_IDENTIFIER"))
}
pub(crate) fn c3Model(model: &Model) -> Result<KernelModel> {
    let upstream = match &model.provider {
        Some(p) => model
            .id
            .strip_prefix(&format!("custom:{p}:"))
            .ok_or(KernelError("INVALID_MODEL_BINDING"))?,
        None => model.id.as_str(),
    };
    Ok(KernelModel {
        model_id: id(upstream.to_owned())?,
        custom_provider_id: model.provider.clone().map(id).transpose()?,
    })
}
pub(crate) fn usage(u: Usage) -> Result<KernelEventUsage> {
    let count = |n| {
        if n <= 9_007_199_254_740_991 {
            Ok(n as i64)
        } else {
            Err(KernelError("INVALID_USAGE"))
        }
    };
    Ok(KernelEventUsage {
        input: count(u.input)?,
        output: count(u.output)?,
        cache_read: count(u.cache_read)?,
        cache_write: count(u.cache_write)?,
    })
}
fn result(r: ToolResult) -> Result<KernelToolResult> {
    let parts = r
        .content
        .into_iter()
        .map(media::kernelContent)
        .collect::<Result<_>>()?;
    Ok(KernelToolResult {
        content: parts,
        details: KernelJson(r.details),
        is_error: Some(r.is_error),
    })
}
fn event(e: Event) -> Result<KernelEvent> {
    Ok(match e {
        Event::InputDelivered { .. } | Event::CompactionEnd { .. } => {
            return Err(KernelError("UNEXPECTED_CONTROL_EVENT"));
        }
        Event::CompactionStart { .. } => KernelEvent::Compaction { active: true },
        Event::Start { model } => KernelEvent::Start {
            model: c3Model(&model)?,
        },
        Event::Text { block_id, delta } => KernelEvent::Text {
            block_id: id(block_id)?,
            delta,
        },
        Event::Thinking { block_id, delta } => KernelEvent::Thinking {
            block_id: id(block_id)?,
            delta,
        },
        Event::ToolCall { call } => KernelEvent::ToolCall {
            call_id: id(call.id)?,
            name: id(call.name)?,
            args: KernelRecord(
                call.args
                    .into_iter()
                    .map(|(k, v)| (k, KernelJson(v)))
                    .collect(),
            ),
        },
        Event::ToolUpdate { call_id, result: r } => KernelEvent::ToolUpdate {
            call_id: id(call_id)?,
            result: result(r)?,
        },
        Event::ToolResult { call_id, result: r } => KernelEvent::ToolResult {
            call_id: id(call_id)?,
            result: result(r)?,
        },
        Event::Usage { usage: u } => KernelEvent::Usage { usage: usage(u)? },
        Event::Error { code, message } => KernelEvent::Error {
            code: id(code)?,
            message,
        },
        Event::Done { reason } => KernelEvent::Done {
            reason: doneReason(reason),
        },
    })
}
fn doneReason(reason: DoneReason) -> KernelEventReason {
    match reason {
        DoneReason::Completed => KernelEventReason::Completed,
        DoneReason::Aborted => KernelEventReason::Aborted,
        DoneReason::Failed => KernelEventReason::Failed,
    }
}
fn engineError(e: anyhow::Error) -> KernelError {
    if let Some(error) = e.downcast_ref::<KernelError>() {
        return *error;
    }
    match e.to_string().as_str() {
        "session busy" => KernelError("SESSION_BUSY"),
        "empty or reused run id" => KernelError("DUPLICATE_RUN"),
        "empty session" => KernelError("EMPTY_SESSION"),
        "invalid or unfinished tool history" => KernelError("INCOMPLETE_TOOL_TURN"),
        _ => KernelError("EMBEDDED_ENGINE"),
    }
}
// 即使调用方丢弃 compact future 或摘要任务出错，投影模式也随持有者释放。
struct CompactScope(Arc<Mutex<Operation>>);
impl Drop for CompactScope {
    fn drop(&mut self) {
        *self.0.lock() = Operation::Idle;
    }
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunFrame {
    Event(KernelEvent),
    InputDelivered(embedded::SteeringMessage),
    // C3 的压缩事件仍是 active 布尔值；私有通道携带终态以区分摘要已提交、失败和取消。
    #[serde(untagged)]
    CompactionEnd {
        event: KernelEvent,
        compactionReason: KernelEventReason,
    },
}
impl Kernel {
    pub fn run(
        &self,
        sessionId: &str,
        input: RunOptions,
        maxRequests: NonZeroU16,
    ) -> Result<(UnboundedReceiver<RunFrame>, embedded::TurnInput)> {
        let rt = tokio::runtime::Handle::try_current().map_err(|_| KernelError("NO_RUNTIME"))?;
        if input.content.is_empty()
            || input.context_window.is_some_and(|v| v.get() > 10_485_760)
            || input.max_output_tokens.is_some_and(|v| v.get() > 1_048_576)
            || input.run_id.encode_utf16().count() > 1024
        {
            return Err(KernelError("INVALID_RUN_OPTIONS"));
        }
        // 来源一：用户输入。媒体路径在交给引擎前核对。
        let content = input
            .content
            .into_iter()
            .map(media::content)
            .collect::<Result<Vec<_>>>()?;
        media::checkContent(&self.workspace, &content)?;
        let options = embedded::RunOptions {
            session_id: sessionId.to_owned(),
            run_id: input.run_id.to_string(),
            model: modelKey(&input.model)?,
            system_prompt: input.system_prompt,
            content,
            max_requests: maxRequests.get() as usize,
            settings: ModelSettings {
                thinking_level: input.thinking_level.map(|v| v.to_string()),
                context_window: input.context_window.map(|v| v.get() as usize),
                max_output_tokens: input.max_output_tokens.map(|v| v.get() as usize),
            },
        };
        let session = self.opened(sessionId)?;
        let runId = options.run_id.clone();
        let finished = embedded::CancellationToken::new();
        let turn = {
            let mut operation = session.operation.lock();
            if !matches!(*operation, Operation::Idle) {
                return Err(KernelError("SESSION_BUSY"));
            }
            let source = session
                .engine
                .run_with_input(options)
                .map_err(engineError)?;
            *operation = Operation::Run {
                id: runId.clone(),
                finished: finished.clone(),
                started: false,
                runtimeContext: None,
                appendError: None,
                inputError: None,
            };
            source
        };
        let mut source = turn.events;
        let (tx, rx) = mpsc::unbounded_channel();
        let sessionId = sessionId.to_owned();
        rt.spawn(async move {
            let mut failure = None;
            let terminal = loop {
                let next = match source.recv().await {
                    Some(Event::CompactionEnd { reason }) => {
                        let _ = tx.send(RunFrame::CompactionEnd { event: KernelEvent::Compaction { active: false }, compactionReason: doneReason(reason) });
                        continue;
                    }
                    Some(Event::InputDelivered { message }) => {
                        let _ = tx.send(RunFrame::InputDelivered(message));
                        continue;
                    }
                    next => next,
                }.map(|mut next| {
                    if let Event::Error { code, message } = &mut next
                        && code == "SESSION_APPEND"
                        && let Operation::Run { id, appendError, .. } = &mut *session.operation.lock()
                        && id == &runId
                        && let Some((cause, detail)) = appendError.take()
                    {
                        *code = cause.to_owned();
                        *message = detail;
                    }
                    if let Event::Error { code, message } = &mut next
                        && matches!(code.as_str(), "MODEL_PREFLIGHT" | "COMPACTION_PREFLIGHT" | "SESSION_LOAD")
                        && let Operation::Run { id, inputError, .. } =
                            &mut *session.operation.lock()
                        && id == &runId
                        && let Some(error) = inputError.take()
                    {
                        *code = error.0.to_owned();
                        *message = match error.0 {
                            crate::transport::messageLimitCode => crate::transport::messageLimitHint,
                            "MODEL_CONTEXT_LIMIT" => "当前对话已达到所选模型的上下文上限。请压缩对话、新建对话或选择更大窗口的模型。",
                            "MODEL_RESPONSES_MIN_OUTPUT" => "所选协议至少需要 16 个输出 token，请提高输出上限或压缩对话。",
                            "MODEL_THINKING_BUDGET" => "剩余输出预算不足以启用思考。请关闭思考、压缩对话或提高输出上限。",
                            "MODEL_VISION_UNSUPPORTED" => "所选模型未声明图像输入能力，请选择支持图片的模型或新建纯文字对话。",
                            "MODEL_IMAGE_FORMAT" => "该格式不能作为模型图片输入，请改用 PNG、JPEG、WebP 或 GIF。",
                            "MODEL_IMAGES_TOO_LARGE" => "本轮图片超过请求大小上限，请减少图片或新建对话。",
                            "MODEL_IMAGE_ROLE" => "仅支持用户消息或工具结果中的图片。",
                            "INVALID_MEDIA_PATH" => "会话中的媒体引用路径无效或越出工作区，已拒绝读取。请保留原会话并新建对话。",
                            "SESSION_TOO_LARGE" => "会话文件已达 128 MiB 上限，无法补写中断工具结果或继续追加，请新建对话。",
                            "LEASE_LOST" | "leaseLost" => "工作区占用已被其他客户端接管，无法继续加载会话。",
                            "ESTALE" => "会话状态已变更，请重试或重新打开会话。",
                            "ENOSPC" => "磁盘空间不足，无法写入会话文件。",
                            "SESSION_WRITE" | "EIO" => "写入会话文件失败，请检查磁盘状态后重试。",
                            _ => crate::store::storageFailure(error).unwrap_or(error.0),
                        }.to_owned();
                    }
                    event(next)
                });
                match next {
                    Some(Ok(done @ KernelEvent::Done { .. })) if failure.is_none() => break done,
                    Some(Ok(KernelEvent::Done { .. })) | None => {
                        let error = failure.unwrap_or(KernelError("KERNEL_WORKER"));
                        let _ = tx.send(RunFrame::Event(KernelEvent::Error {
                            code: error.0.try_into().expect("static error code"),
                            message: error.0.to_owned(),
                        }));
                        break KernelEvent::Done {
                            reason: KernelEventReason::Failed,
                        };
                    }
                    Some(Ok(e)) if failure.is_none() => {
                        let _ = tx.send(RunFrame::Event(e));
                    }
                    Some(Err(e)) if failure.is_none() => {
                        failure = Some(e);
                        session.engine.abort(&sessionId, &runId).await;
                    }
                    _ => (),
                }
            };
            let mut operation = session.operation.lock();
            if let Operation::Run { id, runtimeContext, .. } = &mut *operation
                && id == &runId
            {
                // 轮内可能已经压缩。首发超窗重试会换 runId，原快照移回同一宿主调用。
                if let Some((_, ctx)) = runtimeContext.take()
                    && let Some(prompt) = session.record.lock().prompt.as_mut()
                {
                    prompt.snapshot = Some(ctx);
                }
                *operation = Operation::Idle;
            }
            drop(operation);
            drop(session);
            let _ = tx.send(RunFrame::Event(terminal));
            finished.cancel();
        });
        Ok((rx, turn.input))
    }
    pub async fn abort(&self, sessionId: &str, runId: &str) {
        let Ok(session) = self.opened(sessionId) else {
            return;
        };
        let finished = match &*session.operation.lock() {
            Operation::Run { id, finished, .. } if id == runId => Some(finished.clone()),
            _ => None,
        };
        session.engine.abort(sessionId, runId).await;
        drop(session);
        if let Some(finished) = finished {
            finished.cancelled().await;
        }
    }
    pub async fn compact(
        &self,
        input: CompactSession,
        tokensBefore: u64,
    ) -> Result<CompactionResult> {
        if tokensBefore > 9_007_199_254_740_991 {
            return Err(KernelError("INVALID_CONTEXT_TOKENS"));
        }
        let rt = tokio::runtime::Handle::try_current().map_err(|_| KernelError("NO_RUNTIME"))?;
        let session = self.opened(&input.session_id)?;
        let model = modelKey(&input.model)?;
        let scope = {
            let mut operation = session.operation.lock();
            if !matches!(*operation, Operation::Idle) {
                return Err(KernelError("SESSION_BUSY"));
            }
            *operation = Operation::Compact(tokensBefore);
            CompactScope(session.operation.clone())
        };
        // 请求方离开时，仍持有注册记录直到上游摘要和 CAS 完成。
        rt.spawn(async move {
            let _scope = scope;
            let entry = session
                .engine
                .compact(
                    &input.session_id,
                    model,
                    input.instructions.as_deref().unwrap_or(""),
                )
                .await
                .map_err(engineError)?;
            Ok(CompactionResult {
                entry_id: id(entry)?,
            })
        })
        .await
        .map_err(|_| KernelError("KERNEL_WORKER"))?
    }
}
