//! 页面目录复用模型层的投影，只适配 HTTP 响应、缓存标志和桥接状态。
use crate::{
    model::{CatalogError, ModelAuthority},
    request::RequestContext,
    turn::TurnError,
};
use axum::{
    Json,
    http::HeaderValue,
    response::{IntoResponse, Response},
};
use coda_core::oidc::Tenant;
use serde_json::{Value, json};

impl From<CatalogError> for TurnError {
    fn from(error: CatalogError) -> Self {
        Self::new(error.status, error.message)
    }
}

impl ModelAuthority {
    pub(crate) async fn listForPage(
        &self,
        local: bool,
        site: Option<Tenant>,
        probe: bool,
        ctx: &RequestContext,
    ) -> Result<Response, TurnError> {
        let (data, stale, bridge) = if probe {
            let bridge = self.magpieCatalog(local)?;
            (bridge.clone(), false, bridge)
        } else {
            let snapshot = self.textCatalog(local, site, true).await?;
            (Value::Array(snapshot.models), snapshot.stale, snapshot.bridge)
        };
        let mut response =
            Json(json!({"code":200,"data":data,"message":ctx.translate("成功")})).into_response();
        let headers = response.headers_mut();
        if stale {
            headers.insert(
                "x-coda-gateway-models",
                HeaderValue::from_static("unavailable"),
            );
        }
        for (key, field) in [
            ("x-coda-magpie-generation", "generation"),
            ("x-coda-magpie-default-model", "defaultModel"),
        ] {
            if let Some(s) = bridge[field].as_str()
                && let Ok(v) = HeaderValue::from_str(s)
            {
                headers.insert(key, v);
            }
        }
        Ok(response)
    }
}
