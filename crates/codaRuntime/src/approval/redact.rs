//! 对齐 `apps/desktop/server/src/utils/mcp/redaction.ts`：工具结果与复核参数里的密钥字段一律脱敏。
use crate::{context::jsJson, tools::trimJs};
use coda_contracts::{KernelContent, KernelJson, KernelToolResult};
use serde_json::{Map, Value};
use std::collections::HashSet;

const redacted: &str = "[REDACTED]";

fn endsWithAscii(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len()
        && text.as_bytes()[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

/// `<head>.?<tail>$`：非 u 模式的 `.` 是除换行类以外的单个 UTF-16 单元。
fn endsWithGap(key: &str, head: &str, tail: &str) -> bool {
    if !endsWithAscii(key, tail) {
        return false;
    }
    let rest = &key[..key.len() - tail.len()];
    if endsWithAscii(rest, head) {
        return true;
    }
    rest.chars().next_back().is_some_and(|c| {
        c.len_utf16() == 1
            && !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
            && endsWithAscii(&rest[..rest.len() - c.len_utf8()], head)
    })
}

/// `/(?:api.?key|access.?token|refresh.?token|password|secret|authorization|cookie)$|^token$/i`，
/// 非 u 模式的忽略大小写只折叠 ASCII。
pub(crate) fn secretKey(key: &str) -> bool {
    key.eq_ignore_ascii_case("token")
        || endsWithGap(key, "api", "key")
        || endsWithGap(key, "access", "token")
        || endsWithGap(key, "refresh", "token")
        || ["password", "secret", "authorization", "cookie"]
            .iter()
            .any(|tail| endsWithAscii(key, tail))
}

/// JS 真值：JSON 里只有 false、0、空串与 null 为假。
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// 插件配置字段名由插件自定，按 configRules 中的 sensitive 或密码输入框声明脱敏。
fn sensitiveFields(rules: Option<&Value>, fields: &mut HashSet<String>) {
    let Some(Value::Array(items)) = rules else {
        return;
    };
    for rule in items {
        let Value::Object(rule) = rule else { continue };
        if let Some(Value::String(field)) = rule.get("field")
            && (rule.get("sensitive") == Some(&Value::Bool(true))
                || rule.get("props").and_then(|p| p.get("type")) == Some(&Value::from("password")))
        {
            fields.insert(field.clone());
        }
        sensitiveFields(rule.get("children"), fields);
        if let Some(Value::Array(control)) = rule.get("control") {
            for item in control {
                sensitiveFields(item.get("rule"), fields);
            }
        }
    }
}

fn redactString(text: &str) -> String {
    let trimmed = trimJs(text);
    let looksJson = (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'));
    if !looksJson {
        return text.to_owned();
    }
    match serde_json::from_str::<Value>(text) {
        Ok(parsed) => jsJson(&redactSecrets(&parsed)),
        // 文本可能含 serde 无法无损表示的代理项或超范围数字。不能把未审查的密钥原样回传。
        Err(_) if text.contains('"') => redacted.to_owned(),
        Err(_) => text.to_owned(),
    }
}

fn redactObject(record: &Map<String, Value>) -> Value {
    let mut masked = HashSet::new();
    if matches!(record.get("config"), Some(Value::Object(_))) {
        sensitiveFields(record.get("configRules"), &mut masked);
    }
    let fields = record.iter().map(|(key, item)| {
        let value = if secretKey(key) {
            Value::from(if truthy(item) { redacted } else { "" })
        } else if key == "config" && !masked.is_empty() {
            match redactSecrets(item) {
                Value::Object(config) => Value::Object(
                    config
                        .into_iter()
                        .map(|(field, value)| {
                            if masked.contains(&field) && truthy(&value) {
                                (field, Value::from(redacted))
                            } else {
                                (field, value)
                            }
                        })
                        .collect(),
                ),
                other => other,
            }
        } else {
            redactSecrets(item)
        };
        (key.clone(), value)
    });
    Value::Object(fields.collect())
}

pub fn redactSecrets(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(redactSecrets).collect()),
        Value::String(text) => Value::String(redactString(text)),
        Value::Object(record) => redactObject(record),
        _ => value.clone(),
    }
}

/// 对应 redactToolOutput：只改文字块与 details，图片原样保留。
pub fn redactResult(result: KernelToolResult) -> KernelToolResult {
    KernelToolResult {
        content: result
            .content
            .into_iter()
            .map(|part| match part {
                KernelContent::Text { text } => KernelContent::Text {
                    text: redactString(&text),
                },
                // 图片字节与媒体引用（工作区路径和元数据）不是工具输出的正文，原样保留。
                part @ (KernelContent::Image { .. }
                | KernelContent::Audio { .. }
                | KernelContent::Video { .. }
                | KernelContent::Resource { .. }) => part,
            })
            .collect(),
        details: KernelJson(redactSecrets(&result.details.0)),
        is_error: result.is_error,
    }
}
