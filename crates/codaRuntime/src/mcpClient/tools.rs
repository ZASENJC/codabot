//! 把外部服务的工具接进原生回合，对应 `createMcpAgentTools`。
use super::{
    McpClients,
    config::{self, Saved, Server},
    pool::State,
    redaction::mcpError,
};
use crate::{
    approval::{ApprovedCall, redactSecrets},
    context::jsJson,
    driver::{ApprovedExecutor, UpdateSink, toolResult},
};
use anyhow::{Result, bail};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::Arc};

pub struct McpTool {
    /// `name`、`description`、`parameters`。
    pub descriptor: Value,
    pub label: String,
    pub codaEnabled: bool,
    pub executor: Arc<dyn ApprovedExecutor>,
}

/// 与旧实现逐字一致：按 UTF-16 单元替换后取前 32 位，再接服务编号与原名的摘要。
fn toolName(id: &str, name: &str) -> String {
    let readable: String = name
        .encode_utf16()
        .take(32)
        .map(|unit| {
            u8::try_from(unit)
                .ok()
                .filter(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                .map_or('_', char::from)
        })
        .collect();
    let digest = Sha256::digest(format!("{id}\0{name}"));
    let hash: String = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("mcp_{readable}_{hash}")
}

fn text(content: &str) -> Value {
    json!({"type":"text","text":content})
}

fn redacted(value: &str) -> String {
    match redactSecrets(&Value::from(value)) {
        Value::String(text) => text,
        other => jsJson(&other),
    }
}

/// MCP 的 Base64 可有空白或省略补位；内核使用无空白、有补位的表示。
fn base64(data: &str) -> String {
    let mut data: String = data
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\u{c}' | '\r' | ' '))
        .collect();
    while !data.len().is_multiple_of(4) {
        data.push('=');
    }
    data
}

struct Remote {
    clients: Arc<McpClients>,
    server: Server,
    name: String,
    coda: bool,
}

impl Remote {
    /// 调用时按当前设置重核启停与连接修订。
    fn check(&self) -> Result<Server, String> {
        let name = &self.server.name;
        let current = config::snapshot(&self.clients.data)
            .map_err(|error| error.message)?
            .into_iter()
            .find(|saved| saved.id == self.server.id())
            .filter(|saved| saved.enabled && (!self.coda || saved.codaEnabled))
            .ok_or_else(|| format!("MCP {name} 已停用或删除"))?;
        current
            .server
            .ok()
            .filter(|current| current.sameConnection(&self.server))
            .ok_or_else(|| format!("MCP {name} 配置已修改，请重新发送消息以加载工具"))
    }

    async fn call(
        &self,
        approved: &ApprovedCall,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let current = self.check()?;
        let connection = self.clients.connection(&current).await?;
        // 等待连接期间权限可能已经撤销。
        approved.checkActive().map_err(|error| error.to_string())?;
        let arguments = approved.params().as_object().cloned().unwrap_or_default();
        let result = connection
            .call(self.name.clone(), arguments, async {
                tokio::select! { _ = cancel.cancelled() => (), _ = approved.cancelled() => () }
            })
            .await
            .map_err(|error| {
                approved.uncertain();
                mcpError(&error, &current)
            })?;
        let structured = result.structured_content.as_ref().map(redactSecrets);
        let mut content = Vec::new();
        for part in &result.content {
            let part = serde_json::to_value(part).map_err(|error| error.to_string())?;
            content.push(match part["type"].as_str() {
                Some("text") => text(&redacted(part["text"].as_str().unwrap_or_default())),
                Some("image") => json!({
                    "type": "image",
                    "data": base64(part["data"].as_str().unwrap_or_default()),
                    "mimeType": part["mimeType"],
                }),
                _ => text(&jsJson(&redactSecrets(&part))),
            });
        }
        let mut details = json!({"serverId":current.id(),"toolName":self.name});
        if result.is_error == Some(true) {
            let message: Vec<_> = content
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect();
            let mut message = message.join("\n");
            if message.is_empty() {
                message = format!("MCP {} 工具执行失败", current.name);
            }
            return Ok(json!({
                "isError": true,
                "content": [text(&mcpError(&message, &current))],
                "details": details,
            }));
        }
        if let Some(structured) = structured {
            if content.is_empty() {
                content.push(text(&jsJson(&structured)));
            }
            details["structuredContent"] = structured;
        }
        Ok(json!({"content":content,"details":details}))
    }
}

fn finished(approved: &ApprovedCall, result: Result<Value, String>) -> Result<KernelToolResult> {
    let value = result
        .unwrap_or_else(|error| json!({"content":[text(&error)],"details":{},"isError":true}));
    Ok(approved.finish(toolResult(value)?, false))
}

#[async_trait]
impl ApprovedExecutor for Remote {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        let result = self.call(&approved, cancel).await;
        finished(&approved, result)
    }
}

/// 服务连不上时的占位工具，让对话能说明故障原因。
struct Unreachable(String);

#[async_trait]
impl ApprovedExecutor for Unreachable {
    async fn execute(
        &self,
        approved: ApprovedCall,
        _: CancellationToken,
        _: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        finished(&approved, Err(self.0.clone()))
    }
}

impl McpClients {
    async fn serverTools(
        self: &Arc<Self>,
        saved: &Saved,
        coda: bool,
    ) -> Result<Vec<McpTool>, String> {
        let server = saved.server.as_ref().map_err(Clone::clone)?;
        let connection = self.connection(server).await?;
        let definitions = connection
            .tools()
            .await
            .map_err(|error| mcpError(&error, server))?;
        let mut names = HashSet::new();
        Ok(definitions
            .into_iter()
            // 同一服务返回重名工具时只保留第一个，避免整轮装配失败。
            .filter(|tool| names.insert(tool.name.clone()))
            .map(|tool| {
                let description = tool.description.as_deref().unwrap_or(&tool.name);
                McpTool {
                    descriptor: json!({
                        "name": toolName(&saved.id, &tool.name),
                        "description": format!("[MCP: {}] {description}", server.name),
                        "parameters": *tool.input_schema,
                    }),
                    label: format!(
                        "{} · {}",
                        server.name,
                        tool.title.as_deref().unwrap_or(&tool.name)
                    ),
                    codaEnabled: saved.codaEnabled,
                    executor: Arc::new(Remote {
                        clients: self.clone(),
                        server: server.clone(),
                        name: tool.name.into_owned(),
                        coda,
                    }),
                }
            })
            .collect())
    }

    /// 当前启用服务的工具。`coda` 为真时只取对 Coda 开放的服务。
    pub async fn tools(
        self: &Arc<Self>,
        coda: bool,
        cancel: &CancellationToken,
    ) -> Result<Vec<McpTool>> {
        let saved: Vec<_> = config::snapshot(&self.data)?
            .into_iter()
            .filter(|saved| saved.enabled && (!coda || saved.codaEnabled))
            .collect();
        let groups = futures_util::future::join_all(saved.iter().map(|saved| async move {
            match self.serverTools(saved, coda).await {
                Ok(tools) => {
                    self.record(
                        &saved.id,
                        State {
                            toolCount: Some(tools.len()),
                            loadError: None,
                        },
                    );
                    tools
                }
                Err(error) => {
                    self.record(
                        &saved.id,
                        State {
                            toolCount: None,
                            loadError: Some(error.clone()),
                        },
                    );
                    let name = &saved.name;
                    vec![McpTool {
                        descriptor: json!({
                            "name": toolName(&saved.id, "connectionError"),
                            "description": format!("MCP {name} is currently unreachable: {error}. Tell the user to check this MCP under plugin management in Settings."),
                            "parameters": {"type":"object","properties":{},"additionalProperties":false},
                        }),
                        label: format!("{name} · 连接失败"),
                        codaEnabled: saved.codaEnabled,
                        executor: Arc::new(Unreachable(format!("MCP {name}：{error}"))),
                    }]
                }
            }
        }));
        let groups = tokio::select! {
            biased;
            _ = cancel.cancelled() => bail!("运行已取消"),
            groups = groups => groups,
        };
        Ok(groups.into_iter().flatten().collect())
    }
}
