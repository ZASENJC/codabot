use super::search::{SearchItem, SearchOptions};
use super::*;
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

const maxResponseBytes: usize = 32 * 1024 * 1024;
const indexBatch: usize = 32;
const indexRounds: usize = 20;
const failureBackoff: Duration = Duration::from_secs(60);

pub type MemoryEmbeddingFuture<'a> =
    Pin<Box<dyn Future<Output = MemoryResult<Vec<u8>>> + Send + 'a>>;
/// 由受信模型路由实现。传输层在流式读取时限制字节数，future 被丢弃时取消网络请求。
/// 账号经网关并带独立 request_id，自定义供应商经过原授权代理；不在记忆模块保管凭据。
pub trait MemoryEmbedder: Send + Sync {
    fn embed<'a>(
        &'a self,
        model: &'a str,
        texts: &'a [String],
        maxBytes: usize,
    ) -> MemoryEmbeddingFuture<'a>;
}

#[derive(Debug, Serialize)]
pub struct EmbeddingStats {
    pub total: usize,
    pub indexed: Option<usize>,
    pub ephemeralTotal: usize,
    pub ephemeralIndexed: usize,
}

#[derive(Clone, Copy)]
enum PendingTarget {
    Digest,
    Skill,
    High,
    Ephemeral,
}

type PendingItem = (PendingTarget, String, String);

fn invalidResponse() -> MemoryError {
    MemoryError::new(502, "向量模型返回的结果无效")
}

fn parseVectors(bytes: &[u8], count: usize) -> MemoryResult<Vec<Vec<f32>>> {
    if bytes.len() > maxResponseBytes {
        return Err(invalidResponse());
    }
    let parsed: Value = serde_json::from_slice(bytes).map_err(|_| invalidResponse())?;
    let items = parsed["data"]
        .as_array()
        .filter(|a| a.len() == count)
        .ok_or_else(invalidResponse)?;
    let mut vectors = vec![None; count];
    let mut dimension = None;
    for (position, item) in items.iter().enumerate() {
        let index = match item["index"].as_f64() {
            Some(n) if n.fract() == 0.0 && n >= 0.0 && n < count as f64 => n as usize,
            Some(_) => return Err(invalidResponse()),
            None => position,
        };
        let values = item["embedding"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(invalidResponse)?;
        if vectors[index].is_some() || *dimension.get_or_insert(values.len()) != values.len() {
            return Err(invalidResponse());
        }
        let numbers = values
            .iter()
            .map(|v| {
                v.as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(invalidResponse)
            })
            .collect::<MemoryResult<Vec<_>>>()?;
        let norm: f64 = numbers.iter().map(|x| x * x).sum();
        if norm == 0.0 || !norm.is_finite() {
            return Err(invalidResponse());
        }
        let scale = 1.0 / norm.sqrt();
        vectors[index] = Some(numbers.into_iter().map(|n| (n * scale) as f32).collect());
    }
    vectors
        .into_iter()
        .map(|v| v.ok_or_else(invalidResponse))
        .collect()
}

pub(super) async fn embed(
    embedder: &dyn MemoryEmbedder,
    model: &str,
    texts: &[String],
    timeout: Duration,
) -> MemoryResult<Vec<Vec<f32>>> {
    let bytes = tokio::time::timeout(timeout, embedder.embed(model, texts, maxResponseBytes))
        .await
        .map_err(|_| MemoryError::new(503, "向量模型请求超时"))??;
    parseVectors(&bytes, texts.len())
}

impl MemoryStore {
    pub fn embeddingStats(&self, model: &str) -> MemoryResult<EmbeddingStats> {
        let state = self.lock()?;
        let db = state.db()?;
        let (memTotal, memIndexed): (usize, Option<usize>) = db.query_row(
            "select count(*), sum(case when embeddingModel = ? then 1 else 0 end) from memories where invalidAt is null",
            [model],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (digestTotal, digestIndexed): (usize, Option<usize>) = db.query_row(
            "select count(*), sum(case when embeddingModel = ? then 1 else 0 end) from sessionDigests where l0Abstract != '' and botFile != '__shared__'",
            [model],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (skillTotal, skillIndexed): (usize, Option<usize>) = db.query_row(
            "select count(*), sum(case when embeddingModel = ? then 1 else 0 end) from skillIndex where abstractText != ''",
            [model],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (ephemeralTotal, ephemeralIndexed) = ephemeral::embeddingStats(
            state.ephDb()?,
            model,
            state.settings.ephemeralRetentionDays,
        )?;
        let total = memTotal + digestTotal + skillTotal;
        let indexed = memIndexed.unwrap_or(0) + digestIndexed.unwrap_or(0) + skillIndexed.unwrap_or(0);
        Ok(EmbeddingStats {
            total,
            indexed: Some(indexed),
            ephemeralTotal,
            ephemeralIndexed,
        })
    }

    fn pending(&self, model: &str) -> MemoryResult<(u64, Vec<PendingItem>)> {
        let state = self.lock()?;
        let generation = state.settings.generation;
        if !state.settings.enabled
            || state.settings.model.as_deref() != Some(model)
            || state.db.is_none()
            || state.ephDb.is_none()
        {
            return Ok((generation, vec![]));
        }
        let db = state.db()?;
        let mut items: Vec<PendingItem> = Vec::with_capacity(indexBatch);

        // 1. 会话 L0 摘要优先索引
        {
            let mut stmt = db.prepare(
                "select botFile, l0Abstract from sessionDigests where l0Abstract != '' and botFile != '__shared__' and (embeddingModel is null or embeddingModel != ?) limit ?",
            )?;
            for row in stmt.query_map(params![model, indexBatch as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })? {
                let (id, text) = row?;
                items.push((PendingTarget::Digest, id, text));
            }
        }
        // 2. 沉淀技能摘要索引
        if items.len() < indexBatch {
            let rem = indexBatch - items.len();
            let mut stmt = db.prepare(
                "select id, skillName || char(10) || abstractText from skillIndex where abstractText != '' and (embeddingModel is null or embeddingModel != ?) limit ?",
            )?;
            for row in stmt.query_map(params![model, rem as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })? {
                let (id, text) = row?;
                items.push((PendingTarget::Skill, id, text));
            }
        }
        // 3. 高熵记忆主表
        if items.len() < indexBatch {
            let rem = indexBatch - items.len();
            let mut stmt = db.prepare(
                "select id, content from memories where invalidAt is null and (embeddingModel is null or embeddingModel != ?) order by case when tier = 'S' then 0 else 1 end, seq limit ?",
            )?;
            for row in stmt.query_map(params![model, rem as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })? {
                let (id, text) = row?;
                items.push((PendingTarget::High, id, text));
            }
        }
        // 4. 低熵未过期临时记忆
        if items.len() < indexBatch {
            let rem = indexBatch - items.len();
            let ephRows = ephemeral::pendingEmbeddings(
                state.ephDb()?,
                model,
                state.settings.ephemeralRetentionDays,
                rem,
            )?;
            for (id, text) in ephRows {
                items.push((PendingTarget::Ephemeral, id, text));
            }
        }

        Ok((generation, items))
    }

    async fn indexRound(
        &self,
        model: &str,
        embedder: &dyn MemoryEmbedder,
        leaseClient: Option<&str>,
    ) -> MemoryResult<bool> {
        self.assertWorkspaceLease(leaseClient)?;
        let (generation, rows) = self.pending(model)?;
        if rows.is_empty() {
            return Ok(false);
        }
        let texts: Vec<String> = rows.iter().map(|(_, _, t)| t.clone()).collect();
        let vectors = embed(embedder, model, &texts, Duration::from_secs(60)).await?;

        let mut state = self.lock()?;
        if !state.settings.enabled
            || state.settings.model.as_deref() != Some(model)
            || state.settings.generation != generation
        {
            return Ok(false);
        }
        self.assertWorkspaceLease(leaseClient)?;
        let Some(mut db) = state.db.take() else {
            return Ok(false);
        };
        let Some(mut ephDb) = state.ephDb.take() else {
            state.db = Some(db);
            return Ok(false);
        };
        let writeRes = (|| -> MemoryResult<()> {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let ephTx = ephDb.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for ((target, id, text), vector) in rows.iter().zip(vectors) {
                let bytes: Vec<u8> = vector.iter().flat_map(|v| v.to_ne_bytes()).collect();
                match target {
                    PendingTarget::Digest => {
                        tx.execute(
                            "update sessionDigests set embedding = ?, embeddingModel = ? where botFile = ? and l0Abstract = ?",
                            params![bytes, model, id, text],
                        )?;
                    }
                    PendingTarget::Skill => {
                        tx.execute(
                            "update skillIndex set embedding = ?, embeddingModel = ? where id = ? and (skillName || char(10) || abstractText) = ?",
                            params![bytes, model, id, text],
                        )?;
                    }
                    PendingTarget::High => {
                        tx.execute(
                            "update memories set embedding = ?, embeddingModel = ? where id = ? and invalidAt is null and content = ?",
                            params![bytes, model, id, text],
                        )?;
                    }
                    PendingTarget::Ephemeral => {
                        ephTx.execute(
                            "update ephemeralMemories set embedding = ?, embeddingModel = ? where id = ? and content = ?",
                            params![bytes, model, id, text],
                        )?;
                    }
                }
            }
            tx.commit()?;
            ephTx.commit()?;
            Ok(())
        })();
        state.db = Some(db);
        state.ephDb = Some(ephDb);
        writeRes?;
        Ok(true)
    }

    /// 在构建向量客户端前先复用 `MemoryStore` 自身单飞状态判断：
    /// 若未启用、在退避期内或工作区租约无效则返回 `None`；已有任务运行且租约不同时由调用方经 `indexMemoriesWithLease` 排队接力。
    pub fn prepareBackgroundIndex(&self, leaseClient: Option<&str>) -> MemoryResult<Option<String>> {
        self.assertWorkspaceLease(leaseClient)?;
        let state = self.lock()?;
        state.db()?;
        if !state.settings.enabled
            || state.settings.model.is_none()
            || state.failedAt.is_some_and(|t| t.elapsed() < failureBackoff)
        {
            return Ok(None);
        }
        if state.indexTask.as_ref().is_some_and(|t| !t.is_finished())
            && self.workspaceLeaseDir.is_none()
            && state.pendingIndex.is_some()
        {
            return Ok(None);
        }
        Ok(state.settings.model.clone())
    }

    /// 搜索/新增触发后台补齐。索引互斥，正在执行时记录最新一轮补扫及其租约凭据。
    pub fn indexMemoriesWithLease(
        self: &Arc<Self>,
        embedder: Arc<dyn MemoryEmbedder>,
        leaseClient: Option<String>,
    ) -> MemoryResult<()> {
        self.assertWorkspaceLease(leaseClient.as_deref())?;
        let mut state = self.lock()?;
        state.db()?;
        if !state.settings.enabled
            || state.settings.model.is_none()
            || state.failedAt.is_some_and(|t| t.elapsed() < failureBackoff)
        {
            return Ok(());
        }
        if state.indexTask.as_ref().is_some_and(|t| !t.is_finished()) {
            state.pendingIndex = Some((embedder, leaseClient));
            return Ok(());
        }
        state.pendingIndex = None;
        let store = self.clone();
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| MemoryError::new(503, "记忆索引缺少运行时"))?;
        state.indexTask = Some(runtime.spawn(async move {
            store.runIndex(embedder, leaseClient).await;
        }));
        Ok(())
    }

    async fn runIndex(&self, mut embedder: Arc<dyn MemoryEmbedder>, mut leaseClient: Option<String>) {
        loop {
            let model = self.lock().ok().and_then(|s| s.settings.model.clone());
            let mut failed = None;
            if let Some(model) = model {
                for _ in 0..indexRounds {
                    match self
                        .indexRound(&model, &*embedder, leaseClient.as_deref())
                        .await
                    {
                        Ok(true) => {}
                        Ok(false) => break,
                        Err(error)
                            if error.status == 409 && self.workspaceLeaseDir.is_some() =>
                        {
                            // 工作区已被其他客户端接管，立刻停止当前租约的后台写库，不惩罚新持有者的退避窗口。
                            break;
                        }
                        Err(error) => {
                            failed = Some(error);
                            break;
                        }
                    }
                }
            }
            let Ok(mut state) = self.lock() else { return };
            if let Some(error) = failed {
                if state.db.is_some() {
                    state.failedAt = Some(Instant::now());
                    tracing::warn!("记忆向量索引失败，稍后重试：{error}");
                }
            } else if state.db.is_some()
                && state.settings.enabled
                && let Some((nextEmbedder, nextLease)) = state.pendingIndex.take()
            {
                embedder = nextEmbedder;
                leaseClient = nextLease;
                continue;
            }
            state.indexTask.take();
            return;
        }
    }

    pub(super) async fn searchHybridItems(
        self: &Arc<Self>,
        scopes: &[String],
        selfBotFile: Option<&str>,
        query: &str,
        options: SearchOptions,
        embedder: Option<Arc<dyn MemoryEmbedder>>,
        leaseClient: Option<&str>,
    ) -> MemoryResult<(Vec<SearchItem>, &'static str, Option<String>)> {
        let model = {
            let state = self.lock()?;
            state.settings.requireEnabled()?;
            state.db()?;
            state.settings.model.clone()
        };
        let text = jsTrim(query);
        let Some(model) = model.filter(|_| !text.is_empty() && (!scopes.is_empty() || options.crossSession))
        else {
            return Ok((
                self.searchCombined(scopes, selfBotFile, query, options, None)?,
                "keyword",
                None,
            ));
        };
        let found = async {
            let embedder = embedder.ok_or_else(|| MemoryError::new(503, "向量模型不可用"))?;
            let _ = self.indexMemoriesWithLease(embedder.clone(), leaseClient.map(str::to_owned));
            let vectors = embed(
                &*embedder,
                &model,
                &[text.to_owned()],
                Duration::from_secs(8),
            )
            .await?;
            self.searchCombined(
                scopes,
                selfBotFile,
                query,
                options,
                Some((&model, &vectors[0])),
            )
        }
        .await;
        match found {
            Ok(rows) => Ok((rows, "hybrid", None)),
            Err(error) => Ok((
                self.searchCombined(scopes, selfBotFile, query, options, None)?,
                "keyword",
                Some(format!("向量检索暂不可用（{error}），已改用关键词检索")),
            )),
        }
    }
}
