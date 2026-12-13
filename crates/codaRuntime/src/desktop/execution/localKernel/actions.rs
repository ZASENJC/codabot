//! 只出现在宿主启动的本机单聊内核中。检索声明不展开整份工具表，执行仍需本轮的真实绑定和权限票据。
use super::*;
use crate::{
    approval::{ToolCall, redactSecrets},
    mcpServer::{CallContext, SourceFuture, ToolSource, toMcpCallToolResult},
};
use rmcp::{
    ErrorData,
    model::{
        CallToolResult, JsonObject, ListResourcesResult, ListToolsResult, ReadResourceResult, Tool,
    },
};

pub(super) struct Actions {
    pub catalog: catalog::OpenedCatalog,
    pub exec: Weak<Execution>,
    pub cancel: CancellationToken,
    pub gate: tokio::sync::Mutex<()>,
    pub user: std::sync::OnceLock<String>,
}

impl Drop for Actions {
    fn drop(&mut self) {
        self.catalog.approval.close();
    }
}

fn section(name: &str) -> &'static str {
    if name == "news" {
        "news"
    } else if crate::tools::isScienceModuleTool(name) {
        "science"
    } else if name == "harnessProject" || name.starts_with("vps") {
        "harness"
    } else if name.starts_with("workspace")
        || name.starts_with("ws")
        || matches!(
            name,
            "getDocument"
                | "writeDocument"
                | "openDocument"
                | "workbench"
                | "openInHarness"
                | "listProjects"
                | "switchPanel"
                | "openInWorkspace"
        )
    {
        "work"
    } else if matches!(name, "appOperation" | "listAppOperations") {
        "app"
    } else {
        "bot"
    }
}

impl Actions {
    fn catalogPage(&self, args: JsonObject) -> Result<Value> {
        ensure!(
            args.keys()
                .all(|k| matches!(k.as_str(), "query" | "name" | "offset")),
            "查询参数无效"
        );
        let mut input = Value::Object(args);
        let exact = input["name"].as_str().unwrap_or("");
        let query = input["query"].as_str().unwrap_or("").trim().to_lowercase();
        let start = input["offset"].as_u64().unwrap_or_default() as usize;
        ensure!(
            query.len() <= 512 && exact.len() <= 160 && start <= 4096,
            "超出查询范围"
        );
        let mut found = vec![];
        let mut single = None;
        for item in self.catalog.tools.iterDescriptors() {
            let name = item["name"].as_str().unwrap_or_default();
            if !exact.is_empty() {
                if name == exact {
                    return Ok(json!({"tool":item}));
                }
                continue;
            }
            let label = item["label"].as_str().unwrap_or_default();
            let group = section(name);
            let description = item["description"].as_str().unwrap_or_default();
            if !query.is_empty()
                && !format!("{group} {name} {label} {description}")
                    .to_lowercase()
                    .contains(&query)
            {
                continue;
            }
            single = Some(item);
            found.push(json!({"name":name,"module":group,"label":label,"summary":description.chars().take(100).collect::<String>()}));
        }
        let count = found.len();
        if count == 1 && start == 0 && !query.is_empty() {
            return Ok(json!({"total":1,"tool":single}));
        }
        input = json!({"total":count,"tools":found.into_iter().skip(start).take(20).collect::<Vec<_>>()});
        if start + 20 < count {
            input["nextOffset"] = json!(start + 20);
        }
        Ok(input)
    }

    async fn run(&self, mut args: JsonObject, cancel: CancellationToken) -> Result<Value> {
        let name = args
            .remove("name")
            .and_then(|v| v.as_str().map(str::to_owned))
            .context("缺少工具名称")?;
        let params = args.remove("arguments").unwrap_or_else(|| json!({}));
        ensure!(args.is_empty() && params.is_object(), "工具参数必须为对象");
        let item = self
            .catalog
            .tools
            .iterDescriptors()
            .find(|t| t["name"] == name)
            .context("当前角色未提供该工具")?;
        let label = item["label"].as_str().map(str::to_owned);
        let _guard = self.gate.lock().await;
        ensure!(!cancel.is_cancelled(), "本次操作已取消");
        let user = self.user.get().context("消息尚未提交")?;
        let exec = self.exec.upgrade().context("对话已结束")?;
        exec.withDirectHistory(|h| {
            h.work()?
                .recoveryGate(h.leaf())?
                .checkReplay(&name, &params)?;
            Ok(())
        })?;
        let id = Uuid::new_v4().to_string();
        let call = ToolCall {
            toolCallId: id.clone(),
            name: name.clone(),
            label,
            revision: self.catalog.tools.revision,
            params,
        };
        let frame = |status: &str| json!({"type":"tool","blockId":id,"tool":{"id":id,"name":name,"args":redactSecrets(&call.params),"status":status}});
        exec.send(frame("running"))?;
        let onUpdate = frame("running");
        let weak = self.exec.clone();
        let result = self
            .catalog
            .tools
            .moduleCall(
                &self.catalog.approval,
                call.clone(),
                cancel.clone(),
                || {
                    exec.withDirectHistoryMut(|h| {
                        Ok(h.beginModule(user, &id, &name, &call.params)?)
                    })
                },
                || exec.withDirectHistoryMut(|h| Ok(h.finishModule(user, &id)?)),
                Arc::new(move |part| {
                    if let Some(exec) = weak.upgrade() {
                        let mut event = onUpdate.clone();
                        event["tool"]["details"] = redactSecrets(&part.details.0);
                        let _ = exec.send(event);
                    }
                }),
            )
            .await;
        let success = result.as_ref().is_ok_and(|r| r.is_error != Some(true));
        let mut event = frame(if success { "success" } else { "error" });
        if let Ok(result) = &result {
            event["tool"]["details"] = result.details.0.clone();
            event["tool"]["result"] = json!(
                result
                    .content
                    .iter()
                    .filter_map(
                        |c| if let coda_contracts::KernelContent::Text { text } = c {
                            Some(text.as_str())
                        } else {
                            None
                        }
                    )
                    .collect::<Vec<_>>()
                    .join("\n")
                    .chars()
                    .take(4000)
                    .collect::<String>()
            );
        }
        let _ = exec.send(event);
        let result = result?;
        Ok(serde_json::to_value(result)?)
    }
}

impl ToolSource for Actions {
    fn instructions(&self) -> Option<String> {
        Some("Coda 模块功能：用 findCodaTools 查找。唯一匹配已包含参数定义，可直接用 callCodaTool。若匹配多个，用 name 取选中工具的参数。不得代替主人回答授权，操作失败时先核对执行结果。".into())
    }
    fn listTools(&self, _: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            let spec = |name, desc, properties: Value, required: Vec<&str>| {
                let value = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
                Tool::new(
                    name,
                    desc,
                    Arc::new(value.as_object().cloned().unwrap_or_default()),
                )
            };
            Ok(ListToolsResult {
                tools: vec![
                    spec(
                        "findCodaTools",
                        "搜索当前 Bot 可用的工具和模块，query 支持 work、harness、science、news、app、bot 或关键词。唯一匹配时直接返回完整参数，也可指定 name。",
                        json!({"name":{"type":"string"},"query":{"type":"string"},"offset":{"type":"integer","minimum":0}}),
                        vec![],
                    ).with_annotations(rmcp::model::ToolAnnotations::new().read_only(true).open_world(false)),
                    spec(
                        "callCodaTool",
                        "按工具名和已查询的参数调用 Coda 模块，调用遵守本轮授权。",
                        json!({"name":{"type":"string"},"arguments":{"type":"object","additionalProperties":true}}),
                        vec!["name", "arguments"],
                    ),
                ],
                ..Default::default()
            })
        })
    }
    fn callTool(
        &self,
        name: String,
        args: JsonObject,
        context: CallContext,
    ) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            let gone = || ErrorData::invalid_params("本次工具授权已结束", None);
            if self.cancel.is_cancelled() || context.ended.is_cancelled() {
                return Err(gone());
            }
            let value = match name.as_str() {
                "findCodaTools" => self.catalogPage(args),
                "callCodaTool" => {
                    let cancel = self.cancel.child_token();
                    let _drop = cancel.clone().drop_guard();
                    tokio::select! {biased;
                        _=cancel.cancelled()=>return Err(gone()),
                        _=context.ended.cancelled()=>return Err(gone()),
                        result=self.run(args,cancel.clone())=>result,
                    }
                }
                _ => return Err(ErrorData::invalid_params("未登记的 Coda 工具", None)),
            };
            Ok(toMcpCallToolResult(value.unwrap_or_else(|e|json!({"isError":true,"content":[{"type":"text","text":redactSecrets(&json!(e.to_string()))}]}))))
        })
    }
    fn listResources(&self, _: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async { Ok(ListResourcesResult::default()) })
    }
    fn readResource(&self, _: String, _: CallContext) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async { Err(ErrorData::resource_not_found("无可读资源", None)) })
    }
}
