use super::*;
use crate::memory::{
    MemoryEmbedder, MemoryEmbeddingFuture, MemoryError, MemoryResult, MemoryStore,
};
struct Unavailable(u16, String);
impl Unavailable {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self(status, message.into())
    }
}
impl MemoryEmbedder for Unavailable {
    fn embed<'a>(&'a self, _: &'a str, _: &'a [String], _: usize) -> MemoryEmbeddingFuture<'a> {
        let message = self.1.clone();
        let status = self.0;
        Box::pin(async move { Err(MemoryError::new(status, message)) })
    }
}
impl BoundModel {
    /// 配置读取失败会阻止继续读取记忆。可选向量服务不可用时由检索层明确降级。
    pub(crate) async fn embedding(
        self: &Arc<Self>,
        store: &MemoryStore,
    ) -> MemoryResult<Option<Arc<dyn MemoryEmbedder>>> {
        let Some(modelId) = store.embeddingModel()? else {
            return Ok(None);
        };
        if modelId.starts_with("custom:") {
            if self.selection.device != DeviceAccess::LocalOwner {
                return Ok(Some(Arc::new(Unavailable::new(
                    403,
                    "远端设备不能调用自定义向量模型",
                ))));
            }
            return match self.authority.customEmbedder(&modelId).await {
                Ok(embedder) => Ok(Some(embedder)),
                Err(err) => Ok(Some(Arc::new(Unavailable::new(err.status, err.message)))),
            };
        }
        // ACT: Rust 网关 MVP 仅开放文本模型，线上账号向量模型待第二期补齐；避免盲发 /v1/embeddings 报 404/503。
        Ok(Some(Arc::new(Unavailable::new(
            501,
            "线上账号向量模型暂未开放，当前使用关键词检索",
        ))))
    }
}

struct BackgroundCustomEmbedding {
    providers: Arc<OfflineProviderStore>,
    modelId: String,
    upstreamModelId: String,
    providerId: String,
    baseUrl: String,
}

impl MemoryEmbedder for BackgroundCustomEmbedding {
    fn embed<'a>(
        &'a self,
        model: &'a str,
        texts: &'a [String],
        maxBytes: usize,
    ) -> MemoryEmbeddingFuture<'a> {
        Box::pin(async move {
            if model != self.modelId {
                return Err(MemoryError::new(409, "所选向量模型已变更"));
            }
            self.providers
                .requestEmbeddings(
                    &self.providerId,
                    &self.baseUrl,
                    &self.upstreamModelId,
                    texts,
                    maxBytes,
                )
                .await
                .map_err(|err| MemoryError::new(err.status(), err.message()))
        })
    }
}

impl ModelAuthority {
    pub(crate) async fn customEmbedder(&self, modelId: &str) -> MemoryResult<Arc<dyn MemoryEmbedder>> {
        let rest = modelId
            .strip_prefix("custom:")
            .ok_or_else(|| MemoryError::new(400, "自定义向量模型标识格式无效"))?;
        let Some((providerId, upstreamModelId)) = rest.split_once(':') else {
            return Err(MemoryError::new(400, "自定义向量模型标识格式无效"));
        };
        if providerId.is_empty() || upstreamModelId.is_empty() {
            return Err(MemoryError::new(400, "自定义向量模型标识不完整"));
        }
        let list = self
            .providers
            .list()
            .await
            .map_err(|e| MemoryError::new(e.status(), "无法读取离线自定义供应商列表"))?;
        let Some(provider) = list.into_iter().find(|p| p.id == providerId && p.enabled) else {
            return Err(MemoryError::new(403, "所选自定义供应商不存在或已禁用"));
        };
        if provider.protocol == coda_core::offlineProviders::OfflineProviderProtocol::Anthropic {
            return Err(MemoryError::new(400, "Anthropic 协议供应商不支持向量模型"));
        }
        Ok(Arc::new(BackgroundCustomEmbedding {
            providers: self.providers.clone(),
            modelId: modelId.to_owned(),
            upstreamModelId: upstreamModelId.to_owned(),
            providerId: provider.id,
            baseUrl: provider.baseUrl,
        }))
    }

    pub(crate) async fn backgroundEmbedder(
        &self,
        modelId: &str,
        allowLocalCustom: bool,
    ) -> Option<Arc<dyn MemoryEmbedder>> {
        if modelId.starts_with("custom:") {
            if !allowLocalCustom {
                return None;
            }
            match self.customEmbedder(modelId).await {
                Ok(embedder) => Some(embedder),
                Err(err) => {
                    tracing::warn!("[memory] 后台记忆向量索引跳过：{}", err.message);
                    None
                }
            }
        } else {
            // ACT: Rust 网关 MVP 暂未开放 /v1/embeddings，后台向量补齐仅对离线自定义向量模型执行。
            None
        }
    }

    /// 单飞后台补齐记忆向量（同时支持账号网关向量模型与本机离线自定义供应商向量模型）。
    /// `allowLocalCustom` 必须取自真实请求来源：接力或远端配对请求触发时跳过本机离线自定义向量供应商。
    pub(crate) fn spawnIndexMemories(&self, store: Arc<MemoryStore>, allowLocalCustom: bool) {
        self.spawnIndexMemoriesWithLease(store, allowLocalCustom, None);
    }

    /// 带工作区租约凭据的后台向量补齐：对绑定了工程租约的库（如 Science 一论文一库），
    /// 启动前与每轮写库前均核验同一租约，接管后立即停止写入。
    pub(crate) fn spawnIndexMemoriesWithLease(
        &self,
        store: Arc<MemoryStore>,
        allowLocalCustom: bool,
        leaseClient: Option<String>,
    ) {
        if !allowLocalCustom
            && matches!(store.embeddingModel(), Ok(Some(ref id)) if id.starts_with("custom:"))
        {
            return;
        }
        let modelId = match store.prepareBackgroundIndex(leaseClient.as_deref()) {
            Ok(Some(id)) => id,
            Ok(None) => return,
            Err(err) if err.status == 409 => return,
            Err(err) => {
                tracing::warn!("[memory] 后台记忆向量索引预检查失败 (status={}): {}", err.status, err.message);
                return;
            }
        };
        if modelId.starts_with("custom:") && !allowLocalCustom {
            return;
        }
        let authority = self.clone();
        tokio::spawn(async move {
            if store.assertWorkspaceLease(leaseClient.as_deref()).is_err() {
                return;
            }
            if let Some(embedder) = authority.backgroundEmbedder(&modelId, allowLocalCustom).await
                && store.assertWorkspaceLease(leaseClient.as_deref()).is_ok()
                && let Err(err) = store.indexMemoriesWithLease(embedder, leaseClient)
                && err.status != 409
            {
                tracing::warn!("[memory] 启动后台记忆向量索引失败 (status={}): {}", err.status, err.message);
            }
        });
    }
}

#[cfg(feature = "science")]
fn normalizeEmbeddingsJson(bytes: &[u8], expected: usize) -> Result<Vec<Vec<f32>>, (u16, String)> {
    let parsed: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| (502u16, "向量响应 JSON 解析失败".to_owned()))?;
    let Some(items) = parsed.get("data").and_then(serde_json::Value::as_array) else {
        return Err((502, "向量响应缺少 data 字段".to_owned()));
    };
    let mut rows: Vec<(usize, Vec<f32>)> = Vec::with_capacity(items.len());
    for (fallbackIdx, item) in items.iter().enumerate() {
        let idx = item
            .get("index")
            .and_then(serde_json::Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(fallbackIdx);
        let Some(arr) = item.get("embedding").and_then(serde_json::Value::as_array) else {
            return Err((502, "向量响应条目缺少 embedding 数组".to_owned()));
        };
        let mut vec = Vec::with_capacity(arr.len());
        for num in arr {
            let Some(v) = num.as_f64() else {
                return Err((502, "向量元素必须为数值".to_owned()));
            };
            vec.push(v as f32);
        }
        let normSq: f32 = vec.iter().map(|x| x * x).sum();
        if normSq.is_finite() && normSq > 0.0 {
            let norm = normSq.sqrt();
            for x in &mut vec {
                *x /= norm;
            }
        }
        rows.push((idx, vec));
    }
    rows.sort_by_key(|(idx, _)| *idx);
    let out: Vec<Vec<f32>> = rows.into_iter().map(|(_, v)| v).collect();
    if out.len() != expected {
        return Err((502, "返回向量条数与请求文本数量不一致".to_owned()));
    }
    Ok(out)
}

/// 经由 `ModelAuthority` 代理（线上 SSO `/v1/embeddings` 或本机自定义供应商）批量计算并 L2 归一化文本向量。
#[cfg(feature = "science")]
pub(crate) async fn embedTexts(
    authority: &ModelAuthority,
    modelId: &str,
    localOwner: bool,
    texts: &[String],
    maxBytes: usize,
) -> std::result::Result<Vec<Vec<f32>>, (u16, String)> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    if modelId.starts_with("custom:") {
        if !localOwner {
            return Err((403, "远端连接不能调用本机自定义向量模型".to_owned()));
        }
        let embedder = authority
            .customEmbedder(modelId)
            .await
            .map_err(|e| (e.status, e.message))?;
        let bytes = embedder
            .embed(modelId, texts, maxBytes)
            .await
            .map_err(|e| (e.status, e.message))?;
        return normalizeEmbeddingsJson(&bytes, texts.len());
    }

    // ACT: Rust 网关 MVP 暂未开放 /v1/embeddings，待第二期补齐后恢复线上账号向量模型调用。
    Err((501, "线上账号向量模型暂未开放，可在「设置 → 模型供应商」添加离线自定义向量模型".to_owned()))
}

/// 若已配置全局离线自定义向量模型，则返回其模型标识（MVP 网关暂不提供线上向量模型）。
#[cfg(feature = "science")]
pub(crate) async fn resolveScienceEmbeddingModel(
    _authority: &ModelAuthority,
    memory: &MemoryStore,
    localOwner: bool,
) -> Option<String> {
    if let Ok(Some(configured)) = memory.embeddingModel() {
        let trimmed = configured.trim();
        if !trimmed.is_empty() && trimmed.starts_with("custom:") && localOwner {
            return Some(trimmed.to_owned());
        }
    }
    None
}
