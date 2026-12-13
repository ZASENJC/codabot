use super::store::HighTierMeta;
use super::*;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

const sidecarNoveltyThreshold: f64 = 0.92;

/// 记忆提取写入模式（Current 为现行全权限，Restricted 为压缩提取降级，Sidecar 为旁路提取全校验）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractionMode {
    Current,
    Restricted,
    Sidecar,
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

/// 旁路批次随记忆写入在同一主库事务内推进的提取游标：落盘提交即游标推进，二者不会分离。
pub struct ExtractionCursor<'a> {
    pub sessionKey: &'a str,
    pub scopeKey: &'a str,
    pub leafId: &'a str,
    /// 会话失效守卫：在状态锁与事务内、提交前调用，返回 false 时整批回滚（含本批记忆写入）。
    pub allow: &'a dyn Fn() -> bool,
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
    candidateUpdatedAt: HashMap<String, String>,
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
                    MemoryScope::Agent if key == super::context::qqChatScope => (
                        Scope::SelfMemory,
                        "这个 QQ 会话里的长期事实、话题结论与约定；群里任何人对你说话方式的长期要求记为 rule 类",
                    ),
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

fn currentUpdatedAt(
    tx: &Connection,
    ephTx: &Connection,
    id: &str,
) -> MemoryResult<Option<String>> {
    if let Some(updatedAt) = tx
        .query_row(
            "select updatedAt from memories where id = ? and invalidAt is null",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some(updatedAt));
    }
    ephTx
        .query_row(
            "select updatedAt from ephemeralMemories where id = ?",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(Into::into)
}

fn matchesCandidateUpdatedAt(
    tx: &Connection,
    ephTx: &Connection,
    candidateUpdatedAt: &HashMap<String, String>,
    id: &str,
) -> MemoryResult<bool> {
    let Some(expected) = candidateUpdatedAt.get(id) else {
        return Ok(false);
    };
    Ok(currentUpdatedAt(tx, ephTx, id)?.as_deref() == Some(expected.as_str()))
}

struct ExtractionTx<'a, 'conn> {
    tx: &'a rusqlite::Transaction<'conn>,
    ephTx: &'a rusqlite::Transaction<'conn>,
    context: &'a MemoryContext,
    scopes: &'a [String],
    writer: &'a str,
    shown: &'a HashSet<String>,
    readonlyIds: &'a HashSet<String>,
    candidateUpdatedAt: &'a HashMap<String, String>,
    restricted: bool,
    sidecar: bool,
    retentionDays: u32,
    activeEmbedModel: Option<&'a str>,
    addVectors: Option<(&'a str, &'a [Option<Vec<f32>>])>,
}

impl<'a, 'conn> ExtractionTx<'a, 'conn> {
    fn isTargetMutable(&self, id: &str) -> MemoryResult<bool> {
        if self.restricted
            && (self.readonlyIds.contains(id) || isProtectedHighTier(self.tx, id)?)
        {
            return Ok(false);
        }
        if self.sidecar
            && !matchesCandidateUpdatedAt(self.tx, self.ephTx, self.candidateUpdatedAt, id)?
        {
            return Ok(false);
        }
        Ok(true)
    }

    fn probeVector(&self, idx: usize) -> Option<(&'a str, &'a [f32])> {
        if !self.sidecar {
            return None;
        }
        let (vecModel, vecs) = self.addVectors?;
        if self.activeEmbedModel != Some(vecModel) {
            return None;
        }
        let qVec = vecs.get(idx).and_then(Option::as_deref)?;
        Some((vecModel, qVec))
    }

    fn applyOperation(&self, idx: usize, op: &Value) -> MemoryResult<bool> {
        let content = text(op, "content", 500);
        let id = text(op, "id", 64).filter(|id| self.shown.contains(*id));
        let rawTier = text(op, "tier", 20);
        let effectiveRawTier = if self.restricted && rawTier == Some("explicit") {
            Some("durable")
        } else {
            rawTier
        };
        let rawKind = text(op, "kind", 20);
        let why = text(op, "why", 200);
        if self.sidecar
            && ["content", "why", "reason"]
                .iter()
                .any(|field| op[*field].as_str().is_some_and(super::secret::isSecretLike))
        {
            return Ok(false);
        }
        match (op["op"].as_str(), content, id) {
            (Some("add"), Some(content), _) => {
                self.applyAdd(idx, op, content, effectiveRawTier, rawKind, why)
            }
            (Some("update"), Some(content), Some(id)) => {
                self.applyUpdate(id, content, effectiveRawTier, why)
            }
            (Some("invalidate"), _, Some(id)) => self.applyInvalidate(op, id),
            _ => Ok(false),
        }
    }

    fn applyAdd(
        &self,
        idx: usize,
        op: &Value,
        content: &str,
        effectiveRawTier: Option<&str>,
        rawKind: Option<&str>,
        why: Option<&str>,
    ) -> MemoryResult<bool> {
        let scope = text(op, "scope", 20);
        let Some((_, key)) = self
            .context
            .write
            .iter()
            .find(|(s, _)| Some(s.name()) == scope)
        else {
            return Ok(false);
        };
        let probeVec = self.probeVector(idx);
        if let Some((vecModel, qVec)) = probeVec
            && let Some((_, sim)) = search::maxSimilarityInScope(self.tx, key, vecModel, qVec)?
            && sim >= sidecarNoveltyThreshold
        {
            return Ok(false);
        }
        let write = MemoryWrite {
            writer: self.writer,
            ..self.context.bind(content)
        };
        if effectiveRawTier == Some("ephemeral") {
            if self.context.noEphemeral {
                return Ok(false);
            }
            let kind = match rawKind {
                Some("rule" | "preference" | "fact" | "procedure" | "episode") => {
                    rawKind.unwrap_or("episode")
                }
                _ => "episode",
            };
            ephemeral::add(self.ephTx, key, kind, why, write, self.retentionDays)?;
            return Ok(true);
        }
        if self.restricted && hasProtectedContent(self.tx, key, content)? {
            return Ok(false);
        }
        // M-D4：无 why 依据的 explicit 自动降为 A 级。
        let tierCode = if effectiveRawTier == Some("explicit") && why.is_some() {
            "S"
        } else {
            "A"
        };
        let kind = match rawKind {
            Some("rule" | "preference" | "fact" | "procedure") => rawKind.unwrap_or("fact"),
            _ => "fact",
        };
        let row = store::addWithMeta(
            self.tx,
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
        if let Some((vecModel, qVec)) = probeVec
            && !qVec.is_empty()
            && qVec.iter().all(|v| v.is_finite())
        {
            let bytes: Vec<u8> = qVec.iter().flat_map(|v| v.to_ne_bytes()).collect();
            let _ = self.tx.execute(
                "update memories set embedding = ?, embeddingModel = ? where id = ?",
                rusqlite::params![bytes, vecModel, row.id],
            );
        }
        Ok(true)
    }

    fn applyUpdate(
        &self,
        id: &str,
        content: &str,
        effectiveRawTier: Option<&str>,
        why: Option<&str>,
    ) -> MemoryResult<bool> {
        if !self.isTargetMutable(id)? {
            return Ok(false);
        }
        let tierOverride = if effectiveRawTier == Some("explicit") && why.is_some() {
            Some("S")
        } else {
            None
        };
        let write = MemoryWrite {
            writer: self.writer,
            ..self.context.bind(content)
        };
        match store::updateWithMeta(self.tx, id, self.scopes, tierOverride, why, write) {
            Ok(_) => return Ok(true),
            Err(err) if err.status == 404 => {}
            Err(err) => return Err(err),
        }
        let Some(eph) = ephemeral::getById(self.ephTx, id, self.retentionDays)? else {
            return Ok(false);
        };
        if !self.scopes.contains(&eph.scope) {
            return Ok(false);
        }
        if tierOverride == Some("S") || effectiveRawTier == Some("durable") {
            if self.restricted && hasProtectedContent(self.tx, &eph.scope, content)? {
                return Ok(false);
            }
            store::addWithMeta(
                self.tx,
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
            ephemeral::deleteByIds(self.ephTx, &[id.to_owned()])?;
        } else {
            ephemeral::updateContent(self.ephTx, id, content, self.context.source.as_deref())?;
        }
        Ok(true)
    }

    fn applyInvalidate(&self, op: &Value, id: &str) -> MemoryResult<bool> {
        if !self.isTargetMutable(id)? {
            return Ok(false);
        }
        let Some(reason) = text(op, "reason", 200) else {
            return Ok(false);
        };
        match store::invalidate(self.tx, id, self.scopes, reason) {
            Ok(()) => return Ok(true),
            Err(err) if err.status == 404 => {}
            Err(err) => return Err(err),
        }
        let Some(eph) = ephemeral::getById(self.ephTx, id, self.retentionDays)? else {
            return Ok(false);
        };
        if !self.scopes.contains(&eph.scope) {
            return Ok(false);
        }
        ephemeral::deleteByIds(self.ephTx, &[id.to_owned()])?;
        Ok(true)
    }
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
        let mut candidateUpdatedAt = HashMap::new();
        let mut candidates = Vec::new();
        for query in [summary, ""] {
            for row in search::limitResults(search::keywordRows(db, scopes, query, 8)?) {
                if shown.insert(row.id.clone())
                    && let Some((scope, _)) =
                        context.write.iter().find(|(_, key)| key == &row.scope)
                {
                    candidateUpdatedAt.insert(row.id.clone(), row.updatedAt.clone());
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
        // 同时将可写作用域内未过期的临时记忆加入候选，方便提取时直接更新或淘汰。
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
                candidateUpdatedAt.insert(row.id.clone(), row.updatedAt.clone());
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
            candidateUpdatedAt,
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
        self.applyExtractionWithVectors(snapshot, operations, embedder, None, None)
    }

    /// `cursor` 只由旁路传入：与本批记忆写入同一 `memory.db` 事务提交（含零条变更），
    /// 返回 `Applied` 即表示游标已推进；`Skipped` 与出错时两者都不落盘。
    /// 提交前守卫 `cursor.allow` 不通过（会话已失效）时整批回滚，返回 `Skipped(GenerationChanged)`。
    pub fn applyExtractionWithVectors(
        self: &Arc<Self>,
        snapshot: MemoryExtraction,
        operations: &Value,
        embedder: Option<Arc<dyn MemoryEmbedder>>,
        addVectors: Option<(&str, &[Option<Vec<f32>>])>,
        cursor: Option<ExtractionCursor<'_>>,
    ) -> MemoryResult<ExtractionOutcome> {
        if snapshot.store != self.identity {
            return Ok(ExtractionOutcome::Skipped(SkipReason::StoreMismatch));
        }
        let restricted = snapshot.mode != ExtractionMode::Current;
        let sidecar = snapshot.mode == ExtractionMode::Sidecar;
        let context = snapshot.context;
        let shown = snapshot.shown;
        let readonlyIds = snapshot.readonlyIds;
        let candidateUpdatedAt = snapshot.candidateUpdatedAt;
        let scopes = context.writable();
        let writer = if sidecar {
            format!("{}（旁路提取）", context.writer)
        } else {
            format!("{}（压缩时整理）", context.writer)
        };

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
            let activeEmbedModel = state.settings.model.clone();
            let Some(mut db) = state.db.take() else {
                return Ok(ExtractionOutcome::Skipped(SkipReason::StoreClosed));
            };
            let Some(mut ephDb) = state.ephDb.take() else {
                state.db = Some(db);
                return Ok(ExtractionOutcome::Skipped(SkipReason::StoreClosed));
            };
            let operations = operations.as_array().map(Vec::as_slice).unwrap_or_default();
            let runRes = (|| -> MemoryResult<Option<usize>> {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let ephTx = ephDb.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let exec = ExtractionTx {
                    tx: &tx,
                    ephTx: &ephTx,
                    context: &context,
                    scopes: &scopes,
                    writer: &writer,
                    shown: &shown,
                    readonlyIds: &readonlyIds,
                    candidateUpdatedAt: &candidateUpdatedAt,
                    restricted,
                    sidecar,
                    retentionDays,
                    activeEmbedModel: activeEmbedModel.as_deref(),
                    addVectors,
                };
                let mut changed = 0usize;
                for (idx, op) in operations.iter().take(5).enumerate() {
                    if exec.applyOperation(idx, op)? {
                        changed += 1;
                    }
                }
                if let Some(cursor) = cursor {
                    // 与 invalidate 同在状态锁下判定：删会话、清库或关闭旁路后在途批次不写回记忆与游标。
                    if !(cursor.allow)() {
                        return Ok(None);
                    }
                    super::store::upsertExtractionCursor(
                        &tx,
                        cursor.sessionKey,
                        cursor.scopeKey,
                        cursor.leafId,
                    )?;
                }
                tx.commit()?;
                ephTx.commit()?;
                Ok(Some(changed))
            })();
            state.db = Some(db);
            state.ephDb = Some(ephDb);
            let Some(changed) = runRes? else {
                return Ok(ExtractionOutcome::Skipped(SkipReason::GenerationChanged));
            };
            changed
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
