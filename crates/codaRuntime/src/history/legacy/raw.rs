use super::{Result, invalid};
use coda_kernel::KernelError;
use serde_json::{Map, Number, Value, value::RawValue};

// 忽略十进制表示中的无效零、指数写法差异，保留有效数字和数量级。
fn decimal(raw: &str) -> (bool, String, i64) {
    let negative = raw.starts_with('-');
    let raw = raw.trim_start_matches('-');
    let (mantissa, exponent) = raw.split_once(['e', 'E']).unwrap_or((raw, "0"));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return (negative, String::new(), 0);
    }
    let exponent = exponent
        .parse::<i64>()
        .unwrap_or(if exponent.starts_with('-') {
            i64::MIN
        } else {
            i64::MAX
        });
    let magnitude = exponent.saturating_add(digits.len() as i64 - fraction.len() as i64);
    (negative, digits.trim_end_matches('0').to_owned(), magnitude)
}

fn number(raw: &str, strict: bool) -> Result<Value> {
    let float: f64 = raw.parse().map_err(|_| KernelError("C3_INVALID_JSON"))?;
    if strict {
        let rendered = if float == 0.0 {
            String::from("0")
        } else {
            Number::from_f64(float)
                .ok_or(KernelError("lossy_number"))?
                .to_string()
        };
        if raw != rendered && decimal(raw) != decimal(&rendered) {
            return Err(KernelError("lossy_number"));
        }
    }
    serde_json::from_str(raw).map_err(|_| KernelError("lossy_number"))
}

struct Frame {
    value: Value,
    key: String,
}

// 先验证整行语法，再按原 token 读键和数字。直接反序列化 Value 会覆盖重复键，
// 且会把用户恰好取名为 serde_json 内部标记的对象误当作特殊值。
pub(super) fn parse(line: &str, strict: bool) -> Result<Value> {
    parseValue(line, strict, false)
}

pub(super) fn boundedView(line: &str) -> Result<Value> {
    parseValue(line, false, true)
}

// C3 已由 SessionFile 保存原行。回放审计最深只到系统快照的工具声明，
// 更深处仍逐项核对重复键、数值和 Unicode，避免克隆与业务无关的扩展数据。
pub(in crate::history) fn auditValue(line: &str) -> Result<Value> {
    parseValue(line, true, true)
}

fn parseValue(line: &str, strict: bool, audit: bool) -> Result<Value> {
    let raw = serde_json::from_str::<&RawValue>(line)
        .map_err(|_| KernelError("C3_INVALID_JSON"))?
        .get();
    let bytes = raw.as_bytes();
    let mut frames: Vec<Frame> = Vec::new();
    let mut root = Value::Null;
    let mut offset = 0;
    while offset < bytes.len() {
        let start = offset;
        offset += 1;
        let value = match bytes[start] {
            b'{' | b'[' => {
                // 后续映射要克隆并序列化完整 Value；超过递归栈预算时保留原档。
                if !audit && frames.len() >= 256 {
                    return Err(KernelError("resource_limit"));
                }
                let value = if bytes[start] == b'{' {
                    Value::Object(Map::new())
                } else {
                    Value::Array(Vec::new())
                };
                frames.push(Frame {
                    value,
                    key: String::new(),
                });
                continue;
            }
            b'}' | b']' => frames.pop().ok_or(invalid)?.value,
            b':' | b',' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            b'"' => {
                while bytes[offset] != b'"' {
                    offset += if bytes[offset] == b'\\' { 2 } else { 1 };
                }
                offset += 1;
                let key = raw[offset..]
                    .trim_start_matches([' ', '\n', '\t', '\r'])
                    .starts_with(':');
                let text: String = serde_json::from_str(&raw[start..offset]).map_err(|_| {
                    KernelError(if key {
                        "C3_INVALID_IDENTIFIER"
                    } else {
                        "C3_INVALID_CONTENT"
                    })
                })?;
                if key {
                    let frame = frames.last_mut().ok_or(invalid)?;
                    if strict && frame.value.get(&text).is_some() {
                        return Err(KernelError("duplicate_key"));
                    }
                    frame.key = text;
                    continue;
                }
                Value::String(text)
            }
            b't' => {
                offset = start + 4;
                Value::Bool(true)
            }
            b'f' => {
                offset = start + 5;
                Value::Bool(false)
            }
            b'n' => {
                offset = start + 4;
                Value::Null
            }
            _ => {
                while bytes
                    .get(offset)
                    .is_some_and(|b| matches!(b, b'0'..=b'9' | b'.' | b'+' | b'-' | b'e' | b'E'))
                {
                    offset += 1;
                }
                number(&raw[start..offset], strict)?
            }
        };
        let omit = audit && frames.len() > 12;
        match frames.last_mut() {
            Some(Frame {
                value: Value::Object(object),
                key,
            }) => {
                object.insert(std::mem::take(key), if omit { Value::Null } else { value });
            }
            Some(Frame {
                value: Value::Array(array),
                ..
            }) => {
                if !omit {
                    array.push(value);
                }
            }
            Some(_) => return Err(invalid),
            None => root = value,
        }
    }
    Ok(root)
}
