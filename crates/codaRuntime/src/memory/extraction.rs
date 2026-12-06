use super::store::HighTierMeta;
use super::*;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};

/// 记忆提取写入模式（M4a 先实现 Current 与 Restricted；M4b 追加 Sidecar）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractionMode {
    Current,
    Restricted,
}

/// applyExtraction 未执行写入的明确原因（供压缩日志与 M4b 游标决策区分）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    StoreMismatch,
    MemoryDisabled,
    GenerationChanged,
    LeaseLost,
    StoreClosed,
}

impl SkipReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::StoreMismatch => "记忆存储实例已切换",
            Self::MemoryDisabled => "长期记忆已关闭",
            Self::GenerationChanged => "记忆设置或库状态已变更",
            Self::LeaseLost => "工作区写租约已失效",
            Self::StoreClosed => "记忆库尚未打开或已交接",
        }
    }
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractionOutcome {
    Applied(usize),
    Skipped(SkipReason),
}

/// 这个凭据只能由原生宿主创建并持有。给整理模型的 JSON 不含凭据、代数和数据库键。
pub struct MemoryExtraction {
    store: Uuid,
    generation: u64,
    mode: ExtractionMode,
    context: MemoryContext,
    shown: HashSet<String>,
    readonlyIds: HashSet<String>,
    candidates: Vec<Value>,
}
impl MemoryExtraction {
    pub(crate) fn scopeMeanings(&self) -> Vec<crate::policy::ScopeMeaning> {
        use crate::policy::{MemoryScope as Scope, ScopeMeaning};
        self.context
            .write
            .iter()
            .map(|(scope, key)| {
                let (scope, meaning) = match scope {
                    MemoryScope::Owner => (Scope::Owner, "主人的通用偏好与事实，跨会话与工作区共享"),
                    MemoryScope::Agent if key.starts_with("workspace:") => {
                        (Scope::SelfMemory, "本工程工作区专属的架构约定、规范与事实")
                    }
                    MemoryScope::Agent if key == "science:workspace" => {
                        (Scope::SelfMemory, "本论文工作区专属的研究结论、假设与规范")
                    }
                    MemoryScope::Agent => (Scope::SelfMemory, "这个 Coda 自己长期负责的事"),
                    MemoryScope::Room => (Scope::Room, "本群的决议与共同约定"),
                };
                ScopeMeaning {
                    scope,
                    meaning: meaning.into(),
                }
            })
            .collect()
    }
    /// 交给 QJS 的 buildMemoryExtraction；写回以私有 shown 再核验一次。
    pub fn candidates(&self) -> &[Value] {
        &self.candidates
    }
    pub fn mode(&self) -> ExtractionMode {
        self.mode
    }
}

fn text<'a>(value: &'a Value, key: &str, max: usize) -> Option<&'a str> {
    value[key]
        .as_str()
        .filter(|s| jsLength(s) <= max)
        .map(jsTrim)
        .filter(|s| !s.is_empty())
}

fn isProtectedHighTier(db: &Connection, id: &str) -> MemoryResult<bool> {
    let row: Option<(String, bool)> = db
        .query_row(
            "select tier, pinned from memories where id = ? and invalidAt is null",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(matches!(row, Some((tier, pinned)) if tier == "S" || pinned))
}

fn hasProtectedContent(db: &Connection, scope: &str, content: &str) -> MemoryResult<bool> {
    let exists: bool = db.query_row(
        "select exists(select 1 from memories where scope = ? and content = ? and invalidAt is null and (tier = 'S' or pinned = 1))",
        rusqlite::params![scope, jsTrim(content)],
        |r| r.get(0),
    )?;
    Ok(exists)
}

impl MemoryStore {
    fn prepareLocked(
        &self,
        state: &State,
        db: &Connection,
        context: &MemoryContext,
        scopes: &[String],
        summary: &str,
        mode: ExtractionMode,
    ) -> MemoryResult<MemoryExtraction> {
        let mut shown = HashSet::new();
        let mut readonlyIds = HashSet::new();
        let mut candidates = Vec::new();
        for query in [summary, ""] {
            for row in search::limitResults(search::keywordRows(db, scopes, query, 8)?) {
                if shown.insert(row.id.clone())
                    && let Some((scope, _)) =
                        context.write.iter().find(|(_, key)| key == &row.scope)
                {
                    let tierLabel = if row.tier == "S" {
                        "explicit"
                    } else {
                        "durable"
                    };
                    let item = if mode != ExtractionMode::Current && (row.tier == "S" || row.pinned)
                    {
                        readonlyIds.insert(row.id.clone());
                        json!({
                            "id": row.id,
                            "scope": scope.name(),
                            "tier": tierLabel,
                            "content": row.content,
                            "readonly": true,
                        })
                    } else {
                        json!({
                            "id": row.id,
                            "scope": scope.name(),
                            "tier": tierLabel,
                            "content": row.content,
                        })
                    };
                    candidates.push(item);
                }
            }
        }
        // 同时将可写作用域内未过期的临时记忆加入候选，方便压缩整理时直接更新或淘汰。
        for row in ephemeral::keywordCandidates(
            state.ephDb()?,
            scopes,
            summary,
            state.settings.ephemeralRetentionDays,
            4,
        )? {
            if shown.insert(row.id.clone())
                && let Some((scope, _)) = context.write.iter().find(|(_, key)| key == &row.scope)
            {
                candidates.push(json!({
                    "id": row.id,
                    "scope": scope.name(),
                    "tier": "ephemeral",
                    "content": row.content,
                }));
            }
        }
        Ok(MemoryExtraction {
            store: self.identity,
            generation: state.settings.generation,
            mode,
            context: context.clone(),
            shown,
            readonlyIds,
            candidates,
        })
    }

    /// 针对已成功压缩的新摘要调用一次。在同一临界区取候选和代数，避免查询候选后恰好清库。
    pub fn prepareExtraction(
        &self,
        context: &MemoryContext,
        summary: &str,
        mode: ExtractionMode,
    ) -> MemoryResult<Option<MemoryExtraction>> {
        let state = self.lock()?;
        let db = state.db()?;
        let scopes = context.writable();
        if !state.settings.enabled || scopes.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            self.prepareLocked(&state, db, context, &scopes, summary, mode)?,
        ))
    }

    /// 压缩提取专用：在同一临界区内读取 extractorModelId、选定模式并抓取候选与 generation，
    /// 避免选模与取快照之间并发改配置导致 generation 不一致。
    pub(crate) fn prepareCompactionExtraction(
        &self,
        context: &MemoryContext,
        summary: &str,
        choose: impl FnOnce(Option<&str>) -> (Option<String>, ExtractionMode),
    ) -> MemoryResult<Option<(Option<String>, MemoryExtraction)>> {
        let state = self.lock()?;
        let db = state.db()?;
        let scopes = context.writable();
        if !state.settings.enabled || scopes.is_empty() {
            return Ok(None);
        }
        let (extractorModelId, mode) = choose(state.settings.extractorModel.as_deref());
        let snapshot = self.prepareLocked(&state, db, context, &scopes, summary, mode)?;
        Ok(Some((extractorModelId, snapshot)))
    }

    /// operations 是 QJS 从当前模型回复中解析的数组；原生端独立限制条数、字数、可写范围和展示过的 ID。
    /// 删除、关闭或交接后的回复直接丢弃。单次消费快照，不能重放同一批操作。
    pub fn applyExtraction(
        self: &Arc<Self>,
        snapshot: MemoryExtraction,
        operations: &Value,
        embedder: Option<Arc<dyn MemoryEmbedder>>,
    ) -> MemoryResult<ExtractionOutcome> {
        if snapshot.store != self.identity {
            return Ok(ExtractionOutcome::Skipped(SkipReason::StoreMismatch));
        }
        let restricted = snapshot.mode != ExtractionMode::Current;
        let context = snapshot.context;
        let scopes = context.writable();
        let writer = format!("{}（压缩时整理）", context.writer);

        let changed = {
            if let Some(ref target) = context.archiveTarget
                && target.requiresWorkspaceLease()
                && target.assertWriteLease().is_err()
            {
                return Ok(ExtractionOutcome::Skipped(SkipReason::LeaseLost));
            }
            let mut state = self.lock()?;
            if !state.settings.enabled {
                return Ok(ExtractionOutcome::Skipped(SkipReason::MemoryDisabled));
            }
            if snapshot.generation != state.settings.generation {
                return Ok(ExtractionOutcome::Skipped(SkipReason::GenerationChanged));
            }
            if let Some(ref target) = context.archiveTarget
                && target.requiresWorkspaceLease()
                && target.assertWriteLease().is_err()
            {
                return Ok(ExtractionOutcome::Skipped(SkipReason::LeaseLost));
            }
            let retentionDays = state.settings.ephemeralRetentionDays;
            let Some(mut db) = state.db.take() else {
                return Ok(ExtractionOutcome::Skipped(SkipReason::StoreClosed));
            };
            let Some(mut ephDb) = state.ephDb.take() else {
                state.db = Some(db);
                return Ok(ExtractionOutcome::Skipped(SkipReason::StoreClosed));
            };
            let Some(operations) = operations.as_array() else {
                state.db = Some(db);
                state.ephDb = Some(ephDb);
                return Ok(ExtractionOutcome::Applied(0));
            };
            let runRes = (|| -> MemoryResult<usize> {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let ephTx = ephDb.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut changed = 0usize;
                for op in operations.iter().take(5) {
                    let content = text(op, "content", 500);
                    let id = text(op, "id", 64).filter(|id| snapshot.shown.contains(*id));
                    let rawTier = text(op, "tier", 20);
                    let effectiveRawTier = if restricted && rawTier == Some("explicit") {
                        Some("durable")
                    } else {
                        rawTier
                    };
                    let rawKind = text(op, "kind", 20);
                    let why = text(op, "why", 200);
                    match (op["op"].as_str(), content, id) {
                        (Some("add"), Some(content), _) => {
                            let scope = text(op, "scope", 20);
                            let Some((_, key)) =
                                context.write.iter().find(|(s, _)| Some(s.name()) == scope)
                            else {
                                continue;
                            };
                            let write = MemoryWrite {
                                writer: &writer,
                                ..context.bind(content)
                            };
                            if effectiveRawTier == Some("ephemeral") {
                                let kind = match rawKind {
                                    Some("rule" | "preference" | "fact" | "procedure" | "episode") => {
                                        rawKind.unwrap_or("episode")
                                    }
                                    _ => "episode",
                                };
                                ephemeral::add(&ephTx, key, kind, why, write, retentionDays)?;
                            } else {
                                if restricted && hasProtectedContent(&tx, key, content)? {
                                    continue;
                                }
                                // M-D4：无 why 依据的 explicit 自动降为 A 级。
                                let tierCode =
                                    if effectiveRawTier == Some("explicit") && why.is_some() {
                                        "S"
                                    } else {
                                        "A"
                                    };
                                let kind = match rawKind {
                                    Some("rule" | "preference" | "fact" | "procedure") => {
                                        rawKind.unwrap_or("fact")
                                    }
                                    _ => "fact",
                                };
                                store::addWithMeta(
                                    &tx,
                                    key,
                                    false,
                                    HighTierMeta {
                                        tier: tierCode,
                                        kind,
                                        why,
                                    },
                                    write,
                                    None,
                                )?;
                            }
                        }
                        (Some("update"), Some(content), Some(id)) => {
                            if restricted
                                && (snapshot.readonlyIds.contains(id)
                                    || isProtectedHighTier(&tx, id)?)
                            {
                                continue;
                            }
                            let tierOverride =
                                if effectiveRawTier == Some("explicit") && why.is_some() {
                                    Some("S")
                                } else {
                                    None
                                };
                            let write = MemoryWrite {
                                writer: &writer,
                                ..context.bind(content)
                            };
                            if store::updateWithMeta(&tx, id, &scopes, tierOverride, why, write)
                                .is_err()
                            {
                                if let Some(eph) = ephemeral::getById(&ephTx, id, retentionDays)?
                                    && scopes.contains(&eph.scope)
                                {
                                    if tierOverride == Some("S")
                                        || effectiveRawTier == Some("durable")
                                    {
                                        if restricted
                                            && hasProtectedContent(&tx, &eph.scope, content)?
                                        {
                                            continue;
                                        }
                                        store::addWithMeta(
                                            &tx,
                                            &eph.scope,
                                            false,
                                            HighTierMeta {
                                                tier: tierOverride.unwrap_or("A"),
                                                kind: "fact",
                                                why: why.or(eph.why.as_deref()),
                                            },
                                            write,
                                            None,
                                        )?;
                                        ephemeral::deleteByIds(&ephTx, &[id.to_owned()])?;
                                    } else {
                                        ephemeral::updateContent(&ephTx, id, content)?;
                                    }
                                } else {
                                    continue;
                                }
                            }
                        }
                        (Some("invalidate"), _, Some(id)) => {
                            if restricted
                                && (snapshot.readonlyIds.contains(id)
                                    || isProtectedHighTier(&tx, id)?)
                            {
                                continue;
                            }
                            let Some(reason) = text(op, "reason", 200) else {
                                continue;
                            };
                            if store::invalidate(&tx, id, &scopes, reason).is_err() {
                                if let Some(eph) = ephemeral::getById(&ephTx, id, retentionDays)?
                                    && scopes.contains(&eph.scope)
                                {
                                    ephemeral::deleteByIds(&ephTx, &[id.to_owned()])?;
                                } else {
                                    continue;
                                }
                            }
                        }
                        _ => continue,
                    }
                    changed += 1;
                }
                tx.commit()?;
                ephTx.commit()?;
                Ok(changed)
            })();
            state.db = Some(db);
            state.ephDb = Some(ephDb);
            runRes?
        };

        if changed > 0 {
            self.syncContextArchives(&context);
            if let Some(embedder) = embedder {
                let leaseClient = context
                    .archiveTarget
                    .as_ref()
                    .and_then(|t| t.leaseClient.clone());
                let _ = self.indexMemoriesWithLease(embedder, leaseClient);
            }
        }
        Ok(ExtractionOutcome::Applied(changed))
    }
}
