//! ACP v1 协议载荷解析与标准化映射（对齐实测 `agy 1.5.0` ACP 线格式，对未知字段宽容忽略）。

use super::api::{
    AcpAuthMethod, AcpConfigChoice, AcpConfigOption, AcpDiffBlock, AcpElicitRequest,
    AcpPermissionOption, AcpPermissionRequest, AcpPromptCapabilities, AcpSessionSummary,
    AcpSlashCommand, AcpTierInfo, AcpToolCall, AcpUsage,
};
use super::protocol::JsonRpcError;
use serde_json::{Value, json};

pub struct ParsedInitialize {
    pub agentName: Option<String>,
    pub agentVersion: Option<String>,
    pub authMethods: Vec<AcpAuthMethod>,
    pub promptCapabilities: AcpPromptCapabilities,
}

pub fn isAuthRequiredError(err: &JsonRpcError) -> bool {
    err.code == -32000
        || err
            .message
            .to_ascii_lowercase()
            .contains("authentication required")
}

pub fn parseInitializeResult(result: &Value) -> ParsedInitialize {
    let agentInfo = result.get("agentInfo").and_then(Value::as_object);
    let agentName = agentInfo
        .and_then(|o| o.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let agentVersion = agentInfo
        .and_then(|o| o.get("version"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let authMethods = result
        .get("authMethods")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let obj = item.as_object()?;
                    let id = obj.get("id")?.as_str()?.to_owned();
                    let name = obj
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(&id)
                        .to_owned();
                    let description = obj
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    Some(AcpAuthMethod {
                        id,
                        name,
                        description,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let promptCaps = result
        .get("agentCapabilities")
        .and_then(|c| c.get("promptCapabilities"))
        .and_then(Value::as_object);
    let promptCapabilities = AcpPromptCapabilities {
        image: promptCaps
            .and_then(|p| p.get("image"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        embeddedContext: promptCaps
            .and_then(|p| p.get("embeddedContext"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };

    ParsedInitialize {
        agentName,
        agentVersion,
        authMethods,
        promptCapabilities,
    }
}

pub fn parseConfigOptions(value: &Value) -> Vec<AcpConfigOption> {
    let Some(arr) = value.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let id = obj.get("id")?.as_str()?.to_owned();
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_owned();
            let category = obj
                .get("category")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let currentValue = obj
                .get("currentValue")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let options = obj
                .get("options")
                .and_then(Value::as_array)
                .map(|opts| {
                    opts.iter()
                        .filter_map(|opt| {
                            let o = opt.as_object()?;
                            let val = o.get("value")?.as_str()?.to_owned();
                            let optName = o
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or(&val)
                                .to_owned();
                            let description = o
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            Some(AcpConfigChoice {
                                value: val,
                                name: optName,
                                description,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(AcpConfigOption {
                id,
                name,
                category,
                currentValue,
                options,
            })
        })
        .collect()
}

/// 会话模式选项的 id（旧版 ACP `modes` 合成出的选项也用它）。
pub const modeConfigId: &str = "mode";

/// 是否「会话模式」配置项：`category = mode`，或没有分类时 id 为 `mode`。
pub fn isModeOption(option: &AcpConfigOption) -> bool {
    option.category.as_deref() == Some("mode") || (option.category.is_none() && option.id == modeConfigId)
}

/// 旧版 ACP 会话模式（`modes: { currentModeId, availableModes[] }`）转成一个模式配置项。
pub fn parseLegacyModes(value: &Value) -> Option<AcpConfigOption> {
    let currentValue = value.get("currentModeId").and_then(Value::as_str)?.to_owned();
    let options: Vec<AcpConfigChoice> = value
        .get("availableModes")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|mode| {
            let id = mode.get("id").and_then(Value::as_str)?.to_owned();
            Some(AcpConfigChoice {
                name: mode.get("name").and_then(Value::as_str).unwrap_or(&id).to_owned(),
                description: mode.get("description").and_then(Value::as_str).map(str::to_owned),
                value: id,
            })
        })
        .collect();
    if options.is_empty() {
        return None;
    }
    Some(AcpConfigOption {
        id: modeConfigId.to_owned(),
        name: "Mode".to_owned(),
        category: Some("mode".to_owned()),
        currentValue,
        options,
    })
}

/// `session/new`、`session/load` 应答里的配置项。规范建议两者并存时以 `configOptions` 为准；只给了旧版 `modes`
/// 时把它合成为模式配置项，第二个返回值标记这种情形（切换要走 `session/set_mode`）。
pub fn parseSessionOptions(result: &Value) -> (Vec<AcpConfigOption>, bool) {
    let mut options = result.get("configOptions").map(parseConfigOptions).unwrap_or_default();
    if options.iter().any(isModeOption) {
        return (options, false);
    }
    match result.get("modes").and_then(parseLegacyModes) {
        Some(mode) => {
            options.push(mode);
            (options, true)
        }
        None => (options, false),
    }
}

pub fn parseTierInfo(result: &Value) -> Option<AcpTierInfo> {
    let tier = result
        .get("_meta")
        .and_then(|m| m.get("antigravity"))
        .and_then(|a| a.get("tier"))
        .and_then(Value::as_object)?;
    let name = tier.get("name").and_then(Value::as_str)?.trim();
    if name.is_empty() {
        return None;
    }
    let id = tier
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    Some(AcpTierInfo {
        name: name.to_owned(),
        id,
    })
}

pub fn parseCommands(value: &Value) -> Vec<AcpSlashCommand> {
    let Some(arr) = value.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let name = obj.get("name")?.as_str()?.trim();
            if name.is_empty() {
                return None;
            }
            let description = obj
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            Some(AcpSlashCommand {
                name: name.to_owned(),
                hint: obj
                    .get("input")
                    .and_then(|input| input.get("hint"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|hint| !hint.is_empty())
                    .map(str::to_owned),
                description,
            })
        })
        .collect()
}

pub fn parseUsage(value: &Value) -> Option<AcpUsage> {
    let obj = value.as_object()?;
    let read = |k: &str| obj.get(k).and_then(Value::as_u64).unwrap_or(0);
    Some(AcpUsage {
        inputTokens: read("inputTokens"),
        outputTokens: read("outputTokens"),
        cachedReadTokens: read("cachedReadTokens"),
        cachedWriteTokens: read("cachedWriteTokens"),
        thoughtTokens: read("thoughtTokens"),
        totalTokens: read("totalTokens"),
    })
}

pub fn parseSessionList(result: &Value) -> Vec<AcpSessionSummary> {
    let Some(arr) = result.get("sessions").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let sessionId = obj.get("sessionId")?.as_str()?.to_owned();
            let rawCwd = obj
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let title = obj
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let updatedAt = obj
                .get("updatedAt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            Some(AcpSessionSummary {
                sessionId,
                cwd: percentDecode(&rawCwd),
                title,
                updatedAt,
                running: false,
                background: false,
            })
        })
        .collect()
}

pub fn extractContentText(content: &Value) -> Option<String> {
    if let Some(s) = content.as_str() {
        return Some(s.to_owned());
    }
    if let Some(obj) = content.as_object() {
        if let Some(text) = obj.get("text").and_then(Value::as_str) {
            return Some(text.to_owned());
        }
        if let Some(inner) = obj.get("content") {
            return extractContentText(inner);
        }
    }
    None
}

pub fn parseToolCall(obj: &serde_json::Map<String, Value>) -> Option<AcpToolCall> {
    let toolCallId = obj.get("toolCallId").and_then(Value::as_str)?.to_owned();
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(&name)
        .to_owned();
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("other")
        .to_owned();
    let status = obj
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("in_progress")
        .to_owned();
    let args = obj
        .get("args")
        .or_else(|| obj.get("rawInput"))
        .cloned()
        .unwrap_or_else(|| json!({}));

    let locations = obj
        .get("locations")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("path").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    let mut diffs = Vec::new();
    let mut textChunks = Vec::new();

    if let Some(arr) = obj.get("content").and_then(Value::as_array) {
        for item in arr {
            let Some(itemObj) = item.as_object() else {
                continue;
            };
            match itemObj.get("type").and_then(Value::as_str) {
                Some("diff") => {
                    let path = itemObj
                        .get("path")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let oldText = itemObj
                        .get("oldText")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let newText = itemObj
                        .get("newText")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    diffs.push(AcpDiffBlock {
                        path,
                        oldText,
                        newText,
                    });
                }
                _ => {
                    if let Some(text) = extractContentText(item)
                        && !text.is_empty()
                    {
                        textChunks.push(text);
                    }
                }
            }
        }
    }

    let output = if !textChunks.is_empty() {
        Some(textChunks.join("\n"))
    } else if let Some(rawOut) = obj.get("rawOutput") {
        match rawOut {
            Value::Null => None,
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Object(map) if map.is_empty() => None,
            Value::Object(map) => {
                if let Some(s) = map
                    .get("output")
                    .or_else(|| map.get("stdout"))
                    .or_else(|| map.get("content"))
                    .and_then(Value::as_str)
                {
                    Some(s.to_owned())
                } else {
                    serde_json::to_string_pretty(rawOut).ok()
                }
            }
            other => serde_json::to_string_pretty(other).ok(),
        }
    } else {
        None
    };

    Some(AcpToolCall {
        toolCallId,
        name: if name.is_empty() { title.clone() } else { name },
        title,
        kind,
        status,
        args,
        output,
        diffs,
        locations,
    })
}

pub fn parsePermissionRequest(requestId: String, params: &Value) -> Option<AcpPermissionRequest> {
    let obj = params.as_object()?;
    let sessionId = obj.get("sessionId").and_then(Value::as_str)?.to_owned();
    let tcObj = obj.get("toolCall").and_then(Value::as_object)?;
    let tool = parseToolCall(tcObj)?;
    let options = obj
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let o = item.as_object()?;
                    let optionId = o.get("optionId")?.as_str()?.to_owned();
                    let name = o
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(&optionId)
                        .to_owned();
                    let kind = o
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("allow_once")
                        .to_owned();
                    Some(AcpPermissionOption {
                        optionId,
                        name,
                        kind,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Some(AcpPermissionRequest {
        requestId,
        sessionId,
        toolCallId: tool.toolCallId,
        toolName: tool.name,
        title: tool.title,
        kind: tool.kind,
        args: tool.args,
        diffs: tool.diffs,
        options,
        tainted: false,
    })
}

/// 会话内的表单提问（`elicitation/create`）。不带 `sessionId` 的请求级提问页面上没处显示，返回 `None` 由调用方回 `cancel`，
/// 免得 `agy` 一直等。
pub fn parseElicitRequest(requestId: String, params: &Value) -> Option<AcpElicitRequest> {
    let obj = params.as_object()?;
    let sessionId = obj
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?
        .to_owned();
    let toolCallId = obj
        .get("toolCallId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let message = obj
        .get("message")
        .or_else(|| obj.get("prompt"))
        .and_then(Value::as_str)
        .unwrap_or("Antigravity 请求进一步输入")
        .to_owned();
    let schema = obj
        .get("requestedSchema")
        .or_else(|| obj.get("schema"))
        .cloned();
    Some(AcpElicitRequest {
        requestId,
        sessionId,
        toolCallId,
        message,
        schema,
    })
}

/// 解码 `agy session/list` 可能返回的百分号编码 UTF-8 路径（解码失败原样返回）。
pub fn percentDecode(input: &str) -> String {
    if !input.as_bytes().contains(&b'%') {
        return input.to_owned();
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hexVal(bytes[i + 1]), hexVal(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hexVal(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
