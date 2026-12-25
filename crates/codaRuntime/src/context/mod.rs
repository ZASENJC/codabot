//! 请求前的历史视图和估算只读取已选叶。分支和编辑投影由同一历史快照提供。
#![allow(non_snake_case, non_upper_case_globals)]

mod compact;
mod estimate;
mod location;
pub mod projection;
mod request;
mod rolling;
mod routine;

pub use compact::*;
pub use estimate::*;
pub use request::*;
pub(crate) use location::locationEdits;
pub(crate) use routine::routineEdits;
use serde_json::Value;

/// 与 HostHistory 的 projectedEntries 对应。条目身份能区分内容和时间都相同的两条回复。
#[derive(Clone)]
pub struct ProjectedMessage {
    pub entryId: String,
    pub message: Value,
}

/// 已校验的 HostHistoryEntry（含已合并原生 usage）及其应用边界、编辑后的消息。
#[derive(Clone, Copy)]
pub struct HistoryView<'a> {
    pub branch: &'a [Value],
    pub messages: &'a [ProjectedMessage],
}

/// 宿主每次刷新生成一个快照，供同一请求的估算、投影共同使用。
pub struct RequestHistory {
    pub branch: Vec<Value>,
    pub messages: Vec<ProjectedMessage>,
}

impl RequestHistory {
    pub fn view(&self) -> HistoryView<'_> {
        HistoryView {
            branch: &self.branch,
            messages: &self.messages,
        }
    }
}
