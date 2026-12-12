use serde_json::{Value, json};
use std::collections::HashMap;

/// 一次回合的实时 parts，顺序等于块的首次出现顺序。父子会话各自持有跟踪器。
#[derive(Default)]
pub struct EventTracker {
    parts: Vec<Value>,
    textIndex: HashMap<String, usize>,
    toolIndex: HashMap<String, usize>,
}

impl EventTracker {
    pub fn parts(&self) -> &[Value] {
        &self.parts
    }

    pub fn tool(&self, toolCallId: &str) -> Option<&Value> {
        self.parts
            .get(*self.toolIndex.get(toolCallId)?)?
            .get("tool")
    }

    /// 在发送公开事件前调用。只更新本会话的块，不展开 subAgentEvent 或改写待发帧。
    pub fn track(&mut self, event: &Value) {
        match event["type"].as_str() {
            Some(kind @ ("text" | "thinking")) => self.trackText(kind, event),
            Some("tool") => self.trackTool(event),
            Some("question") => self.trackQuestion(event),
            _ => {}
        }
    }

    fn trackText(&mut self, kind: &str, event: &Value) {
        let Some(id) = event["blockId"].as_str() else {
            return;
        };
        let index = *self.textIndex.entry(id.into()).or_insert_with(|| {
            self.parts
                .push(json!({"id": id, "type": kind, "content": ""}));
            self.parts.len() - 1
        });
        if let Value::String(text) = &mut self.parts[index]["content"] {
            if let Some(full) = event["content"].as_str() {
                text.clear();
                text.push_str(full);
            } else if let Some(delta) = event["delta"].as_str() {
                text.push_str(delta);
            }
        }
        if kind == "thinking" {
            if let Some(startedAt) = event.get("startedAt").filter(|v| v.is_number()) {
                self.parts[index]["startedAt"] = startedAt.clone();
            }
            if let Some(durationMs) = event.get("durationMs").and_then(Value::as_u64) {
                self.parts[index]["durationMs"] = json!(durationMs);
                self.parts[index]["duration"] = json!((durationMs as f64) / 1000.0);
            }
        }
    }

    fn trackTool(&mut self, event: &Value) {
        let (Some(blockId), Some(tool), Some(id)) = (
            event["blockId"].as_str(),
            event["tool"].as_object(),
            event["tool"]["id"].as_str(),
        ) else {
            return;
        };
        let index = *self.toolIndex.entry(id.into()).or_insert_with(|| {
            self.parts
                .push(json!({"id": blockId, "type": "tool", "tool": {}}));
            self.parts.len() - 1
        });
        if let Some(current) = self.parts[index]["tool"].as_object_mut() {
            current.extend(tool.clone());
            if current.get("status").and_then(Value::as_str) != Some("running")
                && !current
                    .get("question")
                    .is_some_and(|q| q["permission"] == true)
            {
                current.remove("question");
            }
            let startedAt = current.get("startedAt").cloned();
            let durationMs = current.get("durationMs").cloned();
            if let Some(val) = startedAt {
                self.parts[index]["startedAt"] = val;
            }
            if let Some(val) = durationMs {
                self.parts[index]["durationMs"] = val;
            }
        }
    }

    fn trackQuestion(&mut self, event: &Value) {
        let Some(index) = event["toolCallId"]
            .as_str()
            .and_then(|id| self.toolIndex.get(id))
        else {
            return;
        };
        if let Some(mut question) = event.as_object().cloned() {
            question.remove("type");
            question.remove("toolCallId");
            self.parts[*index]["tool"]["question"] = Value::Object(question);
        }
    }
}
