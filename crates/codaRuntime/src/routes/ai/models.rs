//! `GET /api/ai/models`：文本模型目录与 Magpie 桥接探测，对照 `apps/desktop/server/src/routes/ai/models.ts`。
use super::super::{Caller, Control, Fail, Out, guard, invalidField, strictObject};
use crate::{
    desktop::Language,
    dispatch::{RequestContext, RequestSource},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::oidc::Tenant;
use serde_json::{Map, Value};
use std::sync::Arc;

fn parseTenantOpt(input: &Map<String, Value>) -> Result<Option<Tenant>, Fail> {
    match input.get("siteId") {
        None => Ok(None),
        Some(Value::String(s)) => match s.as_str() {
            "coda" => Ok(Some(Tenant::Coda)),
            "siteA" => Ok(Some(Tenant::SiteA)),
            "siteB" => Ok(Some(Tenant::SiteB)),
            _ => Err(invalidField("siteId")),
        },
        Some(_) => Err(invalidField("siteId")),
    }
}

pub(super) async fn handle(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::localClient(caller)?;
    strictObject(input, &["siteId", "magpieOnly"])?;
    let siteId = parseTenantOpt(input)?;
    let magpieOnly = match input.get("magpieOnly") {
        None => false,
        Some(Value::String(s)) if s == "1" => true,
        Some(_) => return Err(invalidField("magpieOnly")),
    };
    let authority = control.model.as_ref().ok_or_else(|| {
        TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "模型目录暂时不可用")
    })?;
    let isLocal = matches!(caller.source, RequestSource::Local);
    let effectiveSite = if isLocal { siteId } else { None };
    let mut ctx = RequestContext::local(None, Arc::new(Language));
    ctx.source = caller.source.clone();
    ctx.localOwner = caller.localOwner;
    ctx.language = Some(caller.language.clone());
    let response = authority
        .listForPage(isLocal && caller.localOwner, effectiveSite, magpieOnly, &ctx)
        .await?;
    Ok(Out::Raw(response))
}
