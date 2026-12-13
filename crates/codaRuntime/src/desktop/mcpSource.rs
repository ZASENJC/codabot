//! 对外 MCP 的协议入口。列举与调用各自重建清单，目标和权限仅在本次调用内有效。
mod control;
#[cfg(feature = "science")]
mod science;
mod workspace;

use super::DesktopHost;
#[cfg(feature = "work")]
use crate::profile::Workbench;
#[cfg(feature = "science")]
use crate::science::toolBridge::isScienceToolName;
use crate::{
    mcpServer::{CallContext, SourceFuture, ToolSource},
    profile::{Entry, Platform, Profile},
    registry::{
        control::PageControl,
        mcpSource::{McpCatalog, McpCatalogListing, McpFeatures, McpPlugin},
        mcpTarget::McpTarget,
        skills::{listSkillResources, readSkillResource},
        tools::{executeRuntimeInfo, wrapMcpSchema},
    },
    tools::{Registration, RunTarget, Source},
};
use anyhow::Result;
use coda_kernel::embedded::CancellationToken;
use rmcp::{
    ErrorData,
    model::{
        CallToolResult, ContentBlock, JsonObject, ListResourcesResult, ListToolsResult,
        ReadResourceResult, Tool,
    },
};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use uuid::Uuid;

/// 已通过参数校验的单次调用。目录、页面和租约由具体操作按需解析。
struct McpCall<'a> {
    name: &'a str,
    args: Value,
    target: McpTarget<'a>,
    sessionId: &'a str,
    cancel: &'a CancellationToken,
}

impl McpCall<'_> {
    fn runTarget(&self) -> RunTarget {
        RunTarget {
            sessionId: format!("mcp:{}", self.sessionId),
            runId: Uuid::new_v4().to_string(),
        }
    }
}

/// 列举时为全部工具生成参数结构，执行时只为本次命中的注册生成。两处使用同一份包装规则。
fn inputSchema(tool: &Registration) -> Result<Value> {
    let raw = serde_json::to_value(&tool.descriptor.parameters)?;
    Ok(if tool.name() == "getAppState" {
        raw
    } else {
        wrapMcpSchema(&raw)
    })
}

struct NativeMcpSource {
    desktop: Arc<DesktopHost>,
    pageControl: Arc<PageControl>,
    catalog: McpCatalog,
}

impl DesktopHost {
    /// 不单独传递目录、插件或页面连接，避免列举与执行落到不同宿主。
    pub fn mcpSource(self: &Arc<Self>) -> Option<(Arc<dyn ToolSource>, Arc<PageControl>)> {
        let pageControl = self.pageControl.clone()?;
        let source = Arc::new(NativeMcpSource {
            desktop: self.clone(),
            pageControl: pageControl.clone(),
            catalog: McpCatalog::default(),
        });
        Some((source, pageControl))
    }
}

impl NativeMcpSource {
    async fn assembleListing(&self) -> Result<McpCatalogListing> {
        let host = &self.desktop;
        let conf = host.settings()?;
        let (workbench, science) = host.moduleStates(&conf)?;
        let profile =
            Profile::new(Platform::Desktop, Entry::Mcp, workbench, false).withScience(science);
        self.catalog
            .assembleListing(
                &host.data,
                host.bundleTools.as_deref(),
                host.plugins.as_ref(),
                &profile,
                &conf,
                McpFeatures {
                    nativeMedia: host.nativeMedia().is_some(),
                    #[cfg(feature = "harness")]
                    harnessProjects: host.operationRouter().and_then(|router| router.enter().ok())
                        .is_some_and(|active| active.target.harnessAvailable()),
                },
            )
            .await
    }

    fn appState(&self, listing: &McpCatalogListing) -> Result<Value, String> {
        let workspaceRoot = self.desktop.data.join("workspaces");
        std::fs::create_dir_all(&workspaceRoot)
            .map_err(|e| format!("无法准备工作区根目录：{e}"))?;
        let mut out = json!({"connections":self.pageControl.listConnections(),"workspaceRoot":workspaceRoot.to_string_lossy()});
        if let Some(err) = &listing.selected.pluginError {
            out["pluginError"] = json!(err.message);
        }
        Ok(out)
    }

    #[cfg(any(feature = "news", feature = "harness"))]
    async fn moduleTool(
        &self,
        call: McpCall<'_>,
        executor: impl crate::driver::ApprovedExecutor,
    ) -> Result<Value, String> {
        use crate::registry::mcpSource::{McpScope, makeMcpApprovedCall};
        let roots = self.desktop.catalogRoots();
        let conf = roots.conf().map_err(|e| e.to_string())?;
        let review = roots
            .mcpReview(&self.desktop.data, &conf)
            .map_err(|e| e.to_string())?;
        let (_guard, approved) = makeMcpApprovedCall(
            self.catalog.policy().map_err(|e| e.to_string())?,
            review,
            call.runTarget(),
            call.name,
            call.args,
            McpScope::Tool(crate::profile::ScienceState::Missing),
            call.cancel,
        )
        .await
        .map_err(|e| e.to_string())?;
        let result = executor
            .execute(approved, call.cancel.clone(), Arc::new(|_| {}))
            .await
            .map_err(|e| e.to_string())?;
        serde_json::to_value(result).map_err(|e| e.to_string())
    }

    async fn executeListed(
        &self,
        listing: &McpCatalogListing,
        tool: &Registration,
        plugin: Option<&McpPlugin>,
        arguments: JsonObject,
        context: &CallContext,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let mut input = Value::Object(arguments);
        let schema = inputSchema(tool).map_err(|e| e.to_string())?;
        if let Ok(validator) = jsonschema::draft7::new(&schema) {
            validator.validate(&input).map_err(|err| err.to_string())?;
        }
        if tool.name() == "getAppState" {
            return self.appState(listing);
        }
        // 借用 target，移出 args，避免复制整个请求及其大字段。
        let args = input.get_mut("args").map(Value::take).unwrap_or_default();
        let target = McpTarget::new(&self.pageControl, &input["target"]);
        if let Some(id) = target.connectionId
            && Uuid::parse_str(id).is_err()
        {
            return Err("target.connectionId 必须是有效的 UUID".into());
        }
        if !args.is_object() {
            return Err("缺少有效的 args 对象".into());
        }
        let call = McpCall {
            name: tool.name(),
            args,
            target,
            sessionId: &context.sessionId,
            cancel,
        };
        match call.name {
            "openProject" | "getSettings" | "updateSettings" => {
                self.pageAction(call, listing.workbench).await
            }
            "switchPanel" | "getDocument" | "openDocument" | "writeDocument" => {
                self.document(call, listing.workbench).await
            }
            #[cfg(feature = "news")]
            "news" => {
                let executor = crate::registry::operations::news::News {
                    router: self.desktop.operationRouter().ok_or("应用操作路由尚未就绪")?,
                    source: crate::request::RequestSource::Local,
                };
                self.moduleTool(call, executor).await
            }
            #[cfg(feature = "harness")]
            "harnessProject" => {
                use crate::registry::operations::harness::{Project, Scope};
                let target = call.target.workspace()?;
                let executor = Project {
                    router: self.desktop.operationRouter().ok_or("应用操作路由尚未就绪")?,
                    scope: Scope::Workspace(target.directory),
                    permit: None,
                };
                self.moduleTool(call, executor).await
            }
            "runtimeInfo" => {
                call.target.workspace()?;
                let info = executeRuntimeInfo();
                Ok(json!({
                    "content": [{ "type": "text", "text": info.to_string() }],
                    "details": info
                }))
            }
            "listAppOperations" | "appOperation" => self.operation(call).await,
            "runTeam" | "runAgent" => self.run(call, listing).await,
            #[cfg(feature = "science")]
            name if isScienceToolName(name) => self.science(call).await,
            "read" | "write" | "edit" | "ls" | "glob" | "grep" | "workspaceFiles"
                if plugin.is_none() =>
            {
                self.files(call).await
            }
            _ => {
                if let (Some(plugin), Some(runtime)) = (plugin, &self.desktop.plugins) {
                    return self.plugin(call, plugin, runtime, listing.workbench).await;
                }
                if matches!(&tool.source, Source::Plugin(id) if id == "mediaGeneration")
                    && let Some(tasks) = self.desktop.nativeMedia()
                {
                    return self.media(call, tasks).await;
                }
                Err("工具已禁用，或缺少原生执行器，请重新读取工具列表".into())
            }
        }
    }
}

impl ToolSource for NativeMcpSource {
    fn listTools(&self, _context: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            let listing = self
                .assembleListing()
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
            let mut tools = Vec::with_capacity(listing.selected.tools.len());
            for item in listing.selected.tools {
                let schema = inputSchema(&item)
                    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
                let mut schemaObj = match schema {
                    Value::Object(map) => map,
                    _ => Map::new(),
                };
                schemaObj.insert("type".into(), json!("object"));
                tools.push(Tool::new(
                    String::from(item.descriptor.name),
                    item.descriptor.description,
                    Arc::new(schemaObj),
                ));
            }
            Ok(ListToolsResult {
                tools,
                ..Default::default()
            })
        })
    }

    fn callTool(
        &self,
        name: String,
        arguments: JsonObject,
        context: CallContext,
    ) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            // future 被丢弃即取消在途工具调用。
            let cancel = CancellationToken::new();
            let _cancelOnDrop = cancel.clone().drop_guard();

            let mut listing = self
                .assembleListing()
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
            let Some(tool) = listing.selected.tools.iter().find(|t| t.name() == name) else {
                return Err(ErrorData::invalid_params(
                    format!("工具不存在或已停用：{name}"),
                    None,
                ));
            };

            // 长任务和故障回退都不能延长无关插件的寿命。
            let plugin = match &tool.source {
                Source::Plugin(id) => listing.bindings.remove(id),
                _ => None,
            };
            listing.bindings.clear();
            // 只有未找到工具属于协议错误。参数和执行错误按 MCP 约定写入工具结果。
            match self
                .executeListed(
                    &listing,
                    tool,
                    plugin.as_ref(),
                    arguments,
                    &context,
                    &cancel,
                )
                .await
            {
                Ok(value) => Ok(crate::mcpServer::toMcpCallToolResult(value)),
                Err(msg) => Ok(CallToolResult::error(vec![ContentBlock::text(msg)])),
            }
        })
    }

    fn listResources(&self, _context: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async move {
            let data = self.desktop.data.clone();
            #[cfg_attr(not(feature = "work"), allow(unused_mut))]
            let mut result = tokio::task::spawn_blocking(move || listSkillResources(&data))
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))??;
            #[cfg(feature = "work")]
            if self.desktop.workbench().unwrap_or(Workbench::Missing) != Workbench::Missing {
                let mut res = rmcp::model::Resource::new(
                    "coda://workspace/ops-kb-skill",
                    "workspace/ops-kb-skill",
                );
                res.description =
                    Some("Coda for Work 运维知识库提案规范、格式模板与脱敏红线".into());
                res.mime_type = Some("text/markdown".into());
                result.resources.push(res);
            }
            Ok(result)
        })
    }

    fn readResource(
        &self,
        uri: String,
        _context: CallContext,
    ) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async move {
            #[cfg(feature = "work")]
            if uri == "coda://workspace/ops-kb-skill" {
                if self.desktop.workbench().unwrap_or(Workbench::Missing) == Workbench::Missing {
                    return Err(ErrorData::resource_not_found(
                        "Coda for Work 模块尚未下载或已删除",
                        None,
                    ));
                }
                return Ok(rmcp::model::ReadResourceResult::new(vec![
                    rmcp::model::ResourceContents::TextResourceContents {
                        uri,
                        mime_type: Some("text/markdown".into()),
                        text: coda_work::opsKbSkillMarkdown().to_owned(),
                        meta: None,
                    },
                ]));
            }
            let data = self.desktop.data.clone();
            tokio::task::spawn_blocking(move || readSkillResource(&data, &uri))
                .await
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        })
    }
}
