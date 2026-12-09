//! singleAgent 五个 POST 共用进程内临时会话；只有本轮输出流的寿命绑定页面连接。
#![allow(non_snake_case)]

mod calls;
mod input;
mod run;
pub use run::{SingleAction, SingleRun};

use super::shutdown::Shutdown;
use crate::dispatch::{RequestContext, RequestSource};
use crate::events::{StreamKind, channelUntil};
use async_trait::async_trait;
use axum::{
    body::Body,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use futures_util::{FutureExt, stream};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub type SingleResult<T> = Result<T, SingleError>;

/// message、data 由宿主传入已适合公开响应的内容（如 data.code）。
#[derive(Clone, Debug)]
pub struct SingleError {
    pub status: StatusCode,
    pub message: String,
    pub data: Value,
}

impl SingleError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            data: Value::Null,
        }
    }
    fn bad(message: &str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    fn conflict(message: &str) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }
    fn missing(message: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }
    fn sessionMissing() -> Self {
        Self::missing("临时对话不存在或已关闭")
    }
    fn internal() -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "临时对话执行失败")
    }
    fn stopped() -> Self {
        Self::conflict("本次回复已停止")
    }
}

fn envelope(status: StatusCode, message: &str, data: Value) -> Response {
    let value = json!({"code":status.as_u16(), "message":message, "data":data});
    (
        status,
        [("content-type", "application/json; charset=utf-8")],
        Body::from(value.to_string()),
    )
        .into_response()
}

fn success(context: &RequestContext, data: Value) -> Response {
    envelope(StatusCode::OK, &context.translate("成功"), data)
}
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

#[derive(Debug)]
pub struct SinglePrompt {
    pub runId: Uuid,
    pub prompt: String,
    pub modelId: String,
    pub thinkingLevel: Option<String>,
}

#[async_trait]
pub trait SingleHost: Send + Sync + 'static {
    /// 按 context 授权目录，分配会话内存历史、浏览器归属与声明的工具。未传目录才分配私有目录。
    /// 宿主展开插件选择并拒绝任何重名；失败或取消后须清理已部分分配的资源。
    async fn create(
        &self,
        context: &RequestContext,
        sessionId: Uuid,
        input: Value,
        cancel: CancellationToken,
    ) -> SingleResult<Arc<dyn SingleResource>>;
}

#[async_trait]
pub trait SingleResource: Send + Sync + 'static {
    /// 路由已在开流前校验 modelId、档位枚举与会话归属。与旧 createAgentModel 一致，
    /// 宿主在 run 内查具体模型权益、档位及路由，失败进入流内 error/idle/done。
    /// 所有轮次共用 create 创建的同一份历史，宿主负责将每轮内核历史（含被中止轮次）接回。
    /// 每次模型请求与工具执行必须经过 run.action，传递 run.cancellation()，等待内核收束后返回最终正文。
    async fn run(
        &self,
        context: &RequestContext,
        prompt: SinglePrompt,
        run: SingleRun,
    ) -> SingleResult<String>;

    /// 对照原始 question 卡归一化 answer/values，失败保留等待。此方法只作校验，不执行授权或副作用。
    fn resolveAnswer(&self, card: &Value, input: &Value) -> SingleResult<Value>;

    /// 释放本会话的浏览器、内存历史和私有临时目录；用户指定的工作区始终归用户。
    async fn close(&self) -> SingleResult<()>;

    /// 临时会话对应的浏览器归属 `(workspaceId, ownerSessionId)`，供浏览器画面流与输入路由校验。
    fn browserOwner(&self) -> Option<(Option<String>, String)> {
        None
    }
}

#[derive(Default)]
struct State {
    active: Option<SingleRun>,
    seen: HashSet<Uuid>,
    closed: bool,
    closing: Option<watch::Receiver<Option<SingleResult<()>>>>,
}

struct Session {
    source: RequestSource,
    lease: Option<String>,
    localOwner: bool,
    clients: Arc<HashSet<String>>,
    resource: Arc<dyn SingleResource>,
    state: Mutex<State>,
}

type Sessions = Arc<Mutex<HashMap<Uuid, Arc<Session>>>>;

#[derive(Clone)]
pub struct SingleSessions {
    pub(crate) shutdown: Shutdown,
    host: Arc<dyn SingleHost>,
    sessions: Sessions,
}

impl SingleSessions {
    pub fn new(host: Arc<dyn SingleHost>) -> Self {
        Self {
            host,
            sessions: Default::default(),
            shutdown: Default::default(),
        }
    }

    /// 校验调用方是否拥有该临时对话，并返回其浏览器归属 `(workspaceId, ownerSessionId)`。
    pub fn browserOwnerFor(
        &self,
        sessionId: Uuid,
        source: &RequestSource,
        lease: Option<&str>,
        localOwner: bool,
    ) -> Option<(Option<String>, String)> {
        let session = lock(&self.sessions).get(&sessionId).cloned()?;
        if &session.source != source
            || session.lease.as_deref() != lease
            || session.localOwner != localOwner
        {
            return None;
        }
        session.resource.browserOwner()
    }

    /// 判断给定浏览器归属是否属于某个活跃临时对话（禁止经工作区目录越权访问）。
    pub fn isTemporaryBrowserOwner(
        &self,
        workspaceId: Option<&str>,
        ownerSessionId: &str,
    ) -> bool {
        let sessions: Vec<_> = lock(&self.sessions).values().cloned().collect();
        sessions.into_iter().any(|session| {
            session
                .resource
                .browserOwner()
                .is_some_and(|(ws, historyId)| {
                    historyId == ownerSessionId
                        && match (ws.as_deref(), workspaceId) {
                            (None, None) => true,
                            (Some(a), Some(b)) => {
                                crate::registry::control::sameDirectory(Some(a), b)
                            }
                            _ => false,
                        }
                })
        })
    }

    /// 主分派已完成 app 请求校验、来源确认与受限设备拦截。action 为五个路由末段之一。
    pub async fn handle(&self, action: &str, context: &RequestContext, input: Value) -> Response {
        match self.dispatch(action, context, input).await {
            Ok(response) => response,
            Err(error) => envelope(error.status, &context.translate(&error.message), error.data),
        }
    }

    async fn dispatch(
        &self,
        action: &str,
        context: &RequestContext,
        mut input: Value,
    ) -> SingleResult<Response> {
        if action == "create" {
            return self.create(context, input::create(input)?).await;
        }
        if !matches!(action, "run" | "control" | "answer" | "toolResult") {
            return Err(SingleError::missing("接口不存在"));
        }
        let sessionId = input::id(&input["sessionId"])?;
        let found = lock(&self.sessions).get(&sessionId).cloned();
        let session = match found {
            Some(session)
                if session.source == context.source
                    && session.lease == context.lease
                    && session.localOwner == context.localOwner =>
            {
                session
            }
            // close 对已经释放的会话幂等；来源错配不泄露会话也不能释放资源。
            None if action == "control" && input::control(&input)?.0 == "close" => {
                return Ok(idle(context));
            }
            _ => return Err(SingleError::sessionMissing()),
        };
        match action {
            "control" => {
                let (action, runId) = input::control(&input)?;
                if action == "close" {
                    return self.close(context, sessionId, session).await;
                }
                let Some(run) = active(&session)? else {
                    return Ok(idle(context));
                };
                if Some(run.0.id) != runId {
                    return Err(SingleError::conflict("当前回复已变化，控制请求已失效"));
                }
                if action == "stop" {
                    run.0.cancel.cancel();
                    run.0.finished.cancelled().await;
                    return Ok(idle(context));
                }
                let status = run.pause(action == "pause").await?;
                Ok(success(context, json!({"status": status})))
            }
            "run" => self.start(context, session, input::prompt(&input)?).await,
            "answer" => {
                let id = input::id(&input["callId"])?;
                let input = input::answer(input)?;
                let run = active(&session)?
                    .ok_or_else(|| SingleError::missing("提问不属于此对话或已结束"))?;
                Ok(success(
                    context,
                    run.answer(session.resource.as_ref(), id, input).await?,
                ))
            }
            _ => {
                let id = input::id(&input["callId"])?;
                input::toolResult(&mut input)?;
                let run = active(&session)?
                    .ok_or_else(|| SingleError::missing("工具调用不存在或已结束"))?;
                run.toolResult(id, input).await?;
                Ok(success(context, Value::Null))
            }
        }
    }

    async fn create(&self, context: &RequestContext, input: Value) -> SingleResult<Response> {
        let id = Uuid::new_v4();
        let host = self.host.clone();
        let hostContext = context.clone();
        let source = context.source.clone();
        let lease = context.lease.clone();
        let clients = input["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect();
        let cancel = self.shutdown.stopped.child_token();
        let guard = cancel.clone().drop_guard();
        let (offer, take) = oneshot::channel();
        let (accept, mut accepted) = oneshot::channel::<()>();
        // 即便 HTTP 创建 future 中途被丢弃，仍等宿主清理；领取资源与登记会话之间没有 await。
        let worker = self
            .shutdown
            .enter()
            .map_err(|e| SingleError::new(e.status, e.message))?;
        let stop = self.shutdown.stopped.clone();
        let manager = self.clone();
        tokio::spawn(async move {
            let _worker = worker;
            let result = host
                .create(&hostContext, id, input, cancel)
                .await
                .map(|resource| {
                    Arc::new(Session {
                        source,
                        lease,
                        localOwner: hostContext.localOwner,
                        clients: Arc::new(clients),
                        resource,
                        state: Mutex::default(),
                    })
                });
            let session = result.as_ref().ok().cloned();
            let _ = offer.send(result);
            let claimed = tokio::select! {biased; result=&mut accepted=>result.is_ok(),_=stop.cancelled()=>{accepted.close();accepted.try_recv().is_ok()}};
            if !claimed && let Some(session) = session {
                // 未领取的会话不可运行；清理失败时保留关闭状态，正式停服仍能重试。
                lock(&session.state).closed = true;
                lock(&manager.sessions).insert(id, session.clone());
                if let Err(error) = manager.release(id, session).await {
                    tracing::warn!("释放未领取的临时会话失败（HTTP {}）", error.status);
                }
            }
        });
        let session = take.await.map_err(|_| SingleError::internal())??;
        let sessions = self.sessions.clone();
        let payload = json!({"code":200, "message":context.translate("成功"), "data":{"sessionId":id.to_string()}}).to_string();
        // 等 HTTP 消费到完整 JSON 的 EOF 才移交。首帧之后、EOF 之前断线仍由创建任务清理。
        let claim = move || {
            let mut sessions = lock(&sessions);
            if accept.send(()).is_ok() {
                sessions.insert(id, session);
                let _ = guard.disarm();
            }
        };
        let body = Body::from_stream(stream::unfold(
            (Some(payload), claim),
            |(payload, claim)| async move {
                if let Some(payload) = payload {
                    Some((Ok::<_, std::convert::Infallible>(payload), (None, claim)))
                } else {
                    claim();
                    None
                }
            },
        ));
        Ok((
            [
                ("content-type", "application/json; charset=utf-8"),
                ("cache-control", "no-store"),
            ],
            body,
        )
            .into_response())
    }

    async fn start(
        &self,
        context: &RequestContext,
        session: Arc<Session>,
        prompt: SinglePrompt,
    ) -> SingleResult<Response> {
        let cancel = self.shutdown.stopped.child_token();
        let disconnected = cancel.clone();
        let (writer, response) = channelUntil(
            StreamKind::Single,
            self.shutdown.stopped.clone(),
            move || disconnected.cancel(),
        );
        writer
            .send(&json!({"type":"status", "status":"running"}))
            .await;
        let run = SingleRun::new(prompt.runId, writer, session.clients.clone(), cancel);
        {
            let mut state = lock(&session.state);
            if state.closed {
                return Err(SingleError::sessionMissing());
            }
            if state.active.is_some() {
                return Err(SingleError::conflict("此对话正在运行，请等待当前回复完成"));
            }
            if !state.seen.insert(prompt.runId) {
                return Err(SingleError::conflict("此回复已经运行"));
            }
            state.active = Some(run.clone());
        }
        let context = context.clone();
        tokio::spawn(async move {
            let result = if run.cancellation().is_cancelled() {
                Err(SingleError::stopped())
            } else {
                AssertUnwindSafe(session.resource.run(&context, prompt, run.clone()))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| Err(SingleError::internal()))
            };
            let (writer, frames) = run.finish(result).await;
            // 宿主已收束，慢页面的网络背压不能扣住历史、close 或下一轮。
            lock(&session.state).active = None;
            run.0.finished.cancel();
            drop(session);
            drop(run);
            if let Some(writer) = writer {
                for mut frame in frames {
                    if frame["type"] == "error"
                        && let Some(message) = frame["message"].as_str()
                    {
                        frame["message"] = json!(context.translate(message));
                    }
                    writer.send(&frame).await;
                }
            }
        });
        Ok(response)
    }

    async fn close(
        &self,
        context: &RequestContext,
        id: Uuid,
        session: Arc<Session>,
    ) -> SingleResult<Response> {
        self.release(id, session).await?;
        Ok(idle(context))
    }
    pub(crate) async fn shutdownSessions(&self) -> SingleResult<()> {
        let sessions: Vec<_> = lock(&self.sessions)
            .iter()
            .map(|(id, s)| (*id, s.clone()))
            .collect();
        let results =
            futures_util::future::join_all(sessions.into_iter().map(|(id, s)| self.release(id, s)))
                .await;
        results.into_iter().collect()
    }
    async fn release(&self, id: Uuid, session: Arc<Session>) -> SingleResult<()> {
        let mut completion = {
            let mut state = lock(&session.state);
            if let Some(existing) = &state.closing {
                existing.clone()
            } else {
                let (outcome, wait) = watch::channel(None);
                state.closed = true;
                state.closing = Some(wait.clone());
                let run = state.active.clone();
                if let Some(run) = &run {
                    run.0.cancel.cancel();
                }
                let sessions = self.sessions.clone();
                let owner = session.clone();
                // 清理独立于 close 的 HTTP 连接，所有同时到达的 close 等同一次清理。
                tokio::spawn(async move {
                    if let Some(run) = run {
                        run.0.finished.cancelled().await;
                    }
                    let result = AssertUnwindSafe(owner.resource.close())
                        .catch_unwind()
                        .await
                        .unwrap_or_else(|_| Err(SingleError::internal()));
                    if result.is_ok() {
                        lock(&sessions).remove(&id);
                    } else {
                        lock(&owner.state).closing = None;
                    }
                    outcome.send_replace(Some(result));
                });
                wait
            }
        };
        let result = completion
            .wait_for(Option::is_some)
            .await
            .map_err(|_| SingleError::internal())?;
        result.as_ref().ok_or_else(SingleError::internal)?.clone()
    }
}

fn idle(context: &RequestContext) -> Response {
    success(context, json!({"status":"idle"}))
}

fn active(session: &Session) -> SingleResult<Option<SingleRun>> {
    let state = lock(&session.state);
    if state.closed {
        return Err(SingleError::sessionMissing());
    }
    Ok(state.active.clone())
}
