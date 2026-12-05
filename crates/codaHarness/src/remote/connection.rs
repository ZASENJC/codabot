//! SSH 连接池：每主机一条 `russh` 连接（`nodelay`、keepalive、断线指数退避重连、会话通道配额），
//! 认证（agent / keyFile / vaultKey / password / keyboard-interactive）、主机公钥校验，
//! 拒绝一切服务端发起的通道，并按 [`super::pty::PtySpec`] 打开 PTY 通道（设计 §3.1、§4.1）。
//! 骨架：由 H1a-1 工作包 A 实现（实现时删除下一行的 allow）。
#![allow(dead_code, unused_variables)]

use super::pty::{PtyIo, PtySpec};
use super::stream::StreamRegistry;
use super::{RemoteError, SecretStore};
use std::sync::Arc;

pub(crate) struct ConnectionPool {
    secrets: Arc<dyn SecretStore>,
    streams: Arc<StreamRegistry>,
}

impl ConnectionPool {
    pub(crate) fn new(secrets: Arc<dyn SecretStore>, streams: Arc<StreamRegistry>) -> Self {
        Self { secrets, streams }
    }

    /// 在已连接的主机上打开 PTY 会话通道；未连接返回 `NOT_CONNECTED`，配额用尽返回 `SESSION_LIMIT`。
    pub(crate) async fn openPty(&self, hostId: &str, spec: PtySpec) -> Result<PtyIo, RemoteError> {
        todo!("H1a-1 工作包 A")
    }

    pub(crate) async fn shutdown(&self) {}
}
