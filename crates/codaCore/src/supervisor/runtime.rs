//! Long-lived loopback gateway host owned by the desktop shell.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::gateway::{Gateway, GatewayUpstream};
use std::io;
use tokio::{runtime::Handle, sync::oneshot, task::JoinHandle};

struct RunningGateway {
    port: u16,
    upstream: GatewayUpstream,
    shutdownTx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

/// Manages the long-lived `Gateway` instance whose `publicPort` stays stable for the host's lifetime.
#[derive(Default)]
pub struct GatewayHost {
    running: Option<RunningGateway>,
}

impl GatewayHost {
    pub fn new() -> Self {
        Self { running: None }
    }

    /// Binds the gateway on an ephemeral loopback port, lets the composition root inject native
    /// routes and the static page once, then serves until host shutdown, returning the stable
    /// `publicPort`.
    pub fn ensureStartedWith(
        &mut self,
        handle: &Handle,
        configure: impl FnOnce(Gateway) -> Gateway,
    ) -> io::Result<u16> {
        self.ensureStartedWithPreferredPort(handle, 0, configure)
    }

    /// Binds the gateway preferring `preferredPort` (falling back to an ephemeral port when `0`
    /// or unavailable), lets the composition root inject native routes and the static page once,
    /// then serves until host shutdown, returning the bound `publicPort`.
    pub fn ensureStartedWithPreferredPort(
        &mut self,
        handle: &Handle,
        preferredPort: u16,
        configure: impl FnOnce(Gateway) -> Gateway,
    ) -> io::Result<u16> {
        // 已在服务的网关无法再注入路由；静默沿用会让新装配的原生路由失效。
        if self.running.is_some() {
            return Err(io::Error::other("桌面入口閘道已啟動，不能重新裝配"));
        }
        let gateway = configure(handle.block_on(Gateway::bindDetachedPreferred(preferredPort))?);
        let port = gateway.port();
        let upstream = gateway.upstream();
        let (shutdownTx, shutdownRx) = oneshot::channel::<()>();
        let task = handle.spawn(async move {
            let _ = gateway
                .serve(async move {
                    let _ = shutdownRx.await;
                })
                .await;
        });
        self.running = Some(RunningGateway {
            port,
            upstream,
            shutdownTx: Some(shutdownTx),
            task: Some(task),
        });
        Ok(port)
    }

    pub fn port(&self) -> Option<u16> {
        self.running.as_ref().map(|g| g.port)
    }

    /// 开发构建把原生路由以外的请求转给 Vite；安装版不接上游。
    pub fn attachUpstream(&self, port: u16) -> io::Result<u16> {
        let Some(ref running) = self.running else {
            return Err(io::Error::other("桌面入口閘道尚未啟動"));
        };
        running.upstream.setUpstream(port)?;
        Ok(running.port)
    }

    /// Idempotently detaches upstream, closes the listener and all active connections, and waits for exit.
    pub fn shutdown(&mut self, handle: &Handle) {
        let Some(mut running) = self.running.take() else {
            return;
        };
        running.upstream.clearUpstream();
        if let Some(tx) = running.shutdownTx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = running.task.take() {
            let _ = handle.block_on(task);
        }
    }
}
