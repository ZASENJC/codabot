//! [`RemoteHub`] 的本机正向端口转发方法（路由 `/hosts/:id/forwards`、`/forwards/:forwardId`）。
//! 骨架：由 H1a-2 工作包 F 实现（实现时删除下一行的 allow）。
#![allow(unused_variables)]

use super::api::{Forward, ForwardList, ForwardRequest};
use super::{RemoteError, RemoteHub};

impl RemoteHub {
    pub async fn listForwards(&self, hostId: &str) -> Result<ForwardList, RemoteError> {
        todo!("H1a-2 工作包 F")
    }

    /// 建立 `-L` 转发：只绑定本机 `127.0.0.1`（设计 §4.1）。
    pub async fn openForward(&self, hostId: &str, request: ForwardRequest) -> Result<Forward, RemoteError> {
        todo!("H1a-2 工作包 F")
    }

    pub async fn closeForward(&self, forwardId: &str) -> Result<(), RemoteError> {
        todo!("H1a-2 工作包 F")
    }
}
