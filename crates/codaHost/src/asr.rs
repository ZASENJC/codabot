//! Trusted ASR (speech-to-text) capability gate and bridge (`HostCall::Asr`).
//!
//! `Invocation::new` leaves ASR disabled (always 403). Callers that want to expose
//! audio transcription attach an `AsrAttachment` (via `Invocation::withAsr` or
//! `Invocation::attachAsr`) with a trusted `AsrContext` and an `AsrBridge`
//! implementation (the desktop uses `coda_runtime::executors::NativeAsrBridge`). Audio files
//! are preflighted against mounted `FsAttachment` roots before forwarding to the bridge.
use crate::{
    failure, forbidden,
    fs::FsAttachment,
    service::{BoxFuture, sanitizeFailure},
};
use coda_contracts::{HostAsrInput, HostAsrOutput, HostCapabilities, HostFailure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::watch;

// ACT: 單一 ASR 橋並發在途上限預設 1；超過立即回 429 BUSY。
pub const maxPendingAsrCalls: usize = 1;
pub const defaultAsrTimeout: Duration = Duration::from_secs(600);
pub const maxAsrInputBytes: u64 = 100 * 1024 * 1024;
pub const maxAsrOutputTextBytes: usize = 2 * 1024 * 1024;

const maxAsrLangBytes: usize = 40;

const allowedAudioExtensions: &[&str] = &[
    "wav", "mp3", "m4a", "aac", "aif", "aiff", "caf", "flac", "ogg", "opus", "webm",
];

/// Trusted caller identity constructed by the host for a single ASR invocation.
/// Never derived from guest JS or `coda-plugin-host`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsrContext {
    pub instanceId: String,
    pub pluginId: String,
    pub callId: String,
    pub workspaceId: Option<String>,
    pub isOwner: bool,
    pub restricted: bool,
}

/// Transport-agnostic async bridge used by `Invocation::call` to forward validated
/// `HostCall::Asr` requests to the host ASR runtime.
pub trait AsrBridge: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a AsrContext,
        input: HostAsrInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

/// Validates a simplified BCP-47 language tag (`^[a-zA-Z]{2,3}(?:-[a-zA-Z0-9]{2,8})*$`, 1–40 chars).
pub fn isValidAsrLang(lang: &str) -> bool {
    if lang.is_empty() || lang.len() > maxAsrLangBytes || !lang.is_ascii() {
        return false;
    }
    let mut parts = lang.split('-');
    let Some(primary) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&primary.len()) || !primary.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    for sub in parts {
        if !(2..=8).contains(&sub.len()) || !sub.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
    }
    true
}

fn isAllowedAudioPath(relative: &str) -> bool {
    if relative.is_empty() || relative.chars().any(char::is_control) {
        return false;
    }
    let fileName = match relative.rfind('/') {
        Some(idx) => &relative[idx + 1..],
        None => relative,
    };
    let Some(dot) = fileName.rfind('.') else {
        return false;
    };
    if dot == 0 || dot + 1 >= fileName.len() {
        return false;
    }
    let ext = &fileName[dot + 1..];
    allowedAudioExtensions
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(ext))
}

fn parseAsrOutput(value: Value) -> Result<Value, HostFailure> {
    let output: HostAsrOutput = serde_json::from_value(value)
        .map_err(|_| failure(502, "BAD_GATEWAY", "Invalid ASR response payload"))?;
    if output.text.len() > maxAsrOutputTextBytes {
        return Err(failure(
            502,
            "BAD_GATEWAY",
            "ASR transcription exceeds maximum text size",
        ));
    }
    serde_json::to_value(output)
        .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to serialize ASR output"))
}

/// Host attachment pairing a trusted `AsrContext`, capability gate, and `AsrBridge`.
pub struct AsrAttachment {
    context: AsrContext,
    bridge: Arc<dyn AsrBridge>,
    allowed: bool,
}

impl AsrAttachment {
    pub fn new(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: AsrContext,
        bridge: Arc<dyn AsrBridge>,
    ) -> Self {
        let allowed = declared.asr == Some(true) && granted.asr == Some(true);
        Self {
            context,
            bridge,
            allowed,
        }
    }

    pub fn context(&self) -> &AsrContext {
        &self.context
    }

    pub fn isAllowed(&self) -> bool {
        self.allowed && !self.context.restricted
    }

    pub(crate) async fn execute(
        &self,
        fs: Option<&FsAttachment>,
        mut revokeRx: watch::Receiver<bool>,
        input: HostAsrInput,
    ) -> Result<Value, HostFailure> {
        let Some(fs) = fs else {
            return Err(forbidden());
        };
        if !self.isAllowed() || fs.isRestricted() {
            return Err(forbidden());
        }
        if let Some(ref lang) = input.lang
            && !isValidAsrLang(lang)
        {
            return Err(failure(400, "INVALID_INPUT", "Invalid ASR language tag"));
        }
        if !isAllowedAudioPath(input.input.relative.as_str()) {
            return Err(failure(
                400,
                "INVALID_INPUT",
                "Unsupported ASR audio file format",
            ));
        }
        let meta = fs.verifyReadableFile(&input.input).await?;
        if meta.size == 0 {
            return Err(failure(400, "INVALID_INPUT", "ASR audio file is empty"));
        }
        if meta.size > maxAsrInputBytes {
            return Err(failure(
                413,
                "EFBIG",
                "ASR audio file exceeds 100 MiB size limit",
            ));
        }
        if *revokeRx.borrow() {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Plugin instance has been unloaded",
            ));
        }
        let callFut = self.bridge.call(&self.context, input);
        let rawValue = tokio::select! {
            biased;
            _ = revokeRx.wait_for(|revoked| *revoked) => {
                return Err(failure(
                    409,
                    "INSTANCE_REVOKED",
                    "Plugin instance has been unloaded",
                ));
            }
            result = callFut => result.map_err(sanitizeFailure)?,
        };
        parseAsrOutput(rawValue)
    }
}
