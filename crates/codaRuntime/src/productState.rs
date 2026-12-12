//! 读取产品启用设置。缺省启用的语义由工具目录与签名包管理共用。
#![allow(non_snake_case, non_upper_case_globals)]
pub(crate) mod bundle;

use serde_json::{Value, json};
use std::{fs, path::Path};

#[cfg(feature = "harness")]
pub(crate) const harnessEnabledPointer: &str = "/settings/harness/enabled";

pub(crate) fn readSettingsJson(data: &Path) -> Value {
    fs::read(data.join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_else(|| json!({}))
}

pub(crate) fn enabled(data: &Path, pointer: &str) -> bool {
    readSettingsJson(data).pointer(pointer) != Some(&Value::Bool(false))
}

#[cfg(feature = "harness")]
pub(crate) fn isHarnessEnabled(data: &Path) -> bool {
    enabled(data, harnessEnabledPointer)
}
