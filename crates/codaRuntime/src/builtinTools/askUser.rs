#![allow(non_snake_case, non_upper_case_globals)]

use super::{BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, hostFailure};
use crate::{driver::toolResult, plugins::services::question, tools::trimJs};
use coda_contracts::{HostFailure, ToolDescriptor};
use coda_host::BoxFuture;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, sync::LazyLock};

const fieldTypes: &[&str] = &[
    "input",
    "textarea",
    "radio",
    "checkbox",
    "select",
    "inputNumber",
    "switch",
];
const choiceTypes: &[&str] = &["radio", "checkbox", "select"];
const reservedFieldNames: &[&str] = &["constructor", "prototype", "__proto__"];

const askUserPrompt: &str = "Keep questions short and specific; merge related questions into one askUser call. Fields may be left empty by default; do not mark every field required.
A parameter validation error means the form was not created: read the returned error, fix the arguments and call askUser again. Do not ask the user to debug technical errors, and do not treat a failed call as answered, skipped or authorized.
Wait for the user to submit or explicitly skip; never simulate answers or treat inaction as a skip. skipped: true only means the user skipped this question set; for multi-question forms, values contains only submitted answers. If ordinary supplementary info is skipped or partly unanswered, continue with what you have and reasonable assumptions; if required info that cannot be inferred is missing, state the specific limitation. If a stage confirmation is skipped, keep current results, pause work that depends on that decision, do not auto-approve the stage, and do not re-ask in a loop. Skipping, cancelling or not answering never means consent or authorization. Do not interrupt work for details you can reasonably infer. Always include a final free-text \"other\" field so the user can add information.";

const askUserReadme: &str = r#"# 提问器（`@coda/tool-ask-user`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"askUser"` |
| `displayName` | `"提问器"` |
| `version` | `"0.0.1"` |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]` |
| `components` | `["askUser"]`（`configComponent: false`） |

## 功能职责

一次向用户提出一个或多个问题，在对话流中渲染可交互的提问卡片（`questionCard.vue`），等待用户提交回答或明确跳过后将结果返回给 Agent。跳过、取消或未回答不代表用户同意或通过阶段确认。

- 单个问题支持文字回答、选项选择（单选或 `multiple: true` 多选，支持 `defaultValue` 默认勾选）和补充说明，最多提供 20 个选项。
- 多问题表单最多包含 12 项，支持文本、长文本、单选、多选、下拉选择、数字和开关，并支持通过 `defaultValue` 设置字段默认值。
- 表单可按问题设置必填项；提交后，Agent 获取回答并继续处理任务。
- 跳过整组提问会明确记录为“已跳过”，不代表同意或通过阶段确认。

## 接口与能力

在存在宿主提问通道时注册单个顺序执行（`executionMode: "sequential"`）工具 `askUser`：

- **顶层参数（`questionParameters`）**：
  - `title`：必填字符串（`1`–`100` 字符），提问卡片标题。
  - `question`：必填字符串（`1`–`4000` 字符），问题或整组问题的说明。
  - `options`：可选去重字符串数组（最多 `20` 项，单项 `1`–`300` 字符），用于单个选择题（默认单选，配合 `multiple: true` 支持多选勾选），不可与非空 `fields` 同时提供。
  - `multiple`：可选布尔值，控制顶层 `options` 是否允许多选（默认 `false` 单选）；当未显式传入 `multiple` 且选项包含至少 2 项预设插件或提示语涉及多选/插件选择时，会自动启用 `multiple: true`。不可与非空 `fields` 同时提供。
  - `defaultValue`：可选去重字符串数组（最多 `20` 项，单项 `1`–`300` 字符），当 `multiple: true` 时默认预先勾选的选项列表（仅保留存在于 `options` 中的有效项）。不可与非空 `fields` 同时提供。
  - `fields`：可选多问题动态表单数组（最多 `12` 项，`field` 唯一），每项包含：
    - `field`：匹配 `/^[a-zA-Z][a-zA-Z0-9]{0,63}$/` 且非保留字（`constructor`、`prototype`、`__proto__`）。
    - `title`：字段标题（`1`–`200` 字符）。
    - `type`：`"input" | "textarea" | "radio" | "checkbox" | "select" | "inputNumber" | "switch"`。
    - `required`：可选布尔值。
    - `options`：`radio`、`checkbox`、`select` 必填的非空去重选项数组（最多 `20` 项，单项 `1`–`300` 字符）。
    - `placeholder`：可选占位提示（最多 `300` 字符）。
    - `defaultValue`：可选初始默认值，支持字符串（最长 `8000` 字符）、数字、布尔值，或 `checkbox` 默认勾选的字符串数组（最多 `20` 项，单项 `1`–`300` 字符）。
- **返回结构（`QuestionAnswer`）**：包含 `answer`、可选多字段键值 `values`，以及用户点击跳过时的 `skipped: true`。

## 配置规则

- 本工具无配置项，`validateConfig` 校验配置对象必须为空对象 `{}`。

## 运行环境与边界

- 仅在桌面后端交互回合运行，依赖宿主注入的 `PageInteractions` 提问通道（最长等待 1800s，区分回答、跳过与取消），并将主人提交的 `CommittedAnswer` 记入本轮原话。
"#;

static fieldNameRegex: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z][a-zA-Z0-9]{0,63}$").expect("static regex"));
static pluginChoiceRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:fishPet|webSearch|webFetch|browser|biliEyes|qqOfficial|mediaGeneration|桌宠|联网搜索|网页抓取|B\s*站|QQ)")
        .expect("static regex")
});
static forceMultiplePromptRegex: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"插件|装备|多选|勾选哪些").expect("static regex"));
static precheckEnablePromptRegex: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"开启|启用|确认|保持|推荐").expect("static regex"));
static precheckDisablePromptRegex: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"卸载|删除|移除|禁用|解绑").expect("static regex"));

fn utf16Len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn badRequest(message: impl Into<String>) -> HostFailure {
    hostFailure(400, "INVALID_INPUT", message.into().as_str())
}

fn questionParameters() -> Value {
    let optionsSchema = json!({
        "type": "array",
        "items": { "type": "string", "minLength": 1, "maxLength": 300 },
        "maxItems": 20
    });
    json!({
        "type": "object",
        "properties": {
            "title": {
                "type": "string",
                "minLength": 1,
                "maxLength": 100,
                "description": "Card title summarizing what needs confirmation."
            },
            "question": {
                "type": "string",
                "minLength": 1,
                "maxLength": 4000,
                "description": "Required. The question, or an intro for the question set; required even with fields."
            },
            "options": {
                "type": "array",
                "items": { "type": "string", "minLength": 1, "maxLength": 300 },
                "maxItems": 20,
                "description": "Options for a single choice question (max 20). Single-select by default; set multiple=true for multi-select."
            },
            "multiple": {
                "type": "boolean",
                "description": "Allow multiple selections for top-level options. Default false; set true when the user should pick several, e.g. enabling multiple preset plugins."
            },
            "defaultValue": {
                "type": "array",
                "items": { "type": "string", "minLength": 1, "maxLength": 300 },
                "maxItems": 20,
                "description": "Options pre-checked when multiple=true."
            },
            "fields": {
                "type": "array",
                "maxItems": 12,
                "description": "Multiple questions, one per item. Cannot be combined with top-level options.",
                "items": {
                    "type": "object",
                    "properties": {
                        "field": {
                            "type": "string",
                            "pattern": "^[a-zA-Z][a-zA-Z0-9]{0,63}$",
                            "description": "Unique camelCase field name, e.g. duckRef; letters and digits only, no underscores or hyphens."
                        },
                        "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                        "type": { "type": "string", "enum": fieldTypes },
                        "required": { "type": "boolean" },
                        "options": {
                            "type": "array",
                            "items": { "type": "string", "minLength": 1, "maxLength": 300 },
                            "maxItems": 20,
                            "description": "Non-empty options; required for radio, checkbox and select."
                        },
                        "placeholder": { "type": "string", "maxLength": 300 },
                        "defaultValue": {
                            "anyOf": [
                                { "type": "string", "maxLength": 8000 },
                                { "type": "number" },
                                { "type": "boolean" },
                                optionsSchema
                            ],
                            "description": "Optional initial value; for checkbox, an array of pre-checked options."
                        }
                    },
                    "required": ["field", "title", "type"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["title", "question"],
        "additionalProperties": false
    })
}

fn parseOptions(value: &Value, label: &str) -> Result<Vec<String>, HostFailure> {
    let Some(items) = value.as_array() else {
        return Err(badRequest(format!("{label} 无效")));
    };
    if items.len() > 20 {
        return Err(badRequest(format!("{label} 无效")));
    }
    let mut list = Vec::with_capacity(items.len());
    let mut seen = HashSet::new();
    for item in items {
        let Some(raw) = item.as_str() else {
            return Err(badRequest(format!("{label} 必须是字符串数组")));
        };
        let trimmed = trimJs(raw);
        let len = utf16Len(trimmed);
        if len == 0 || len > 300 {
            return Err(badRequest(format!("{label} 选项长度无效")));
        }
        if !seen.insert(trimmed.to_owned()) {
            return Err(badRequest("选项不能重复"));
        }
        list.push(trimmed.to_owned());
    }
    Ok(list)
}

fn filterSubset(items: Vec<String>, options: Option<&[String]>) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| {
            options.is_none_or(|opts| opts.iter().any(|opt| opt == item))
                && seen.insert(item.clone())
        })
        .collect()
}

fn parseField(raw: &Value) -> Result<Value, HostFailure> {
    let Some(item) = raw.as_object() else {
        return Err(badRequest("问题字段必须是对象"));
    };
    const allowed: &[&str] = &[
        "field",
        "title",
        "type",
        "required",
        "options",
        "placeholder",
        "defaultValue",
    ];
    for key in item.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(badRequest(format!("字段包含未知属性 {key}")));
        }
    }
    let Some(field) = item.get("field").and_then(Value::as_str) else {
        return Err(badRequest("字段名不可用"));
    };
    if !fieldNameRegex.is_match(field) || reservedFieldNames.contains(&field) {
        return Err(badRequest("字段名不可用"));
    }
    let Some(titleRaw) = item.get("title").and_then(Value::as_str) else {
        return Err(badRequest("字段标题无效"));
    };
    let title = trimJs(titleRaw);
    if title.is_empty() || utf16Len(title) > 200 {
        return Err(badRequest("字段标题无效"));
    }
    let Some(kind) = item.get("type").and_then(Value::as_str) else {
        return Err(badRequest("字段类型无效"));
    };
    if !fieldTypes.contains(&kind) {
        return Err(badRequest("字段类型无效"));
    }

    let mut out = Map::new();
    out.insert("field".into(), Value::String(field.to_owned()));
    out.insert("title".into(), Value::String(title.to_owned()));
    out.insert("type".into(), Value::String(kind.to_owned()));

    if let Some(req) = item.get("required") {
        let Some(flag) = req.as_bool() else {
            return Err(badRequest("required 必须是布尔值"));
        };
        out.insert("required".into(), Value::Bool(flag));
    }

    let parsedOptions = match item.get("options") {
        Some(opts) => {
            let list = parseOptions(opts, "字段选项")?;
            out.insert(
                "options".into(),
                Value::Array(list.iter().cloned().map(Value::String).collect()),
            );
            Some(list)
        }
        None => None,
    };

    if choiceTypes.contains(&kind) && parsedOptions.as_ref().is_none_or(Vec::is_empty) {
        return Err(badRequest("选择类字段必须提供选项"));
    }

    if let Some(ph) = item.get("placeholder") {
        let Some(rawPh) = ph.as_str() else {
            return Err(badRequest("placeholder 无效"));
        };
        let trimmed = trimJs(rawPh);
        if utf16Len(trimmed) > 300 {
            return Err(badRequest("placeholder 无效"));
        }
        out.insert("placeholder".into(), Value::String(trimmed.to_owned()));
    }

    if let Some(dv) = item.get("defaultValue") {
        let normalized = match dv {
            Value::String(s) => {
                let trimmed = trimJs(s);
                if utf16Len(trimmed) > 8000 {
                    return Err(badRequest("defaultValue 过长"));
                }
                Value::String(trimmed.to_owned())
            }
            Value::Number(n) => {
                if !n.as_f64().is_some_and(f64::is_finite) {
                    return Err(badRequest("defaultValue 无效"));
                }
                Value::Number(n.clone())
            }
            Value::Bool(b) => Value::Bool(*b),
            Value::Array(items) => {
                if items.len() > 20 {
                    return Err(badRequest("defaultValue 数组过长"));
                }
                let mut list = Vec::with_capacity(items.len());
                for v in items {
                    let Some(s) = v.as_str() else {
                        return Err(badRequest("defaultValue 数组项无效"));
                    };
                    let trimmed = trimJs(s);
                    let len = utf16Len(trimmed);
                    if len == 0 || len > 300 {
                        return Err(badRequest("defaultValue 数组项无效"));
                    }
                    list.push(trimmed.to_owned());
                }
                let filtered = if kind == "checkbox" {
                    filterSubset(list, parsedOptions.as_deref())
                } else {
                    list
                };
                Value::Array(filtered.into_iter().map(Value::String).collect())
            }
            _ => return Err(badRequest("defaultValue 类型无效")),
        };
        out.insert("defaultValue".into(), normalized);
    }

    Ok(Value::Object(out))
}

fn parseQuestionRequest(args: Map<String, Value>) -> Result<Value, HostFailure> {
    const allowed: &[&str] = &[
        "title",
        "question",
        "options",
        "multiple",
        "defaultValue",
        "fields",
    ];
    for key in args.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(badRequest(format!("askUser 不接受字段 {key}")));
        }
    }
    let Some(titleRaw) = args.get("title").and_then(Value::as_str) else {
        return Err(badRequest("title 无效"));
    };
    let title = trimJs(titleRaw);
    if title.is_empty() || utf16Len(title) > 100 {
        return Err(badRequest("title 无效"));
    }
    let Some(questionRaw) = args.get("question").and_then(Value::as_str) else {
        return Err(badRequest("question 无效"));
    };
    let questionText = trimJs(questionRaw);
    if questionText.is_empty() || utf16Len(questionText) > 4000 {
        return Err(badRequest("question 无效"));
    }

    let mut parsed = Map::new();
    parsed.insert("title".into(), Value::String(title.to_owned()));
    parsed.insert("question".into(), Value::String(questionText.to_owned()));

    let options = match args.get("options") {
        Some(raw) => {
            let list = parseOptions(raw, "options")?;
            parsed.insert(
                "options".into(),
                Value::Array(list.iter().cloned().map(Value::String).collect()),
            );
            Some(list)
        }
        None => None,
    };

    if let Some(rawMultiple) = args.get("multiple") {
        let Some(flag) = rawMultiple.as_bool() else {
            return Err(badRequest("multiple 必须是布尔值"));
        };
        parsed.insert("multiple".into(), Value::Bool(flag));
    }

    if let Some(rawDefault) = args.get("defaultValue") {
        let Some(items) = rawDefault.as_array() else {
            return Err(badRequest("defaultValue 无效"));
        };
        if items.len() > 20 {
            return Err(badRequest("defaultValue 无效"));
        }
        let mut defaults = Vec::with_capacity(items.len());
        for v in items {
            let Some(s) = v.as_str() else {
                return Err(badRequest("defaultValue 选项无效"));
            };
            let trimmed = trimJs(s);
            let len = utf16Len(trimmed);
            if len == 0 || len > 300 {
                return Err(badRequest("defaultValue 选项无效"));
            }
            defaults.push(trimmed.to_owned());
        }
        let filtered = filterSubset(defaults, options.as_deref());
        parsed.insert(
            "defaultValue".into(),
            Value::Array(filtered.into_iter().map(Value::String).collect()),
        );
    }

    if let Some(rawFields) = args.get("fields") {
        let Some(items) = rawFields.as_array() else {
            return Err(badRequest("fields 无效"));
        };
        if items.len() > 12 {
            return Err(badRequest("fields 无效"));
        }
        let mut fields = Vec::with_capacity(items.len());
        let mut names = HashSet::new();
        for item in items {
            let parsedField = parseField(item)?;
            let name = parsedField["field"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if !names.insert(name) {
                return Err(badRequest("字段名不能重复"));
            }
            fields.push(parsedField);
        }
        if !fields.is_empty()
            && (args.contains_key("options")
                || args.contains_key("multiple")
                || args.contains_key("defaultValue"))
        {
            return Err(badRequest("动态表单不能同时提供顶层选项配置"));
        }
        parsed.insert("fields".into(), Value::Array(fields));
    }

    let promptText = format!("{title} {questionText}");
    let pluginChoiceCount = options
        .as_ref()
        .map_or(0, |opts| opts.iter().filter(|o| pluginChoiceRegex.is_match(o)).count());
    let shouldForceMultiple = !parsed.contains_key("multiple")
        && options.as_ref().is_some_and(|opts| opts.len() >= 2)
        && (pluginChoiceCount >= 2 || forceMultiplePromptRegex.is_match(&promptText));
    let shouldPrecheckAll = shouldForceMultiple
        && !parsed.contains_key("defaultValue")
        && pluginChoiceCount >= 2
        && precheckEnablePromptRegex.is_match(&promptText)
        && !precheckDisablePromptRegex.is_match(&promptText);
    if shouldForceMultiple {
        parsed.insert("multiple".into(), Value::Bool(true));
        if shouldPrecheckAll && let Some(opts) = &options {
            parsed.insert(
                "defaultValue".into(),
                Value::Array(opts.iter().cloned().map(Value::String).collect()),
            );
        }
    }

    question::arguments(parsed).map_err(badRequest)
}

pub(crate) struct AskUserPlugin;

pub(crate) static plugin: AskUserPlugin = AskUserPlugin;

impl BuiltinToolPlugin for AskUserPlugin {
    fn id(&self) -> &'static str {
        "askUser"
    }

    fn displayName(&self) -> &'static str {
        "提问器"
    }

    fn description(&self) -> &'static str {
        "一次向用户提出一个或多个问题，支持回答或跳过本次提问。"
    }

    fn readme(&self) -> &'static str {
        askUserReadme
    }

    fn prompt(&self) -> &'static str {
        askUserPrompt
    }

    fn components(&self) -> &'static [&'static str] {
        &["askUser"]
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        if !merged.is_empty() {
            return Err("提问器工具没有配置项".into());
        }
        Ok(Map::new())
    }

    fn describeTools(&self, _config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        let descriptor: ToolDescriptor = serde_json::from_value(json!({
            "name": "askUser",
            "description": "Ask the user for missing information or a choice. Use options for one choice question (multiple: true for multi-select, defaultValue to pre-check), or fields for several questions. Returns answer, plus values for multi-question forms; skipped: true if the user skipped the whole set.",
            "parameters": questionParameters()
        }))
        .expect("static askUser descriptor");
        vec![BuiltinToolSpec {
            descriptor,
            guidelines: Vec::new(),
            label: Some("向用户提问".into()),
            executionMode: Some("sequential".into()),
        }]
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            if toolName != "askUser" {
                return Err(badRequest(format!("未知工具：{toolName}")));
            }
            if ctx.cancel.is_cancelled() {
                return Err(hostFailure(499, "CANCELLED", "提问已取消"));
            }
            let request = parseQuestionRequest(args)?;
            let Some(pages) = ctx.pages else {
                return Err(hostFailure(403, "FORBIDDEN", "当前宿主回合未开放提问服务"));
            };

            let (answer, proof) = if let Some(single) = &pages.singleQuestion {
                let value = single
                    .ask(ctx.toolCallId, request, &ctx.cancel)
                    .await
                    .map_err(|msg| {
                        if ctx.cancel.is_cancelled() {
                            hostFailure(499, "CANCELLED", "提问已取消")
                        } else {
                            hostFailure(500, "UPSTREAM_ERROR", &msg)
                        }
                    })?;
                (value, None)
            } else if let Some(channel) = &pages.question {
                channel
                    .askOwner(ctx.toolCallId, request, &ctx.cancel)
                    .await
                    .map_err(|msg| {
                        if ctx.cancel.is_cancelled() {
                            hostFailure(499, "CANCELLED", "提问已取消")
                        } else {
                            hostFailure(500, "UPSTREAM_ERROR", &msg)
                        }
                    })?
            } else {
                return Err(hostFailure(403, "FORBIDDEN", "当前宿主回合未开放提问服务"));
            };

            let text = serde_json::to_string(&answer)
                .map_err(|e| hostFailure(500, "UPSTREAM_ERROR", &format!("序列化提问结果失败：{e}")))?;
            let result = toolResult(json!({
                "content": [{ "type": "text", "text": text }],
                "details": answer
            }))
            .map_err(|e| hostFailure(500, "UPSTREAM_ERROR", &format!("构造提问结果失败：{e}")))?;

            Ok(BuiltinToolOutput {
                result,
                answerProofs: proof.into_iter().collect(),
            })
        })
    }
}
