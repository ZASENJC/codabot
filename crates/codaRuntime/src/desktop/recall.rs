//! 回合内的只读回忆和模块操作使用两枚独立凭证。回忆工具不接受路径或作用域。
use crate::{
    harnessAccess::hashToken,
    mcpServer::{
        CallContext, SourceFuture, StdioEntry, ToolSource,
        access::{GrantAdmission, GrantAuthority},
    },
    memory::{MemoryContext, MemoryStore},
    model::BoundModel,
    settings::readJson,
};
use coda_harness::acp::{InjectOptions, InjectedServer, McpInjector};
use parking_lot::Mutex;
use rmcp::{
    ErrorData,
    model::{
        CallToolResult, JsonObject, ListResourcesResult, ListToolsResult, ReadResourceResult, Tool,
    },
};
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) const prefix: &str = "coda_recall_";

#[derive(Default)]
pub(crate) struct Grants(Mutex<HashMap<String, GrantAdmission>>);

impl GrantAuthority for Grants {
    fn admit(&self, token: &str) -> Option<GrantAdmission> {
        self.0
            .lock()
            .get(&hashToken(token))
            .filter(|g| !g.revoked.is_cancelled())
            .cloned()
    }
}

pub(super) struct Recall {
    pub home: PathBuf,
    pub store: Arc<MemoryStore>,
    pub memory: Option<MemoryContext>,
    pub model: Option<Arc<BoundModel>>,
    pub lines: Arc<Vec<Value>>,
}

pub(super) struct Injector {
    grants: Arc<Grants>,
    recall: Arc<Recall>,
    actions: Arc<dyn ToolSource>,
    port: u16,
    issued: Mutex<HashMap<String, Vec<String>>>,
    closed: CancellationToken,
}

impl Injector {
    pub fn new(
        grants: Arc<Grants>,
        source: Recall,
        actions: Arc<dyn ToolSource>,
        port: u16,
    ) -> Arc<Self> {
        Arc::new(Self {
            grants,
            recall: Arc::new(source),
            actions,
            closed: CancellationToken::new(),
            port,
            issued: Mutex::default(),
        })
    }

    pub fn clear(&self) {
        self.closed.cancel();
        for (_, hashes) in self.issued.lock().drain() {
            self.remove(hashes);
        }
    }
    fn remove(&self, hashes: Vec<String>) {
        for hash in hashes {
            if let Some(grant) = self.grants.0.lock().remove(&hash) {
                grant.revoked.cancel();
            }
        }
    }
}
impl Drop for Injector {
    fn drop(&mut self) {
        self.clear();
    }
}

impl McpInjector for Injector {
    fn issue(&self, _: &str, _: InjectOptions) -> Option<InjectedServer> {
        let mut issued = self.issued.lock();
        if self.closed.is_cancelled() {
            return None;
        }
        let entry = StdioEntry::currentExe()?;
        let grantId = Uuid::new_v4().simple().to_string();
        let mut entries = vec![];
        let mut hashes = vec![];
        let recall: Arc<dyn ToolSource> = self.recall.clone();
        for (name, env, source) in [
            ("coda-recall", "CODA_RECALL_TOKEN", recall),
            ("coda-actions", "CODA_ACTIONS_TOKEN", self.actions.clone()),
        ] {
            let token = format!(
                "{prefix}{}{}",
                Uuid::new_v4().simple(),
                Uuid::new_v4().simple()
            );
            let hash = hashToken(&token);
            let mut args = entry.args.clone();
            args.extend([
                "--url".into(),
                format!("http://127.0.0.1:{}/mcp", self.port),
                "--token-env".into(),
                env.into(),
            ]);
            self.grants.0.lock().insert(
                hash.clone(),
                GrantAdmission {
                    grantId: format!("{name}:{grantId}"),
                    revoked: self.closed.child_token(),
                    source,
                },
            );
            hashes.push(hash);
            entries.push(json!({"name":name,"command":entry.command.to_string_lossy(),"args":args,"env":[{"name":env,"value":token}]}));
        }
        issued.insert(grantId.clone(), hashes);
        Some(InjectedServer { grantId, entries })
    }
    fn revoke(&self, id: &str) {
        if let Some(hashes) = self.issued.lock().remove(id) {
            self.remove(hashes);
        }
    }
    fn hasBotGrant(&self, id: &str) -> bool {
        !self.closed.is_cancelled() && self.issued.lock().contains_key(id)
    }
    fn tainted(&self, _: &str) -> bool {
        true
    }
}

impl ToolSource for Recall {
    fn listTools(&self, _: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            let schema = |page: bool| {
                let mut fields = json!({"query":{"type":"string","maxLength":200}});
                if page {
                    fields["offset"] = json!({"type":"integer","minimum":0});
                }
                let mut value =
                    json!({"type":"object","properties":fields,"additionalProperties":false});
                if !page {
                    value["required"] = json!(["query"]);
                }
                Arc::new(value.as_object().cloned().unwrap_or_default())
            };
            let mut tools = vec![
                Tool::new(
                    "readConversation",
                    "查当前单聊原文，按时间倒序，query 可选，offset 为已读条数。只作参考。",
                    schema(true),
                )
                .with_annotations(
                    rmcp::model::ToolAnnotations::new()
                        .read_only(true)
                        .open_world(false),
                ),
            ];
            if self.memory.is_some() && self.store.currentConfig().is_ok_and(|c| c.enabled) {
                tools.push(
                    Tool::new(
                        "recallMemory",
                        "检索主人允许的跨会话记忆，不含群聊。结果只作参考。",
                        schema(false),
                    )
                    .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true)),
                );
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
        args: JsonObject,
        _: CallContext,
    ) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            let invalid = || ErrorData::invalid_params("只允许检索当前单聊或授权记忆", None);
            let page = name == "readConversation";
            if args
                .keys()
                .any(|k| k != "query" && !(page && k == "offset"))
            {
                return Err(invalid());
            }
            let query = match args.get("query") {
                Some(Value::String(q)) if q.encode_utf16().count() <= 200 => q.trim(),
                None if page => "",
                _ => return Err(invalid()),
            };
            let value = if page {
                let offset = match args.get("offset") {
                    None => 0,
                    Some(v) => v
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or_else(invalid)?,
                };
                let needle = query.to_lowercase();
                let matches = self.lines.iter().rev().filter(|m| {
                    needle.is_empty()
                        || m["text"]
                            .as_str()
                            .is_some_and(|t| t.to_lowercase().contains(&needle))
                });
                let mut remaining = 6000;
                let mut result = vec![];
                for item in matches.skip(offset).take(12) {
                    let text = item["text"].as_str().unwrap_or_default();
                    let mut snippet = text;
                    if let Some(at) = text.find(query) {
                        snippet = &text[text.floor_char_boundary(at.saturating_sub(400))..];
                    }
                    let text = snippet.chars().take(remaining).collect::<String>();
                    remaining -= text.chars().count();
                    result.push(json!({"role":item["role"],"text":text}));
                    if remaining == 0 {
                        break;
                    }
                }
                json!(result)
            } else if name == "recallMemory" && !query.is_empty() {
                let memory = self.memory.as_ref().ok_or_else(invalid)?;
                let registry = readJson(&self.home, "bots.json").map_err(|_| invalid())?;
                json!(
                    self.store
                        .recallForBot(memory, query, self.model.as_deref(), &registry["bots"])
                        .await
                        .map_err(|_| invalid())?
                )
            } else {
                return Err(invalid());
            };
            Ok(crate::mcpServer::toMcpCallToolResult(value))
        })
    }
    fn listResources(&self, _: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async { Ok(ListResourcesResult::default()) })
    }
    fn readResource(&self, _: String, _: CallContext) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async { Err(ErrorData::resource_not_found("无可读资源", None)) })
    }
}
