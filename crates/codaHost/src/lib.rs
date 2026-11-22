//! One instance per trusted invocation. Dropping the invocation drops its work.
#![allow(non_snake_case, non_upper_case_globals)] // Coda 自有名稱統一使用小駝峰。
pub mod control;
mod fetch;
pub mod request;
pub mod socket;

use coda_contracts::{HostCall, HostCapabilities, HostEvent, HostFailure, JsonValue};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

pub struct Invocation {
    origins: HashSet<String>,
    extra: Arc<OnceLock<String>>,
    log: bool,
    events: bool,
}

pub struct Output {
    pub value: JsonValue,
    pub event: Option<HostEvent>,
}

fn failure(status: i64, code: &'static str, message: &'static str) -> HostFailure {
    HostFailure {
        status,
        code: code.try_into().expect("static host code"),
        message: message.into(),
    }
}

fn forbidden() -> HostFailure {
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
        }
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
                event = Some(HostEvent::Event {
                    topic: input.topic,
                    payload: input.payload,
                });
                Value::Null
            }
            _ => return Err(forbidden()),
        };
        Ok(Output {
            value: JsonValue(value),
            event,
        })
    }
}
