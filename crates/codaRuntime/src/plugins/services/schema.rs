//! 服务参数的声明式校验，对齐旧 `serviceRouter.ts` 里的 zod 严格对象：
//! 拒绝未知字段、按 UTF-16 计长度、先裁剪再校验、补默认值。
use crate::tools::trimJs;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub(super) enum Shape {
    Text {
        min: usize,
        max: usize,
        trim: bool,
    },
    Int {
        min: i64,
        max: i64,
    },
    Number,
    Float {
        min: f64,
        max: f64,
    },
    Flag,
    Choice(&'static [&'static str]),
    List {
        item: Box<Shape>,
        min: usize,
        max: usize,
    },
    Object(Vec<Field>),
    Record,
    OneOf(Vec<Shape>),
}

pub(super) struct Field {
    name: &'static str,
    shape: Shape,
    required: bool,
    fallback: Option<Value>,
}

pub(super) fn required(name: &'static str, shape: Shape) -> Field {
    Field {
        name,
        shape,
        required: true,
        fallback: None,
    }
}

pub(super) fn optional(name: &'static str, shape: Shape) -> Field {
    Field {
        name,
        shape,
        required: false,
        fallback: None,
    }
}

pub(super) fn defaulted(name: &'static str, shape: Shape, value: Value) -> Field {
    Field {
        name,
        shape,
        required: false,
        fallback: Some(value),
    }
}

pub(super) fn text(min: usize, max: usize) -> Shape {
    Shape::Text {
        min,
        max,
        trim: false,
    }
}

pub(super) fn trimmed(min: usize, max: usize) -> Shape {
    Shape::Text {
        min,
        max,
        trim: true,
    }
}

pub(super) fn int(min: i64, max: i64) -> Shape {
    Shape::Int { min, max }
}

pub(super) fn list(item: Shape, min: usize, max: usize) -> Shape {
    Shape::List {
        item: Box::new(item),
        min,
        max,
    }
}

fn invalid(path: &str) -> String {
    if path.is_empty() {
        "服务参数无效".into()
    } else {
        format!("服务参数无效：{path}")
    }
}

pub(super) fn parse(fields: Vec<Field>, args: Map<String, Value>) -> Result<Value, String> {
    check(&Shape::Object(fields), Value::Object(args), "")
}

fn check(shape: &Shape, value: Value, path: &str) -> Result<Value, String> {
    let fail = || invalid(path);
    match (shape, value) {
        (Shape::Text { min, max, trim }, Value::String(raw)) => {
            let out = if *trim { trimJs(&raw).to_owned() } else { raw };
            let length = out.encode_utf16().count();
            (length >= *min && length <= *max)
                .then_some(Value::String(out))
                .ok_or_else(fail)
        }
        (Shape::Int { min, max }, Value::Number(raw)) => {
            // JS 不区分 3 与 3.0。
            let whole = raw.as_i64().or_else(|| {
                raw.as_f64()
                    .filter(|f| f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_991.0)
                    .map(|f| f as i64)
            });
            whole
                .filter(|n| n >= min && n <= max)
                .map(|n| json!(n))
                .ok_or_else(fail)
        }
        (Shape::Number, value @ Value::Number(_)) => Ok(value),
        (Shape::Float { min, max }, Value::Number(raw)) => raw
            .as_f64()
            .filter(|n| n.is_finite() && n >= min && n <= max)
            .map(|_| Value::Number(raw))
            .ok_or_else(fail),
        (Shape::Flag, value @ Value::Bool(_)) => Ok(value),
        (Shape::Choice(options), Value::String(raw)) => options
            .contains(&raw.as_str())
            .then_some(Value::String(raw))
            .ok_or_else(fail),
        (Shape::List { item, min, max }, Value::Array(items)) => {
            if items.len() < *min || items.len() > *max {
                return Err(fail());
            }
            items
                .into_iter()
                .map(|v| check(item, v, path))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array)
        }
        (Shape::Object(fields), Value::Object(mut input)) => {
            let mut out = Map::new();
            for field in fields {
                match input.remove(field.name) {
                    Some(v) => {
                        out.insert(field.name.into(), check(&field.shape, v, field.name)?);
                    }
                    None if field.required => return Err(invalid(field.name)),
                    None => {
                        if let Some(v) = &field.fallback {
                            out.insert(field.name.into(), v.clone());
                        }
                    }
                }
            }
            input
                .is_empty()
                .then_some(Value::Object(out))
                .ok_or_else(fail)
        }
        (Shape::Record, value @ Value::Object(_)) => Ok(value),
        (Shape::OneOf(options), value) => options
            .iter()
            .find_map(|option| check(option, value.clone(), path).ok())
            .ok_or_else(fail),
        _ => Err(fail()),
    }
}

/// 缺省或数组内字符串互不重复。
pub(super) fn unique(value: Option<&Value>) -> bool {
    let Some(Value::Array(items)) = value else {
        return true;
    };
    let mut seen = HashSet::new();
    items
        .iter()
        .all(|item| item.as_str().is_none_or(|s| seen.insert(s)))
}
