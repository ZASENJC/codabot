//! 一个持久回合持有一份插话队列，首次预检恢复时只更换内核 run。
#![allow(non_snake_case)]
use crate::{approval::TurnApproval, events::EventMapper, turnError::TurnError};
use axum::http::StatusCode;
use coda_contracts::RunOptions;
use coda_kernel::{
    Kernel, RunFrame,
    embedded::{Content, EnqueueError, SteeringMessage, TurnInput, UnconfirmedInput},
};
use serde_json::Value;
use std::{collections::VecDeque, num::NonZeroU16, sync::Arc};
use tokio::sync::{Mutex, mpsc::UnboundedReceiver};
use uuid::Uuid;

/// G 绑定同一会话的历史权威。补写按稳定条目 ID 幂等，写入结果不确定时可用同一 ID 重试。
pub trait SteeringHistory: Send + Sync {
    fn settled(&self) -> anyhow::Result<()> {
        Ok(())
    }
    fn appendOnce(&self, id: Uuid, message: &SteeringMessage) -> anyhow::Result<()>;
    /// 刷新分支，只返回游标之后的已保存 userMessage（含真实 id）及可见 report。
    /// 空游标从本轮开始前的历史位置读取；成功时推进至已扫描位置。
    fn deliveredSince(&self, cursor: &mut Option<String>) -> anyhow::Result<Vec<Value>>;
}

struct Bound {
    id: String,
    input: TurnInput,
}
#[derive(Default)]
struct State {
    driverRunId: Option<String>,
    bound: Option<Bound>,
    uncertain: Option<UnconfirmedInput>,
    local: VecDeque<SteeringMessage>,
    appendId: Option<Uuid>,
    ended: bool,
}

pub struct Steering {
    kernel: Kernel,
    session: String,
    history: Arc<dyn SteeringHistory>,
    owner: Option<Arc<TurnApproval>>,
    state: Mutex<State>,
}
fn unavailable(err: impl std::fmt::Display) -> TurnError {
    TurnError::new(StatusCode::SERVICE_UNAVAILABLE, err.to_string())
}
fn stale() -> TurnError {
    TurnError {
        code: Some("STALE_RUN".into()),
        ..TurnError::new(StatusCode::CONFLICT, "内核回合已更换")
    }
}
pub(crate) fn relayBusy() -> TurnError {
    TurnError {
        code: Some("EBUSY".into()),
        ..TurnError::new(StatusCode::CONFLICT, "对方正在忙，请稍后再试")
    }
}
fn full() -> TurnError {
    TurnError {
        code: Some("STEERING_FULL".into()),
        ..TurnError::new(StatusCode::TOO_MANY_REQUESTS, "本轮插话队列已满")
    }
}
impl Steering {
    /// 会话建立后才交给 TurnExecution；此前显式追加返回准备中。
    pub fn new(
        kernel: Kernel,
        session: String,
        history: Arc<dyn SteeringHistory>,
        owner: Option<Arc<TurnApproval>>,
    ) -> Self {
        Self {
            kernel,
            session,
            history,
            owner,
            state: Mutex::default(),
        }
    }
    pub async fn accept(&self, original: &str, content: String) -> Result<(), TurnError> {
        if original.trim().is_empty() {
            return Err(TurnError::bad("请输入消息"));
        }
        self.enqueue(
            SteeringMessage::User {
                content: vec![Content::Text { text: content }],
            },
            Some(original),
        )
        .await
    }
    /// 群聊成员在工具执行边界注入最新增量群消息（`botGroupChatDesign` §4.3）。
    pub(crate) async fn groupLiveUpdate(
        &self,
        text: String,
        details: Value,
        ownerWords: Option<&str>,
    ) -> Result<(), TurnError> {
        self.enqueue(
            SteeringMessage::Custom(coda_kernel::embedded::CustomMessage {
                custom_type: "codaGroupLiveUpdate".into(),
                content: vec![Content::Text { text }],
                display: false,
                details: Some(details),
            }),
            ownerWords,
        )
        .await
    }
    pub(crate) async fn report(&self, content: String, details: Value) -> Result<(), TurnError> {
        self.enqueue(
            SteeringMessage::Custom(coda_kernel::embedded::CustomMessage {
                custom_type: "subAgentReport".into(),
                content: vec![Content::Text { text: content }],
                display: true,
                details: Some(details),
            }),
            None,
        )
        .await
    }
    async fn enqueue(
        &self,
        message: SteeringMessage,
        original: Option<&str>,
    ) -> Result<(), TurnError> {
        let mut state = self.state.lock().await;
        if state.ended {
            return Err(TurnError::ended());
        }
        if let Some(bound) = &state.bound {
            if !state.local.is_empty() {
                return Err(full());
            }
            bound.input.enqueue(message).map_err(|err| match err {
                EnqueueError::Full(_) => full(),
                EnqueueError::Closed(_) => TurnError::ended(),
            })?;
        } else if state.local.len() < 1024 {
            state.local.push_back(message);
        } else {
            return Err(full());
        }
        if let (Some(owner), Some(original)) = (&self.owner, original) {
            owner.pushOwnerWords(original);
        }
        Ok(())
    }
    /// 锁内启动并绑定真实队列；旧 run 完成核对前禁止覆盖其句柄。
    pub async fn startRun(
        &self,
        options: RunOptions,
        limit: NonZeroU16,
    ) -> Result<UnboundedReceiver<RunFrame>, TurnError> {
        let mut state = self.state.lock().await;
        if state.ended {
            return Err(TurnError::ended());
        }
        if state.bound.is_some() {
            return Err(stale());
        }
        let id = options.run_id.to_string();
        let (frames, input) = self
            .kernel
            .run(&self.session, options, limit)
            .map_err(unavailable)?;
        while let Some(message) = state.local.pop_front() {
            if let Err(err) = input.enqueue(message) {
                state.local.push_front(err.into_message());
                break;
            }
        }
        state.driverRunId.get_or_insert_with(|| id.clone());
        state.bound = Some(Bound { id, input });
        Ok(frames)
    }
    /// G 对本次 startRun 的帧按顺序调用。投递帧只触发读已提交历史，不在这里重写正文。
    pub(crate) fn publicFrames(
        &self,
        frame: RunFrame,
        mapper: &mut EventMapper,
        cursor: &mut Option<String>,
    ) -> Result<Vec<Value>, TurnError> {
        match frame {
            RunFrame::InputDelivered(_) => {
                let mut frames = mapper.finishMessage();
                frames.extend(self.history.deliveredSince(cursor).map_err(unavailable)?);
                Ok(frames)
            }
            RunFrame::Event(event) | RunFrame::CompactionEnd { event, .. } => {
                mapper.map(&event).map_err(unavailable)
            }
        }
    }
    pub(crate) fn deliveredSince(
        &self,
        cursor: &mut Option<String>,
    ) -> Result<Vec<Value>, TurnError> {
        self.history.deliveredSince(cursor).map_err(unavailable)
    }
    async fn reclaim(&self, state: &mut State) -> Result<(), TurnError> {
        let Some(bound) = &state.bound else {
            return Ok(());
        };
        if state.uncertain.is_none() {
            state.uncertain = bound.input.take_unconfirmed().await;
        }
        let mut returned = if let Some(batch) = &state.uncertain {
            self.kernel
                .reconcileInput(
                    &self.session,
                    UnconfirmedInput {
                        expected_revision: batch.expected_revision.clone(),
                        messages: batch.messages.clone(),
                    },
                )
                .map_err(unavailable)?
        } else {
            Vec::new()
        };
        returned.extend(bound.input.take_remaining().await);
        returned.extend(state.local.drain(..));
        state.local = returned.into();
        state.uncertain = None;
        state.bound = None;
        Ok(())
    }
    /// 仅首次预检恢复前使用；过期回调不能解绑新 run。
    pub async fn unbind(&self, runId: &str) -> Result<(), TurnError> {
        let mut state = self.state.lock().await;
        if state.bound.as_ref().is_none_or(|b| b.id != runId) {
            return Err(stale());
        }
        self.reclaim(&mut state).await
    }
    pub async fn finish(&self) -> Result<(), TurnError> {
        let mut state = self.state.lock().await;
        state.ended = true;
        self.reclaim(&mut state).await?;
        while !state.local.is_empty() {
            let id = *state.appendId.get_or_insert_with(Uuid::new_v4);
            self.history
                .appendOnce(id, &state.local[0])
                .map_err(unavailable)?;
            state.appendId = None;
            state.local.pop_front();
        }
        self.history.settled().map_err(unavailable)
    }
    pub async fn updateTools<R>(
        &self,
        runId: &str,
        publish: impl FnOnce() -> R,
    ) -> Result<R, TurnError> {
        let state = self.state.lock().await;
        if state.ended {
            return Err(TurnError::ended());
        }
        if state
            .bound
            .as_ref()
            .is_none_or(|b| b.id != runId && state.driverRunId.as_deref() != Some(runId))
        {
            return Err(stale());
        }
        Ok(publish())
    }
}
