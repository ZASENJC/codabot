//! 接力的配置与状态（由 Rust `NativeLink` 全权持有）。
use super::{Control, Reply, strictObject, unavailable};
use serde_json::{Map, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Config,
    Status,
}

pub struct BackendError {
    pub status: u16,
    pub message: String,
    pub code: Option<String>,
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    _language: &str,
    input: &Map<String, Value>,
) -> Reply {
    if matches!(op, Op::Config) {
        strictObject(
            input,
            &["autoStart", "primaryWorkspace", "primaryDirectory"],
        )?;
        for key in ["autoStart", "primaryWorkspace"] {
            if input.get(key).is_some_and(|v| !v.is_boolean()) {
                return Err(super::invalidField(key));
            }
        }
        if input
            .get("primaryDirectory")
            .is_some_and(|v| v.as_str().is_none_or(|s| s.encode_utf16().count() > 4096))
        {
            return Err(super::invalidField("primaryDirectory"));
        }
    }
    let link = control.mobileLink.as_ref().ok_or_else(unavailable)?;
    let value = match op {
        Op::Status => link.cloudRelayStatus().await?,
        Op::Config => {
            let autoStart = input.get("autoStart").and_then(Value::as_bool);
            let primaryWorkspace = input.get("primaryWorkspace").and_then(Value::as_bool);
            let primaryDirectory = input
                .get("primaryDirectory")
                .and_then(Value::as_str)
                .map(str::to_owned);
            link.updateCloudRelayConfig(autoStart, primaryWorkspace, primaryDirectory)
                .await?
        }
    };
    #[cfg(feature = "harness")]
    if matches!(op, Op::Config) && !link.relayEnabled() {
        { control.harnessRelay.reset(); control.botRelay.reset(); }
    }
    Ok((value, "成功"))
}
