use super::search::SearchOptions;
use super::store::HighTierMeta;
use super::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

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

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum TierArg {
    Explicit,
    Durable,
    Ephemeral,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum KindArg {
    Rule,
    Preference,
    Fact,
    Procedure,
    Episode,
}

impl KindArg {
    fn asStr(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::Preference => "preference",
            Self::Fact => "fact",
            Self::Procedure => "procedure",
            Self::Episode => "episode",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    action: Action,
    content: Option<String>,
    revision: Option<String>,
    nickname: Option<String>,
    scope: Option<MemoryScope>,
    tier: Option<TierArg>,
    kind: Option<KindArg>,
    why: Option<String>,
    pinned: Option<bool>,
    query: Option<String>,
    includeCrossSession: Option<bool>,
    includeEphemeral: Option<bool>,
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
        if let Some(value) = &mut args.why {
            *value = jsTrim(value).to_owned();
            if value.is_empty() || jsLength(value) > 200 {
                return Err(bad("why 需要 1 到 200 字"));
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
        let mut desc: Value =
            serde_json::from_str(&include_str!("toolDescriptor.json").replace("{canWrite}", &writable))
                .expect("内置的记忆工具声明必须是有效 JSON");
        if self.isolated && self.archiveTarget.as_ref().is_some_and(|t| !t.isScience) {
            desc["description"] = Value::String(
                "读写这个 QQ 会话专属的分层记忆（只在本群或本私聊，不与主记忆库或其他 QQ 会话共享；群聊记忆群里所有人都会读到，不要写主人的私事或本机内容）。用 search/add/update/invalidate 维护本会话的长期事实、约定与流程（durable/explicit）与近期情况（ephemeral）；read/save 读写本会话 .memory/MEMORY.md 档案。"
                    .to_owned(),
            );
        } else if self.isolated {
            desc["description"] = Value::String(
                "读写本论文工作区专属的分层记忆（仅垂直存在于当前论文工作区，不与个人记忆库或其他论文工作区共享）。优先用 search/add/update/invalidate 维护课题假设、研究规范、核心结论（durable/explicit）与阶段进展（ephemeral）；read/save 读写本工作区 .coda/science/memories/MEMORY.md 档案。"
                    .to_owned(),
            );
        }
        desc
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
            Action::Read => {
                if context.isolated
                    && let Some(ref target) = context.archiveTarget
                {
                    let view = self.readTargetMemoryView(target)?;
                    json!({
                        "content": view["content"],
                        "revision": view["revision"],
                    })
                } else {
                    self.readDocument(false)?
                }
            }
            Action::Save | Action::Nickname => {
                if context.isolated {
                    if matches!(args.action, Action::Nickname) {
                        return Err(MemoryError::new(
                            403,
                            "论文工作区记忆与个人资料隔离，不支持修改个人称呼",
                        ));
                    }
                    let Some(ref target) = context.archiveTarget else {
                        return Err(bad("当前工作区未绑定记忆档案"));
                    };
                    let (Some(content), Some(revision)) = (args.content, args.revision) else {
                        return Err(bad("保存记忆档案需要提供 content 和最近读取的 revision"));
                    };
                    let saved = self.saveTargetMemoryDocument(target, &content, &revision)?;
                    json!({
                        "content": saved["content"],
                        "revision": saved["revision"],
                    })
                } else {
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
            }
            Action::Search => {
                let options = SearchOptions {
                    crossSession: args
                        .includeCrossSession
                        .unwrap_or(true)
                        && context.canReadCrossSession(args.scope),
                    includeEphemeral: args.includeEphemeral.unwrap_or(true),
                };
                let leaseClient = context
                    .archiveTarget
                    .as_ref()
                    .and_then(|t| t.leaseClient.as_deref());
                let (items, retrieval, degraded) = self
                    .searchHybridItems(
                        &context.readable(args.scope),
                        context.source.as_deref(),
                        args.query.as_deref().unwrap_or_default(),
                        options,
                        embedder,
                        leaseClient,
                    )
                    .await?;
                let mut details = json!({
                    "memories": items.iter().map(|item| item.toJson(context)).collect::<Vec<_>>(),
                    "retrieval": retrieval,
                });
                if let Some(reason) = degraded {
                    details["degraded"] = json!(reason);
                }
                details
            }
            _ => {
                let needsIndex = !matches!(args.action, Action::Invalidate);
                if let Some(ref target) = context.archiveTarget {
                    if target.requiresWorkspaceLease() {
                        target.assertWriteLease()?;
                    }
                    let _ = self.reconcileTargetIfPresent(target);
                }
                let probeVec = if matches!(args.action, Action::Add)
                    && args.tier != Some(TierArg::Ephemeral)
                    && let Some(content) = args.content.as_deref().map(jsTrim).filter(|s| !s.is_empty())
                    && let Ok(Some(model)) = self.embeddingModel()
                    && let Some(ref emb) = embedder
                {
                    vector::embed(&**emb, &model, &[content.to_owned()], Duration::from_secs(4))
                        .await
                        .ok()
                        .and_then(|mut v| v.pop().map(|vec| (model, vec)))
                } else {
                    None
                };
                if let Some(ref target) = context.archiveTarget
                    && target.requiresWorkspaceLease()
                {
                    target.assertWriteLease()?;
                }
                let details = self.writeAction(context, &args, probeVec.as_ref())?;
                self.syncContextArchives(context);
                if needsIndex && let Some(embedder) = embedder {
                    let leaseClient = context
                        .archiveTarget
                        .as_ref()
                        .and_then(|t| t.leaseClient.clone());
                    let _ = self.indexMemoriesWithLease(embedder, leaseClient);
                }
                details
            }
        };
        Ok(
            json!({ "content": [{ "type": "text", "text": details.to_string() }], "details": details }),
        )
    }

    pub(crate) fn syncContextArchives(&self, context: &MemoryContext) {
        if let Some(ref target) = context.archiveTarget {
            let hasAny = self
                .lock()
                .ok()
                .and_then(|st| st.db().ok().and_then(|db| Self::listScopeActive(db, &target.scope).ok()))
                .is_some_and(|rows| !rows.is_empty());
            let diskExists = ScopedFiles::openUnleased(&target.rootDir)
                .ok()
                .is_some_and(|sc| sc.stat(&target.archiveRelPath).is_ok());
            if hasAny || diskExists {
                let _ = self.exportTargetArchive(target);
            }
        }
        if let Some(ref shared) = context.sharedArchiveTarget {
            let hasAny = self
                .lock()
                .ok()
                .and_then(|st| st.db().ok().and_then(|db| Self::listScopeActive(db, "owner").ok()))
                .is_some_and(|rows| !rows.is_empty());
            if hasAny {
                let _ = self.exportTargetArchive(shared);
            }
        }
    }

    fn writeAction(
        &self,
        context: &MemoryContext,
        args: &Args,
        probeVec: Option<&(String, Vec<f32>)>,
    ) -> MemoryResult<Value> {
        let mut state = self.lock()?;
        state.settings.requireEnabled()?;
        let retentionDays = state.settings.ephemeralRetentionDays;
        let content = args.content.as_deref().map(jsTrim).filter(|s| !s.is_empty());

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
            if args.tier == Some(TierArg::Ephemeral) {
                if context.noEphemeral {
                    return Err(MemoryError::new(
                        403,
                        "这个会话关闭了临时记忆，请改存为长期记忆（durable）或不记",
                    ));
                }
                if pinned {
                    return Err(bad("临时低熵记忆不能设为常驻置顶"));
                }
                let kind = args.kind.map_or("episode", KindArg::asStr);
                let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
                let tx = ephDb.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let row = ephemeral::add(
                    &tx,
                    scope,
                    kind,
                    args.why.as_deref(),
                    context.bind(content),
                    retentionDays,
                )?;
                tx.commit()?;
                return Ok(json!({ "added": context.showEphemeral(&row), "similar": [] }));
            }

            // M-D4：未置顶时评为 explicit 必须带 why 证据锚点，否则自动降级为 durable（A 级）。
            let tierCode = match args.tier {
                Some(TierArg::Explicit) if pinned || args.why.is_some() => "S",
                _ if pinned => "S",
                _ => "A",
            };
            let kind = args.kind.map_or("fact", KindArg::asStr);
            let currentModel = state.settings.model.clone();
            let db = state.db.as_mut().ok_or_else(closed)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;

            // 向量新颖度去重（余弦 ≥ 0.92 视为同义重复，直接复用并强化已有记录）。
            if !pinned
                && let Some((model, qVec)) = probeVec
                && currentModel.as_deref() == Some(model.as_str())
                && let Some((existing, sim)) = search::maxSimilarityInScope(&tx, scope, model, qVec)?
                && sim >= 0.92
            {
                let nextTier = if tierCode == "S" || existing.tier == "S" {
                    "S"
                } else {
                    "A"
                };
                tx.execute(
                    "update memories set tier = ?, why = coalesce(?, why), hitCount = hitCount + 1, lastHitAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
                    rusqlite::params![nextTier, args.why.as_deref(), existing.id],
                )?;
                store::markDirtyForScope(&tx, scope)?;
                let updated = tx.query_row(
                    &format!("select {} from memories m where id = ?", store::columns),
                    [&existing.id],
                    store::entry,
                )?;
                tx.commit()?;
                return Ok(json!({
                    "added": context.show(&updated),
                    "deduplicated": true,
                    "similar": [],
                }));
            }

            let row = store::addWithMeta(
                &tx,
                scope,
                pinned,
                HighTierMeta {
                    tier: tierCode,
                    kind,
                    why: args.why.as_deref(),
                },
                context.bind(content),
                None,
            )?;
            if let Some((model, qVec)) = probeVec
                && currentModel.as_deref() == Some(model.as_str())
            {
                let bytes: Vec<u8> = qVec.iter().flat_map(|v| v.to_ne_bytes()).collect();
                let _ = tx.execute(
                    "update memories set embedding = ?, embeddingModel = ? where id = ?",
                    rusqlite::params![bytes, model, row.id],
                );
            }
            let found =
                search::limitResults(search::keywordRows(&tx, &[scope.to_owned()], content, 8)?);
            let similar: Vec<_> = found
                .iter()
                .filter(|r| r.id != row.id)
                .take(3)
                .map(|r| context.show(r))
                .collect();
            tx.commit()?;
            return Ok(json!({ "added": context.show(&row), "similar": similar }));
        }

        let scopes = context.writable();
        let id = args
            .id
            .as_deref()
            .ok_or_else(|| bad("需要提供 id，请先 search"))?;
        if matches!(args.action, Action::Update) {
            let newContent = content.ok_or_else(|| bad("update 需要提供新的 content"))?;
            let tierOverride = match args.tier {
                Some(TierArg::Explicit) if args.why.is_some() => Some("S"),
                Some(TierArg::Durable) => Some("A"),
                _ => None,
            };
            // 先尝试更新主库；若该 id 位于临时库，支持原位更新或直接提拔进主库。
            {
                let db = state.db.as_mut().ok_or_else(closed)?;
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                if let Ok(row) = store::updateWithMeta(
                    &tx,
                    id,
                    &scopes,
                    tierOverride,
                    args.why.as_deref(),
                    context.bind(newContent),
                ) {
                    tx.commit()?;
                    return Ok(json!({ "updated": context.show(&row) }));
                }
            }
            if let Some(eph) = ephemeral::getById(state.ephDb()?, id, retentionDays)?
                && scopes.contains(&eph.scope)
            {
                if matches!(args.tier, Some(TierArg::Explicit | TierArg::Durable)) {
                    let promotedTier = if args.tier == Some(TierArg::Explicit) && args.why.is_some()
                    {
                        "S"
                    } else {
                        "A"
                    };
                    let row = {
                        let db = state.db.as_mut().ok_or_else(closed)?;
                        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                        let row = store::addWithMeta(
                            &tx,
                            &eph.scope,
                            false,
                            HighTierMeta {
                                tier: promotedTier,
                                kind: args.kind.map_or("fact", KindArg::asStr),
                                why: args.why.as_deref().or(eph.why.as_deref()),
                            },
                            context.bind(newContent),
                            None,
                        )?;
                        tx.commit()?;
                        row
                    };
                    let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
                    ephemeral::deleteByIds(ephDb, &[id.to_owned()])?;
                    return Ok(json!({ "updated": context.show(&row), "promoted": true }));
                }
                let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
                ephemeral::updateContent(ephDb, id, newContent)?;
                if let Some(updated) = ephemeral::getById(ephDb, id, retentionDays)? {
                    return Ok(json!({ "updated": context.showEphemeral(&updated) }));
                }
            }
            Err(MemoryError::new(
                404,
                "找不到这条记忆，或这一轮不能改它；先用 search 确认 id",
            ))
        } else {
            let reason = args
                .reason
                .as_deref()
                .ok_or_else(|| bad("invalidate 需要说明 reason"))?;
            {
                let db = state.db.as_mut().ok_or_else(closed)?;
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                if store::invalidate(&tx, id, &scopes, reason).is_ok() {
                    tx.commit()?;
                    return Ok(json!({ "invalidated": id }));
                }
            }
            if let Some(eph) = ephemeral::getById(state.ephDb()?, id, retentionDays)?
                && scopes.contains(&eph.scope)
            {
                let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
                ephemeral::deleteByIds(ephDb, &[id.to_owned()])?;
                return Ok(json!({ "invalidated": id }));
            }
            Err(MemoryError::new(
                404,
                "找不到这条记忆，或这一轮不能改它；先用 search 确认 id",
            ))
        }
    }
}
