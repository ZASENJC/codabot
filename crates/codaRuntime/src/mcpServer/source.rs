//! 对外 MCP 的工具与资源来源（桌面缺省由 `registry::mcpSource::NativeMcpSource` 提供）。
use rmcp::{
    ErrorData,
    model::{CallToolResult, ContentBlock, JsonObject, ListResourcesResult, ListToolsResult, ReadResourceResult},
};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin};
use tokio_util::sync::CancellationToken;

pub type SourceFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, ErrorData>> + Send + 'a>>;

#[derive(Clone)]
pub struct CallContext {
    /// 本次请求的语言，来源按它翻译错误文案。
    pub locale: String,
    pub sessionId: String,
    /// MCP 会话结束（DELETE、停服或授权吊销）时取消；远程工具包据此交还该会话持有的接管。
    pub ended: CancellationToken,
}

/// 丢弃返回的 future 即取消：实现须让在途工作随之中止，且不得补发或重试。
pub trait ToolSource: Send + Sync {
    /// `initialize` 返回的说明；`None` 用缺省说明。
    fn instructions(&self) -> Option<String> {
        None
    }
    /// 只列可对外暴露的工具，不得包含用户接入的外部 MCP（`includeMcp=false`）。
    fn listTools(&self, context: CallContext) -> SourceFuture<'_, ListToolsResult>;
    /// 参数校验与执行失败写进结果的 `isError`；`Err` 只表示协议错误，例如工具不存在或已停用。
    fn callTool(
        &self,
        name: String,
        arguments: JsonObject,
        context: CallContext,
    ) -> SourceFuture<'_, CallToolResult>;
    fn listResources(&self, context: CallContext) -> SourceFuture<'_, ListResourcesResult>;
    fn readResource(
        &self,
        uri: String,
        context: CallContext,
    ) -> SourceFuture<'_, ReadResourceResult>;
}

/// 将任意工具结果映射为 MCP `CallToolResult`。
pub(crate) fn toMcpCallToolResult(value: Value) -> CallToolResult {
    if let Some(obj) = value.as_object()
        && let Some(contentArr) = obj.get("content").and_then(Value::as_array)
    {
        let mut blocks = Vec::with_capacity(contentArr.len());
        for part in contentArr {
            match part["type"].as_str() {
                Some("text") => {
                    blocks.push(ContentBlock::text(
                        part["text"].as_str().unwrap_or_default(),
                    ));
                }
                Some("image") => {
                    let data = part["data"].as_str().unwrap_or_default();
                    let mime = part["mimeType"].as_str().unwrap_or("image/png");
                    blocks.push(ContentBlock::image(data, mime));
                }
                _ => {
                    blocks.push(ContentBlock::text(part.to_string()));
                }
            }
        }
        let isError = obj.get("isError").and_then(Value::as_bool);
        let structured = obj
            .get("structuredContent")
            .cloned()
            .or_else(|| obj.get("details").map(|d| json!({ "details": d })));
        let mut res = if isError == Some(true) {
            CallToolResult::error(blocks)
        } else {
            CallToolResult::success(blocks)
        };
        res.structured_content = structured;
        return res;
    }
    let text = match &value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let structured = match &value {
        Value::Object(_) => value,
        other => json!({ "result": other }),
    };
    let mut res = CallToolResult::success(vec![ContentBlock::text(text)]);
    res.structured_content = Some(structured);
    res
}
