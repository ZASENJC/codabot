//! 授权卡、提问卡与页面执行的登记和单次结算（N1-D）。
//!
//! 对应 `agent/bridge/question.ts`、`agent/bridge/canvas.ts`、`utils/bot/workbench.ts` 与
//! `routes/agent/answer.ts`。每张卡有随机 callId，记下所属目录、会话、run 与来源；
//! 只有同目录、同来源的回答能领取，先领取者结算，之后的回答一律 404。
//! 提问随回合存活（Coda 断页后可重新领取），画布与工作台调用随发起页面存活。
//! 临时会话的 clientTool 已由 `turn::single` 按同样规则实现，这里不重复登记。
#![allow(non_snake_case, non_upper_case_globals)]
use crate::{tools::trimJs, turnError::TurnError, operationBinding::OperationRouter};
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_kernel::embedded::CancellationToken;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::oneshot;
use uuid::Uuid;

/// 工作台调用的执行超时；音频转写按实际时长播放，不设超时。
pub const pageCallTimeout: Duration = Duration::from_secs(120);
const skippedAnswer: &str = "用户跳过了本次提问";
const timedOutAnswer: &str = "用户未在限定时间内回答，已自动跳过";
const questionGone: &str = "提问所属对话已结束";
const questionCancelled: &str = "提问已取消";
const questionTimedOutMarker: &str = "__QUESTION_TIMED_OUT__";

/// 卡片归属。directory 是已授权的规范化工作区。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub directory: PathBuf,
    pub sessionId: String,
    pub runId: String,
}

/// 由认证连接适配器提供，不从请求正文推导。
pub use crate::request::RequestSource as Origin;
mod answer;
pub use answer::{AnswerInput, parseAnswerBody};
pub(crate) use answer::{resolveAnswer, validUuid};
use tokio::time::Instant;

/// 事件写入回合输出，由 G 接到发起这轮对话的事件流。
/// send 同步排入输出队列，不能同步回调登记表或阻塞等待页面。
pub trait CardSink: Send + Sync {
    fn send(&self, event: Value) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKind {
    Canvas,
    Workbench,
    /// 发起回合的手机代为执行的只读查询。
    Device,
}
impl PageKind {
    fn event(self) -> &'static str {
        match self {
            Self::Canvas => "canvasCall",
            Self::Workbench => "workbenchCall",
            Self::Device => "deviceCall",
        }
    }
    fn ended(self) -> &'static str {
        match self {
            Self::Canvas => "工作台调用所属对话已结束",
            Self::Workbench => "这轮对话已结束，工作台调用已停止",
            Self::Device => "手机已离开这轮对话，无法读取手机信息",
        }
    }
    fn cancelled(self) -> &'static str {
        match self {
            Self::Canvas | Self::Workbench => "工作台调用已取消",
            Self::Device => "手机查询已取消",
        }
    }
    fn timedOut(self) -> &'static str {
        match self {
            Self::Canvas => "工作台调用超时，请确认工作台仍然打开",
            Self::Workbench => "工作台调用超时，请确认 Coda Bot 仍然打开",
            Self::Device => "手机没有响应，请在手机上保持 Coda Bot 打开",
        }
    }
}

/// 拒绝发送或收到明确的页面错误时有结论；成功发出后失去应答时不能判断操作是否生效。
#[derive(Debug)]
pub enum PageFailure {
    Rejected(String),
    Interrupted(String),
}

impl From<&str> for PageFailure {
    fn from(message: &str) -> Self {
        Self::Rejected(message.into())
    }
}

impl From<PageFailure> for String {
    fn from(error: PageFailure) -> Self {
        match error {
            PageFailure::Rejected(message) | PageFailure::Interrupted(message) => message,
        }
    }
}

type Reply = oneshot::Sender<Result<Value, PageFailure>>;

/// 提问/授权卡的统一结算原因（供单聊、群聊与未来 V2 后台任务事件流复用）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettleReason {
    Answered,
    Skipped,
    Cancelled,
    TimedOut,
    Interrupted { by: String },
    Closed,
}

impl SettleReason {
    fn asStr(&self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::Skipped => "skipped",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timedOut",
            Self::Interrupted { .. } => "interrupted",
            Self::Closed => "closed",
        }
    }

    fn interruptedBy(&self) -> Option<&str> {
        match self {
            Self::Interrupted { by } => Some(by.as_str()),
            _ => None,
        }
    }
}

enum Slot {
    Question {
        channelId: Uuid,
        harnessEpoch: Option<Uuid>,
        desktopOnly: bool,
        card: Value,
        cancelRun: CancellationToken,
        cancelRunOnCardCancel: bool,
        taskId: Option<String>,
        sink: Arc<dyn CardSink>,
    },
    Page(PageKind, Uuid, Option<Box<WorkbenchClaim>>),
}

struct Entry {
    owner: Owner,
    origin: Origin,
    slot: Slot,
    reply: Reply,
    life: Life,
}

#[derive(Clone)]
struct Life {
    cancel: CancellationToken,
    released: CancellationToken,
    deadline: Option<Instant>,
}

impl Entry {
    fn ended(&self) -> Option<&'static str> {
        match &self.slot {
            Slot::Question { cancelRun, .. }
                if cancelRun.is_cancelled() || self.life.cancel.is_cancelled() =>
            {
                Some(questionCancelled)
            }
            Slot::Question { .. } if self.life.released.is_cancelled() => Some(questionGone),
            Slot::Question { .. } if self.life.deadline.is_some_and(|end| Instant::now() >= end) => {
                Some(questionTimedOutMarker)
            }
            Slot::Page(kind, _, _) if self.life.cancel.is_cancelled() => Some(kind.cancelled()),
            Slot::Page(kind, _, _) if self.life.released.is_cancelled() => Some(kind.ended()),
            Slot::Page(kind, _, _) if self.life.deadline.is_some_and(|end| Instant::now() >= end) => {
                Some(kind.timedOut())
            }
            _ => None,
        }
    }
}

struct PendingGuard<'a> {
    hub: &'a Interactions,
    id: String,
    dropped: &'static str,
}
impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if let Some(entry) = self.hub.pending.lock().remove(&self.id) {
            let reason = entry.ended().unwrap_or(self.dropped);
            if reason == questionTimedOutMarker && matches!(entry.slot, Slot::Question { .. }) {
                let _ = settle(
                    entry,
                    Ok(json!({ "answer": timedOutAnswer, "timedOut": true, "skipped": true })),
                    SettleReason::TimedOut,
                );
            } else {
                let settleReason = if reason == questionGone {
                    SettleReason::Closed
                } else {
                    SettleReason::Cancelled
                };
                let _ = settle(entry, Err(reason.into()), settleReason);
            }
        }
    }
}

fn checkSource(
    expected: &Origin,
    actual: &Origin,
    missing: TurnError,
    kind: &str,
) -> Result<(), TurnError> {
    if expected == actual {
        return Ok(());
    }
    let message = match (expected, actual) {
        (Origin::Local, Origin::Relay(_)) => {
            format!("这条{kind}来自电脑本机发起的对话，请在电脑上回答")
        }
        (Origin::Relay(_), Origin::Local) => {
            format!("这条{kind}来自接力设备发起的对话，请在接力设备上回答")
        }
        _ => return Err(missing),
    };
    Err(TurnError::new(StatusCode::CONFLICT, message))
}

#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "news"), allow(dead_code))]
pub struct PendingQuestionSnapshot {
    pub callId: String,
    pub directory: PathBuf,
    pub sessionId: String,
    pub runId: String,
    pub isPermission: bool,
    pub title: Option<String>,
    pub question: Option<String>,
}

/// 进程内唯一的待答登记表；G 在宿主装配时创建一份并分给各回合。
#[derive(Default)]
pub struct Interactions {
    pending: Mutex<HashMap<String, Entry>>,
}

fn notFound(message: &str) -> TurnError {
    TurnError::new(StatusCode::NOT_FOUND, message)
}
fn badRequest(message: &str) -> TurnError {
    TurnError::new(StatusCode::BAD_REQUEST, message)
}

fn utf16(text: &str) -> usize {
    text.encode_utf16().count()
}

fn isTrue(value: Option<&Value>) -> bool {
    value == Some(&Value::Bool(true))
}

/// 卡片事件：请求字段在前，类型与编号覆盖同名字段（同 JS 展开）。
fn cardEvent(request: &Value, toolCallId: &str, callId: &str) -> Value {
    let mut card = request.as_object().cloned().unwrap_or_default();
    card.remove("answered");
    card.remove("permissionAnswer");
    card.remove("relayOnce");
    card.insert("type".into(), json!("question"));
    card.insert("toolCallId".into(), json!(toolCallId));
    card.insert("callId".into(), json!(callId));
    Value::Object(card)
}

/// 远端只显示本机专属授权的等待状态，电脑保留原始审批信息和选项。
pub(crate) fn projectDeviceCard(card:&mut Value) {
    if card["desktopOnly"] == true { hideCard(card); }
}

fn hideCard(card:&mut Value) {
    // 结算也不携带原始选项、输入或决定。保留关联 ID 让已有卡片结束等待。
    *card=json!({"type":"question","callId":card["callId"],"toolCallId":card["toolCallId"],
        "title":"仅发起端可处理","question":"请在有权限的设备上处理此请求","options":[],
        "permission":card["permission"]==true,"answered":card["answered"]==true,"desktopOnly":true});
}

/// 单次结算：谁从登记表里取走卡片，谁负责发授权卡的 answered 帧、通用 questionSettled 事件并交付结果。
fn settle(entry: Entry, result: Result<Value, String>, reason: SettleReason) -> Result<(), String> {
    let mut outcome = Ok(());
    let mut result = result;
    if let Slot::Question {
        card, sink, taskId, ..
    } = &entry.slot
    {
        if isTrue(card.get("permission")) {
            let answer = match &result {
                Ok(value) if !isTrue(value.get("skipped")) => {
                    value.get("answer").cloned().unwrap_or(Value::Null)
                }
                _ => Value::Null,
            };
            let mut settled = card.clone();
            settled["answered"] = json!(true);
            settled["permissionAnswer"] = answer;
            if let Err(error) = sink.send(settled) {
                // 与旧实现一致：结算帧发不出去时这次提问以错误结束，已领取的回答也报错。
                if result.is_ok() {
                    outcome = Err(error.clone());
                }
                result = Err(error);
            }
        }
        let mut settledEvent = json!({
            "type": "questionSettled",
            "callId": card.get("callId").cloned().unwrap_or(Value::Null),
            "toolCallId": card.get("toolCallId").cloned().unwrap_or(Value::Null),
            "reason": reason.asStr(),
        });
        if let Some(by) = reason.interruptedBy() {
            settledEvent["interruptedBy"] = json!(by);
        }
        if let Some(tid) = taskId {
            settledEvent["taskId"] = json!(tid);
        }
        let _ = sink.send(settledEvent);
    }
    let _ = entry.reply.send(result.map_err(|message| {
        if matches!(entry.slot, Slot::Page(..)) && reason != SettleReason::Answered {
            PageFailure::Interrupted(message)
        } else {
            PageFailure::Rejected(message)
        }
    }));
    outcome
}

impl Interactions {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub(crate) fn projectBotCard(&self, context:&crate::request::RequestContext,card:&mut Value){
        let Some(id)=card["callId"].as_str() else{return};
        let pending=self.pending.lock();
        let visible=pending.get(id).is_some_and(|entry|{
            let Slot::Question{desktopOnly,..}=&entry.slot else{return false};
            if entry.ended().is_some(){return false}
            if *desktopOnly && matches!(&entry.origin,Origin::Relay(scope) if scope.starts_with("botDevice:")){
                return context.localOwner && matches!(context.source,Origin::Local);
            }
            if matches!(&entry.origin,Origin::Relay(scope) if scope.starts_with("botDevice:")) {
                entry.origin == context.questionOrigin()
            } else {
                entry.origin == context.source
            }
        });
        if !visible && (card["answered"]!=true || !matches!(context.source,Origin::Local)) {
            hideCard(card);
        }
    }

    /// 重新打开 Coda 时恢复该会话仍在等待的提问卡（不含已结算的）。
    pub fn cards(&self, directory: &Path, sessionId: &str, origin: &Origin) -> Vec<Value> {
        self.pending
            .lock()
            .values()
            .filter(|e| {
                e.owner.directory == directory
                    && e.owner.sessionId == sessionId
                    && (if matches!(
                        e.slot,
                        Slot::Question {
                            harnessEpoch: Some(_),
                            ..
                        }
                    ) {
                        matches!(origin, Origin::Local)
                    } else {
                        &e.origin == origin
                    })
                    && e.ended().is_none()
            })
            .filter_map(|e| match &e.slot {
                Slot::Question { card, .. } => Some(card.clone()),
                Slot::Page(..) => None,
            })
            .collect()
    }

    /// 供群聊 `roomSync` 恢复某个成员会话的全部待答卡（含同源与异源只读卡，并附带真实截止时间戳 `deadlineMs`）。
    pub fn cardsForSessionWithOrigin(
        &self,
        directory: &Path,
        sessionId: &str,
    ) -> Vec<(Value, Origin, Option<i64>)> {
        let nowMono = Instant::now();
        let nowMs = chrono::Utc::now().timestamp_millis();
        self.pending
            .lock()
            .values()
            .filter(|e| {
                e.owner.directory == directory
                    && e.owner.sessionId == sessionId
                    && e.ended().is_none()
            })
            .filter_map(|e| match &e.slot {
                Slot::Question { card, .. } => {
                    let deadlineMs = e.life.deadline.map(|dl| {
                        let rem = dl.saturating_duration_since(nowMono);
                        nowMs.saturating_add(i64::try_from(rem.as_millis()).unwrap_or(0))
                    });
                    Some((card.clone(), e.origin.clone(), deadlineMs))
                }
                Slot::Page(..) => None,
            })
            .collect()
    }

    /// 是否还有待主人回答的提问；回答后仍在执行的工具不算。
    pub fn questionPending(&self, sessionId: &str, runId: &str) -> bool {
        self.pending.lock().values().any(|e| {
            e.owner.sessionId == sessionId
                && e.owner.runId == runId
                && e.ended().is_none()
                && matches!(e.slot, Slot::Question { .. })
        })
    }

    /// 指定会话/回合是否正等待主人确认安全授权卡（群聊中不可被同伴打断）。
    pub fn hasPermissionPending(&self, sessionId: &str, runId: &str) -> bool {
        self.pending.lock().values().any(|e| {
            e.owner.sessionId == sessionId
                && e.owner.runId == runId
                && e.ended().is_none()
                && matches!(&e.slot, Slot::Question { card, .. } if isTrue(card.get("permission")))
        })
    }

    /// 指定会话/回合是否正等待非授权类提问卡（如 `askUser`）。
    pub fn hasNonPermissionQuestionPending(&self, sessionId: &str, runId: &str) -> bool {
        self.pending.lock().values().any(|e| {
            e.owner.sessionId == sessionId
                && e.owner.runId == runId
                && e.ended().is_none()
                && matches!(&e.slot, Slot::Question { card, .. } if !isTrue(card.get("permission")))
        })
    }

    /// 同伴经 `interruptGroupMember` 打断目标成员时关闭其非授权类提问卡（安全授权卡不受影响）。
    pub fn interruptNonPermissionQuestions(
        &self,
        sessionId: &str,
        runId: &str,
        by: &str,
    ) -> usize {
        let mut pending = self.pending.lock();
        let ids: Vec<String> = pending
            .iter()
            .filter(|(_, e)| {
                e.owner.sessionId == sessionId
                    && e.owner.runId == runId
                    && e.ended().is_none()
                    && matches!(&e.slot, Slot::Question { card, .. } if !isTrue(card.get("permission")))
            })
            .map(|(id, _)| id.clone())
            .collect();
        let count = ids.len();
        for id in ids {
            if let Some(entry) = pending.remove(&id) {
                let _ = settle(
                    entry,
                    Err(format!("提问已被 {by} 打断")),
                    SettleReason::Interrupted { by: by.to_owned() },
                );
            }
        }
        count
    }

    #[cfg_attr(not(feature = "news"), allow(dead_code))]
    pub fn pendingQuestionsSnapshot(&self) -> Vec<PendingQuestionSnapshot> {
        self.pending
            .lock()
            .values()
            .filter(|e| e.ended().is_none())
            .filter_map(|e| match &e.slot {
                Slot::Question { card, .. } => Some(PendingQuestionSnapshot {
                    callId: card
                        .get("callId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    directory: e.owner.directory.clone(),
                    sessionId: e.owner.sessionId.clone(),
                    runId: e.owner.runId.clone(),
                    isPermission: isTrue(card.get("permission")),
                    title: card
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    question: card
                        .get("question")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }),
                Slot::Page(..) => None,
            })
            .collect()
    }

    /// 受信手机发起的工作台调用只允许桌面主窗口凭随机编号领取一次。
    pub(crate) async fn claimWorkbench(
        &self,
        context: &crate::request::RequestContext,
        callId: &str,
    ) -> Result<Value, TurnError> {
        let denied = || TurnError::forbidden("工作台请求不存在、已过期或不属于此窗口");
        if !context.localDesktopPage
            || !context.localOwner
            || !matches!(context.source, Origin::Local)
        {
            return Err(denied());
        }
        let lease = context
            .lease
            .as_deref()
            .filter(|s| validUuid(s))
            .ok_or_else(denied)?;
        let directory = {
            let pending = self.pending.lock();
            let entry = pending.get(callId).ok_or_else(denied)?;
            if entry.ended().is_some()
                || !matches!(&entry.slot,Slot::Page(PageKind::Workbench,_,Some(claim))
                if claim.lease.is_none() && Instant::now()<claim.until)
            {
                return Err(denied());
            }
            entry.owner.directory.clone()
        };
        let actual = lease.to_owned();
        let access = tokio::task::spawn_blocking(move || {
            coda_core::lease::Leases::assertWrite(&directory, Some(&actual))
        })
        .await;
        // 文件系统检查期间不占交互锁。重入后再次验证时限、撤权、调用归属和领取状态。
        let mut pending = self.pending.lock();
        let entry = pending.get_mut(callId).ok_or_else(denied)?;
        if entry.ended().is_some() || entry.origin != Origin::Local {
            return Err(denied());
        }
        let Slot::Page(PageKind::Workbench, _, Some(claim)) = &mut entry.slot else {
            return Err(denied());
        };
        if claim.lease.is_some() || Instant::now() >= claim.until {
            return Err(denied());
        }
        if !matches!(access, Ok(Ok(()))) {
            let message = "无法取得工程占用，请确认主工作机上的项目仍可用且未由其他客户端占用";
            if let Some(entry) = pending.remove(callId) {
                let _ = settle(entry, Err(message.to_owned()), SettleReason::Answered);
            }
            return Err(TurnError::forbidden(message));
        }
        let command = claim.command.take().ok_or_else(denied)?;
        claim.lease = Some(lease.to_owned());
        claim.accepted.cancel();
        Ok(command)
    }

    /// 在已由认证适配器按发起页面绑定的通道内结算。旧工作台回调正文只有 callId，
    /// 目录以宿主为该页面登记的工程为准，不能从正文中借用其它页面的目录。
    pub fn finishBoundPage(
        &self,
        channels: &[(PathBuf, Arc<PageChannel>)],
        directory: Option<&Path>,
        kind: PageKind,
        callId: &str,
        context: &crate::request::RequestContext,
        response: &Value,
    ) -> Result<(), TurnError> {
        let origin = &context.source;
        let missing = || notFound("工作台调用不存在或已结束");
        let pending = self.pending.lock();
        let Some(entry) = pending.get(callId) else {
            return Ok(());
        };
        checkSource(&entry.origin, origin, missing(), "工作台调用")?;
        if let Slot::Page(_, _, Some(claim)) = &entry.slot
            && (!context.localDesktopPage || claim.lease.is_none() || context.lease != claim.lease)
        {
            return Err(missing());
        }
        let path = entry.owner.directory.clone();
        let Some((_, channel)) = channels.iter().find(|(workspace, channel)| {
            // Workbench 调用已由原生授权器绑定到实际操作的工程；其发起回合所在目录是 Bot 家目录。
            (kind == PageKind::Workbench || workspace == &path)
                && directory.is_none_or(|d| d == path)
                && channel.kind == kind
                && matches!(entry.slot,Slot::Page(k,id,_) if k==kind && id==channel.pageId)
        }) else {
            return Err(missing());
        };
        drop(pending);
        channel.finishPage(&path, callId, origin, response)
    }

    /// 结算手机查询。正文为 `{callId, deviceResult}` 或 `{callId, deviceError}`，不是这类回传时返回 false。
    /// 回传须与发起回合的来源一致，经接力时精确到同一台可信设备。
    pub(crate) fn finishDevice(
        &self,
        context: &crate::request::RequestContext,
        body: &Value,
    ) -> Result<bool, TurnError> {
        let result = match (body.get("deviceResult"), body.get("deviceError")) {
            (None, None) => return Ok(false),
            (Some(value), None) if value.is_object() => Ok(value.clone()),
            (None, Some(Value::String(message)))
                if !message.is_empty() && utf16(message) <= 500 =>
            {
                Err(message.clone())
            }
            _ => return Err(TurnError::bad("参数错误")),
        };
        let id = body["callId"]
            .as_str()
            .filter(|s| validUuid(s))
            .ok_or_else(|| TurnError::bad("参数错误"))?;
        let mut pending = self.pending.lock();
        let owned = pending.get(id).is_some_and(|entry| {
            matches!(entry.slot, Slot::Page(PageKind::Device, ..))
                && entry.origin == context.questionOrigin()
                && entry.ended().is_none()
        });
        if !owned {
            return Err(notFound("手机查询不存在或已结束"));
        }
        if let Some(entry) = pending.remove(id) {
            let _ = settle(entry, result, SettleReason::Answered);
        }
        Ok(true)
    }

    /// 回答提问或授权卡，对应 answerQuestion。返回结算后的回答；取消时为 None。
    pub fn answer(
        &self,
        directory: &Path,
        callId: &str,
        context: &crate::request::RequestContext,
        input: &AnswerInput,
    ) -> Result<Option<Value>, TurnError> {
        self.resolveBoundAnswer(
            directory,
            callId,
            &context.source,
            input,
            None,
            context.localOwner,
        )
    }

    #[cfg(feature = "harness")]
    pub(crate) fn answerHarness(
        &self,
        owner: &Owner,
        callId: &str,
        origin: &Origin,
        input: &AnswerInput,
    ) -> Result<Option<Value>, TurnError> {
        self.resolveBoundAnswer(&owner.directory, callId, origin, input, Some(owner), false)
    }

    fn resolveBoundAnswer(
        &self,
        directory: &Path,
        callId: &str,
        origin: &Origin,
        input: &AnswerInput,
        takeover: Option<&Owner>,
        localOwner: bool,
    ) -> Result<Option<Value>, TurnError> {
        let missing = || notFound("提问不存在或已结束");
        let mut pending = self.pending.lock();
        let result = {
            let entry = pending.get(callId).ok_or_else(missing)?;
            let Slot::Question {
                card,
                desktopOnly,
                harnessEpoch,
                ..
            } = &entry.slot
            else {
                return Err(missing());
            };
            if entry.owner.directory != directory || entry.ended().is_some() {
                return Err(missing());
            }
            // 接管会话的可信设备与电脑本机同权，可处理长期授权与仅限本机的卡（HD-D11）。
            if let Some(owner) = takeover {
                if &entry.owner != owner
                    || !matches!(origin, Origin::Relay(_))
                    || !(matches!(entry.origin, Origin::Local)
                        || harnessEpoch.is_some() && entry.origin == *origin)
                {
                    return Err(missing());
                }
            } else if matches!(&entry.origin,Origin::Relay(scope) if scope.starts_with("botDevice:")) {
                if *desktopOnly {
                    if !localOwner || !matches!(origin,Origin::Local){return Err(missing())}
                } else {
                    checkSource(&entry.origin,origin,missing(),"提问")?;
                }
            } else if harnessEpoch.is_some() {
                if !localOwner || !matches!(origin, Origin::Local) {
                    return Err(missing());
                }
            } else {
                checkSource(&entry.origin, origin, missing(), "提问")?;
            }
            if input.cancelled {
                None
            } else if input.skipped {
                Some(json!({"answer": skippedAnswer, "skipped": true}))
            } else {
                Some(resolveAnswer(card, input)?)
            }
        };
        if pending.get(callId).and_then(Entry::ended).is_some() {
            return Err(missing());
        }
        let entry = pending.remove(callId).ok_or_else(missing)?;
        let Some(result) = result else {
            if let Slot::Question {
                cancelRun,
                cancelRunOnCardCancel,
                ..
            } = &entry.slot
                && *cancelRunOnCardCancel
            {
                cancelRun.cancel();
            }
            let _ = settle(
                entry,
                Err(questionCancelled.into()),
                SettleReason::Cancelled,
            );
            return Ok(None);
        };
        let settleReason = if input.skipped {
            SettleReason::Skipped
        } else {
            SettleReason::Answered
        };
        settle(entry, Ok(result.clone()), settleReason).map_err(|_| {
            TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "服务暂时不可用，请稍后再试",
            )
        })?;
        Ok(Some(result))
    }

    async fn exchange(
        &self,
        id: String,
        entry: Entry,
        mut receiver: oneshot::Receiver<Result<Value, PageFailure>>,
        sink: &dyn CardSink,
        event: Value,
    ) -> Result<Value, PageFailure> {
        let life = entry.life.clone();
        let (dropped, run) = match &entry.slot {
            Slot::Question { cancelRun, .. } => (questionCancelled, Some(cancelRun.clone())),
            Slot::Page(..) => ("工作台调用已取消", None),
        };
        let guard = PendingGuard {
            hub: self,
            id,
            dropped,
        };
        {
            let mut pending = self.pending.lock();
            if let Some(reason) = entry.ended() {
                return Err(reason.into());
            }
            pending.insert(guard.id.clone(), entry);
            if let Err(error) = sink.send(event) {
                pending.remove(&guard.id);
                return Err(PageFailure::Rejected(if error.is_empty() {
                    "发送交互请求失败".into()
                } else {
                    error
                }));
            }
        }
        let deadline = async {
            match life.deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        let runCancelled = async {
            match run {
                Some(token) => token.cancelled().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            result = &mut receiver => return result.unwrap_or_else(|_| Err(PageFailure::Interrupted(dropped.into()))),
            _ = life.cancel.cancelled() => {},
            _ = life.released.cancelled() => {},
            _ = runCancelled => {},
            _ = deadline => {},
        }
        drop(guard);
        receiver
            .await
            .unwrap_or_else(|_| Err(PageFailure::Interrupted(dropped.into())))
    }
}

/// 一次回合的提问通道。Coda 的提问在断页后仍等待，停止或回合结束才释放；Work 断页即停止。
pub struct QuestionChannel {
    harnessEpoch: Option<Uuid>,
    hub: Arc<Interactions>,
    owner: Owner,
    origin: Origin,
    sink: Arc<dyn CardSink>,
    /// 对应 TurnSignals.questionsReleased。
    released: CancellationToken,
    /// 主人在卡上点「取消」时停止整轮（旧 onCancel）。
    cancelRun: CancellationToken,
    /// 点卡片「取消」是否联动取消整轮（单聊默认 true；群聊单成员提问设 false 只结束本次提问）。
    cancelRunOnCardCancel: bool,
    /// 非授权提问卡超时时长（单聊 None；群聊 180s）。授权卡不受此超时影响。
    timeout: Option<Duration>,
    /// V2 后台任务预留标识，随 questionSettled 透传。
    taskId: Option<String>,
    channelId: Uuid,
}

/// 提问通道，由 `QuestionChannel` 实现。转达和例行任务没有提问通道。
#[async_trait]
pub trait Asker: Send + Sync {
    /// 只接受该通道核对过设备、目录与卡片编号的回答。其他提问器缺省不登记原话。
    fn ownsAnswer(&self, _answer: &CommittedAnswer) -> bool {
        false
    }

    /// 返回旧 QuestionAnswer（`{answer, values?, skipped?}`）；取消、页面结束等返回错误文字。
    async fn ask(
        &self,
        toolCallId: &str,
        request: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String>;
}

/// 宿主内置 askUser 收到的单次提交凭据，仅供同一回合、同一次调用消费。
pub struct CommittedAnswer {
    channelId: Uuid,
    owner: Owner,
    toolCallId: String,
    question: Value,
    answer: Value,
}

impl CommittedAnswer {
    pub fn owner(&self) -> &Owner {
        &self.owner
    }
    pub fn toolCallId(&self) -> &str {
        &self.toolCallId
    }
    pub fn question(&self) -> &Value {
        &self.question
    }
    pub fn answer(&self) -> &Value {
        &self.answer
    }
}

impl QuestionChannel {
    pub fn new(
        hub: Arc<Interactions>,
        owner: Owner,
        origin: Origin,
        sink: Arc<dyn CardSink>,
        released: CancellationToken,
        cancelRun: CancellationToken,
    ) -> Self {
        Self {
            hub,
            owner,
            origin,
            sink,
            released,
            cancelRun,
            cancelRunOnCardCancel: true,
            timeout: None,
            taskId: None,
            channelId: Uuid::new_v4(),
            harnessEpoch: None,
        }
    }

    pub(crate) fn withHarnessEpoch(mut self, epoch: Option<Uuid>) -> Self {
        self.harnessEpoch = epoch;
        self
    }

    /// 配置非授权提问卡（如 `askUser`）的通道超时；授权卡始终不应用此超时。
    pub fn withTimeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    /// 配置点卡片「取消」时是否同时取消整轮回合（群聊设为 `false`，仅影响该成员本次提问）。
    pub fn withCancelRunOnCardCancel(mut self, cancelRunOnCardCancel: bool) -> Self {
        self.cancelRunOnCardCancel = cancelRunOnCardCancel;
        self
    }

    /// 绑定可选任务标识（V2 后台任务预留，随 `questionSettled` 下发）。
    pub fn withTaskId(mut self, taskId: Option<String>) -> Self {
        self.taskId = taskId;
        self
    }

    /// 仅宿主验证内置 askUser 的执行器身份后调用。插件和通用提问接口只取得回答正文。
    pub async fn askOwner(
        &self,
        toolCallId: &str,
        request: Value,
        cancel: &CancellationToken,
    ) -> Result<(Value, Option<CommittedAnswer>), String> {
        let eligible = !matches!(self.origin, Origin::Paired(_))
            && !request
                .as_object()
                .is_some_and(|o| o.contains_key("permission") || o.contains_key("modelChoice"));
        let answer = self.ask(toolCallId, request.clone(), cancel).await?;
        let committed = (eligible && !isTrue(answer.get("skipped"))).then(|| CommittedAnswer {
            channelId: self.channelId,
            owner: self.owner.clone(),
            toolCallId: toolCallId.into(),
            question: request,
            answer: answer.clone(),
        });
        Ok((answer, committed))
    }

    /// 回合结束时结算本通道仍在等待的卡片；授权卡随之发 answered 帧。
    pub fn close(&self) {
        let mut pending = self.hub.pending.lock();
        self.released.cancel();
        let ids: Vec<_> = pending
            .iter()
            .filter(|(_, e)| matches!(e.slot, Slot::Question { channelId, .. } if channelId == self.channelId))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Some(entry) = pending.remove(&id) {
                let _ = settle(entry, Err(questionGone.into()), SettleReason::Closed);
            }
        }
    }
}

#[async_trait]
impl Asker for QuestionChannel {
    fn ownsAnswer(&self, answer: &CommittedAnswer) -> bool {
        self.channelId == answer.channelId
    }

    async fn ask(
        &self,
        toolCallId: &str,
        request: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        if self.released.is_cancelled() {
            return Err(questionGone.into());
        }
        if cancel.is_cancelled() {
            return Err(questionCancelled.into());
        }
        if !request.is_object() {
            return Err("无效的提问".into());
        }
        let callId = Uuid::new_v4().to_string();
        let mut card = cardEvent(&request, toolCallId, &callId);
        let signed=matches!(&self.origin,Origin::Relay(scope) if scope.starts_with("botDevice:"));
        if signed {card["signedBot"]=json!(true);}
        if signed && isTrue(request.get("permission")){
            card["desktopOnly"] = json!(!isTrue(request.get("relayOnce")));
            if let Some(options)=card["options"].as_array_mut(){
                options.retain(|item|matches!(item.as_str(),Some("允许"|"允许一次"|"拒绝")) || !isTrue(request.get("relayOnce")));
            }
        }
        let (reply, receiver) = oneshot::channel();
        let isPermission = isTrue(request.get("permission"));
        let deadline = if isPermission {
            None
        } else {
            self.timeout.map(|dur| Instant::now() + dur)
        };
        let entry = Entry {
            owner: self.owner.clone(),
            origin: self.origin.clone(),
            slot: Slot::Question {
                harnessEpoch: self.harnessEpoch,
                desktopOnly: isPermission && !isTrue(request.get("relayOnce")),
                card: card.clone(),
                channelId: self.channelId,
                cancelRun: self.cancelRun.clone(),
                cancelRunOnCardCancel: self.cancelRunOnCardCancel,
                taskId: self.taskId.clone(),
                sink: self.sink.clone(),
            },
            reply,
            life: Life {
                cancel: cancel.clone(),
                released: self.released.clone(),
                deadline,
            },
        };
        self.hub
            .exchange(callId, entry, receiver, self.sink.as_ref(), card)
            .await
            .map_err(String::from)
    }
}

// 工作台请求本身留在原交互登记表。窗口事件只负责通知领取或取消，不接受跨窗口传入的工具参数。
struct WorkbenchClaim {
    command: Option<Value>,
    until: Instant,
    lease: Option<String>,
    accepted: CancellationToken,
}

struct WorkbenchNotice<'a> {
    router: &'a OperationRouter,
    id: &'a str,
    settled: bool,
}

impl CardSink for WorkbenchNotice<'_> {
    fn send(&self, _: Value) -> Result<(), String> {
        self.router
            .enter()
            .map_err(|e| e.message)?
            .target
            .notifyWorkbench(self.id, false)
    }
}
impl Drop for WorkbenchNotice<'_> {
    fn drop(&mut self) {
        if !self.settled
            && let Ok(active) = self.router.enter()
        {
            let _ = active.target.notifyWorkbench(self.id, true);
        }
    }
}

/// 一次回合的页面执行通道（Work 画布或 Coda 工作台），随发起页面释放。
pub struct PageChannel {
    hub: Arc<Interactions>,
    owner: Owner,
    origin: Origin,
    kind: PageKind,
    pageId: Uuid,
    primary: Option<OperationRouter>,
    sink: Arc<dyn CardSink>,
    /// 对应 TurnSignals.pageReleased。
    released: CancellationToken,
    /// 页面顺序执行工作台变更；轮到当前调用再发送和计时，排队不消耗超时。
    queue: tokio::sync::Mutex<()>,
}

impl PageChannel {
    pub fn new(
        hub: Arc<Interactions>,
        owner: Owner,
        origin: Origin,
        kind: PageKind,
        sink: Arc<dyn CardSink>,
        released: CancellationToken,
    ) -> Self {
        Self {
            hub,
            owner,
            origin,
            kind,
            pageId: Uuid::new_v4(),
            primary: None,
            sink,
            released,
            queue: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn usePrimary(
        &mut self,
        router: Option<OperationRouter>,
        revoked: CancellationToken,
    ) {
        self.origin = Origin::Local;
        self.released = revoked.child_token();
        self.primary = router;
        if self.primary.is_none() {
            self.released.cancel();
        }
    }
    pub(crate) fn primaryWorkbench(&self) -> bool {
        self.primary.is_some()
    }

    /// fields 为事件正文：画布 `{name,args}`，工作台 `{directory,name,args}`；参数由调用方按操作 schema 校验后传入。
    pub async fn call(
        &self,
        fields: Map<String, Value>,
        timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<Value, PageFailure> {
        let _turn = tokio::select! {
            guard = self.queue.lock() => guard,
            _ = cancel.cancelled() => return Err(self.kind.cancelled().into()),
            _ = self.released.cancelled() => return Err(self.kind.ended().into()),
        };
        if self.released.is_cancelled() {
            return Err(self.kind.ended().into());
        }
        if cancel.is_cancelled() {
            return Err(self.kind.cancelled().into());
        }
        let directory = match self.kind {
            PageKind::Canvas | PageKind::Device => self.owner.directory.clone(),
            PageKind::Workbench => fields
                .get("directory")
                .and_then(Value::as_str)
                .map(Path::new)
                .filter(|path| path.is_absolute())
                .ok_or("工作台调用缺少有效的工程目录")?
                .to_owned(),
        };
        let deadline = timeout
            .map(|duration| {
                Instant::now()
                    .checked_add(duration)
                    .ok_or("无效的工作台超时")
            })
            .transpose()?;
        let callId = Uuid::new_v4().to_string();
        let (reply, receiver) = oneshot::channel();
        let mut event = fields;
        event.insert("type".into(), json!(self.kind.event()));
        event.insert("callId".into(), json!(callId));
        let mut value = Value::Object(event);
        let accepted = CancellationToken::new();
        let until = Instant::now() + Duration::from_secs(8);
        let claim = self.primary.as_ref().map(|_| {
            Box::new(WorkbenchClaim {
                command: Some(value.take()),
                until,
                lease: None,
                accepted: accepted.clone(),
            })
        });
        let entry = Entry {
            owner: Owner {
                directory,
                ..self.owner.clone()
            },
            origin: self.origin.clone(),
            slot: Slot::Page(self.kind, self.pageId, claim),
            reply,
            life: Life {
                cancel: cancel.clone(),
                released: self.released.clone(),
                deadline,
            },
        };
        let Some(router) = self.primary.as_ref() else {
            return self
                .hub
                .exchange(callId, entry, receiver, self.sink.as_ref(), value)
                .await;
        };
        let mut notice = WorkbenchNotice {
            router,
            id: &callId,
            settled: false,
        };
        let result = {
            let operation =
                self.hub
                    .exchange(callId.clone(), entry, receiver, &notice, Value::Null);
            tokio::pin!(operation);
            tokio::select! {biased;
                result=&mut operation=>result,
                _=accepted.cancelled()=>operation.await,
                _=tokio::time::sleep_until(until)=>Err(PageFailure::Interrupted("主工作机没有响应，请打开电脑上的 Coda 主窗口".into())),
            }
        };
        notice.settled = !matches!(result, Err(PageFailure::Interrupted(_)));
        result
    }

    /// 由宿主按已认证的发起页面选择通道，绝不按请求中的 callId 查找页面实例。
    pub fn finishPage(
        &self,
        directory: &Path,
        callId: &str,
        origin: &Origin,
        response: &Value,
    ) -> Result<(), TurnError> {
        let missing = || notFound("工作台调用不存在或已结束");
        let mut pending = self.hub.pending.lock();
        let Some(entry) = pending.get(callId) else {
            return Ok(());
        };
        if entry.owner.directory != directory || !matches!(entry.slot, Slot::Page(..)) {
            return Err(missing());
        }
        checkSource(&entry.origin, origin, missing(), "工作台调用")?;
        if !matches!(entry.slot, Slot::Page(kind,id,_) if kind == self.kind && id == self.pageId)
            || entry.ended().is_some()
        {
            return Err(missing());
        }
        let result = match response.get("error") {
            Some(Value::String(e)) => Err(if e.is_empty() {
                "工作台调用失败".into()
            } else {
                e.clone()
            }),
            _ => Ok(response.get("result").cloned().unwrap_or(Value::Null)),
        };
        if let Some(entry) = pending.remove(callId) {
            let reason =
                if self.primaryWorkbench() && result.is_err() && response["interrupted"] == true {
                    SettleReason::Closed
                } else {
                    SettleReason::Answered
                };
            let _ = settle(entry, result, reason);
        }
        Ok(())
    }
}

/// 画布回调抽象：Work 回合走页面通道 `PageChannel`，对外 MCP 走页面控制 `PageControl`。
#[async_trait]
pub trait CanvasCaller: Send + Sync {
    async fn call(
        &self,
        name: &str,
        args: Value,
        timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<Value, PageFailure>;
}

#[async_trait]
impl CanvasCaller for PageChannel {
    async fn call(
        &self,
        name: &str,
        args: Value,
        timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<Value, PageFailure> {
        let mut fields = Map::new();
        fields.insert("name".into(), json!(name));
        fields.insert("args".into(), args);
        PageChannel::call(self, fields, timeout, cancel).await
    }
}

/// 核实请求有权操作最近工程并返回规范目录。
pub type AuthorizeDirectory = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// 本次已授权回合开放的进程内页面交互通道：提问卡、Work 画布与 Coda 工作台。没有对应通道的一律拒绝。
#[derive(Default)]
pub struct PageInteractions {
    pub singleQuestion: Option<Arc<dyn Asker>>,
    pub question: Option<Arc<QuestionChannel>>,
    pub canvas: Option<Arc<PageChannel>>,
    /// 对外 MCP 等无页面流通道的画布调用方（例如经 `PageControl` 执行）。
    pub canvasCaller: Option<Arc<dyn CanvasCaller>>,
    pub workbench: Option<(Arc<PageChannel>, AuthorizeDirectory)>,
    pub device: Option<Arc<PageChannel>>,
}

impl PageInteractions {
    pub(crate) fn hasCanvas(&self) -> bool {
        self.canvas.is_some() || self.canvasCaller.is_some()
    }
}
