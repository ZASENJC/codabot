use super::*;
use crate::memory::{
    MemoryEmbedder, MemoryEmbeddingFuture, MemoryError, MemoryResult, MemoryStore,
};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use coda_core::desktopAccount::proxy;
use serde_json::json;
use uuid::Uuid;

struct AccountEmbedding {
    turn: Arc<BoundModel>,
    modelId: String,
    snapshot: DesktopAccountSnapshot,
    router: Router,
    token: String,
}
struct Unavailable(u16, &'static str);
impl MemoryEmbedder for Unavailable {
    fn embed<'a>(&'a self, _: &'a str, _: &'a [String], _: usize) -> MemoryEmbeddingFuture<'a> {
        Box::pin(async move { Err(MemoryError::new(self.0, self.1)) })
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
            let reason = if self.selection.device == DeviceAccess::LocalOwner {
                "当前供应商代理无法绑定向量模型与地址修订"
            } else {
                "远端设备不能调用自定义向量模型"
            };
            return Ok(Some(Arc::new(Unavailable(403, reason))));
        }
        if !routes::isEmbedding(&modelId) {
            return Ok(Some(Arc::new(Unavailable(
                409,
                "所选模型不属于向量模型目录",
            ))));
        }
        let account = &self.authority.account;
        let snapshot = match &self.identity {
            Identity::Account { snapshot, .. } => Some(snapshot.clone()),
            _ => match account.currentAccount().await {
                Ok(view) => view.snapshot,
                Err(_) => {
                    return Ok(Some(Arc::new(Unavailable(
                        503,
                        "无法读取向量模型的账号状态",
                    ))));
                }
            },
        };
        let Some(snapshot) = snapshot else {
            return Ok(Some(Arc::new(Unavailable(401, "账号向量模型需要登录"))));
        };
        let project = &self.selection.project;
        if project.cloud
            && (project.siteId != Some(snapshot.tenant)
                || project.userId.as_ref() != Some(&snapshot.userId))
        {
            return Ok(Some(Arc::new(Unavailable(403, "账号与工程绑定不一致"))));
        }
        let token = Uuid::new_v4().to_string();
        // 此 router 只在进程内发送下方固定请求，不挂载中继控制面。
        let router = proxy::router(account.clone(), Arc::new(token.clone().into()));
        Ok(Some(Arc::new(AccountEmbedding {
            turn: self.clone(),
            modelId,
            snapshot,
            router,
            token,
        })))
    }
}
impl MemoryEmbedder for AccountEmbedding {
    fn embed<'a>(
        &'a self,
        model: &'a str,
        texts: &'a [String],
        maxBytes: usize,
    ) -> MemoryEmbeddingFuture<'a> {
        Box::pin(async move {
            let changed = || MemoryError::new(409, "账号、工程或所选模型已变更");
            if model != self.modelId
                || self.turn.inputs.current().await.map_err(|_| changed())? != self.turn.selection
            {
                return Err(changed());
            }
            let account = &self.turn.authority.account;
            let models = account
                .listGatewayModels(Some(self.snapshot.tenant), true)
                .await
                .map_err(|e| MemoryError::new(e.status(), "无法核验账号向量模型"))?;
            if models.snapshot != self.snapshot
                || models.stale == Some(true)
                || !models.modelIds.contains(&self.modelId)
            {
                return Err(changed());
            }
            let request=Request::post("/a/gateway/bearer/v1/embeddings").header("x-coda-vault-proxy-token",&self.token).header("x-coda-account-tenant",self.snapshot.tenant.asStr()).header("x-coda-account-epoch",self.snapshot.epoch.to_string()).header("content-type","application/json").body(Body::from(json!({"model":model,"input":texts,"encoding_format":"float","request_id":Uuid::new_v4()}).to_string())).map_err(|_|MemoryError::new(400,"向量请求无效"))?;
            let response = coda_core::gateway::callLocal(self.router.clone(), request).await;
            if !response.status().is_success() {
                return Err(MemoryError::new(
                    response.status().as_u16(),
                    "账号向量请求失败",
                ));
            }
            let bytes = to_bytes(response.into_body(), maxBytes)
                .await
                .map_err(|_| MemoryError::new(502, "向量响应无效或超限"))?;
            account
                .assertAccountSnapshot(&self.snapshot)
                .await
                .map_err(|_| changed())?;
            if self.turn.inputs.current().await.map_err(|_| changed())? != self.turn.selection {
                return Err(changed());
            }
            Ok(bytes.to_vec())
        })
    }
}

struct BackgroundAccountEmbedding {
    account: Arc<DesktopAccountAuthority>,
    modelId: String,
    snapshot: DesktopAccountSnapshot,
    router: Router,
    token: String,
}

impl MemoryEmbedder for BackgroundAccountEmbedding {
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
            let request = Request::post("/a/gateway/bearer/v1/embeddings")
                .header("x-coda-vault-proxy-token", &self.token)
                .header("x-coda-account-tenant", self.snapshot.tenant.asStr())
                .header("x-coda-account-epoch", self.snapshot.epoch.to_string())
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "model": model,
                        "input": texts,
                        "encoding_format": "float",
                        "request_id": Uuid::new_v4(),
                    })
                    .to_string(),
                ))
                .map_err(|_| MemoryError::new(400, "向量请求无效"))?;
            let response = coda_core::gateway::callLocal(self.router.clone(), request).await;
            if !response.status().is_success() {
                return Err(MemoryError::new(
                    response.status().as_u16(),
                    "账号向量请求失败",
                ));
            }
            let bytes = to_bytes(response.into_body(), maxBytes)
                .await
                .map_err(|_| MemoryError::new(502, "向量响应无效或超限"))?;
            self.account
                .assertAccountSnapshot(&self.snapshot)
                .await
                .map_err(|_| MemoryError::new(409, "账号已变更"))?;
            Ok(bytes.to_vec())
        })
    }
}

struct BackgroundCustomEmbedding {
    modelId: String,
    upstreamModelId: String,
    providerId: String,
    baseUrl: String,
    updatedAt: u64,
    router: Router,
    token: String,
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
            let request = Request::post(format!("/p/{}/v1/embeddings", self.providerId))
                .header("x-coda-vault-proxy-token", &self.token)
                .header("x-coda-provider-base-url", &self.baseUrl)
                .header("x-coda-provider-updated-at", self.updatedAt.to_string())
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "model": self.upstreamModelId,
                        "input": texts,
                        "encoding_format": "float",
                    })
                    .to_string(),
                ))
                .map_err(|_| MemoryError::new(400, "向量请求无效"))?;
            let response = coda_core::gateway::callLocal(self.router.clone(), request).await;
            if !response.status().is_success() {
                return Err(MemoryError::new(
                    response.status().as_u16(),
                    "自定义向量请求失败",
                ));
            }
            let bytes = to_bytes(response.into_body(), maxBytes)
                .await
                .map_err(|_| MemoryError::new(502, "向量响应无效或超限"))?;
            Ok(bytes.to_vec())
        })
    }
}

impl ModelAuthority {
    /// 单飞后台补齐记忆向量（同时支持账号网关向量模型与本机离线自定义供应商向量模型）。
    /// 直接复用 `MemoryStore` 自身的单飞与退避状态；失败时输出不含凭据的诊断日志。
    pub(crate) fn spawnIndexMemories(&self, store: Arc<MemoryStore>) {
        let modelId = match store.prepareBackgroundIndex() {
            Ok(Some(id)) => id,
            Ok(None) => return,
            Err(err) => {
                eprintln!("[memory] 后台记忆向量索引预检查失败 (status={}): {}", err.status, err.message);
                return;
            }
        };
        let authority = self.clone();
        tokio::spawn(async move {
            let embedder: Option<Arc<dyn MemoryEmbedder>> = if let Some(rest) =
                modelId.strip_prefix("custom:")
            {
                let Some((providerId, upstreamModelId)) = rest.split_once(':') else {
                    eprintln!("[memory] 后台记忆向量索引跳过：自定义向量模型标识格式无效");
                    return;
                };
                if providerId.is_empty() || upstreamModelId.is_empty() {
                    eprintln!("[memory] 后台记忆向量索引跳过：自定义向量模型标识不完整");
                    return;
                }
                let list = match authority.providers.list().await {
                    Ok(list) => list,
                    Err(_) => {
                        eprintln!("[memory] 后台记忆向量索引失败：无法读取离线自定义供应商列表");
                        return;
                    }
                };
                let Some(provider) = list.into_iter().find(|p| p.id == providerId && p.enabled)
                else {
                    eprintln!("[memory] 后台记忆向量索引跳过：所选自定义供应商不存在或已禁用");
                    return;
                };
                let token = Uuid::new_v4().to_string();
                let router = customRouter(authority.providers.clone(), token.clone());
                let upstreamId = upstreamModelId.to_owned();
                Some(Arc::new(BackgroundCustomEmbedding {
                    modelId,
                    upstreamModelId: upstreamId,
                    providerId: provider.id,
                    baseUrl: provider.baseUrl,
                    updatedAt: provider.updatedAt,
                    router,
                    token,
                }))
            } else if routes::isEmbedding(&modelId) {
                let current = match authority.account.currentAccount().await {
                    Ok(current) => current,
                    Err(_) => {
                        eprintln!("[memory] 后台记忆向量索引失败：无法读取账号状态");
                        return;
                    }
                };
                let Some(snapshot) = current.snapshot else {
                    return;
                };
                let token = Uuid::new_v4().to_string();
                let router =
                    proxy::router(authority.account.clone(), Arc::new(token.clone().into()));
                Some(Arc::new(BackgroundAccountEmbedding {
                    account: authority.account.clone(),
                    modelId,
                    snapshot,
                    router,
                    token,
                }))
            } else {
                None
            };
            if let Some(embedder) = embedder
                && let Err(err) = store.indexMemories(embedder)
            {
                eprintln!("[memory] 启动后台记忆向量索引失败 (status={}): {}", err.status, err.message);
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
    if let Some(rest) = modelId.strip_prefix("custom:") {
        if !localOwner {
            return Err((403, "远端连接不能调用本机自定义向量模型".to_owned()));
        }
        let Some((providerId, upstreamModelId)) = rest.split_once(':') else {
            return Err((400, "自定义向量模型标识格式无效".to_owned()));
        };
        if providerId.is_empty() || upstreamModelId.is_empty() {
            return Err((400, "自定义向量模型标识不完整".to_owned()));
        }
        let list = authority
            .providers
            .list()
            .await
            .map_err(|e| (e.status(), "无法读取自定义供应商列表".to_owned()))?;
        let Some(provider) = list.into_iter().find(|p| p.id == providerId && p.enabled) else {
            return Err((403, "所选自定义供应商不存在或已禁用".to_owned()));
        };
        if provider.protocol == coda_core::offlineProviders::OfflineProviderProtocol::Anthropic {
            return Err((400, "Anthropic 协议供应商不支持向量模型".to_owned()));
        }
        let token = Uuid::new_v4().to_string();
        let router = customRouter(authority.providers.clone(), token.clone());
        let embedder = BackgroundCustomEmbedding {
            modelId: modelId.to_owned(),
            upstreamModelId: upstreamModelId.to_owned(),
            providerId: provider.id,
            baseUrl: provider.baseUrl,
            updatedAt: provider.updatedAt,
            router,
            token,
        };
        let bytes = embedder
            .embed(modelId, texts, maxBytes)
            .await
            .map_err(|e| (e.status, e.message))?;
        return normalizeEmbeddingsJson(&bytes, texts.len());
    }

    if !routes::isEmbedding(modelId) {
        return Err((409, "所选模型不属于向量模型目录".to_owned()));
    }
    let current = authority
        .account
        .currentAccount()
        .await
        .map_err(|e| (e.status(), "无法读取账号状态".to_owned()))?;
    let Some(snapshot) = current.snapshot else {
        return Err((401, "账号向量模型需要先登录".to_owned()));
    };
    let models = authority
        .account
        .listGatewayModels(Some(snapshot.tenant), true)
        .await
        .map_err(|e| (e.status(), "无法核验账号向量模型".to_owned()))?;
    if models.snapshot != snapshot || models.stale == Some(true) || !models.modelIds.iter().any(|m| m == modelId) {
        return Err((409, "所选网关向量模型当前不可用或已过期".to_owned()));
    }
    let token = Uuid::new_v4().to_string();
    let router = proxy::router(authority.account.clone(), Arc::new(token.clone().into()));
    let embedder = BackgroundAccountEmbedding {
        account: authority.account.clone(),
        modelId: modelId.to_owned(),
        snapshot,
        router,
        token,
    };
    let bytes = embedder
        .embed(modelId, texts, maxBytes)
        .await
        .map_err(|e| (e.status, e.message))?;
    normalizeEmbeddingsJson(&bytes, texts.len())
}

/// 若已配置全局向量模型或账号网关存在可用向量模型，则返回其模型标识。
#[cfg(feature = "science")]
pub(crate) async fn resolveScienceEmbeddingModel(
    authority: &ModelAuthority,
    memory: &MemoryStore,
    localOwner: bool,
) -> Option<String> {
    if let Ok(Some(configured)) = memory.embeddingModel() {
        let trimmed = configured.trim();
        if !trimmed.is_empty() && (!trimmed.starts_with("custom:") || localOwner) {
            return Some(trimmed.to_owned());
        }
    }
    if let Ok(models) = authority.account.listGatewayModels(None, true).await
        && models.stale != Some(true)
    {
        return models
            .modelIds
            .into_iter()
            .find(|id| routes::isEmbedding(id));
    }
    None
}
