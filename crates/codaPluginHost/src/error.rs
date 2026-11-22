use coda_contracts::{HostFailure, HostId};
use std::fmt;

#[derive(Clone, Debug)]
pub struct PluginError {
    pub status: i64,
    pub code: String,
    pub message: String,
    pub(crate) fatal: bool,
}

pub type Result<T> = std::result::Result<T, PluginError>;

fn truncateUtf8(text: &mut String, maxBytes: usize) {
    if text.len() <= maxBytes {
        return;
    }
    let mut end = maxBytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

impl PluginError {
    pub fn new(status: i64, code: impl Into<String>, message: impl Into<String>) -> Self {
        let mut message = message.into();
        truncateUtf8(&mut message, 512);
        Self {
            status,
            code: code.into(),
            message,
            fatal: false,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, "INVALID_INPUT", message)
    }

    pub fn notFound(message: impl Into<String>) -> Self {
        Self::new(404, "TOOL_NOT_FOUND", message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(409, "ALREADY_LOADED", message)
    }

    pub fn cancelled() -> Self {
        Self::new(409, "CANCELLED", "Plugin execution cancelled")
    }

    pub fn tooLarge(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(413, code, message)
    }

    pub fn busy(message: impl Into<String>) -> Self {
        Self::new(429, "BUSY", message)
    }

    pub fn instanceLimit(limit: usize) -> Self {
        Self::new(
            429,
            "PLUGIN_INSTANCE_LIMIT",
            format!("Plugin instance limit ({limit}) reached"),
        )
    }

    pub fn timeout() -> Self {
        Self::new(504, "TIMEOUT", "Plugin execution timed out")
    }

    pub fn cpuLimit() -> Self {
        Self::new(504, "CPU_LIMIT", "QuickJS CPU budget exceeded").fatal()
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, "PLUGIN_ERROR", message)
    }

    pub fn fatal(mut self) -> Self {
        self.fatal = true;
        self
    }

    pub fn failure(&self) -> HostFailure {
        HostFailure {
            status: self.status,
            code: HostId::try_from(self.code.as_str())
                .unwrap_or_else(|_| HostId::try_from("PLUGIN_ERROR").expect("static code")),
            message: self.message.clone(),
        }
    }
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PluginError {}

impl From<std::io::Error> for PluginError {
    fn from(_: std::io::Error) -> Self {
        Self::invalid("Invalid host call")
    }
}

impl From<serde_json::Error> for PluginError {
    fn from(_: serde_json::Error) -> Self {
        Self::invalid("Invalid plugin JSON")
    }
}

impl From<rquickjs::Error> for PluginError {
    fn from(error: rquickjs::Error) -> Self {
        if matches!(error, rquickjs::Error::Allocation) {
            Self::tooLarge("MEMORY_LIMIT", "QuickJS memory limit exceeded").fatal()
        } else {
            Self::internal("QuickJS execution failed")
        }
    }
}

impl From<HostFailure> for PluginError {
    fn from(failure: HostFailure) -> Self {
        Self::new(failure.status, failure.code.as_str(), failure.message)
    }
}
