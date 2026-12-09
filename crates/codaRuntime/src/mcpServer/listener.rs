//! 独立监听（只挂 `/mcp`）、端口顺延与 stdio 用的运行信息文件。
use super::{
    McpServer,
    access::Settings,
    http::{self, Entrance},
};
use anyhow::Result;
use axum::{Router, extract::Request, http::StatusCode, response::IntoResponse};
use coda_core::storage::{ScopedFiles, WriteMode};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{net::TcpListener, task::JoinSet};
use tokio_util::sync::CancellationToken;

const portAttempts: u16 = 32;

#[derive(Clone, Default, Serialize)]
pub(super) struct Status {
    pub endpoint: Option<String>,
    pub preferredPort: u16,
    pub port: Option<u16>,
    pub error: Option<String>,
    pub file: Option<PathBuf>,
}

pub(super) struct Active {
    preferred: u16,
    port: u16,
    ct: CancellationToken,
    pub file: PathBuf,
}

#[derive(Default)]
pub(super) struct Listening {
    pub active: Option<Active>,
    error: Option<String>,
}

fn runtimeName(file: &Path) -> Option<&str> {
    file.file_name()?.to_str()
}

/// 按端口复用文件名：只删除仍属于本进程的记录，不动接替该端口的另一实例。
pub(super) fn removeRuntime(data: &Path, file: &Path) {
    let Some(name) = runtimeName(file) else {
        return;
    };
    let result = ScopedFiles::openUnleased(data).and_then(|files| {
        let owned = match files.read(name, 64 * 1024) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
                .is_ok_and(|v| v["pid"] == std::process::id()),
            Err(error) if error.code() == "ENOENT" => false,
            Err(error) => return Err(error),
        };
        if owned {
            match files.remove(name, false) {
                Err(error) if error.code() != "ENOENT" => return Err(error),
                _ => {}
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        tracing::warn!("清理 MCP 运行信息失败：{}", error.code());
    }
}

fn saveRuntime(data: &Path, file: &Path, port: u16, settings: &Settings) -> Result<()> {
    if !settings.usable() {
        removeRuntime(data, file);
        return Ok(());
    }
    let name = runtimeName(file).ok_or_else(|| anyhow::anyhow!("运行信息路径无效"))?;
    let content = json!({"pid":std::process::id(),"url":format!("http://127.0.0.1:{port}/mcp"),"token":settings.token});
    // 经 Rust 文件权威原子写入；类 Unix 上临时文件以 0600 创建，改名后权限不变。
    // ACT: Windows 上文件沿用数据目录的 ACL，没有额外收紧；stdio 桥只在类 Unix 上校验属主与 0600。
    ScopedFiles::openUnleased(data)?
        .write(
            name,
            content.to_string().as_bytes(),
            WriteMode::Atomic,
            None,
        )
        .map_err(|error| anyhow::anyhow!("写入 MCP 运行信息失败：{}", error.code()))
}

impl McpServer {
    pub(super) fn statusSnapshot(&self) -> Status {
        let settings = self.access.current().map(|(s, _)| s);
        let listening = self.listening.lock();
        let active = listening.active.as_ref();
        Status {
            endpoint: active.map(|a| format!("http://127.0.0.1:{}/mcp", a.port)),
            preferredPort: settings
                .map(|s| s.port)
                .or(active.map(|a| a.preferred))
                .unwrap_or_default(),
            port: active.map(|a| a.port),
            error: listening.error.clone(),
            file: active.map(|a| a.file.clone()),
        }
    }

    /// 设置保存、凭证变化与设备切换共用的串行对账。
    pub(super) async fn reconcile(self: &Arc<Self>) -> Status {
        let _serial = self.reconciling.lock().await;
        let settings = self.access.current().map(|(settings, _)| settings);
        let wanted = !self.ct.is_cancelled() && (self.local)();
        if !wanted {
            if let Some(active) = self.listening.lock().active.take() {
                active.ct.cancel();
                removeRuntime(&self.data, &active.file);
            }
        } else if let Some(settings) = &settings
            && let Err(error) = self.listen(settings).await
        {
            let mut listening = self.listening.lock();
            let message = format!(
                "MCP 端口切换失败{}：{error}",
                if listening.active.is_some() {
                    "，继续使用原地址"
                } else {
                    ""
                }
            );
            tracing::warn!("{message}");
            listening.error = Some(message);
        }
        let listening = self.listening.lock();
        let active = listening.active.as_ref();
        Status {
            endpoint: active.map(|a| format!("http://127.0.0.1:{}/mcp", a.port)),
            preferredPort: settings
                .map(|s| s.port)
                .or(active.map(|a| a.preferred))
                .unwrap_or_default(),
            port: active.map(|a| a.port),
            error: listening.error.clone(),
            file: active.map(|a| a.file.clone()),
        }
    }

    async fn listen(self: &Arc<Self>, settings: &Settings) -> Result<()> {
        let current = {
            let listening = self.listening.lock();
            let current = listening
                .active
                .as_ref()
                .map(|a| (a.preferred, a.port, a.file.clone()));
            if let Some((preferred, port, file)) = &current
                && *preferred == settings.port
                && listening.error.is_none()
            {
                return saveRuntime(&self.data, file, *port, settings);
            }
            current
        };
        let last = settings.port.saturating_add(portAttempts - 1);
        // ACT: 单机多开最多尝试 32 个相邻端口；直接绑定，避免探测后被抢占。
        for port in settings.port..=last {
            if let Some((_, used, file)) = &current
                && *used == port
            {
                let mut listening = self.listening.lock();
                if let Some(active) = listening.active.as_mut() {
                    active.preferred = settings.port;
                }
                listening.error = None;
                return saveRuntime(&self.data, file, port, settings);
            }
            let socket = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
                Ok(socket) => socket,
                Err(error) if error.kind() == io::ErrorKind::AddrInUse => continue,
                Err(error) => return Err(error.into()),
            };
            let file = self.data.join(format!("mcpRuntime{port}.json"));
            // 写入失败时丢弃新监听，保留原地址。
            saveRuntime(&self.data, &file, port, settings)?;
            let ct = self.ct.child_token();
            tokio::spawn(serve(self.clone(), socket, ct.clone()));
            let mut listening = self.listening.lock();
            listening.error = None;
            if let Some(previous) = listening.active.replace(Active {
                preferred: settings.port,
                port,
                ct,
                file,
            }) {
                previous.ct.cancel();
                removeRuntime(&self.data, &previous.file);
            }
            return Ok(());
        }
        let template = self.locale.translate(
            &self.locale.resolve(None),
            "MCP 端口 {0}–{1} 均已占用，请修改首选端口",
        );
        anyhow::bail!(
            template
                .replace("{0}", &settings.port.to_string())
                .replace("{1}", &last.to_string())
        )
    }
}

/// 取消时连同已建立的连接一起关闭，旧端口上的长连接不残留。
async fn serve(server: Arc<McpServer>, socket: TcpListener, ct: CancellationToken) {
    let app = Router::new().fallback(move |request: Request| {
        let server = server.clone();
        async move {
            if !matches!(request.uri().path(), "/mcp" | "/mcp/") {
                return StatusCode::NOT_FOUND.into_response();
            }
            http::handle(&server, request, Entrance::Listener).await
        }
    });
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = ct.cancelled() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            next = socket.accept() => {
                let Ok((stream, peer)) = next else {
                    // 描述符耗尽等持续错误不能让接收循环空转。
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                };
                if peer.ip() != Ipv4Addr::LOCALHOST { continue; }
                let service = TowerToHyperService::new(app.clone());
                connections.spawn(async move {
                    let _ = http1::Builder::new().timer(TokioTimer::new())
                        .serve_connection(TokioIo::new(stream), service).await;
                });
            }
        }
    }
    drop(socket);
    connections.shutdown().await;
}
