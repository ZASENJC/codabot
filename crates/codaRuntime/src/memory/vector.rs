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
}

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

async fn embed(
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

type Pending = (String, String);
impl MemoryStore {
    pub fn embeddingStats(&self, model: &str) -> MemoryResult<EmbeddingStats> {
        Ok(self.lock()?.db()?.query_row("select count(*), sum(case when embeddingModel = ? then 1 else 0 end) from memories where invalidAt is null", [model], |r| Ok(EmbeddingStats {total:r.get(0)?, indexed:r.get(1)?}))?)
    }

    pub(super) fn pending(&self, model: &str) -> MemoryResult<(u64, Vec<Pending>)> {
        let state = self.lock()?;
        let generation = state.settings.generation;
        if !state.settings.enabled
            || state.settings.model.as_deref() != Some(model)
            || state.db.is_none()
        {
            return Ok((generation, vec![]));
        }
        let mut stmt = state.db()?.prepare("select id, content from memories where invalidAt is null and (embeddingModel is null or embeddingModel != ?) order by seq limit ?")?;
        let rows = stmt
            .query_map(params![model, indexBatch], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok((generation, rows))
    }

    async fn indexRound(&self, model: &str, embedder: &dyn MemoryEmbedder) -> MemoryResult<bool> {
        let (generation, rows) = self.pending(model)?;
        if rows.is_empty() {
            return Ok(false);
        }
        let (ids, texts): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let vectors = embed(embedder, model, &texts, Duration::from_secs(60)).await?;
        self.transaction(|db, settings| {
            if !settings.enabled || settings.model.as_deref() != Some(model) { return Ok(false); }
            if generation == settings.generation {
                let mut update = db.prepare("update memories set embedding = ?, embeddingModel = ? where id = ? and invalidAt is null")?;
                for (id, vector) in ids.iter().zip(vectors) {
                    let bytes: Vec<_> = vector.iter().flat_map(|v| v.to_ne_bytes()).collect();
                    update.execute(params![bytes,model,id])?;
                }
            }
            Ok(true)
        })
    }

    /// 在构建向量客户端前先复用 `MemoryStore` 自身单飞状态判断：
    /// 若已有索引任务在跑则直接标记 `indexAgain` 并返回 `None`；若未启用或在退避期内也返回 `None`。
    pub fn prepareBackgroundIndex(&self) -> MemoryResult<Option<String>> {
        let mut state = self.lock()?;
        state.db()?;
        if !state.settings.enabled
            || state.settings.model.is_none()
            || state.failedAt.is_some_and(|t| t.elapsed() < failureBackoff)
        {
            return Ok(None);
        }
        if state.indexTask.as_ref().is_some_and(|t| !t.is_finished()) {
            state.indexAgain = true;
            return Ok(None);
        }
        Ok(state.settings.model.clone())
    }

    /// 搜索/新增触发后台补齐。索引互斥，正在执行时只记录一次补扫请求。
    pub fn indexMemories(self: &Arc<Self>, embedder: Arc<dyn MemoryEmbedder>) -> MemoryResult<()> {
        let mut state = self.lock()?;
        state.db()?;
        if !state.settings.enabled
            || state.settings.model.is_none()
            || state.failedAt.is_some_and(|t| t.elapsed() < failureBackoff)
        {
            return Ok(());
        }
        if state.indexTask.as_ref().is_some_and(|t| !t.is_finished()) {
            state.indexAgain = true;
            return Ok(());
        }
        state.indexAgain = false;
        let store = self.clone();
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| MemoryError::new(503, "记忆索引缺少运行时"))?;
        state.indexTask = Some(runtime.spawn(async move {
            store.runIndex(embedder).await;
        }));
        Ok(())
    }

    async fn runIndex(&self, embedder: Arc<dyn MemoryEmbedder>) {
        loop {
            let model = self.lock().ok().and_then(|s| s.settings.model.clone());
            let mut failed = None;
            if let Some(model) = model {
                for _ in 0..indexRounds {
                    match self.indexRound(&model, &*embedder).await {
                        Ok(true) => {}
                        Ok(false) => break,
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
                    eprintln!("记忆向量索引失败，稍后重试：{error}");
                }
            } else if state.db.is_some()
                && state.settings.enabled
                && std::mem::take(&mut state.indexAgain)
            {
                continue;
            }
            state.indexTask.take();
            return;
        }
    }

    pub(super) async fn searchHybrid(
        self: &Arc<Self>,
        scopes: &[String],
        query: &str,
        embedder: Option<Arc<dyn MemoryEmbedder>>,
    ) -> MemoryResult<(Vec<MemoryEntry>, &'static str, Option<String>)> {
        let model = {
            let state = self.lock()?;
            state.settings.requireEnabled()?;
            state.db()?;
            state.settings.model.clone()
        };
        let text = jsTrim(query);
        let Some(model) = model.filter(|_| !text.is_empty() && !scopes.is_empty()) else {
            return Ok((self.searchMemories(scopes, query)?, "keyword", None));
        };
        let found = async {
            let embedder = embedder.ok_or_else(|| MemoryError::new(503, "向量模型不可用"))?;
            self.indexMemories(embedder.clone())?;
            let vectors = embed(
                &*embedder,
                &model,
                &[text.to_owned()],
                Duration::from_secs(8),
            )
            .await?;
            self.hybridSearch(scopes, query, &model, &vectors[0])
        }
        .await;
        match found {
            Ok(rows) => Ok((rows, "hybrid", None)),
            Err(error) => Ok((
                self.searchMemories(scopes, query)?,
                "keyword",
                Some(format!("向量检索暂不可用（{error}），已改用关键词检索")),
            )),
        }
    }
}
