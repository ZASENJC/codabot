//! ACP v1 协议载荷解析与标准化映射（对齐实测 `agy 1.5.0` ACP 线格式，对未知字段宽容忽略）。

use super::api::{
    AcpAgentCapabilities, AcpAuthMethod, AcpConfigChoice, AcpConfigOption, AcpContextUsage,
    AcpDiffBlock, AcpElicitRequest, AcpLocation, AcpMediaBlock, AcpMessagePart,
    AcpPermissionOption, AcpPermissionRequest, AcpPlanEntry, AcpPromptCapabilities,
    AcpResourceLink, AcpSessionSummary, AcpSlashCommand, AcpTierInfo, AcpToolCall, AcpUsage,
};
use super::protocol::JsonRpcError;
use serde_json::{Value, json};

/// 单条媒体块（图片/音频 base64）最大保留长度，避免极端大载荷撑爆内存与事件流。
const maxInlineMediaBase64Bytes: usize = 10 * 1024 * 1024;

pub struct ParsedInitialize {
    pub agentName: Option<String>,
    pub agentVersion: Option<String>,
    pub authMethods: Vec<AcpAuthMethod>,
    pub promptCapabilities: AcpPromptCapabilities,
    pub capabilities: AcpAgentCapabilities,
    pub supportsResume: bool,
    pub supportsSystemPromptAppend: bool,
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

    let agentCaps = result.get("agentCapabilities").and_then(Value::as_object);
    let promptCaps = agentCaps
        .and_then(|c| c.get("promptCapabilities"))
        .and_then(Value::as_object);
    let promptCapabilities = AcpPromptCapabilities {
        image: promptCaps
            .and_then(|p| p.get("image"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        audio: promptCaps
            .and_then(|p| p.get("audio"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        audioModels: Vec::new(),
        embeddedContext: promptCaps
            .and_then(|p| p.get("embeddedContext"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let sessionCaps = agentCaps
        .and_then(|c| c.get("sessionCapabilities").or_else(|| c.get("session_capabilities")))
        .and_then(Value::as_object);
    let antigravityMeta = agentCaps
        .and_then(|c| c.get("_meta"))
        .and_then(|m| m.get("antigravity"));
    let capabilities = AcpAgentCapabilities {
        fork: sessionCaps.and_then(|s| s.get("fork")).is_some_and(|v| !v.is_null() && *v != Value::Bool(false)),
        additionalDirectories: sessionCaps
            .and_then(|s| s.get("additionalDirectories"))
            .is_some_and(|v| !v.is_null() && *v != Value::Bool(false)),
        logout: agentCaps
            .and_then(|c| c.get("auth"))
            .and_then(|a| a.get("logout"))
            .is_some_and(|v| !v.is_null() && *v != Value::Bool(false)),
        autoReview: antigravityMeta
            .and_then(|a| a.get("autoReview"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let supportsSystemPromptAppend = antigravityMeta
        .and_then(|a| a.get("systemPrompt"))
        .and_then(|sp| sp.get("append"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    ParsedInitialize {
        agentName,
        agentVersion,
        authMethods,
        promptCapabilities,
        capabilities,
        supportsResume: sessionCaps.and_then(|s| s.get("resume"))
            .is_some_and(|v| v.is_object() || v == true),
        supportsSystemPromptAppend,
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
                .map(|opts| parseChoices(opts))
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

/// 解析配置项的选项列表。ACP 允许分组：元素若是 `{ group, name, options: [...] }` 就展平，子项带上 `group` 与 `groupName`
/// （`dsh` 的模型按路由分组）；平铺的 `{ value, name, description? }` 照旧。
fn parseChoices(opts: &[Value]) -> Vec<AcpConfigChoice> {
    let mut list = Vec::new();
    for opt in opts {
        let Some(o) = opt.as_object() else {
            continue;
        };
        match o.get("options").and_then(Value::as_array) {
            Some(children) if !o.contains_key("value") => {
                let groupName = o.get("name").and_then(Value::as_str).map(str::to_owned);
                let group = o
                    .get("group")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| groupName.clone());
                for child in children {
                    if let Some(co) = child.as_object()
                        && let Some(choice) = parseChoice(co, group.clone(), groupName.clone())
                    {
                        list.push(choice);
                    }
                }
            }
            _ => {
                if let Some(choice) = parseChoice(o, None, None) {
                    list.push(choice);
                }
            }
        }
    }
    list
}

fn parseChoice(
    o: &serde_json::Map<String, Value>,
    group: Option<String>,
    groupName: Option<String>,
) -> Option<AcpConfigChoice> {
    let val = o.get("value")?.as_str()?.to_owned();
    let name = o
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
        name,
        description,
        group,
        groupName,
    })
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
                group: None,
                groupName: None,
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

/// 解析 ACP `usage_update` 通知中的实时上下文窗口占用与可选费用。
pub fn parseContextUsage(update: &serde_json::Map<String, Value>) -> Option<AcpContextUsage> {
    let used = update.get("used").and_then(Value::as_u64)?;
    let size = update.get("size").and_then(Value::as_u64).unwrap_or(0);
    let cost = update.get("cost").and_then(Value::as_object);
    let costAmount = cost.and_then(|c| c.get("amount")).and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0);
    let costCurrency = cost
        .and_then(|c| c.get("currency"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some(AcpContextUsage {
        used,
        size,
        costAmount,
        costCurrency,
    })
}

fn normalizePlanStatus(raw: Option<&str>) -> String {
    match raw.unwrap_or("pending").trim().to_ascii_lowercase().as_str() {
        "done" | "completed" | "complete" | "finished" | "success" => "done".to_owned(),
        "in_progress" | "inprogress" | "in-progress" | "running" | "active" => "in_progress".to_owned(),
        "skipped" | "cancelled" | "canceled" => "skipped".to_owned(),
        "failed" | "error" | "blocked" => "failed".to_owned(),
        _ => "pending".to_owned(),
    }
}

fn parsePlanEntriesArray(arr: &[Value]) -> Vec<AcpPlanEntry> {
    arr.iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let title = obj
                .get("title")
                .or_else(|| obj.get("content"))
                .or_else(|| obj.get("text"))
                .and_then(Value::as_str)?
                .trim();
            if title.is_empty() {
                return None;
            }
            let status = normalizePlanStatus(obj.get("status").and_then(Value::as_str));
            let priority = obj
                .get("priority")
                .and_then(Value::as_str)
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| matches!(p.as_str(), "high" | "medium" | "low"));
            Some(AcpPlanEntry {
                title: title.to_owned(),
                status,
                priority,
            })
        })
        .collect()
}

/// 解析 ACP 标准 `plan` / `plan_update` 通知中的步骤清单。
pub fn parsePlanUpdate(update: &serde_json::Map<String, Value>) -> Option<Vec<AcpPlanEntry>> {
    let entriesVal = update
        .get("entries")
        .or_else(|| update.get("steps"))
        .or_else(|| update.get("plan").and_then(|p| p.get("entries")))
        .or_else(|| update.get("plan").and_then(|p| p.get("steps")));
    let arr = entriesVal.and_then(Value::as_array)?;
    Some(parsePlanEntriesArray(arr))
}

fn canonicalToolLeaf(raw: &str) -> &str {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("Run ")
        .or_else(|| trimmed.strip_prefix("run "))
        .unwrap_or(trimmed)
        .trim();
    let afterDunder = stripped.rsplit("__").next().unwrap_or(stripped);
    afterDunder
        .rsplit([':', '/', '.'])
        .next()
        .unwrap_or(afterDunder)
}

fn toolArgsObject(args: &Value) -> Option<std::borrow::Cow<'_, serde_json::Map<String, Value>>> {
    if let Some(obj) = args.as_object() {
        return Some(std::borrow::Cow::Borrowed(obj));
    }
    if let Some(raw) = args.as_str()
        && let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(raw)
    {
        return Some(std::borrow::Cow::Owned(obj));
    }
    None
}

/// 从 `agy` 原生 `update_steps`（以及同类 `TodoWrite` / `update_plan`）工具调用入参提取任务清单。
pub fn extractStepsFromTool(tool: &AcpToolCall) -> Option<Vec<AcpPlanEntry>> {
    let isPlan = [tool.name.as_str(), tool.title.as_str()]
        .into_iter()
        .map(canonicalToolLeaf)
        .any(|leaf| matches!(leaf, "update_steps" | "TodoWrite" | "todo_write" | "update_plan"));
    if !isPlan {
        return None;
    }
    let obj = toolArgsObject(&tool.args)?;
    let arr = obj
        .get("steps")
        .or_else(|| obj.get("todos"))
        .or_else(|| obj.get("entries"))
        .or_else(|| obj.get("items"))
        .and_then(Value::as_array)?;
    Some(parsePlanEntriesArray(arr))
}

/// 从 `agy` 原生 `update_focus` 工具调用入参提取当前活动焦点短语。
pub fn extractFocusFromTool(tool: &AcpToolCall) -> Option<String> {
    let isFocus = [tool.name.as_str(), tool.title.as_str()]
        .into_iter()
        .map(canonicalToolLeaf)
        .any(|leaf| leaf == "update_focus");
    if !isFocus {
        return None;
    }
    let obj = toolArgsObject(&tool.args)?;
    let focus = obj.get("focus").and_then(Value::as_str)?.trim();
    (!focus.is_empty()).then(|| focus.to_owned())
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
        let blockType = obj.get("type").and_then(Value::as_str);
        if matches!(blockType, Some("image" | "audio" | "resource_link")) {
            return None;
        }
        if blockType == Some("resource") {
            return obj
                .get("resource")
                .and_then(|r| r.get("text"))
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        if let Some(text) = obj.get("text").and_then(Value::as_str) {
            return Some(text.to_owned());
        }
        if let Some(inner) = obj.get("content") {
            return extractContentText(inner);
        }
    }
    None
}

fn parseMediaBlock(obj: &serde_json::Map<String, Value>) -> Option<AcpMediaBlock> {
    let kind = obj.get("type").and_then(Value::as_str)?;
    if !matches!(kind, "image" | "audio") {
        return None;
    }
    let data = obj.get("data").and_then(Value::as_str)?;
    if data.is_empty() || data.len() > maxInlineMediaBase64Bytes {
        return None;
    }
    let mimeType = obj
        .get("mimeType")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(if kind == "image" { "image/png" } else { "audio/mpeg" })
        .to_owned();
    Some(AcpMediaBlock {
        kind: kind.to_owned(),
        mimeType,
        data: data.to_owned(),
    })
}

fn parseResourceLinkBlock(obj: &serde_json::Map<String, Value>) -> Option<AcpResourceLink> {
    if obj.get("type").and_then(Value::as_str) != Some("resource_link") {
        return None;
    }
    let uri = obj.get("uri").and_then(Value::as_str)?.trim();
    if uri.is_empty() {
        return None;
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(uri)
        .to_owned();
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mimeType = obj
        .get("mimeType")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some(AcpResourceLink {
        uri: uri.to_owned(),
        name,
        title,
        mimeType,
        description,
    })
}

fn parseEmbeddedResourceAsPart(obj: &serde_json::Map<String, Value>) -> Option<AcpMessagePart> {
    if obj.get("type").and_then(Value::as_str) != Some("resource") {
        return None;
    }
    let res = obj.get("resource").and_then(Value::as_object)?;
    let mime = res.get("mimeType").and_then(Value::as_str).unwrap_or("");
    if let Some(blob) = res.get("blob").and_then(Value::as_str)
        && !blob.is_empty()
        && blob.len() <= maxInlineMediaBase64Bytes
        && (mime.starts_with("image/") || mime.starts_with("audio/"))
    {
        return Some(AcpMessagePart::Media {
            media: AcpMediaBlock {
                kind: if mime.starts_with("image/") { "image" } else { "audio" }.to_owned(),
                mimeType: mime.to_owned(),
                data: blob.to_owned(),
            },
        });
    }
    if let Some(uri) = res.get("uri").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        let name = uri.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(uri).to_owned();
        return Some(AcpMessagePart::ResourceLink {
            link: AcpResourceLink {
                uri: uri.to_owned(),
                name,
                title: None,
                mimeType: (!mime.is_empty()).then(|| mime.to_owned()),
                description: None,
            },
        });
    }
    None
}

/// 从 `agent_message_chunk` 的 `content` 提取非文本富媒体/资源块（图片、音频、资源链接）。
pub fn extractRichContentPart(content: &Value) -> Option<AcpMessagePart> {
    let obj = content.as_object()?;
    if let Some(media) = parseMediaBlock(obj) {
        return Some(AcpMessagePart::Media { media });
    }
    if let Some(link) = parseResourceLinkBlock(obj) {
        return Some(AcpMessagePart::ResourceLink { link });
    }
    if let Some(part) = parseEmbeddedResourceAsPart(obj) {
        return Some(part);
    }
    if let Some(inner) = obj.get("content") {
        return extractRichContentPart(inner);
    }
    None
}

/// 按 ACP `kind` 与工具真实名称归类到轨迹图轨道（`explore` / `search` / `edit` / `execute` / `delegate`）。
pub fn acpToolLane(kind: &str, name: &str, args: &Value, hasDiffs: bool) -> &'static str {
    let trimmed = name.trim();
    let afterDunder = trimmed
        .rsplit_once("__")
        .map(|(_, tail)| tail)
        .unwrap_or(trimmed);
    let leaf = afterDunder
        .rsplit([':', '/', '.'])
        .next()
        .unwrap_or(afterDunder)
        .to_ascii_lowercase();

    if matches!(
        leaf.as_str(),
        "invoke_subagent"
            | "define_subagent"
            | "manage_subagents"
            | "send_message"
            | "swarm"
            | "run_workflow"
            | "subagent"
            | "subagent_fork"
            | "task"
            | "agent"
    ) {
        return "delegate";
    }
    if hasDiffs {
        return "edit";
    }
    match kind {
        "execute" => return "execute",
        "edit" | "delete" | "move" => return "edit",
        "search" | "fetch" => return "search",
        "read" => return "explore",
        _ => {}
    }
    match leaf.as_str() {
        "bash" | "shell" | "run_command" | "terminal" | "exec" | "job_list" | "job_output"
        | "job_kill" | "manage_task" | "schedule" => "execute",
        "edit" | "edit_file" | "write" | "write_file" | "multiedit" | "multi_edit"
        | "notebookedit" | "notebook_edit" | "apply_patch" => "edit",
        "grep" | "glob" | "find" | "search" | "search_web" | "web_search" | "websearch"
        | "web_fetch" | "webfetch" | "search_marketplace" => "search",
        "read" | "read_file" | "list" | "ls" | "list_dir" | "list_resources" | "read_resource"
        | "notebookread" => "explore",
        "call_mcp_tool" => {
            let innerTool = args
                .get("ToolName")
                .or_else(|| args.get("toolName"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !innerTool.is_empty() && !innerTool.eq_ignore_ascii_case("call_mcp_tool") {
                acpToolLane("other", innerTool, &Value::Null, false)
            } else {
                "delegate"
            }
        }
        _ if leaf.starts_with("vps") => {
            if leaf.contains("terminal") || leaf.contains("exec") || leaf.contains("run") {
                "execute"
            } else if leaf.contains("write") || leaf.contains("edit") || leaf.contains("sync") {
                "edit"
            } else if leaf.contains("read") || leaf.contains("list") || leaf.contains("stat") {
                "explore"
            } else {
                "delegate"
            }
        }
        _ if leaf.starts_with("workspace") => {
            if leaf.contains("search") {
                "search"
            } else if leaf.contains("create")
                || leaf.contains("update")
                || leaf.contains("delete")
                || leaf.contains("write")
                || leaf.contains("deploy")
            {
                "edit"
            } else if leaf.contains("list") || leaf.contains("get") || leaf.contains("read") {
                "explore"
            } else {
                "delegate"
            }
        }
        _ => "delegate",
    }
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

    let locationDetails: Vec<AcpLocation> = obj
        .get("locations")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let path = item.get("path").and_then(Value::as_str)?.trim();
                    if path.is_empty() {
                        return None;
                    }
                    let line = item.get("line").and_then(Value::as_u64);
                    Some(AcpLocation {
                        path: path.to_owned(),
                        line,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let locations: Vec<String> = locationDetails.iter().map(|loc| loc.path.clone()).collect();

    let mut diffs = Vec::new();
    let mut textChunks = Vec::new();
    let mut media = Vec::new();
    let mut resourceLinks = Vec::new();
    let mut terminalIds = Vec::new();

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
                Some("terminal") => {
                    if let Some(tid) = itemObj.get("terminalId").and_then(Value::as_str).filter(|s| !s.is_empty())
                        && !terminalIds.iter().any(|x| x == tid)
                    {
                        terminalIds.push(tid.to_owned());
                    }
                }
                _ => {
                    let innerObj = itemObj
                        .get("content")
                        .and_then(Value::as_object)
                        .unwrap_or(itemObj);
                    if let Some(block) = parseMediaBlock(innerObj) {
                        media.push(block);
                        continue;
                    }
                    if let Some(link) = parseResourceLinkBlock(innerObj) {
                        resourceLinks.push(link);
                        continue;
                    }
                    if let Some(part) = parseEmbeddedResourceAsPart(innerObj) {
                        match part {
                            AcpMessagePart::Media { media: block } => media.push(block),
                            AcpMessagePart::ResourceLink { link } => resourceLinks.push(link),
                            _ => {}
                        }
                    }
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

    let finalName = if name.is_empty() { title.clone() } else { name };
    let lane = acpToolLane(&kind, &finalName, &args, !diffs.is_empty()).to_owned();
    Some(AcpToolCall {
        toolCallId,
        name: finalName,
        title,
        kind,
        status,
        args,
        output,
        outputLength: None,
        diffs,
        locations,
        locationDetails,
        media,
        resourceLinks,
        terminalIds,
        lane: Some(lane),
        startedAt: None,
        endedAt: None,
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

pub(super) fn isReadableHistoryUpdate(kind: &str, update: &serde_json::Map<String, Value>) -> bool {
    match kind {
        "user_message_chunk" | "agent_message_chunk" | "agent_thought_chunk" => update
            .get("content")
            .is_some_and(|c| {
                extractContentText(c).is_some_and(|text| !text.trim().is_empty())
                    || extractRichContentPart(c).is_some()
            }),
        "tool_call" | "tool_call_update" => parseToolCall(update).is_some(),
        "plan" | "plan_update" => parsePlanUpdate(update).is_some_and(|items| !items.is_empty()),
        _ => false,
    }
}
