//! `question.ask` 的参数表，对齐旧路由的 `questionAskSchema`。
//! 严格对象挡住插件伪造 `permission`、`modelChoice` 等宿主专用字段。
use super::schema::{Field, Shape, list, optional, parse, required, trimmed, unique};
use serde_json::{Map, Value};
use std::collections::HashSet;

const choiceTypes: &[&str] = &["radio", "checkbox", "select"];

fn options() -> Shape {
    list(trimmed(1, 300), 0, 20)
}

fn field() -> Vec<Field> {
    vec![
        required("field", trimmed(1, 64)),
        required("title", trimmed(1, 200)),
        required(
            "type",
            Shape::Choice(&[
                "input",
                "textarea",
                "radio",
                "checkbox",
                "select",
                "inputNumber",
                "switch",
            ]),
        ),
        optional("required", Shape::Flag),
        optional("options", options()),
        optional("placeholder", trimmed(0, 300)),
        optional(
            "defaultValue",
            Shape::OneOf(vec![
                trimmed(0, 8000),
                Shape::Number,
                Shape::Flag,
                options(),
            ]),
        ),
    ]
}

fn fieldName(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
        && !["constructor", "prototype"].contains(&name)
}

pub(super) fn arguments(args: Map<String, Value>) -> Result<Value, String> {
    // 字段名在旧 schema 里不裁剪，带空白的名字应当拒绝而不是裁掉后放行。
    let untrimmed = args
        .get("fields")
        .and_then(Value::as_array)
        .is_some_and(|fields| {
            fields
                .iter()
                .any(|f| f["field"].as_str().is_some_and(|name| !fieldName(name)))
        });
    if untrimmed {
        return Err("字段名不可用".into());
    }
    let out = parse(
        vec![
            required("title", trimmed(1, 100)),
            required("question", trimmed(1, 4000)),
            optional("options", options()),
            optional("multiple", Shape::Flag),
            optional("defaultValue", options()),
            optional("fields", list(Shape::Object(field()), 0, 12)),
        ],
        args,
    )?;
    if !unique(out.get("options")) {
        return Err("选项不能重复".into());
    }
    let fields = out.get("fields").and_then(Value::as_array);
    let mut names = HashSet::new();
    for entry in fields.into_iter().flatten() {
        if !names.insert(entry["field"].as_str()) {
            return Err("字段名不能重复".into());
        }
        if !unique(entry.get("options")) {
            return Err("选项不能重复".into());
        }
        let needsOptions = entry["type"]
            .as_str()
            .is_some_and(|kind| choiceTypes.contains(&kind));
        if needsOptions && entry["options"].as_array().is_none_or(Vec::is_empty) {
            return Err("选择类字段必须提供选项".into());
        }
    }
    if fields.is_some_and(|f| !f.is_empty())
        && ["options", "multiple", "defaultValue"]
            .iter()
            .any(|key| out.get(*key).is_some())
    {
        return Err("动态表单不能同时提供顶层选项配置".into());
    }
    Ok(out)
}
