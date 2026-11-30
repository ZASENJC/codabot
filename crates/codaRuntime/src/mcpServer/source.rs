//! 对外 MCP 的工具与资源来源（桌面缺省由 `registry::mcpSource::NativeMcpSource` 提供）。
use rmcp::{
    ErrorData,
    model::{CallToolResult, JsonObject, ListResourcesResult, ListToolsResult, ReadResourceResult},
};
use std::{future::Future, pin::Pin};

pub type SourceFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, ErrorData>> + Send + 'a>>;

#[derive(Clone)]
pub struct CallContext {
    /// 本次请求的语言，来源按它翻译错误文案。
    pub locale: String,
    pub sessionId: String,
}

/// 丢弃返回的 future 即取消：实现须让在途工作随之中止，且不得补发或重试。
pub trait ToolSource: Send + Sync {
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
