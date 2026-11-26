use super::*;

/// `/api/agent/answer` 正文里除 directory、callId 外的部分。和旧路由一样只校验、不改写原值。
#[derive(Clone, Debug, Default)]
pub struct AnswerInput {
    pub cancelled: bool,
    pub skipped: bool,
    pub answer: Option<String>,
    pub values: Option<Map<String, Value>>,
}

/// 解析旧路由的正文：返回原样的 directory、callId 与回答。directory 交宿主按请求授权后再规范化。
pub fn parseAnswerBody(body: &Value) -> Result<(String, String, AnswerInput), TurnError> {
    let invalid = || badRequest("参数错误");
    let fields = body.as_object().ok_or_else(invalid)?;
    let directory = fields
        .get("directory")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if directory.is_empty() || utf16(directory) > 4096 {
        return Err(invalid());
    }
    let callId = fields
        .get("callId")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if !validUuid(callId) {
        return Err(invalid());
    }
    let flag = |key: &str| match fields.get(key) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(invalid()),
    };
    let answer = match fields.get("answer") {
        None => None,
        Some(Value::String(text)) => {
            let trimmed = utf16(trimJs(text));
            if trimmed == 0 || trimmed > 8000 {
                return Err(invalid());
            }
            Some(text.clone())
        }
        Some(_) => return Err(invalid()),
    };
    let values = match fields.get("values") {
        None => None,
        Some(Value::Object(values)) => {
            for (key, value) in values {
                let ok = utf16(key) <= 64
                    && match value {
                        Value::String(s) => utf16(s) <= 8000,
                        Value::Number(_) | Value::Bool(_) | Value::Null => true,
                        Value::Array(items) => {
                            items.len() <= 20
                                && items
                                    .iter()
                                    .all(|i| i.as_str().is_some_and(|s| utf16(s) <= 300))
                        }
                        Value::Object(_) => false,
                    };
                if !ok {
                    return Err(invalid());
                }
            }
            Some(values.clone())
        }
        Some(_) => return Err(invalid()),
    };
    Ok((
        directory.into(),
        callId.into(),
        AnswerInput {
            cancelled: flag("cancelled")?,
            skipped: flag("skipped")?,
            answer,
            values,
        },
    ))
}

/// zod 的 uuid 格式：8-4-4-4-12 位十六进制，版本 1–8、RFC 变体，另接受全 0 与全 f。
pub(crate) fn validUuid(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    if lower == "00000000-0000-0000-0000-000000000000"
        || lower == "ffffffff-ffff-ffff-ffff-ffffffffffff"
    {
        return true;
    }
    bytes.iter().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => *b == b'-',
        14 => (b'1'..=b'8').contains(b),
        19 => b"89abAB".contains(b),
        _ => b.is_ascii_hexdigit(),
    })
}

fn jsText(value: &Value) -> String {
    match value {
        Value::Number(n) => ryu_js::Buffer::new()
            .format_finite(n.as_f64().unwrap_or_default())
            .into(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// 按发问时的原始声明校验回答，对应 answerQuestion 的授权卡、模型选择卡、表单与自由回答四支。
pub(crate) fn resolveAnswer(card: &Value, input: &AnswerInput) -> Result<Value, TurnError> {
    let options: Vec<&str> = card
        .get("options")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let truthy =
        |key: &str| !matches!(card.get(key), None | Some(Value::Null | Value::Bool(false)));
    if truthy("permission") {
        return match input.answer.as_deref() {
            Some(answer) if options.contains(&answer) => Ok(json!({"answer": answer})),
            _ => Err(badRequest("请选择当前授权卡上的选项")),
        };
    }
    let modelParams = truthy("modelChoice")
        .then(|| card.get("modelParams"))
        .flatten()
        .filter(|v| !v.is_null());
    if let Some(modelParams) = modelParams {
        let answer = input
            .answer
            .as_deref()
            .filter(|a| options.contains(a))
            .ok_or_else(|| badRequest("请选择模型"))?;
        let fields = modelParams
            .get(answer)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut result = json!({"answer": answer});
        if !fields.is_empty() {
            let empty = Map::new();
            let (values, present) =
                parseFieldValues(&fields, Some(input.values.as_ref().unwrap_or(&empty)))?;
            if present {
                result["values"] = Value::Object(values);
            }
        }
        return Ok(result);
    }
    let fields = card
        .get("fields")
        .and_then(Value::as_array)
        .filter(|f| !f.is_empty());
    if let Some(fields) = fields {
        let (values, _) = parseFieldValues(fields, input.values.as_ref())?;
        let lines: Vec<String> = fields
            .iter()
            .filter_map(|field| {
                let value = values.get(field.get("field")?.as_str()?)?;
                let shown = match value {
                    Value::Array(items) => items.iter().map(jsText).collect::<Vec<_>>().join("、"),
                    Value::Bool(b) => if *b { "是" } else { "否" }.into(),
                    other => jsText(other),
                };
                let title = field.get("title").map(jsText).unwrap_or_default();
                Some(format!("{title}：{shown}"))
            })
            .collect();
        let answer = if lines.is_empty() {
            "未填写可选项".into()
        } else {
            lines.join("\n")
        };
        return Ok(json!({"answer": answer, "values": values}));
    }
    let text = input.answer.as_deref().map(trimJs).unwrap_or_default();
    if text.is_empty() || utf16(text) > 8000 {
        return Err(badRequest("请输入回答"));
    }
    Ok(json!({"answer": text}))
}

/// 对应 parseFieldValues：选择类只接受声明的选项，多余字段一律拒绝。
/// 第二个返回值表示输入里出现过已声明的字段（旧实现据此决定是否附带 values）。
fn parseFieldValues(
    fields: &[Value],
    input: Option<&Map<String, Value>>,
) -> Result<(Map<String, Value>, bool), TurnError> {
    let invalid = || badRequest("请按要求填写表单");
    let input = input.ok_or_else(invalid)?;
    let mut declared = HashSet::new();
    let mut values = Map::new();
    let mut present = false;
    for field in fields {
        let name = field
            .get("field")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        declared.insert(name);
        let required = !matches!(
            field.get("required"),
            None | Some(Value::Null | Value::Bool(false))
        );
        let raw = input.get(name);
        present |= raw.is_some();
        let raw = match raw {
            Some(Value::Null) if !required => None,
            Some(Value::String(s)) if !required && s.is_empty() => None,
            other => other,
        };
        let Some(raw) = raw else {
            if required {
                return Err(invalid());
            }
            continue;
        };
        let options: Vec<&str> = field
            .get("options")
            .and_then(Value::as_array)
            .map(|o| o.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let kind = field
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let value = match kind {
            "inputNumber" => raw.as_number().map(|_| raw.clone()),
            "switch" => raw.as_bool().map(Value::Bool),
            "radio" | "select" => raw
                .as_str()
                .filter(|s| options.contains(s))
                .map(|_| raw.clone()),
            "checkbox" => raw.as_array().and_then(|items| {
                let picked: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                let unique: HashSet<_> = picked.iter().collect();
                (picked.len() == items.len()
                    && items.len() <= options.len()
                    && unique.len() == picked.len()
                    && picked.iter().all(|p| options.contains(p)))
                .then(|| raw.clone())
            }),
            _ => raw
                .as_str()
                .map(trimJs)
                .filter(|s| utf16(s) <= 8000)
                .map(Value::from),
        }
        .ok_or_else(invalid)?;
        if required && (value == json!("") || value.as_array().is_some_and(Vec::is_empty)) {
            return Err(invalid());
        }
        values.insert(name.into(), value);
    }
    if input.keys().any(|key| !declared.contains(key.as_str())) {
        return Err(invalid());
    }
    Ok((values, present))
}
