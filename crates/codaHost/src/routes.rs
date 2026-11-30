//! Instance-scoped loopback HTTP routes (`routes.register`, `routes.reply`, `routes.chunk`, `routes.remove`).
//!
//! Capability intersection (`declared.routes ∩ granted.routes`), mode filtering, wire-size limits
//! and strict header/status validation are enforced here; actual 127.0.0.1 binding and per-generation
//! token authentication are provided by the trusted `RouteBridge` attached by the host runtime.
use crate::{
    failure, forbidden,
    service::{BoxFuture, sanitizeFailure},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{
    HostCapabilitiesRoutesItem, HostFailure, HostRoutesChunkInput, HostRoutesRegisterInput,
    HostRoutesRegisterInputMode, HostRoutesRegisterOutput, HostRoutesRemoveInput,
    HostRoutesReplyInput,
};
use std::{collections::HashSet, sync::Arc};

// ACT: 单次注册最多 32 条路由，非流式响应体上限 2 MiB，流式单块上限 256 KiB。
pub const maxRoutesPerRegistration: usize = 32;
pub const maxRouteReplyBodyBytes: usize = 2 * 1024 * 1024;
pub const maxRouteChunkBytes: usize = 256 * 1024;
pub const maxRouteHeaders: usize = 64;

/// Trusted instance identity for `routes.*` calls, constructed by the host runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteContext {
    pub instanceId: String,
    pub pluginId: String,
    pub restricted: bool,
}

/// Host-provided implementation backing `routes.*` calls at the instance level.
pub trait RouteBridge: Send + Sync {
    fn register<'a>(
        &'a self,
        context: &'a RouteContext,
        session: &'a Arc<crate::InstanceSession>,
        input: HostRoutesRegisterInput,
    ) -> BoxFuture<'a, Result<HostRoutesRegisterOutput, HostFailure>>;

    fn reply<'a>(
        &'a self,
        context: &'a RouteContext,
        input: HostRoutesReplyInput,
    ) -> BoxFuture<'a, Result<(), HostFailure>>;

    fn chunk<'a>(
        &'a self,
        context: &'a RouteContext,
        input: HostRoutesChunkInput,
    ) -> BoxFuture<'a, Result<(), HostFailure>>;

    fn remove<'a>(
        &'a self,
        context: &'a RouteContext,
        input: HostRoutesRemoveInput,
    ) -> BoxFuture<'a, Result<(), HostFailure>>;
}

pub(crate) struct RouteAttachment {
    pub(crate) context: RouteContext,
    pub(crate) allowedModes: HashSet<HostCapabilitiesRoutesItem>,
    pub(crate) bridge: Arc<dyn RouteBridge>,
}

fn modeFromInput(mode: HostRoutesRegisterInputMode) -> HostCapabilitiesRoutesItem {
    match mode {
        HostRoutesRegisterInputMode::App => HostCapabilitiesRoutesItem::App,
        HostRoutesRegisterInputMode::Loopback => HostCapabilitiesRoutesItem::Loopback,
        HostRoutesRegisterInputMode::OauthCallback => HostCapabilitiesRoutesItem::OauthCallback,
        HostRoutesRegisterInputMode::Mcp => HostCapabilitiesRoutesItem::Mcp,
    }
}

pub(crate) fn intersectModes(
    declared: &[HostCapabilitiesRoutesItem],
    granted: &[HostCapabilitiesRoutesItem],
) -> HashSet<HostCapabilitiesRoutesItem> {
    let approved: HashSet<HostCapabilitiesRoutesItem> = granted.iter().copied().collect();
    declared
        .iter()
        .copied()
        .filter(|mode| approved.contains(mode))
        .collect()
}

fn validateBase64Bounded(raw: &str, limit: usize) -> Result<(), HostFailure> {
    if raw.len() > (limit / 3 + 2) * 4 {
        return Err(failure(413, "BODY_LIMIT", "Route payload exceeds limit"));
    }
    let decoded = STANDARD
        .decode(raw.as_bytes())
        .map_err(|_| failure(400, "INVALID_INPUT", "Invalid base64 route body"))?;
    if decoded.len() > limit {
        return Err(failure(413, "BODY_LIMIT", "Route payload exceeds limit"));
    }
    Ok(())
}

impl RouteAttachment {
    pub(crate) fn new(
        declared: &[HostCapabilitiesRoutesItem],
        granted: &[HostCapabilitiesRoutesItem],
        context: RouteContext,
        bridge: Arc<dyn RouteBridge>,
    ) -> Self {
        Self {
            context,
            allowedModes: intersectModes(declared, granted),
            bridge,
        }
    }

    pub(crate) async fn register(
        &self,
        session: Option<&Arc<crate::InstanceSession>>,
        input: HostRoutesRegisterInput,
    ) -> Result<serde_json::Value, HostFailure> {
        if self.context.restricted {
            return Err(forbidden());
        }
        let mode = modeFromInput(input.mode);
        if !self.allowedModes.contains(&mode) {
            return Err(forbidden());
        }
        if input.routes.is_empty() || input.routes.len() > maxRoutesPerRegistration {
            return Err(failure(400, "INVALID_INPUT", "Invalid route registration list"));
        }
        let mut seen = HashSet::new();
        for route in &input.routes {
            let path = route.path.as_str();
            if path.is_empty() || path.len() > 256 || !path.starts_with('/') {
                return Err(failure(400, "INVALID_INPUT", "Invalid route path"));
            }
            if !seen.insert((route.method, path.to_owned())) {
                return Err(failure(400, "INVALID_INPUT", "Duplicate route entry"));
            }
        }
        let Some(session) = session else {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Route registration requires an active plugin instance",
            ));
        };
        let output = self
            .bridge
            .register(&self.context, session, input)
            .await
            .map_err(sanitizeFailure)?;
        serde_json::to_value(output)
            .map_err(|_| failure(500, "INTERNAL", "Failed to serialize route registration"))
    }

    pub(crate) async fn reply(
        &self,
        input: HostRoutesReplyInput,
    ) -> Result<serde_json::Value, HostFailure> {
        if self.context.restricted || self.allowedModes.is_empty() {
            return Err(forbidden());
        }
        if !(100..=599).contains(&input.response.status) {
            return Err(failure(400, "INVALID_INPUT", "Invalid HTTP status"));
        }
        if input.response.headers.len() > maxRouteHeaders {
            return Err(failure(400, "INVALID_INPUT", "Too many response headers"));
        }
        for (name, value) in &input.response.headers {
            if name.is_empty()
                || name.len() > 128
                || value.len() > 4096
                || name.bytes().any(|b| b <= 0x20 || b >= 0x7f || b == b':')
                || value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
            {
                return Err(failure(400, "INVALID_INPUT", "Invalid response header"));
            }
        }
        validateBase64Bounded(input.response.body.as_str(), maxRouteReplyBodyBytes)?;
        self.bridge
            .reply(&self.context, input)
            .await
            .map_err(sanitizeFailure)?;
        Ok(serde_json::Value::Null)
    }

    pub(crate) async fn chunk(
        &self,
        input: HostRoutesChunkInput,
    ) -> Result<serde_json::Value, HostFailure> {
        if self.context.restricted || self.allowedModes.is_empty() {
            return Err(forbidden());
        }
        validateBase64Bounded(input.data.as_str(), maxRouteChunkBytes)?;
        self.bridge
            .chunk(&self.context, input)
            .await
            .map_err(sanitizeFailure)?;
        Ok(serde_json::Value::Null)
    }

    pub(crate) async fn remove(
        &self,
        input: HostRoutesRemoveInput,
    ) -> Result<serde_json::Value, HostFailure> {
        if self.context.restricted || self.allowedModes.is_empty() {
            return Err(forbidden());
        }
        self.bridge
            .remove(&self.context, input)
            .await
            .map_err(sanitizeFailure)?;
        Ok(serde_json::Value::Null)
    }
}
