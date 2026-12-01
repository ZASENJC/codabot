//! Trusted browser capability bridge (`HostCall::Browser`).
//!
//! `Invocation::new` leaves browser access disabled (always 403). Callers that want to expose
//! host browser actions construct an `Invocation::withBrowser` (or attach via `attachBrowser`)
//! with a trusted `BrowserContext` and a `BrowserBridge` implementation (the desktop uses
//! `coda_runtime::executors::NativeBrowserBridge`). Host-only settings (`executablePath`,
//! `allowPrivateNetwork`) are strictly owned by the host and are rejected if passed in guest `args`.
use crate::{failure, forbidden, service::BoxFuture};
use coda_contracts::{
    HostBrowserInput, HostBrowserInputAction, HostCapabilitiesBrowserItem, HostFailure,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, time::Duration};

// ACT: 單一瀏覽器橋並發在途呼叫上限 16；超過立即回 429 BUSY。
pub const maxPendingBrowserCalls: usize = 16;
pub const defaultBrowserTimeout: Duration = Duration::from_secs(40);
// 截圖序列化上限低於 3 MiB maxWire，保留充足餘裕避免撐爆控制通道。
pub const maxBrowserScreenshotWireBytes: usize = 2_306_867;

const forbiddenGuestArgKeys: &[&str] = &["executablePath", "allowPrivateNetwork"];

/// Trusted caller identity constructed by the host for a single browser tool invocation.
/// Never derived from guest JS or `coda-plugin-host`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserContext {
    pub instanceId: String,
    pub pluginId: String,
    pub callId: String,
    pub workspaceId: Option<String>,
    pub ownerSessionId: String,
    pub isOwner: bool,
    pub restricted: bool,
    pub mobile: bool,
}

/// Transport-agnostic async bridge used by `Invocation::call` to forward approved
/// `HostCall::Browser` requests to the host browser runtime.
pub trait BrowserBridge: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a BrowserContext,
        input: HostBrowserInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

pub(crate) fn actionFromCapability(item: HostCapabilitiesBrowserItem) -> HostBrowserInputAction {
    match item {
        HostCapabilitiesBrowserItem::Open => HostBrowserInputAction::Open,
        HostCapabilitiesBrowserItem::Navigate => HostBrowserInputAction::Navigate,
        HostCapabilitiesBrowserItem::Snapshot => HostBrowserInputAction::Snapshot,
        HostCapabilitiesBrowserItem::Read => HostBrowserInputAction::Read,
        HostCapabilitiesBrowserItem::Click => HostBrowserInputAction::Click,
        HostCapabilitiesBrowserItem::Hover => HostBrowserInputAction::Hover,
        HostCapabilitiesBrowserItem::Type => HostBrowserInputAction::Type,
        HostCapabilitiesBrowserItem::PressKey => HostBrowserInputAction::PressKey,
        HostCapabilitiesBrowserItem::Scroll => HostBrowserInputAction::Scroll,
        HostCapabilitiesBrowserItem::Screenshot => HostBrowserInputAction::Screenshot,
        HostCapabilitiesBrowserItem::Tabs => HostBrowserInputAction::Tabs,
        HostCapabilitiesBrowserItem::NewTab => HostBrowserInputAction::NewTab,
        HostCapabilitiesBrowserItem::SelectTab => HostBrowserInputAction::SelectTab,
        HostCapabilitiesBrowserItem::CloseTab => HostBrowserInputAction::CloseTab,
        HostCapabilitiesBrowserItem::Close => HostBrowserInputAction::Close,
    }
}

pub(crate) fn intersectBrowserActions(
    declared: &[HostCapabilitiesBrowserItem],
    granted: &[HostCapabilitiesBrowserItem],
) -> HashSet<HostBrowserInputAction> {
    let approved: HashSet<HostCapabilitiesBrowserItem> = granted.iter().copied().collect();
    declared
        .iter()
        .copied()
        .filter(|item| approved.contains(item))
        .map(actionFromCapability)
        .collect()
}

pub(crate) fn validateBrowserInput(
    allowedActions: &HashSet<HostBrowserInputAction>,
    context: &BrowserContext,
    input: &HostBrowserInput,
) -> Result<(), HostFailure> {
    if context.restricted || context.mobile || !allowedActions.contains(&input.action) {
        return Err(forbidden());
    }
    if context.ownerSessionId.trim().is_empty() {
        return Err(failure(
            400,
            "INVALID_INPUT",
            "Browser invocation missing ownerSessionId",
        ));
    }
    for key in forbiddenGuestArgKeys {
        if input.args.contains_key(*key) {
            return Err(failure(
                400,
                "INVALID_INPUT",
                "Host-managed browser settings cannot be overridden by plugin arguments",
            ));
        }
    }
    Ok(())
}

pub(crate) fn checkScreenshotWireSize(
    action: HostBrowserInputAction,
    value: &Value,
) -> Result<(), HostFailure> {
    if action != HostBrowserInputAction::Screenshot {
        return Ok(());
    }
    let encodedLen = serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX);
    if encodedLen > maxBrowserScreenshotWireBytes {
        return Err(failure(
            413,
            "FRAME_LIMIT",
            "Browser screenshot exceeds wire size limit",
        ));
    }
    Ok(())
}
