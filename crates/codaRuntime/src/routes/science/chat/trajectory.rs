//! 一次模型请求对应一组块。流式事件按块更新，磁盘只额外保存顺序、计时和字节长度。
use super::*;
use parking_lot::Mutex;

#[derive(Default)]
pub(super) struct Answer {
    pub(super) thinking: String,
    pub(super) text: String,
    pub(super) tools: Vec<Value>,
    pub(super) layout: Vec<Value>,
}

pub(super) struct ModelStep {
    tx: mpsc::UnboundedSender<Bytes>,
    thinkingId: String,
    textId: String,
    thinking: String,
    text: String,
    startedAt: Option<u64>,
    endedAt: Option<u64>,
}

impl ModelStep {
    pub(super) fn begin(
        index: usize,
        tx: &mpsc::UnboundedSender<Bytes>,
    ) -> (Arc<Mutex<Self>>, ChatStreamCallback) {
        let step = Arc::new(Mutex::new(Self {
            tx: tx.clone(),
            thinkingId: format!("t:{index}:thinking"),
            textId: format!("t:{index}:text"),
            thinking: String::new(),
            text: String::new(),
            startedAt: None,
            endedAt: None,
        }));
        let captured = step.clone();
        (step, Arc::new(move |delta| captured.lock().push(delta)))
    }

    fn push(&mut self, delta: ChatStreamDelta) {
        let event = match delta {
            ChatStreamDelta::Thinking(chunk) => {
                let start = *self.startedAt.get_or_insert_with(crate::events::nowEpochMs);
                self.thinking.push_str(&chunk);
                json!({
                    "type": "thinking", "blockId": self.thinkingId,
                    "delta": chunk, "startedAt": start,
                })
            }
            ChatStreamDelta::Text(chunk) => {
                if self.startedAt.is_some() && self.endedAt.is_none() {
                    self.endedAt = Some(crate::events::nowEpochMs());
                }
                self.text.push_str(&chunk);
                json!({"type": "text", "blockId": self.textId, "delta": chunk})
            }
        };
        sendNdjsonEvent(&self.tx, &event);
    }

    fn fallback(&mut self, reply: &ModelReply) {
        if !self.thinking.trim().is_empty() && !self.text.trim().is_empty() {
            return;
        }
        let (text, thinking) = extractReplyTextAndThinking(reply);
        if let Some(chunk) = thinking
            && self.thinking.trim().is_empty()
        {
            self.thinking.clear();
            self.push(ChatStreamDelta::Thinking(chunk));
        }
        if !text.is_empty() && self.text.trim().is_empty() {
            self.text.clear();
            self.push(ChatStreamDelta::Text(text));
        }
    }

    /// 出错或取消时保留已收到的部分，不把中途停止的块标成完成。
    pub(super) fn finish(&mut self, answer: &mut Answer, reply: Option<&ModelReply>) {
        if let Some(reply) = reply {
            self.fallback(reply);
        }
        if !self.thinking.trim().is_empty() {
            let end = self.endedAt.unwrap_or_else(crate::events::nowEpochMs);
            let start = self.startedAt.unwrap_or(end);
            let duration = end.saturating_sub(start);
            if reply.is_some() {
                sendNdjsonEvent(
                    &self.tx,
                    &json!({
                        "type": "thinking", "blockId": self.thinkingId, "content": self.thinking,
                        "startedAt": start, "durationMs": duration, "done": true,
                    }),
                );
            }
            answer.layout.push(json!({
                "id": self.thinkingId, "type": "thinking", "byteLength": self.thinking.len(),
                "startedAt": start, "durationMs": duration, "collapsed": true,
            }));
            appendBlock(&mut answer.thinking, &self.thinking);
        }
        if !self.text.trim().is_empty() {
            if reply.is_some() {
                sendNdjsonEvent(
                    &self.tx,
                    &json!({
                        "type": "text", "blockId": self.textId, "content": self.text, "done": true,
                    }),
                );
            }
            answer.layout.push(json!({
                "id": self.textId, "type": "text", "byteLength": self.text.len(),
            }));
            appendBlock(&mut answer.text, &self.text);
        }
    }
}

fn appendBlock(out: &mut String, part: &str) {
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(part);
}
