//! 记忆库决定是否启用向量检索、如何降级与何时补齐索引。供应商绑定由模型层处理。
use super::{MemoryEmbedder, MemoryEmbeddingFuture, MemoryError, MemoryResult, MemoryStore};
use crate::model::{BoundModel, CustomEmbedder, ModelAuthority};
use std::sync::Arc;

impl MemoryEmbedder for CustomEmbedder {
    fn embed<'a>(
        &'a self,
        model: &'a str,
        texts: &'a [String],
        maxBytes: usize,
    ) -> MemoryEmbeddingFuture<'a> {
        Box::pin(async move {
            self.request(model, texts, maxBytes)
                .await
                .map_err(|(status, message)| MemoryError::new(status, message))
        })
    }
}

struct Unavailable(u16, String);

impl MemoryEmbedder for Unavailable {
    fn embed<'a>(&'a self, _: &'a str, _: &'a [String], _: usize) -> MemoryEmbeddingFuture<'a> {
        Box::pin(async move { Err(MemoryError::new(self.0, self.1.clone())) })
    }
}

impl MemoryStore {
    /// 配置读取失败仍返回错误。模型不可用时保留原因，由检索层降级为关键词检索。
    pub(crate) async fn embedder(
        &self,
        model: &BoundModel,
    ) -> MemoryResult<Option<Arc<dyn MemoryEmbedder>>> {
        let Some(modelId) = self.embeddingModel()? else {
            return Ok(None);
        };
        if !modelId.starts_with("custom:") {
            return Ok(Some(Arc::new(Unavailable(
                501,
                "线上账号向量模型暂未开放，当前使用关键词检索".to_owned(),
            ))));
        }
        let result = model.authority().customEmbedder(&modelId, model.isLocalOwner()).await;
        let embedder: Arc<dyn MemoryEmbedder> = match result {
            Ok(embedder) => Arc::new(embedder),
            Err((status, message)) => Arc::new(Unavailable(status, message)),
        };
        Ok(Some(embedder))
    }

    /// 网关暂未开放向量服务。只有受信入口确认的本机主人可触发自定义模型补齐。
    pub(crate) fn spawnIndexMemories(
        self: &Arc<Self>,
        authority: &ModelAuthority,
        allowLocalCustom: bool,
        leaseClient: Option<String>,
    ) {
        if !allowLocalCustom {
            return;
        }
        let modelId = match self.prepareBackgroundIndex(leaseClient.as_deref()) {
            Ok(Some(id)) if id.starts_with("custom:") => id,
            Ok(_) => return,
            Err(err) if err.status == 409 => return,
            Err(err) => {
                tracing::warn!("[memory] 后台记忆向量索引预检查失败 (status={}): {}", err.status, err.message);
                return;
            }
        };
        let store = self.clone();
        let authority = authority.clone();
        tokio::spawn(async move {
            if store.assertWorkspaceLease(leaseClient.as_deref()).is_err() {
                return;
            }
            let embedder = match authority.customEmbedder(&modelId, allowLocalCustom).await {
                Ok(embedder) => Arc::new(embedder),
                Err((_, message)) => {
                    tracing::warn!("[memory] 后台记忆向量索引跳过：{message}");
                    return;
                }
            };
            // 绑定供应商期间租约可能已被接管。索引入口与各批写入仍核对同一凭据。
            if store.assertWorkspaceLease(leaseClient.as_deref()).is_ok()
                && let Err(err) = store.indexMemoriesWithLease(embedder, leaseClient)
                && err.status != 409
            {
                tracing::warn!("[memory] 启动后台记忆向量索引失败 (status={}): {}", err.status, err.message);
            }
        });
    }
}
