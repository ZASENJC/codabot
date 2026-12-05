//! 单条多路复用事件流：每个页面一条 NDJSON 流，按订阅推送终端输出，主机与终端列表事件全量广播；
//! 单终端积压超过 1 MiB 时丢弃积压并改发一次 `term.snapshot`（设计 §4.2）。
//! 骨架：由 H1a-1 工作包 B 实现（实现时删除下一行的 allow）。
#![allow(dead_code, unused_variables)]

use super::api::Event;

pub(crate) struct StreamRegistry {}

impl StreamRegistry {
    pub(crate) fn new() -> Self {
        Self {}
    }

    /// 向所有流广播（`host.state`、`term.state`、`term.removed`）。
    pub(crate) fn broadcast(&self, event: Event) {
        todo!("H1a-1 工作包 B")
    }
}
