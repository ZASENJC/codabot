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
            .map(|(scope, _)| {
                let (scope, meaning) = match scope {
                    MemoryScope::Owner => (Scope::Owner, "主人的偏好与事实，所有 Coda 都能看到"),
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
                    candidates
                        .push(json!({"id":row.id, "scope":scope.name(), "content":row.content}));
                }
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
        let changed = self
            .transactionIfOpen(|db, settings| {
                if !settings.enabled || snapshot.generation != settings.generation {
                    return Ok(0);
                }
                let mut changed = 0;
                for op in operations.iter().take(5) {
                    let content = text(op, "content", 500);
                    let id = text(op, "id", 64).filter(|id| snapshot.shown.contains(*id));
                    match (op["op"].as_str(), content, id) {
                        (Some("add"), Some(content), _) => {
                            let scope = text(op, "scope", 20);
                            if let Some((_, key)) =
                                context.write.iter().find(|(s, _)| Some(s.name()) == scope)
                            {
                                store::add(
                                    db,
                                    key,
                                    false,
                                    MemoryWrite {
                                        writer: &writer,
                                        ..context.bind(content)
                                    },
                                    None,
                                )?;
                            } else {
                                continue;
                            }
                        }
                        (Some("update"), Some(content), Some(id)) => {
                            store::update(
                                db,
                                id,
                                &scopes,
                                MemoryWrite {
                                    writer: &writer,
                                    ..context.bind(content)
                                },
                            )?;
                        }
                        (Some("invalidate"), _, Some(id)) => {
                            let Some(reason) = text(op, "reason", 200) else {
                                continue;
                            };
                            store::invalidate(db, id, &scopes, reason)?;
                        }
                        _ => continue,
                    }
                    changed += 1;
                }
                Ok(changed)
            })?
            .unwrap_or(0);
        if changed > 0
            && let Some(embedder) = embedder
        {
            self.indexMemories(embedder)?;
        }
        Ok(changed)
    }
}
