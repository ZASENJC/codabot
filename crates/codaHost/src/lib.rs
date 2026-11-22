//! One instance per trusted invocation. Dropping the invocation drops its work.
#![allow(non_snake_case, non_upper_case_globals)] // Coda 自有名稱統一使用小駝峰。
pub mod browser;
pub mod control;
mod fetch;
pub mod request;
pub mod service;
pub mod session;
pub mod socket;

pub use browser::{
    BrowserBridge, BrowserContext, BrowserWireIn, BrowserWireOut, BunBrowserBridge,
    maxBrowserScreenshotWireBytes,
};
pub use service::{
    BoxFuture, BunServiceBridge, ServiceBridge, ServiceContext, ServiceWireIn, ServiceWireOut,
    isAllowedServiceAction, sanitizeFailure,
};
pub use session::{
    EmitOutcome, InstanceEventEmitter, InstanceRegistry, InstanceSession, InstanceSubscription,
};

use coda_contracts::{
    HostBrowserInputAction, HostCall, HostCapabilities, HostEvent, HostFailure,
    HostServiceInputService, JsonValue,
};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

struct ServiceAttachment {
    context: ServiceContext,
    bridge: Arc<dyn ServiceBridge>,
}

struct BrowserAttachment {
    context: BrowserContext,
    bridge: Arc<dyn BrowserBridge>,
}

pub struct Invocation {
    origins: HashSet<String>,
    extra: Arc<OnceLock<String>>,
    log: bool,
    events: bool,
    allowedServices: HashSet<HostServiceInputService>,
    services: Option<ServiceAttachment>,
    allowedBrowserActions: HashSet<HostBrowserInputAction>,
    browser: Option<BrowserAttachment>,
    sessionEmitter: Option<InstanceEventEmitter>,
}

pub struct Output {
    pub value: JsonValue,
    pub event: Option<HostEvent>,
}

pub(crate) fn failure(status: i64, code: &'static str, message: &'static str) -> HostFailure {
    HostFailure {
        status,
        code: code.try_into().expect("static host code"),
        message: message.into(),
    }
}

pub(crate) fn forbidden() -> HostFailure {
    failure(
        403,
        "FORBIDDEN",
        "Capability not granted for this invocation",
    )
}

impl Invocation {
    /// `granted` is computed by trusted Rust for this caller, account and device.
    /// Neither manifest requests nor approval data come from the plugin socket.
    pub fn new(declared: &HostCapabilities, granted: &HostCapabilities) -> Self {
        let mut origins = HashSet::new();
        if let (Some(requested), Some(approved)) = (&declared.network, &granted.network) {
            for origin in &requested.origins {
                if approved.origins.contains(origin) && fetch::validOrigin(origin) {
                    origins.insert(origin.to_string());
                }
            }
        }
        Self {
            origins,
            extra: Arc::default(),
            log: declared.log == Some(true) && granted.log == Some(true),
            events: declared.events == Some(true) && granted.events == Some(true),
            allowedServices: HashSet::new(),
            services: None,
            allowedBrowserActions: HashSet::new(),
            browser: None,
            sessionEmitter: None,
        }
    }

    /// Creates an invocation with trusted `service` dispatch enabled for the intersection
    /// of `declared.services` and `granted.services`.
    pub fn withServices(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: ServiceContext,
        bridge: Arc<dyn ServiceBridge>,
    ) -> Self {
        let mut invocation = Self::new(declared, granted);
        invocation.allowedServices =
            service::intersectServices(&declared.services, &granted.services);
        invocation.services = Some(ServiceAttachment { context, bridge });
        invocation
    }

    /// Creates an invocation with trusted `browser` dispatch enabled for the intersection
    /// of `declared.browser` and `granted.browser`.
    pub fn withBrowser(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: BrowserContext,
        bridge: Arc<dyn BrowserBridge>,
    ) -> Self {
        Self::new(declared, granted).attachBrowser(declared, granted, context, bridge)
    }

    /// Attaches trusted `browser` dispatch to an existing invocation (e.g. combined with services).
    pub fn attachBrowser(
        mut self,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: BrowserContext,
        bridge: Arc<dyn BrowserBridge>,
    ) -> Self {
        self.allowedBrowserActions =
            browser::intersectBrowserActions(&declared.browser, &granted.browser);
        self.browser = Some(BrowserAttachment { context, bridge });
        self
    }

    /// Attaches a per-instance event emitter so `events.publish` delivers directly to
    /// the owning `InstanceSession` (single delivery path: `Output.event` is omitted to
    /// avoid duplicate forwarding when `InstanceSession::takeEventReceiver` feeds `EventHub`).
    pub fn withSessionEmitter(mut self, emitter: InstanceEventEmitter) -> Self {
        self.sessionEmitter = Some(emitter);
        self
    }

    pub async fn call(&self, call: HostCall) -> Result<Output, HostFailure> {
        let mut event = None;
        let value = match call {
            HostCall::Fetch {
                version: 1, input, ..
            } => fetch::read(input, &self.origins, self.extra.get()).await?,
            HostCall::Log {
                version: 1, input, ..
            } if self.log => {
                // Free-form text and fields may both contain credentials. Only log the typed level.
                eprintln!("[codaHost] {} [redacted]", input.level);
                Value::Null
            }
            HostCall::EventsPublish {
                version: 1, input, ..
            } if self.events => {
                if input.topic.encode_utf16().count() > 256 {
                    return Err(failure(400, "INVALID_INPUT", "Invalid event topic"));
                }
                let published = HostEvent::Event {
                    topic: input.topic,
                    payload: input.payload,
                };
                if let Some(emitter) = &self.sessionEmitter {
                    let _ = emitter.emit(published);
                } else {
                    event = Some(published);
                }
                Value::Null
            }
            HostCall::Service {
                version: 1, input, ..
            } => {
                let Some(attachment) = &self.services else {
                    return Err(forbidden());
                };
                service::validateServiceInput(&self.allowedServices, &attachment.context, &input)?;
                attachment
                    .bridge
                    .call(&attachment.context, input)
                    .await
                    .map_err(service::sanitizeFailure)?
            }
            HostCall::Browser {
                version: 1, input, ..
            } => {
                let Some(attachment) = &self.browser else {
                    return Err(forbidden());
                };
                browser::validateBrowserInput(
                    &self.allowedBrowserActions,
                    &attachment.context,
                    &input,
                )?;
                let action = input.action;
                let value = attachment
                    .bridge
                    .call(&attachment.context, input)
                    .await
                    .map_err(service::sanitizeFailure)?;
                browser::checkScreenshotWireSize(action, &value)?;
                value
            }
            _ => return Err(forbidden()),
        };
        Ok(Output {
            value: JsonValue(value),
            event,
        })
    }
}
