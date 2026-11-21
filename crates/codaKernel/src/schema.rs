use jsonschema::{PatternOptions, Validator};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;

// Every input string and key has already passed the scalar decoder below. Replace
// just the UTF-16 surrogate predicate, which Rust regex cannot represent, with false.
fn specialize(node: &mut Value, bare: &Value, typed: &Value) {
    if node == bare || node == typed {
        *node = Value::Bool(false);
    } else {
        match node {
            Value::Object(map) => map.values_mut().for_each(|n| specialize(n, bare, typed)),
            Value::Array(arr) => arr.iter_mut().for_each(|n| specialize(n, bare, typed)),
            _ => {}
        }
    }
}

fn compile(shape: &str) -> Validator {
    let mut contracts: Value = serde_json::from_str(include_str!(
        "../../../packages/contracts/clientSchema.json"
    ))
    .expect("checked-in C3 schema");
    let defs = &mut contracts["definitions"];
    let bare = defs["SessionHeader"]["properties"]["workspace"]["not"].clone();
    let typed = json!({"type":"string", "pattern":bare["pattern"]});
    specialize(defs, &bare, &typed);
    // Only the reader recognizes the scalar-compatible subset of legacy v1. Do
    // not rewrite an instance's header or grant write access to an old session.
    if shape == "sessionHeader" {
        defs["SessionHeader"]["properties"]["version"]["enum"] = json!([1, 2]);
    }
    let root = json!({
        "$ref": contracts["properties"][shape]["$ref"],
        "definitions": contracts["definitions"].take()
    });
    jsonschema::draft7::options()
        .with_pattern_options(PatternOptions::regex())
        // C3 checks the base64 alphabet and padding via its pattern, without decoding.
        .without_content_encoding_support("base64")
        .build(&root)
        .expect("valid C3 session schema")
}

pub(crate) fn header(value: &Value) -> bool {
    static SCHEMA: LazyLock<Validator> = LazyLock::new(|| compile("sessionHeader"));
    SCHEMA.is_valid(value)
}

pub(crate) fn entry(value: &Value) -> bool {
    static SCHEMA: LazyLock<Validator> = LazyLock::new(|| compile("sessionEntry"));
    SCHEMA.is_valid(value)
}

struct Frame {
    value: Value,
    key: String,
}

fn unicode(raw: &str, frames: &[Frame], key: bool) -> &'static str {
    if !key && let Some(root) = frames.first() {
        match root.key.as_str() {
            "metadata" | "usage" | "data" | "details" | "label" | "summary" => {
                return "C3_INVALID_CONTENT";
            }
            "content" | "replacement"
                if frames
                    .get(2)
                    .is_some_and(|b| matches!(b.key.as_str(), "args" | "text")) =>
            {
                return "C3_INVALID_CONTENT";
            }
            // type may come after name. Ignore opaque values, including the failed string.
            "name" => {
                if let Ok(fields) = serde_json::from_str::<HashMap<String, &RawValue>>(raw)
                    && let Some(kind) = fields.get("type")
                    && serde_json::from_str::<String>(kind.get())
                        .is_ok_and(|kind| kind == "sessionInfo")
                {
                    return "C3_INVALID_CONTENT";
                }
            }
            _ => {}
        }
    }
    "C3_INVALID_IDENTIFIER"
}

// RawValue checks the entire grammar iteratively. The deepest constrained C3 v2
// container is message.content[].args (depth 4). Keep a bounded validation tree;
// inspect every scalar below it too, but persist only the original UTF-8 row.
pub(crate) fn parse(line: &str) -> Result<Value, &'static str> {
    parseValue(line, 8, true)
}

pub(crate) fn args(line: &str) -> Result<Value, &'static str> {
    // Executing arguments is not archive validation: reject oversized depth rather
    // than substituting the bounded projection delivered to the archive validator.
    parseValue(line, 64, false)
}

fn parseValue(line: &str, limit: usize, project: bool) -> Result<Value, &'static str> {
    let raw = serde_json::from_str::<&RawValue>(line)
        .map_err(|_| "C3_INVALID_JSON")?
        .get();
    let mut frames = Vec::<Frame>::new();
    let (mut depth, mut cursor) = (0usize, 0);
    let mut root = Value::Null;
    while cursor < raw.len() {
        let byte = raw.as_bytes()[cursor];
        let start = cursor;
        cursor += 1;
        let value = match byte {
            b'{' | b'[' => {
                depth += 1;
                if !project && depth > limit {
                    return Err("TOOL_ARGUMENTS_TOO_DEEP");
                }
                if depth <= limit {
                    frames.push(Frame {
                        value: if byte == b'{' {
                            Value::Object(Default::default())
                        } else {
                            Value::Array(Vec::new())
                        },
                        key: String::new(),
                    });
                }
                continue;
            }
            b'}' | b']' => {
                depth -= 1;
                if depth >= limit {
                    continue;
                }
                frames.pop().unwrap().value
            }
            b',' | b':' | b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => {
                let mut scalar =
                    serde_json::Deserializer::from_str(&raw[start..]).into_iter::<&RawValue>();
                let token = scalar
                    .next()
                    .and_then(Result::ok)
                    .ok_or("C3_INVALID_JSON")?
                    .get();
                cursor = start + scalar.byte_offset();
                let key = byte == b'"' && raw[cursor..].trim_start().starts_with(':');
                // Only scalars go through Value's deserializer. Constructing objects
                // via Map::insert keeps every user key literal, including serde's own markers.
                let value = serde_json::from_str::<Value>(token).map_err(|_| {
                    if byte == b'"' {
                        unicode(raw, &frames, key)
                    } else {
                        "C3_INVALID_JSON"
                    }
                })?;
                if depth > limit {
                    continue;
                }
                if key {
                    let Value::String(key) = value else {
                        unreachable!()
                    };
                    frames.last_mut().unwrap().key = key;
                    continue;
                }
                value
            }
        };
        if let Some(frame) = frames.last_mut() {
            match &mut frame.value {
                Value::Object(map) => {
                    if !project && map.contains_key(&frame.key) {
                        return Err("DUPLICATE_TOOL_ARGUMENT");
                    }
                    map.insert(std::mem::take(&mut frame.key), value);
                }
                Value::Array(items) => items.push(value),
                _ => unreachable!(),
            }
        } else {
            root = value;
        }
    }
    Ok(root)
}
