use super::{SingleError, SingleResource, SingleResult, SingleRun, lock};
use serde_json::{Value, json};
use std::{collections::HashMap, future::Future, sync::Mutex};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

enum Pending {
    Question {
        card: Value,
        reply: oneshot::Sender<Value>,
    },
    Client(mpsc::Sender<ToolReply>),
}

enum ToolReply {
    Partial(Value),
    Final(SingleResult<Value>),
}

#[derive(Default)]
pub(super) struct Calls {
    pending: Mutex<HashMap<Uuid, Pending>>,
    revoked: Mutex<Vec<Value>>,
}

fn revokedCard(mut card: Value, id: Uuid) -> Value {
    card["callId"] = json!(id.to_string());
    card["answered"] = json!(true);
    card["permissionAnswer"] = Value::Null;
    card
}

struct Ticket<'a> {
    calls: &'a Calls,
    id: Uuid,
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        let mut pending = lock(&self.calls.pending);
        if let Some(Pending::Question { card, .. }) = pending.remove(&self.id)
            && card["permission"] == true
        {
            lock(&self.calls.revoked).push(revokedCard(card, self.id));
        }
    }
}

impl Calls {
    fn register(&self, call: Pending) -> Ticket<'_> {
        let id = Uuid::new_v4();
        lock(&self.pending).insert(id, call);
        Ticket { calls: self, id }
    }

    pub(super) fn close(&self) -> Vec<Value> {
        let mut pending = lock(&self.pending);
        let mut revoked = lock(&self.revoked);
        for (id, call) in pending.drain() {
            if let Pending::Question { card, .. } = call
                && card["permission"] == true
            {
                revoked.push(revokedCard(card, id));
            }
        }
        std::mem::take(&mut *revoked)
    }
}

fn missingQuestion() -> SingleError {
    SingleError::missing("提问不属于此对话或已结束")
}
fn missingTool() -> SingleError {
    SingleError::missing("工具调用不存在或已结束")
}

impl SingleRun {
    /// 在宿主当前工具动作内等待提问。callId 只属于本次等待，丢弃这个 future 也会撤销它。
    pub async fn question(&self, toolCallId: &str, request: Value) -> SingleResult<Value> {
        if !request.is_object() {
            return Err(SingleError::bad("无效的提问"));
        }
        let (reply, result) = oneshot::channel();
        let mut card = request;
        card["type"] = json!("question");
        card["toolCallId"] = json!(toolCallId);
        let ticket = self.0.calls.register(Pending::Question {
            card: card.clone(),
            reply,
        });
        card["callId"] = json!(ticket.id.to_string());
        self.frame(&card).await?;
        tokio::select! {
            biased;
            _ = self.0.cancel.cancelled() => Err(SingleError::stopped()),
            result = result => result.map_err(|_| missingQuestion()),
        }
    }

    pub(super) async fn answer(
        &self,
        resource: &dyn SingleResource,
        id: Uuid,
        input: Value,
    ) -> SingleResult<Value> {
        let card = match lock(&self.0.calls.pending).get(&id) {
            Some(Pending::Question { card, .. }) if !self.0.cancel.is_cancelled() => card.clone(),
            _ => return Err(missingQuestion()),
        };
        let cancelled = input["cancelled"] == true;
        let skipped = input["skipped"] == true;
        let result = if cancelled {
            Value::Null
        } else if skipped {
            json!({"answer": "用户跳过了本次提问", "skipped": true})
        } else {
            // 卡片字段、授权/模型选项由宿主按发问时的原始声明校验；400 后仍可重新填写。
            resource.resolveAnswer(&card, &input)?
        };
        let reply = {
            let mut calls = lock(&self.0.calls.pending);
            if self.0.cancel.is_cancelled() {
                return Err(missingQuestion());
            }
            let Some(Pending::Question { reply, .. }) = calls.remove(&id) else {
                return Err(missingQuestion());
            };
            if cancelled {
                if card["permission"] == true {
                    lock(&self.0.calls.revoked).push(revokedCard(card, id));
                }
                // 领取卡与取消属于同一个临界区，撤销帧由收尾发送。
                self.0.cancel.cancel();
                return Ok(Value::Null);
            }
            reply
        };
        // 即使答复 POST 自身断开，仍完成已领取的回调。
        let run = self.clone();
        let answer = result.clone();
        tokio::spawn(async move {
            if card["permission"] == true {
                let mut settled = card;
                settled["callId"] = json!(id.to_string());
                settled["answered"] = json!(true);
                settled["permissionAnswer"] = if skipped {
                    Value::Null
                } else {
                    answer["answer"].clone()
                };
                let _ = run.frame(&settled).await;
            }
            reply.send(answer).map_err(|_| missingQuestion())
        })
        .await
        .map_err(|_| SingleError::internal())??;
        Ok(result)
    }

    /// 在宿主已审查的工具动作内执行页面工具，按序交付 partial，最后返回原始图文结果。
    pub async fn clientTool<F, Fut>(
        &self,
        toolCallId: &str,
        name: &str,
        args: Value,
        mut onPartial: F,
    ) -> SingleResult<Value>
    where
        F: FnMut(Value) -> Fut + Send,
        Fut: Future<Output = SingleResult<()>> + Send,
    {
        if !self.0.clients.contains(name) || !args.is_object() {
            return Err(SingleError::bad("未声明的客户端工具或无效的参数"));
        }
        let (sender, mut replies) = mpsc::channel(1);
        let ticket = self.0.calls.register(Pending::Client(sender));
        self.frame(&json!({"type":"clientTool", "callId":ticket.id.to_string(), "toolCallId":toolCallId, "name":name, "args":args})).await?;
        loop {
            tokio::select! {
                biased;
                _ = self.0.cancel.cancelled() => return Err(SingleError::stopped()),
                reply = replies.recv() => match reply {
                    Some(ToolReply::Partial(value)) => tokio::select! {
                        _ = self.0.cancel.cancelled() => return Err(SingleError::stopped()),
                        update = onPartial(value) => update?,
                    },
                    Some(ToolReply::Final(result)) => return result,
                    None => return Err(missingTool()),
                },
            }
        }
    }

    pub(super) async fn toolResult(&self, id: Uuid, input: Value) -> SingleResult<()> {
        let sender = match lock(&self.0.calls.pending).get(&id) {
            Some(Pending::Client(sender)) => sender.clone(),
            _ => return Err(missingTool()),
        };
        let permit = tokio::select! {
            biased;
            _ = self.0.cancel.cancelled() => return Err(missingTool()),
            permit = sender.reserve() => permit.map_err(|_| missingTool())?,
        };
        let mut calls = lock(&self.0.calls.pending);
        if !calls.contains_key(&id) || self.0.cancel.is_cancelled() {
            return Err(missingTool());
        }
        if input["partial"] == true {
            permit.send(ToolReply::Partial(input["result"].clone()));
        } else {
            calls.remove(&id);
            let result = match input["error"].as_str() {
                Some(message) => Err(SingleError::bad(message)),
                None => Ok(input["result"].clone()),
            };
            permit.send(ToolReply::Final(result));
        }
        Ok(())
    }
}
