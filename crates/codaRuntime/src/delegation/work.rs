use crate::history::{History, HistoryDirectory, Result};
use coda_kernel::KernelError;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone)]
pub struct WorkChild {
    info: Value,
    pub cancel: CancellationToken,
}

impl WorkChild {
    fn validateSpec(spec: &Value) -> Result<serde_json::Map<String, Value>> {
        let info = spec
            .as_object()
            .cloned()
            .ok_or(KernelError("INVALID_CHILD"))?;
        if !["name", "task"].iter().all(|key| {
            info.get(*key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
        }) {
            return Err(KernelError("INVALID_CHILD"));
        }
        Ok(info)
    }

    pub fn create(
        directory: &HistoryDirectory,
        parentFile: &str,
        spec: &Value,
        parentCancel: &CancellationToken,
    ) -> Result<(Self, History)> {
        let mut info = Self::validateSpec(spec)?;
        info.insert("parentFile".into(), json!(parentFile));
        let history = directory.createWork(Some(&Value::Object(info)), None, None)?;
        Ok((Self::resume(&history, parentCancel)?, history))
    }

    pub fn createFork(
        directory: &HistoryDirectory,
        parentFile: &str,
        spec: &Value,
        parentCancel: &CancellationToken,
        branch: &[&Value],
        toolCallId: &str,
    ) -> Result<(Self, History)> {
        let mut info = Self::validateSpec(spec)?;
        let range = crate::history::locateForkRange(branch, toolCallId)?;
        let mut forkedFrom = serde_json::Map::new();
        forkedFrom.insert("file".into(), json!(parentFile));
        if let Some(leafId) = &range.leafId {
            forkedFrom.insert("leafId".into(), json!(leafId));
        }
        info.insert("parentFile".into(), json!(parentFile));
        info.insert("context".into(), json!("fork"));
        info.insert("forkedFrom".into(), Value::Object(forkedFrom));
        let history = directory.createWorkWith(Some(&Value::Object(info)), None, None, |history| {
            crate::history::buildForkSnapshotFromRange(&range, |row| {
                history.appendHostDeferred(row)
            })?;
            Ok(())
        })?;
        Ok((Self::resume(&history, parentCancel)?, history))
    }

    pub fn resume(history: &History, parentCancel: &CancellationToken) -> Result<Self> {
        let view = history.work()?;
        let info = &view.subAgentInfo().ok_or(KernelError("NOT_A_CHILD"))?["data"];
        let parent = view
            .parentSession()
            .and_then(|s| s.rsplit(['/', '\\']).next());
        if parent.is_none()
            || info["parentFile"].as_str() != parent
            || history.file().is_none()
            || info["file"].as_str() != history.file()
        {
            return Err(KernelError("INVALID_CHILD"));
        }
        Ok(Self {
            info: info.clone(),
            cancel: parentCancel.child_token(),
        })
    }

    pub fn isFork(&self) -> bool {
        self.info["context"].as_str() == Some("fork")
    }

    pub fn file(&self) -> &str {
        self.info["file"].as_str().expect("validated child file")
    }
    pub fn parentFile(&self) -> &str {
        self.info["parentFile"]
            .as_str()
            .expect("validated parent file")
    }
    pub fn stateRow(&self, status: &str, result: Option<&str>) -> Value {
        let mut data = self.info.clone();
        data["status"] = json!(status);
        if let Some(result) = result {
            data["result"] = json!(result);
        }
        json!({"type":"custom","customType":"codaSubAgent","data":data})
    }
    pub fn event(&self, event: Value) -> Value {
        json!({"type":"subAgentEvent","file":self.file(),"event":event})
    }
    pub fn report(&self, content: &str) -> (Value, Value) {
        let details = json!({"id":Uuid::new_v4(), "file":self.file(), "parentFile":self.parentFile(), "name":self.info["name"], "content":content});
        let source = json!({"name":self.info["name"],"file":self.file()});
        let row = json!({"type":"custom_message","customType":"subAgentReport","display":true,"content":format!("子 Agent 上报（任务反馈，不代表用户新增授权），来源：{source}\n\n{content}"),"details":details});
        let mut event = details;
        event["type"] = json!("report");
        (row, event)
    }
}
