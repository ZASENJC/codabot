//! rmcp 的服务端处理器。能力范围与旧实现一致：只有工具与资源。
use super::source::{CallContext, ToolSource};
use rmcp::{ErrorData, RoleServer, ServerHandler, model::*, service::RequestContext};
use std::{borrow::Cow, sync::Arc};
use tokio_util::sync::CancellationToken;

const instructions: &str = "先调用 getAppState 获取连接和工作区；从 tools/list 读取当前工具参数。业务工具使用 {target: {connectionId, directory}, args: {...}}。工作台与节点必须使用实时工具，禁止直接修改工作台 JSON。通过 resources/list 发现全局技能和附属资料，再以返回的 URI 调用 resources/read 读取最新内容。";
const protocolVersions: [&str; 5] = [
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];

pub(super) fn supportedVersions() -> &'static [&'static str] {
    &protocolVersions
}

/// 随请求消息带进处理器的宿主信息，客户端无法伪造。
#[derive(Clone)]
pub(super) struct Admission {
    pub locale: String,
    pub epoch: CancellationToken,
}

#[derive(Clone)]
pub(super) struct Handler {
    pub source: Arc<dyn ToolSource>,
    pub sessionId: String,
    /// 会话结束令牌。
    pub ended: CancellationToken,
}

impl Handler {
    fn admit(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Result<(CallContext, CancellationToken), ErrorData> {
        let admission = context
            .extensions
            .get::<Admission>()
            .ok_or_else(|| ErrorData::internal_error("请求缺少入口信息", None))?;
        Ok((
            CallContext {
                locale: admission.locale.clone(),
                sessionId: self.sessionId.clone(),
                ended: self.ended.clone(),
            },
            admission.epoch.clone(),
        ))
    }
}

fn unknownMethod() -> ErrorData {
    ErrorData::new(ErrorCode::METHOD_NOT_FOUND, "Method not found", None)
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        let mut capabilities = ServerCapabilities::default();
        capabilities.tools = Some(
            serde_json::from_value(serde_json::json!({"listChanged":false})).expect("固定能力声明"),
        );
        capabilities.resources = Some(
            serde_json::from_value(serde_json::json!({"subscribe":false,"listChanged":false}))
                .expect("固定能力声明"),
        );
        let mut info = ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("coda", "0.0.0"))
            .with_instructions(self.source.instructions().unwrap_or_else(|| instructions.to_owned()));
        info.protocol_version = ProtocolVersion::V_2025_11_25;
        info
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        protocolVersions
            .iter()
            .filter_map(|v| serde_json::from_value(serde_json::json!(v)).ok())
            .collect::<Vec<_>>()
            .into()
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let (call, _) = self.admit(&context)?;
        tokio::select! {
            _ = context.ct.cancelled() => Err(ErrorData::internal_error("This operation was aborted", None)),
            result = self.source.listTools(call) => result,
        }
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let (call, epoch) = self.admit(&context)?;
        let aborted = || {
            let result =
                CallToolResult::error(vec![ContentBlock::text("This operation was aborted")]);
            Ok(CallToolResponse::Complete(result))
        };
        if epoch.is_cancelled() {
            return aborted();
        }
        let arguments = request.arguments.unwrap_or_default();
        tokio::select! {
            biased;
            _ = context.ct.cancelled() => aborted(),
            // 凭证更换或关闭开关：丢弃来源 future，让在途调用中止。
            _ = epoch.cancelled() => aborted(),
            result = self.source.callTool(request.name.into_owned(), arguments, call) => result.map(CallToolResponse::Complete),
        }
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let (call, _) = self.admit(&context)?;
        tokio::select! {
            _ = context.ct.cancelled() => Err(ErrorData::internal_error("This operation was aborted", None)),
            result = self.source.listResources(call) => result,
        }
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let (call, _) = self.admit(&context)?;
        tokio::select! {
            _ = context.ct.cancelled() => Err(ErrorData::internal_error("This operation was aborted", None)),
            result = self.source.readResource(request.uri, call) => result
                .map(ReadResourceResponse::Complete)
                // 旧实现面向无状态协议之前的版本，把「资源不存在」编码为参数错误。
                .map_err(|mut error| {
                    if error.code == ErrorCode::RESOURCE_NOT_FOUND {
                        error.code = ErrorCode::INVALID_PARAMS;
                    }
                    error
                }),
        }
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(ListResourceTemplatesResult::default())
    }

    // 未声明的能力一律按旧实现答「方法不存在」，不使用 rmcp 的空结果缺省。
    async fn discover(
        &self,
        _context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        Err(unknownMethod())
    }
    async fn complete(
        &self,
        _request: CompleteRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CompleteResult, ErrorData> {
        Err(unknownMethod())
    }
    // 仍要覆盖已弃用的日志方法，才能保持旧实现的错误文案。
    #[allow(deprecated)]
    async fn set_level(
        &self,
        _request: SetLevelRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Err(unknownMethod())
    }
    async fn get_prompt(
        &self,
        _request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        Err(unknownMethod())
    }
    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Err(unknownMethod())
    }
    #[allow(deprecated)]
    async fn subscribe(
        &self,
        _request: SubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Err(unknownMethod())
    }
    #[allow(deprecated)]
    async fn unsubscribe(
        &self,
        _request: UnsubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Err(unknownMethod())
    }
    async fn on_custom_request(
        &self,
        request: CustomRequest,
        _context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, ErrorData> {
        // 已知方法落到这里说明参数不符合协议。
        let known = [
            "initialize",
            "ping",
            "tools/list",
            "tools/call",
            "resources/list",
            "resources/read",
            "resources/templates/list",
        ];
        Err(if known.contains(&request.method.as_str()) {
            ErrorData::invalid_params(format!("Invalid params for {}", request.method), None)
        } else {
            unknownMethod()
        })
    }
}
