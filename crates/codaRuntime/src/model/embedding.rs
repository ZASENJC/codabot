use super::*;
use crate::memory::{
    MemoryEmbedder, MemoryEmbeddingFuture, MemoryError, MemoryResult, MemoryStore,
};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use coda_core::desktopAccount::{RelayAgent, proxy};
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
        // 此 router 只在进程内发送下方固定请求；RelayAgent 不启动连接。
        let router = proxy::router(
            account.clone(),
            RelayAgent::new(account.clone()),
            Arc::new(token.clone().into()),
        );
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
