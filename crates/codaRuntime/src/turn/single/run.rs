use super::{SingleError, SingleResult, calls::Calls};
use crate::events::EventWriter;
use serde_json::{Value, json};
use std::{collections::HashSet, future::Future, sync::Arc};
use tokio::sync::{Mutex, watch};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Flow {
    writer: Option<EventWriter>,
    actions: usize,
    status: &'static str,
    toolResults: Vec<Value>,
    stoppedTools: Vec<Value>,
}

pub(super) struct Running {
    pub(super) id: Uuid,
    pub(super) cancel: CancellationToken,
    pub(super) finished: CancellationToken,
    pub(super) calls: Calls,
    pub(super) clients: Arc<HashSet<String>>,
    paused: watch::Sender<bool>,
    flow: Mutex<Flow>,
}

#[derive(Clone)]
pub struct SingleRun(pub(super) Arc<Running>);

// 动作 future 被工具分支取消或 panic 时也释放计数；正常路径等待状态帧写出。
pub struct SingleAction(Option<SingleRun>);

impl Drop for SingleAction {
    fn drop(&mut self) {
        if let Some(run) = self.0.take() {
            tokio::spawn(async move { run.endAction(None).await });
        }
    }
}

impl SingleRun {
    pub(super) fn new(
        id: Uuid,
        writer: EventWriter,
        clients: Arc<HashSet<String>>,
        cancel: CancellationToken,
    ) -> Self {
        Self(Arc::new(Running {
            id,
            cancel,
            clients,
            finished: CancellationToken::new(),
            calls: Calls::default(),
            paused: watch::channel(false).0,
            flow: Mutex::new(Flow {
                writer: Some(writer),
                actions: 0,
                status: "running",
                toolResults: Vec::new(),
                stoppedTools: Vec::new(),
            }),
        }))
    }

    /// 宿主把它接到内核、模型请求和子动作；run 返回前须等副作用与历史写入收束。
    pub fn cancellation(&self) -> CancellationToken {
        self.0.cancel.clone()
    }

    async fn write(&self, flow: &Flow, event: &Value) -> SingleResult<()> {
        let writer = flow.writer.as_ref().ok_or_else(SingleError::stopped)?;
        tokio::select! {
            biased;
            _ = self.0.cancel.cancelled() => Err(SingleError::stopped()),
            _ = writer.send(event) => Ok(()),
        }
    }

    pub(super) async fn frame(&self, event: &Value) -> SingleResult<()> {
        let flow = self.0.flow.lock().await;
        self.write(&flow, event).await
    }

    // 取消打断有背压的常规写入。继续接收映射器的收尾事件，每个已执行工具只保留
    // 结束状态与完整结果，交给网络写端按原序排空；宿主不需要等页面读取。
    async fn writeMapped(&self, flow: &mut Flow, event: &Value) -> SingleResult<()> {
        if let Err(error) = self.write(flow, event).await {
            if flow.writer.is_none() {
                return Err(error);
            }
            let terminalTool = event["type"] == "tool"
                && matches!(
                    event["tool"]["status"].as_str(),
                    Some("interrupted" | "success" | "error")
                );
            if terminalTool || event["type"] == "toolResult" {
                flow.stoppedTools.push(event.clone());
            }
        }
        Ok(())
    }

    /// 已映射的内核业务帧；工具返回（包括图片）沿用同一份结果形成 complete.toolResults。
    /// status、终态和页面回调都由本模块产生。
    pub async fn emit(&self, event: &Value) -> SingleResult<()> {
        let mut flow = self.0.flow.lock().await;
        match event["type"].as_str() {
            None | Some("error" | "complete" | "done" | "status" | "question" | "clientTool") => {
                return Err(SingleError::bad("此事件由临时对话管理"));
            }
            Some("toolResult") => {
                let id = event["id"]
                    .as_str()
                    .ok_or_else(|| SingleError::bad("无效的工具结果"))?;
                let name = event["name"]
                    .as_str()
                    .ok_or_else(|| SingleError::bad("无效的工具结果"))?;
                if !event["result"]["content"].is_array() {
                    return Err(SingleError::bad("无效的工具结果"));
                }
                if flow.toolResults.iter().any(|item| item["id"] == id) {
                    return Ok(());
                }
                self.writeMapped(&mut flow, event).await?;
                flow.toolResults
                    .push(json!({"id":id, "name":name, "result":event["result"]}));
            }
            _ => self.writeMapped(&mut flow, event).await?,
        }
        Ok(())
    }

    async fn status(&self, flow: &mut Flow, status: &'static str) -> SingleResult<()> {
        if flow.status != status {
            flow.status = status;
            self.write(flow, &json!({"type":"status", "status":status}))
                .await?;
        }
        Ok(())
    }

    pub(super) async fn pause(&self, pause: bool) -> SingleResult<&'static str> {
        let mut flow = self.0.flow.lock().await;
        if self.0.cancel.is_cancelled() {
            return Err(SingleError::conflict("此回复已结束"));
        }
        self.0.paused.send_replace(pause);
        let status = match (pause, flow.actions) {
            (false, _) => "running",
            (true, 0) => "paused",
            (true, _) => "pausing",
        };
        self.status(&mut flow, status).await?;
        Ok(status)
    }

    /// 每次模型请求、每个工具执行各进一次门。先暂停再入场时，动作 future 尚未经 poll。
    pub async fn action<T, F>(&self, work: F) -> SingleResult<T>
    where
        F: Future<Output = SingleResult<T>> + Send,
        T: Send,
    {
        let mut guard = self.enterAction().await?;
        let result = tokio::select! {
            biased;
            _ = self.0.cancel.cancelled() => Err(SingleError::stopped()),
            result = work => result,
        };
        self.endAction(Some(&mut guard)).await;
        result
    }

    pub async fn enterAction(&self) -> SingleResult<SingleAction> {
        let mut paused = self.0.paused.subscribe();
        loop {
            {
                let mut flow = self.0.flow.lock().await;
                if self.0.cancel.is_cancelled() {
                    return Err(SingleError::stopped());
                }
                if !*paused.borrow_and_update() {
                    flow.actions += 1;
                    break;
                }
            }
            tokio::select! {
                _ = self.0.cancel.cancelled() => return Err(SingleError::stopped()),
                change = paused.changed() => change.map_err(|_| SingleError::stopped())?,
            }
        }
        Ok(SingleAction(Some(self.clone())))
    }

    async fn endAction(&self, guard: Option<&mut SingleAction>) {
        let mut flow = self.0.flow.lock().await;
        // 领取计数后立刻解除 Drop，避免状态帧背压期间 future 被丢弃而释放两次。
        if let Some(guard) = guard {
            guard.0 = None;
        }
        flow.actions -= 1;
        if flow.actions == 0 && *self.0.paused.borrow() && !self.0.cancel.is_cancelled() {
            let _ = self.status(&mut flow, "paused").await;
        }
    }

    /// 取走唯一写端，宿主遗留的 run 句柄不会阻止 HTTP EOF。
    pub(super) async fn finish(
        &self,
        result: SingleResult<String>,
    ) -> (Option<EventWriter>, Vec<Value>) {
        let stopped = self.0.cancel.is_cancelled();
        self.0.cancel.cancel();
        let revoked = self.0.calls.close();
        let mut flow = self.0.flow.lock().await;
        let terminal = match result {
            _ if stopped => json!({"type":"error", "message":"本次回复已停止"}),
            Ok(text) => {
                json!({"type":"complete", "text":text, "toolResults":std::mem::take(&mut flow.toolResults)})
            }
            Err(error) => {
                let mut frame = json!({"type":"error", "message":error.message});
                if let Some(code) = error
                    .data
                    .get("code")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    frame["code"] = json!(code);
                }
                if error.data.get("noCharge").and_then(Value::as_bool) == Some(true) {
                    frame["noCharge"] = json!(true);
                }
                frame
            }
        };
        let mut frames = std::mem::take(&mut flow.stoppedTools);
        frames.push(terminal);
        frames.extend(revoked);
        frames.push(json!({"type":"status", "status":"idle"}));
        frames.push(json!({"type":"done"}));
        (flow.writer.take(), frames)
    }
}
