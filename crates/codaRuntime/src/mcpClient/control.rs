//! Bun 管理接口的薄适配。挂在外壳的回环受信代理上，只认该代代理令牌；WebView 与 LAN 到不了。
//!
//! Rust 只做连接、解析和解包，需要写 `settings.json` 的结果原样返回给 Bun。
use super::{McpClients, McpError, dxt, import};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
    http::StatusCode,
    routing::post,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// DXT 以 Base64 传入，50 MB 压缩包约 67 MB。
const bodyLimit: usize = 72 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Command {
    Status,
    Reconcile,
    Test {
        server: Value,
    },
    ParseImport {
        source: String,
    },
    InspectDxt {
        fileName: String,
        content: String,
    },
    ImportDxt {
        fileName: String,
        content: String,
        userConfig: Value,
    },
    RemoveBundle {
        bundleId: String,
    },
}

pub fn router(clients: Arc<McpClients>, token: String) -> Router {
    Router::new()
        .route("/_control/mcpClient", post(handle))
        .with_state((clients, Arc::<str>::from(token)))
}

async fn blocking(
    work: impl FnOnce() -> Result<Value, McpError> + Send + 'static,
) -> Result<Value, McpError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| McpError::new(500, "MCP 操作异常结束"))?
}

async fn run(clients: Arc<McpClients>, command: Command) -> Result<Value, McpError> {
    match command {
        Command::Status => Ok(clients.status()),
        Command::Reconcile => clients.reconcile().await.map(|()| Value::Null),
        Command::Test { server } => clients.test(&server).await,
        Command::ParseImport { source } => import::parse(&source).map(Value::Array),
        Command::InspectDxt { fileName, content } => {
            blocking(move || dxt::inspect(&clients.home, &fileName, &content)).await
        }
        Command::ImportDxt {
            fileName,
            content,
            userConfig,
        } => {
            blocking(move || {
                dxt::import(
                    &clients.data,
                    &clients.home,
                    &fileName,
                    &content,
                    &userConfig,
                )
            })
            .await
        }
        Command::RemoveBundle { bundleId } => {
            // 先关掉仍在包目录里运行的子进程，Windows 上否则删不掉。
            clients.reconcile().await?;
            blocking(move || dxt::remove(&clients.data, &bundleId).map(|()| Value::Null)).await
        }
    }
}

fn reply(status: u16, message: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        Json(json!({"ok":false,"status":status,"message":message})),
    )
}

async fn handle(
    State((clients, token)): State<(Arc<McpClients>, Arc<str>)>,
    request: Request,
) -> (StatusCode, Json<Value>) {
    let candidate = request
        .headers()
        .get("x-coda-vault-proxy-token")
        .map(|value| value.as_bytes())
        .unwrap_or_default();
    let valid = candidate.len() == token.len()
        && candidate
            .iter()
            .zip(token.as_bytes())
            .fold(0u8, |difference, (x, y)| difference | (x ^ y))
            == 0;
    if !valid {
        return reply(401, "无权访问");
    }
    let Ok(body) = to_bytes(request.into_body(), bodyLimit).await else {
        return reply(413, "请求内容过大");
    };
    let Ok(command) = serde_json::from_slice::<Command>(&body) else {
        return reply(400, "MCP 请求无效");
    };
    match run(clients, command).await {
        Ok(value) => (StatusCode::OK, Json(json!({"ok":true,"value":value}))),
        Err(error) => reply(error.status, &error.message),
    }
}
