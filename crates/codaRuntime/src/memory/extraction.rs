use super::store::HighTierMeta;
use super::*;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};

/// 这个凭据只能由原生宿主创建并持有。给整理模型的 JSON 不含凭据、代数和数据库键。
pub struct MemoryExtraction {
    store: Uuid,
    generation: u64,
    context: MemoryContext,
    shown: HashSet<String>,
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
}

fn text<'a>(value: &'a Value, key: &str, max: usize) -> Option<&'a str> {
    value[key]
        .as_str()
        .filter(|s| jsLength(s) <= max)
        .map(jsTrim)
        .filter(|s| !s.is_empty())
}

impl MemoryStore {
    /// 针对已成功压缩的新摘要调用一次。在同一临界区取候选和代数，避免查询候选后恰好清库。
    pub fn prepareExtraction(
        &self,
        context: &MemoryContext,
        summary: &str,
    ) -> MemoryResult<Option<MemoryExtraction>> {
        let state = self.lock()?;
        let db = state.db()?;
        let scopes = context.writable();
        if !state.settings.enabled || scopes.is_empty() {
            return Ok(None);
        }
        let mut shown = HashSet::new();
        let mut candidates = Vec::new();
        for query in [summary, ""] {
            for row in search::limitResults(search::keywordRows(db, &scopes, query, 8)?) {
                if shown.insert(row.id.clone())
                    && let Some((scope, _)) =
                        context.write.iter().find(|(_, key)| key == &row.scope)
                {
                    let tierLabel = if row.tier == "S" {
                        "explicit"
                    } else {
                        "durable"
                    };
                    candidates.push(json!({
                        "id": row.id,
                        "scope": scope.name(),
                        "tier": tierLabel,
                        "content": row.content,
                    }));
                }
            }
        }
        // 同时将可写作用域内未过期的临时记忆加入候选，方便压缩整理时直接更新或淘汰。
        for row in ephemeral::keywordCandidates(
            state.ephDb()?,
            &scopes,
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
        Ok(Some(MemoryExtraction {
            store: self.identity,
            generation: state.settings.generation,
            context: context.clone(),
            shown,
            candidates,
        }))
    }

    /// operations 是 QJS 从当前模型回复中解析的数组；原生端独立限制条数、字数、可写范围和展示过的 ID。
    /// 删除、关闭或交接后的回复直接丢弃。单次消费快照，不能重放同一批操作。
    pub fn applyExtraction(
        self: &Arc<Self>,
        snapshot: MemoryExtraction,
        operations: &Value,
        embedder: Option<Arc<dyn MemoryEmbedder>>,
    ) -> MemoryResult<usize> {
        if snapshot.store != self.identity {
            return Ok(0);
        }
        let Some(operations) = operations.as_array() else {
            return Ok(0);
        };
        let context = snapshot.context;
        let scopes = context.writable();
        let writer = format!("{}（压缩时整理）", context.writer);

        let changed = {
            if let Some(ref target) = context.archiveTarget
                && target.requiresWorkspaceLease()
                && target.assertWriteLease().is_err()
            {
                return Ok(0);
            }
            let mut state = self.lock()?;
            if !state.settings.enabled || snapshot.generation != state.settings.generation {
                return Ok(0);
            }
            if let Some(ref target) = context.archiveTarget
                && target.requiresWorkspaceLease()
                && target.assertWriteLease().is_err()
            {
                return Ok(0);
            }
            let retentionDays = state.settings.ephemeralRetentionDays;
            let Some(mut db) = state.db.take() else {
                return Ok(0);
            };
            let Some(mut ephDb) = state.ephDb.take() else {
                state.db = Some(db);
                return Ok(0);
            };
            let runRes = (|| -> MemoryResult<usize> {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let ephTx = ephDb.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut changed = 0usize;
                for op in operations.iter().take(5) {
                    let content = text(op, "content", 500);
                    let id = text(op, "id", 64).filter(|id| snapshot.shown.contains(*id));
                    let rawTier = text(op, "tier", 20);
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
                            if rawTier == Some("ephemeral") {
                                let kind = match rawKind {
                                    Some("rule" | "preference" | "fact" | "procedure" | "episode") => {
                                        rawKind.unwrap_or("episode")
                                    }
                                    _ => "episode",
                                };
                                ephemeral::add(&ephTx, key, kind, why, write, retentionDays)?;
                            } else {
                                // M-D4：无 why 依据的 explicit 自动降为 A 级。
                                let tierCode = if rawTier == Some("explicit") && why.is_some() {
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
                            let tierOverride = if rawTier == Some("explicit") && why.is_some() {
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
                                    if tierOverride == Some("S") || rawTier == Some("durable") {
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
        Ok(changed)
    }
}
