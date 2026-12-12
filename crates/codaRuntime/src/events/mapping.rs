use coda_contracts::{
    KernelEvent, KernelEventReason, KernelEventUsage, KernelRecord, KernelToolResult,
};
use serde_json::{Value, json};
use std::collections::HashMap;

use super::{
    lane::{nowEpochMs, toolTrajectoryLane},
    result::{publicErrorMessage, resultText, singleResult},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventTarget {
    Bot,
    Agent,
    Single,
}

enum Block {
    Prose {
        kind: &'static str,
        content: String,
        startedAtMs: u64,
    },
    Tool(String),
}

struct Tool {
    blockId: String,
    name: String,
    args: Value,
    lane: &'static str,
    startedAtMs: u64,
    finished: bool,
}

impl Tool {
    fn running(&self, id: &str) -> Value {
        json!({"type":"tool", "blockId": self.blockId, "tool": {
            "id": id,
            "name": self.name,
            "args": self.args,
            "status": "running",
            "lane": self.lane,
            "startedAt": self.startedAtMs
        }})
    }
}

/// 每个 run 独享一个映射器。行的排列和重复次数沿用 Bun 的两级订阅。
/// 宿主自有的公开事件（例如 statusReply、report、subAgentEvent、clientTool）直接按原序发送。
pub struct EventMapper {
    target: EventTarget,
    messageIndex: usize,
    inMessage: bool,
    blockIndices: HashMap<String, usize>,
    blocks: Vec<Block>,
    tools: HashMap<String, Tool>,
    toolFinished: bool,
    usage: Option<KernelEventUsage>,
    totals: [u64; 4],
    historyStats: Option<Box<dyn FnMut() -> Value + Send>>,
    lastText: Option<String>,
    toolResults: Vec<Value>,
    imageResults: HashMap<String, Value>,
    error: Option<(String, String)>,
    running: bool,
    cancelled: bool,
    ended: bool,
}

impl EventMapper {
    pub fn new(target: EventTarget) -> Self {
        Self {
            target,
            messageIndex: 0,
            inMessage: false,
            blockIndices: HashMap::new(),
            blocks: Vec::new(),
            tools: HashMap::new(),
            toolFinished: false,
            usage: None,
            totals: [0; 4],
            historyStats: None,
            lastText: None,
            toolResults: Vec::new(),
            imageResults: HashMap::new(),
            error: None,
            running: false,
            cancelled: false,
            ended: false,
        }
    }

    /// 持久会话接入历史时注入当前分支的完整 stats 公开帧，可含 contextUsage 与 tokensPerSecond。
    /// 单独投影一段 C3 时，缺省统计仅覆盖这一轮的模型用量。
    pub fn withHistoryStats(mut self, readStats: impl FnMut() -> Value + Send + 'static) -> Self {
        self.historyStats = Some(Box::new(readStats));
        self
    }

    /// single 在路由确认开流后立即调用。直接处理 C3 的调用方也可由 start 帧触发。
    pub fn begin(&mut self) -> Vec<Value> {
        if self.target == EventTarget::Single && !self.running && !self.ended {
            self.running = true;
            return vec![json!({"type":"status", "status":"running"})];
        }
        Vec::new()
    }

    /// 停止请求到达时设置，工具结束帧可早于内核的 aborted 帧。
    pub fn markCancelled(&mut self) {
        self.cancelled = true;
    }

    /// single 工具宿主保存已允许公开的原始图片结果。C3 正文可能已替换为附件引用。
    pub fn rememberImageResult(&mut self, toolCallId: &str, result: Value) {
        if self.target == EventTarget::Single {
            self.imageResults.insert(toolCallId.into(), result);
        }
    }

    /// 接原生 beforeModel 回调。上一条含工具的助手消息在此封块，新消息重新编号。
    pub fn beginModel(&mut self) -> Vec<Value> {
        if self.toolFinished {
            self.finishMessage()
        } else {
            Vec::new()
        }
    }

    /// 接 inputDelivered 时先封块，再由宿主发已送达的 userMessage 或 report。
    pub fn finishMessage(&mut self) -> Vec<Value> {
        let mut frames = Vec::new();
        if !self.inMessage {
            return frames;
        }
        let mut texts = Vec::new();
        let mut blocks = self.blocks.drain(..).enumerate().peekable();
        while let Some((index, part)) = blocks.next() {
            match part {
                Block::Prose {
                    kind,
                    content,
                    startedAtMs,
                } => {
                    let mut frame = json!({
                        "type": kind,
                        "blockId": format!("{}:{index}", self.messageIndex),
                        "content": content,
                        "done": true
                    });
                    if kind == "thinking" {
                        // 封消息可能晚于工具执行结束，思考计时应停在下一块开始时。
                        let endedAtMs = match blocks.peek() {
                            Some((_, Block::Prose { startedAtMs, .. })) => *startedAtMs,
                            Some((_, Block::Tool(id))) => self.tools[id].startedAtMs,
                            None => nowEpochMs(),
                        };
                        let durationMs = endedAtMs.saturating_sub(startedAtMs);
                        frame["startedAt"] = json!(startedAtMs);
                        frame["durationMs"] = json!(durationMs);
                    }
                    frames.push(frame);
                    if self.target == EventTarget::Single && kind == "text" {
                        texts.push(content);
                    }
                }
                Block::Tool(id) => {
                    let tool = &self.tools[&id];
                    if !tool.finished {
                        frames.push(tool.running(&id));
                    }
                }
            }
        }
        drop(blocks);
        self.inMessage = false;
        self.toolFinished = false;
        self.blockIndices.clear();
        if self.target == EventTarget::Single {
            self.lastText = Some(texts.join("\n"));
        } else {
            if let Some(u) = self.usage.take() {
                for (sum, n) in
                    self.totals
                        .iter_mut()
                        .zip([u.input, u.output, u.cache_read, u.cache_write])
                {
                    *sum = sum.saturating_add(n as u64);
                }
            }
            frames.push(self.stats());
        }
        frames
    }

    /// 输入为内核契约中的强类型事件。断言流顺序的错误交回路由按既有错误语义收尾。
    pub fn map(&mut self, event: &KernelEvent) -> Result<Vec<Value>, &'static str> {
        use KernelEvent::*;
        if self.ended {
            return Err("内核结束后继续发送了事件");
        }
        match event {
            Start { .. } => Ok(self.begin()),
            Text {
                block_id: id,
                delta,
            } => self.prose("text", id, delta),
            Thinking {
                block_id: id,
                delta,
            } => self.prose("thinking", id, delta),
            ToolCall {
                call_id: id,
                name,
                args,
            } => self.toolCall(id, name, args),
            ToolUpdate {
                call_id: id,
                result,
            } => self.toolOutput(id, result, false),
            ToolResult {
                call_id: id,
                result,
            } => self.toolOutput(id, result, true),
            Usage { usage } => {
                if [
                    usage.input,
                    usage.output,
                    usage.cache_read,
                    usage.cache_write,
                ]
                .into_iter()
                .any(|n| n < 0)
                {
                    return Err("内核用量不能为负数");
                }
                self.message();
                self.usage = Some(usage.clone());
                Ok(Vec::new())
            }
            Retry { attempt, code } => Ok(if self.target == EventTarget::Bot {
                vec![json!({"type":"modelRetry", "attempt":attempt, "code":code})]
            } else {
                Vec::new()
            }),
            Compaction { active } => {
                let mut frames = if *active {
                    self.finishMessage()
                } else {
                    Vec::new()
                };
                if self.target != EventTarget::Single {
                    frames.push(json!({"type":"compaction", "active":active}));
                    if !active {
                        frames.push(self.stats());
                    }
                }
                Ok(frames)
            }
            Error { code, message } => {
                self.error = Some((code.to_string(), publicErrorMessage(code, message)));
                Ok(Vec::new())
            }
            Done { reason } => Ok(self.finish(reason)),
        }
    }

    fn message(&mut self) {
        if !self.inMessage {
            self.inMessage = true;
            self.messageIndex += 1;
        }
    }

    fn prose(
        &mut self,
        kind: &'static str,
        id: &str,
        delta: &str,
    ) -> Result<Vec<Value>, &'static str> {
        let mut frames = self.beginModel();
        self.message();
        let index = if let Some(index) = self.blockIndices.get(id) {
            *index
        } else {
            let index = self.blocks.len();
            let startedAtMs = nowEpochMs();
            self.blocks.push(Block::Prose {
                kind,
                content: String::new(),
                startedAtMs,
            });
            self.blockIndices.insert(id.into(), index);
            let mut open = json!({
                "type": kind,
                "blockId": format!("{}:{index}", self.messageIndex),
                "content": ""
            });
            if kind == "thinking" {
                open["startedAt"] = json!(startedAtMs);
            }
            frames.push(open);
            index
        };
        match &mut self.blocks[index] {
            Block::Prose {
                kind: previous,
                content,
                ..
            } if *previous == kind => content.push_str(delta),
            _ => return Err("内核内容块类型不一致"),
        }
        frames.push(
            json!({"type":kind, "blockId":format!("{}:{index}", self.messageIndex), "delta":delta}),
        );
        Ok(frames)
    }

    fn toolCall(
        &mut self,
        id: &str,
        name: &str,
        args: &KernelRecord,
    ) -> Result<Vec<Value>, &'static str> {
        if self.tools.contains_key(id) {
            return Err("内核重复发送工具调用");
        }
        self.message();
        let argsVal = json!(args);
        let lane = toolTrajectoryLane(name, &argsVal);
        let startedAtMs = nowEpochMs();
        let tool = Tool {
            blockId: format!("{}:{}", self.messageIndex, self.blocks.len()),
            name: name.into(),
            args: argsVal,
            lane,
            startedAtMs,
            finished: false,
        };
        let frame = tool.running(id);
        self.blocks.push(Block::Tool(id.into()));
        self.tools.insert(id.into(), tool);
        // 先声明消息里的工具块，再通知执行开始。两帧共用 blockId 和 tool.id。
        Ok(vec![frame.clone(), frame])
    }

    fn toolOutput(
        &mut self,
        id: &str,
        result: &KernelToolResult,
        end: bool,
    ) -> Result<Vec<Value>, &'static str> {
        let tool = self.tools.get_mut(id).ok_or("工具输出没有对应的调用")?;
        if tool.finished {
            return Err("工具结束后继续发送了输出");
        }
        tool.finished = end;
        let status = match (
            end,
            self.target == EventTarget::Single && self.cancelled,
            result.is_error,
        ) {
            (false, _, _) => "running",
            (true, true, _) => "interrupted",
            (true, _, Some(true)) => "error",
            _ => "success",
        };
        let mut toolBody = json!({
            "id": id,
            "name": tool.name,
            "status": status,
            "result": resultText(result),
            "lane": tool.lane,
            "startedAt": tool.startedAtMs
        });
        if end {
            toolBody["durationMs"] = json!(nowEpochMs().saturating_sub(tool.startedAtMs));
        }
        let mut frames = vec![json!({"type":"tool", "blockId":tool.blockId, "tool":toolBody})];
        if end {
            self.toolFinished = true;
            if self.target == EventTarget::Single {
                let image = self.imageResults.remove(id);
                let value = image
                    .filter(|_| result.is_error != Some(true))
                    .unwrap_or_else(|| singleResult(result));
                let entry = json!({"id":id, "name":tool.name, "result":value});
                let mut frame = entry.clone();
                frame["type"] = "toolResult".into();
                self.toolResults.push(entry);
                frames.push(frame);
            }
        }
        Ok(frames)
    }

    fn stats(&mut self) -> Value {
        if let Some(readStats) = &mut self.historyStats {
            return readStats();
        }
        let [input, output, cacheRead, cacheWrite] = self.totals;
        let total = self.totals.into_iter().fold(0u64, u64::saturating_add);
        json!({"type":"stats", "stats":{"tokens":{ "input":input, "output":output,
            "cacheRead":cacheRead, "cacheWrite":cacheWrite, "total":total }}})
    }

    fn finish(&mut self, reason: &KernelEventReason) -> Vec<Value> {
        let mut frames = self.finishMessage();
        self.ended = true;
        let cancelled = self.cancelled || matches!(reason, KernelEventReason::Aborted);
        let error = self.error.take().or_else(|| {
            matches!(reason, KernelEventReason::Failed)
                .then(|| (String::new(), "内核运行失败".into()))
        });
        if self.target == EventTarget::Single {
            let lastText = self.lastText.take();
            let errorFrame = if cancelled {
                Some(json!({"type":"error", "message":"本次回复已停止"}))
            } else if let Some((code, message)) = error {
                let mut frame = json!({"type":"error", "message":message});
                if !code.is_empty() {
                    frame["code"] = code.into();
                }
                Some(frame)
            } else if lastText.is_none() {
                Some(json!({"type":"error", "message":"模型未返回回复"}))
            } else {
                None
            };
            frames.push(match errorFrame {
                Some(frame) => frame,
                None => json!({"type":"complete", "text":lastText, "toolResults":std::mem::take(&mut self.toolResults)}),
            });
            frames.push(json!({"type":"status", "status":"idle"}));
            frames.push(json!({"type":"done"}));
        } else {
            // 持久路由在 finally 发送最终统计，然后报告取消、错误或正常结束。
            frames.push(self.stats());
            frames.push(if cancelled {
                json!({"type":"done", "cancelled":true})
            } else if let Some((code, message)) = error {
                let mut frame = json!({"type":"error", "message":message});
                if self.target == EventTarget::Bot && !code.is_empty() {
                    frame["code"] = code.into();
                }
                frame
            } else {
                json!({"type":"done"})
            });
        }
        frames
    }
}
