//! `PtyHub`：每个终端一个任务，读空 PTY 输出喂给 `vt100` 网格，作为光标位置与设备属性查询的唯一应答者，
//! 提供 now / plain / seen 屏幕视图、2000 行回滚、`frameSeq` 与 `watch` 通知，按 `inputSeq` 去重排序写入输入（设计 §4.2、§4.3）。
//! 骨架：由 H1a-1 工作包 B 实现（实现时删除下一行的 allow）。
#![allow(dead_code, unused_variables)]

use super::stream::StreamRegistry;
use std::sync::Arc;

pub(crate) struct TerminalRegistry {
    streams: Arc<StreamRegistry>,
}

impl TerminalRegistry {
    pub(crate) fn new(streams: Arc<StreamRegistry>) -> Self {
        Self { streams }
    }

    pub(crate) async fn shutdown(&self) {}
}
