use crate::error::{PluginError, Result};
use coda_contracts::{KernelToolResult, ToolDescriptor};
use serde::Serialize;
use serde_json::{Map, Value};

pub const maxWireBytes: usize = 3 * 1024 * 1024;
pub const maxDescriptors: usize = 64;

pub fn checkWireSize(bytes: usize) -> Result<()> {
    if bytes > maxWireBytes {
        return Err(PluginError::tooLarge(
            "WIRE_LIMIT",
            "Plugin JSON payload exceeds 3 MiB limit",
        ));
    }
    Ok(())
}

pub fn parseJsonBounded(raw: &str) -> Result<Value> {
    checkWireSize(raw.len())?;
    serde_json::from_str(raw).map_err(|_| PluginError::invalid("Invalid plugin JSON"))
}

pub fn toJsonBounded<T: Serialize>(value: &T) -> Result<String> {
    let text = serde_json::to_string(value)
        .map_err(|_| PluginError::invalid("Failed to serialize plugin JSON"))?;
    checkWireSize(text.len())?;
    Ok(text)
}

pub fn parseConfigObject(raw: &str) -> Result<Map<String, Value>> {
    match parseJsonBounded(raw)? {
        Value::Object(map) => Ok(map),
        _ => Err(PluginError::invalid(
            "validateConfig must return a plain JSON object",
        )),
    }
}

pub fn parseDescriptors(raw: &str) -> Result<Vec<ToolDescriptor>> {
    let value = parseJsonBounded(raw)?;
    let Value::Array(items) = value else {
        return Err(PluginError::invalid(
            "createTools must return an array of tool descriptors",
        ));
    };
    if items.len() > maxDescriptors {
        return Err(PluginError::invalid(
            "Plugin exceeds maximum of 64 tool descriptors",
        ));
    }
    let mut seenNames = std::collections::HashSet::with_capacity(items.len());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let descriptor: ToolDescriptor = serde_json::from_value(item)
            .map_err(|_| PluginError::invalid("Invalid C3 tool descriptor"))?;
        if !seenNames.insert(descriptor.name.as_str().to_owned()) {
            return Err(PluginError::invalid("Duplicate tool descriptor name"));
        }
        out.push(descriptor);
    }
    Ok(out)
}

pub fn parseToolResult(raw: &str) -> Result<KernelToolResult> {
    let value = parseJsonBounded(raw)?;
    let Value::Object(ref map) = value else {
        return Err(PluginError::invalid("Tool result must be an object"));
    };
    // C3 schema defines isError?: boolean; explicit null is rejected.
    if map.get("isError").is_some_and(Value::is_null) {
        return Err(PluginError::invalid("Tool result isError cannot be null"));
    }
    serde_json::from_value(value).map_err(|_| PluginError::invalid("Invalid C3 tool result"))
}
