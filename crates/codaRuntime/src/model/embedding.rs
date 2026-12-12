use super::{ModelAuthority, OfflineProviderStore};
use std::sync::Arc;

/// 不透明的单模型绑定，调用方不能读取供应商或替换请求地址。
pub(crate) struct CustomEmbedder {
    providers: Arc<OfflineProviderStore>,
    modelId: String,
    upstreamModelId: String,
    providerId: String,
    baseUrl: String,
}

impl CustomEmbedder {
    pub(crate) async fn request(
        &self,
        model: &str,
        texts: &[String],
        maxBytes: usize,
    ) -> Result<Vec<u8>, (u16, String)> {
        if model != self.modelId {
            return Err((409, "所选向量模型已变更".to_owned()));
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
            .map_err(|err| (err.status(), err.message().to_owned()))
    }
}

impl ModelAuthority {
    pub(crate) async fn customEmbedder(
        &self,
        modelId: &str,
        allowLocalCustom: bool,
    ) -> Result<CustomEmbedder, (u16, String)> {
        if !allowLocalCustom {
            return Err((403, "远端设备不能调用自定义向量模型".to_owned()));
        }
        let (providerId, upstreamModelId) = modelId
            .strip_prefix("custom:")
            .and_then(|rest| rest.split_once(':'))
            .ok_or_else(|| (400, "自定义向量模型标识格式无效".to_owned()))?;
        if providerId.is_empty() || upstreamModelId.is_empty() {
            return Err((400, "自定义向量模型标识不完整".to_owned()));
        }
        let list = self
            .providers
            .list()
            .await
            .map_err(|e| (e.status(), "无法读取离线自定义供应商列表".to_owned()))?;
        let Some(provider) = list.into_iter().find(|p| p.id == providerId && p.enabled) else {
            return Err((403, "所选自定义供应商不存在或已禁用".to_owned()));
        };
        if provider.protocol == coda_core::offlineProviders::OfflineProviderProtocol::Anthropic {
            return Err((400, "Anthropic 协议供应商不支持向量模型".to_owned()));
        }
        Ok(CustomEmbedder {
            providers: self.providers.clone(),
            modelId: modelId.to_owned(),
            upstreamModelId: upstreamModelId.to_owned(),
            providerId: provider.id,
            baseUrl: provider.baseUrl,
        })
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
        let embedder = authority.customEmbedder(modelId, localOwner).await?;
        let bytes = embedder.request(modelId, texts, maxBytes).await?;
        return normalizeEmbeddingsJson(&bytes, texts.len());
    }

    // ACT: Rust 网关 MVP 暂未开放 /v1/embeddings，待第二期补齐后恢复线上账号向量模型调用。
    Err((501, "线上账号向量模型暂未开放，可在「设置 → 模型供应商」添加离线自定义向量模型".to_owned()))
}
