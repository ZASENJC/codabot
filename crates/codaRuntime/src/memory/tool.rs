use super::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Read,
    Save,
    Nickname,
    Add,
    Search,
    Update,
    Invalidate,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    action: Action,
    content: Option<String>,
    revision: Option<String>,
    nickname: Option<String>,
    scope: Option<MemoryScope>,
    pinned: Option<bool>,
    query: Option<String>,
    id: Option<String>,
    reason: Option<String>,
}
fn bad(message: &str) -> MemoryError {
    MemoryError::new(400, message)
}

impl Args {
    fn parse(value: Value) -> MemoryResult<Self> {
        // Zod 的 optional 只允许缺省，不接受显式 null。
        if value
            .as_object()
            .is_some_and(|obj| obj.values().any(Value::is_null))
        {
            return Err(bad("记忆工具参数不能为 null"));
        }
        let mut args: Self =
            serde_json::from_value(value).map_err(|e| bad(&format!("记忆工具参数无效：{e}")))?;
        if args.content.as_deref().is_some_and(|s| jsLength(s) > 20000) {
            return Err(bad("content 最多 20000 字"));
        }
        if args.query.as_deref().is_some_and(|s| jsLength(s) > 200) {
            return Err(bad("query 最多 200 字"));
        }
        if args.revision.as_deref().is_some_and(|s| {
            s.len() != 64
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        }) {
            return Err(bad("无效的 revision"));
        }
        if args.id.as_deref().is_some_and(|s| {
            s.len() != 36
                || !Uuid::parse_str(s).is_ok_and(|id| {
                    id.is_nil()
                        || s == "ffffffff-ffff-ffff-ffff-ffffffffffff"
                        || (id.hyphenated().to_string().eq_ignore_ascii_case(s)
                            && id.get_variant() == uuid::Variant::RFC4122
                            && (1..=8).contains(&id.get_version_num()))
                })
        }) {
            return Err(bad("无效的记忆 id"));
        }
        if let Some(value) = &mut args.nickname {
            *value = jsTrim(value).to_owned();
            if jsLength(value) > 32 || value.contains(['\r', '\n']) {
                return Err(bad("称呼不能换行且最多 32 字"));
            }
        }
        if let Some(value) = &mut args.reason {
            *value = jsTrim(value).to_owned();
            if value.is_empty() || jsLength(value) > 200 {
                return Err(bad("reason 需要 1 到 200 字"));
            }
        }
        Ok(args)
    }
}

impl MemoryContext {
    /// 与旧记忆工具共用的模型可见声明；本轮实际可写范围由宿主绑定。
    pub fn descriptor(&self) -> Value {
        let writable: Vec<_> = self.write.iter().map(|(scope, _)| scope.name()).collect();
        let writable = if writable.is_empty() {
            "无".to_owned()
        } else {
            writable.join("、")
        };
        serde_json::from_str(&include_str!("toolDescriptor.json").replace("{canWrite}", &writable))
            .expect("内置的记忆工具声明必须是有效 JSON")
    }
}

impl MemoryStore {
    /// context 仅由宿主创建，模型只控制 args；工具审查、注册与调用者的取消由宿主处理。
    pub async fn execute(
        self: &Arc<Self>,
        context: &MemoryContext,
        args: Value,
        embedder: Option<Arc<dyn MemoryEmbedder>>,
    ) -> MemoryResult<Value> {
        {
            let state = self.lock()?;
            state.db()?;
            state.settings.requireEnabled()?;
        }
        let args = Args::parse(args)?;
        let details = match args.action {
            Action::Read => self.readDocument(false)?,
            Action::Save | Action::Nickname => {
                context.key(Some(MemoryScope::Owner)).map_err(|_| {
                    MemoryError::new(
                        403,
                        "这一轮不能改主人的置顶记忆；需要时在回复里说明，等主人在对话里让你记",
                    )
                })?;
                if matches!(args.action, Action::Nickname) {
                    self.saveNickname(
                        args.nickname
                            .as_deref()
                            .ok_or_else(|| bad("设置称呼需要提供 nickname"))?,
                    )?
                } else {
                    let (Some(content), Some(revision)) = (args.content, args.revision) else {
                        return Err(bad("保存记忆需要提供 content 和最近读取的 revision"));
                    };
                    self.saveDocument(&content, &revision, true, false)?
                }
            }
            Action::Search => {
                let (rows, retrieval, degraded) = self
                    .searchHybrid(
                        &context.readable(args.scope),
                        args.query.as_deref().unwrap_or_default(),
                        embedder,
                    )
                    .await?;
                let mut details = json!({ "memories": rows.iter().map(|row| context.show(row)).collect::<Vec<_>>(), "retrieval": retrieval });
                if let Some(reason) = degraded {
                    details["degraded"] = json!(reason);
                }
                details
            }
            _ => {
                let needsIndex = !matches!(args.action, Action::Invalidate);
                let details = self.writeAction(context, &args)?;
                if needsIndex && let Some(embedder) = embedder {
                    self.indexMemories(embedder)?;
                }
                details
            }
        };
        Ok(
            json!({ "content": [{ "type": "text", "text": details.to_string() }], "details": details }),
        )
    }

    fn writeAction(&self, context: &MemoryContext, args: &Args) -> MemoryResult<Value> {
        self.transaction(|db, settings| {
            settings.requireEnabled()?;
            let content = args.content.as_deref().filter(|s| !s.is_empty());
            if matches!(args.action, Action::Add) {
                let pinned = args.pinned.unwrap_or(false);
                if pinned && !context.allowPinned {
                    return Err(MemoryError::new(
                        403,
                        "这一轮来自受限设备，不能新增置顶记忆",
                    ));
                }
                let scope = context.key(args.scope)?;
                let content = content.ok_or_else(|| bad("add 需要提供 content"))?;
                if pinned && args.scope == Some(MemoryScope::Owner) {
                    return Err(bad("主人的置顶记忆在 memory.md 里，用 read 与 save 维护"));
                }
                let row = store::add(db, scope, pinned, context.bind(content), None)?;
                let found =
                    search::limitResults(search::keywordRows(db, &[scope.to_owned()], content, 8)?);
                let similar: Vec<_> = found
                    .iter()
                    .filter(|r| r.id != row.id)
                    .take(3)
                    .map(|r| context.show(r))
                    .collect();
                return Ok(json!({ "added": context.show(&row), "similar": similar }));
            }
            let scopes = context.writable();
            let id = args
                .id
                .as_deref()
                .ok_or_else(|| bad("需要提供 id，请先 search"))?;
            if matches!(args.action, Action::Update) {
                let row = store::update(
                    db,
                    id,
                    &scopes,
                    context.bind(content.ok_or_else(|| bad("update 需要提供新的 content"))?),
                )?;
                Ok(json!({ "updated": context.show(&row) }))
            } else {
                store::invalidate(
                    db,
                    id,
                    &scopes,
                    args.reason
                        .as_deref()
                        .ok_or_else(|| bad("invalidate 需要说明 reason"))?,
                )?;
                Ok(json!({ "invalidated": id }))
            }
        })
    }
}
