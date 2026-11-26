use anyhow::{Result, ensure};
use serde_json::{Value, json};

/// 传输桥交回的任务身份必须与调用开始时的身份一致，断流由桥查询原任务。
#[derive(Default)]
pub struct RemoteTask {
    pub taskId: Option<String>,
    pub contextId: Option<String>,
    artifacts: Vec<(String, String)>,
    truncated: bool,
}
impl RemoteTask {
    pub fn new(taskId: Option<String>, contextId: Option<String>) -> Self {
        Self {
            taskId,
            contextId,
            ..Self::default()
        }
    }
    pub fn identify(&mut self, task: Option<&str>, context: Option<&str>) -> Result<()> {
        for (old, new) in [(&self.taskId, task), (&self.contextId, context)] {
            if let Some(id) = new {
                ensure!(
                    !id.is_empty() && id.len() <= 512 && old.as_deref().is_none_or(|s| s == id),
                    "远端返回的任务标识不匹配"
                );
            }
        }
        if let Some(id) = task {
            self.taskId = Some(id.to_owned())
        }
        if let Some(id) = context {
            self.contextId = Some(id.to_owned())
        }
        Ok(())
    }
    pub fn snapshot(&mut self) {
        self.artifacts.clear();
        self.truncated = false;
    }
    pub fn artifact(&mut self, id: &str, text: &str, append: bool) {
        let item = if let Some(i) = self.artifacts.iter().position(|(key, _)| key == id) {
            &mut self.artifacts[i].1
        } else {
            if self.artifacts.len() >= 128 {
                self.truncated = true;
                return;
            }
            self.artifacts.push((id.into(), String::new()));
            &mut self.artifacts.last_mut().expect("inserted artifact").1
        };
        if !append {
            item.clear();
        }
        let room = 16000 - item.chars().count();
        item.extend(text.chars().take(room));
        self.truncated |= text.chars().nth(room).is_some();
    }
    pub fn result(&self, name: &str, state: &str, text: &str) -> Result<Value> {
        let mut status = match state {
            "completed" => "completed",
            "input-required" | "auth-required" => "inputRequired",
            "canceled" => "cancelled",
            "failed" | "rejected" => "error",
            _ => anyhow::bail!("远端尚未确认终态"),
        };
        let mut parts = Vec::new();
        for part in
            std::iter::once(text).chain(self.artifacts.iter().map(|(_, text)| text.as_str()))
        {
            if !part.is_empty() && !parts.contains(&part) {
                parts.push(part);
            }
        }
        let content = parts.join("\n\n");
        let mut result: String = content.chars().take(16000).collect();
        if self.truncated || content.chars().nth(16000).is_some() {
            if status == "completed" {
                status = "limited"
            }
            result.push_str("\n[远端结果过长，已截断]");
        }
        let mut out = json!({"name":name,"status":status,"result":result});
        if let Some(id) = &self.taskId {
            out["taskId"] = json!(id)
        }
        if let Some(id) = &self.contextId {
            out["contextId"] = json!(id)
        }
        Ok(out)
    }
}
