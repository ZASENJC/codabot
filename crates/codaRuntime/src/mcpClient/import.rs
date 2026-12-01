//! JSON 导入，对应 `importMcpServers` 的解析部分。整批通过后由 `routes/mcp/servers.rs` 一次写盘。
use super::{
    McpError,
    config::{self, Server},
};
use serde_json::{Map, Value, json};

const entryLimit: usize = 128;
const fields: &[&str] = &[
    "id",
    "name",
    "type",
    "transport",
    "enabled",
    "disabled",
    "codaEnabled",
    "command",
    "args",
    "env",
    "cwd",
    "url",
    "headers",
];

fn normalized(value: &Value) -> &Value {
    static http: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| Value::from("http"));
    if value == "streamable-http" {
        &http
    } else {
        value
    }
}

fn server(index: usize, key: Option<&str>, value: &Value) -> Result<Server, McpError> {
    let label = format!("第 {} 个 MCP 配置", index + 1);
    let invalid = |message: &str| McpError::invalid(format!("{label}{message}"));
    let Value::Object(map) = value else {
        return Err(invalid("必须是 JSON 对象"));
    };
    if map.keys().any(|field| !fields.contains(&field.as_str())) {
        return Err(invalid("包含不支持的字段，请保留名称、连接方式和连接参数"));
    }
    let kind = map.get("type");
    let transport = map.get("transport");
    if kind
        .zip(transport)
        .is_some_and(|(kind, transport)| normalized(kind) != normalized(transport))
    {
        return Err(invalid("的 type 与 transport 不一致"));
    }
    let disabled = match map.get("disabled") {
        None => None,
        Some(Value::Bool(disabled)) => Some(*disabled),
        Some(_) => return Err(invalid("的 disabled 必须是布尔值")),
    };
    let enabled = map.get("enabled");
    if enabled
        .zip(disabled)
        .is_some_and(|(enabled, disabled)| enabled.as_bool() == Some(disabled))
    {
        return Err(invalid("的 enabled 与 disabled 冲突"));
    }
    let mut config: Map<String, Value> = map
        .iter()
        .filter(|(field, _)| !["id", "type", "disabled"].contains(&field.as_str()))
        .map(|(field, value)| (field.clone(), value.clone()))
        .collect();
    if let Some(key) = key {
        config.insert("name".into(), json!(key));
    }
    let transport = transport.or(kind).cloned().unwrap_or_else(|| {
        json!(if map.contains_key("url") {
            "http"
        } else {
            "stdio"
        })
    });
    config.insert("transport".into(), normalized(&transport).clone());
    config.insert(
        "enabled".into(),
        enabled
            .cloned()
            .unwrap_or_else(|| json!(!disabled.unwrap_or(false))),
    );
    config::parse(&Value::Object(config))
        .map_err(|field| invalid(&format!("的 {field} 格式无效，请检查必填项和字段类型")))
}

/// 接受 `mcpServers` 对象、配置数组或单个配置。返回的配置不带编号。
pub(crate) fn parse(source: &str) -> Result<Vec<Value>, McpError> {
    let parsed: Value = serde_json::from_str(source)
        .map_err(|_| McpError::invalid("请输入有效的 MCP JSON 配置"))?;
    let entries: Vec<(Option<&str>, &Value)> = match &parsed {
        Value::Object(map) if map.contains_key("mcpServers") => map["mcpServers"]
            .as_object()
            .ok_or_else(|| McpError::invalid("mcpServers 必须是以服务名称为键的 JSON 对象"))?
            .iter()
            .map(|(name, value)| (Some(name.as_str()), value))
            .collect(),
        Value::Array(items) => items.iter().map(|value| (None, value)).collect(),
        Value::Object(_) => vec![(None, &parsed)],
        _ => {
            return Err(McpError::invalid(
                "请提供 mcpServers 对象或带名称的 MCP 配置",
            ));
        }
    };
    if entries.is_empty() || entries.len() > entryLimit {
        return Err(McpError::invalid("一次可导入 1 至 128 个 MCP 服务"));
    }
    entries
        .into_iter()
        .enumerate()
        .map(|(index, (key, value))| server(index, key, value).map(|server| server.toValue()))
        .collect()
}
