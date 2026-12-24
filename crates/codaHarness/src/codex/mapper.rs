//! Codex `app-server` JSON-RPC 2.0 消息、模型配置、工具调用、审批请求、提问表单与额度的纯数据映射。
//! 输出统一对齐 `crate::acp::api` 与 `crate::quota::AccountQuota`，供前端 `@coda/harness` 无缝复用。

use super::host::CodexCodaCatalog;
use crate::acp::api::{
    AcpAuthMethod, AcpConfigChoice, AcpConfigOption, AcpContextUsage, AcpDiffBlock,
    AcpElicitRequest, AcpLocation, AcpMessage, AcpMessageAttachment, AcpMessagePart,
    AcpPermissionOption, AcpPermissionRequest, AcpPlanEntry, AcpRouterReason, AcpRouterRoute,
    AcpRouterRouteId, AcpRouterState, AcpRouterStatus, AcpSlashCommand, AcpTierInfo, AcpToolCall,
    AcpUsage,
};
use crate::acp::vendor::VendorFeatures;
use crate::quota::{AccountQuota, QuotaBucket, QuotaGroup, nowMs as quotaNowMs};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const codaRouteId: &str = "coda";
pub const codaCustomRouteId: &str = "coda-custom";
pub const codexOwnRouteId: &str = "codex";

pub const defaultPreset: &str = "workspace-write";
pub const fullAccessPreset: &str = "danger-full-access";

pub(super) fn collaborationOption(mode: Option<&str>) -> AcpConfigOption {
    AcpConfigOption {
        id: "collaborationMode".to_owned(),
        name: "协作模式".to_owned(),
        category: None,
        currentValue: mode.unwrap_or("default").to_owned(),
        options: [
            ("default", "默认模式", "按任务需要直接执行"),
            (
                "plan",
                "计划模式",
                "先探索和提问，确认方案后切回默认模式执行",
            ),
        ]
        .into_iter()
        .map(|(value, name, description)| AcpConfigChoice {
            value: value.to_owned(),
            name: name.to_owned(),
            description: Some(description.to_owned()),
            group: None,
            groupName: None,
        })
        .collect(),
    }
}

pub fn codexFeatures() -> VendorFeatures {
    VendorFeatures {
        replay: true,
        steering: true,
        modes: true,
        plan: true,
        elicit: true,
        fork: true,
        usage: true,
        auth: true,
        historyLog: false,
    }
}

pub fn codexAuthMethods() -> Vec<AcpAuthMethod> {
    vec![
        AcpAuthMethod {
            id: "chatgpt".to_owned(),
            name: "使用 ChatGPT 账号登录（浏览器）".to_owned(),
            description: "经本机 codex 打开浏览器完成官方 OAuth 登录".to_owned(),
        },
        AcpAuthMethod {
            id: "chatgptDeviceCode".to_owned(),
            name: "设备码登录（Device Code）".to_owned(),
            description: "获取一次性设备码并在浏览器中完成授权".to_owned(),
        },
    ]
}

#[derive(Clone, Debug)]
pub struct NativeModelEntry {
    /// model/list 的实时条目，与仅在配置里出现的历史兼容项区分。
    pub(crate) listed: bool,
    pub id: String,
    pub model: String,
    pub displayName: String,
    pub description: Option<String>,
    pub supportedReasoningEfforts: Vec<(String, String)>,
    pub defaultReasoningEffort: Option<String>,
    pub vision: bool,
    pub audio: bool,
    pub isDefault: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub struct CodexQuestionMeta {
    pub fieldKey: String,
    pub otherKey: Option<String>,
    pub questionId: String,
}

#[derive(Clone, Debug)]
pub enum CodexApprovalKind {
    BotModule,
    CommandExecution,
    FileChange,
    Permissions { requested: Value },
}

pub fn effortLabel(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => "关闭".to_owned(),
        "minimal" => "最小".to_owned(),
        "low" => "低".to_owned(),
        "medium" => "中".to_owned(),
        "high" => "高".to_owned(),
        "xhigh" => "极高".to_owned(),
        "max" => "最大".to_owned(),
        "ultra" => "极致".to_owned(),
        other => other.to_owned(),
    }
}

pub fn parseModelList(resp: &Value, config: &Value) -> Vec<NativeModelEntry> {
    let configuredEffort = config["model_reasoning_effort"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut out = Vec::new();
    for item in resp["data"].as_array().into_iter().flatten() {
        let model = item["model"]
            .as_str()
            .or_else(|| item["id"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(model) = model else {
            continue;
        };
        let id = item["id"].as_str().unwrap_or(model).trim().to_owned();
        let displayName = item["displayName"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(model)
            .to_owned();
        let description = item["description"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let supportedReasoningEfforts: Vec<_> = item["supportedReasoningEfforts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let eff = e["reasoningEffort"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?;
                Some((eff.to_owned(), effortLabel(eff)))
            })
            .collect();
        let defaultReasoningEffort = configuredEffort
            .filter(|effort| supportedReasoningEfforts.iter().any(|(id, _)| id == effort))
            .or_else(|| item["defaultReasoningEffort"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let vision = item["inputModalities"]
            .as_array()
            .is_none_or(|arr| arr.iter().any(|v| v == "image"));
        out.push(NativeModelEntry {
            listed: true,
            id,
            model: model.to_owned(),
            displayName,
            description,
            supportedReasoningEfforts,
            defaultReasoningEffort,
            vision,
            audio: item["inputModalities"].as_array().is_some_and(|arr| arr.iter().any(|v| v == "audio")),
            isDefault: item["isDefault"] == true,
            hidden: item["hidden"] == true,
        });
    }
    // 自定义 provider 也可能拿到内置目录，不能用其中的默认模型替换用户指定的模型。
    if let Some(provider) = config["model_provider"].as_str()
        && !matches!(provider, "" | "openai" | "coda")
        && let Some(model) = config["model"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && !out.iter().any(|m| m.model == model || m.id == model)
    {
        out.insert(
            0,
            NativeModelEntry {
                listed: false,
                id: model.to_owned(),
                model: model.to_owned(),
                displayName: model.to_owned(),
                description: Some("来自 Codex 本机配置，模型目录未列出".to_owned()),
                supportedReasoningEfforts: Vec::new(),
                defaultReasoningEffort: configuredEffort.map(str::to_owned),
                vision: false,
                audio: false,
                isDefault: false,
                hidden: false,
            },
        );
    }
    out
}

pub fn encodeModelValue(route: &str, modelId: &str) -> String {
    json!([route, modelId]).to_string()
}

pub fn decodeModelValue(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[')
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed)
        && arr.len() == 2
        && let (Some(route), Some(model)) = (arr[0].as_str(), arr[1].as_str())
    {
        return Some((route.to_owned(), model.to_owned()));
    }
    if !trimmed.is_empty() {
        return Some((codexOwnRouteId.to_owned(), trimmed.to_owned()));
    }
    None
}

pub fn isCodaRoute(route: &str) -> bool {
    route == codaRouteId || route == codaCustomRouteId
}

pub fn buildRouterStatus(codaCatalog: &CodexCodaCatalog, hasModelHost: bool) -> AcpRouterStatus {
    if !hasModelHost {
        return AcpRouterStatus {
            state: AcpRouterState::Disabled,
            routes: Vec::new(),
        };
    }
    let routes = [
        (codaRouteId, AcpRouterRouteId::Coda),
        (codaCustomRouteId, AcpRouterRouteId::CodaCustom),
    ]
    .into_iter()
    .map(|(idStr, id)| {
        let entry = codaCatalog.routes.iter().find(|(r, _, _)| r == idStr);
        let (models, reasonStr) = match entry {
            Some((_, count, reason)) => (*count, reason.as_deref()),
            None => (0, Some("unavailable")),
        };
        let reason = reasonStr.and_then(|r| match r {
            "notLoggedIn" => Some(AcpRouterReason::NotLoggedIn),
            "noProviders" => Some(AcpRouterReason::NoProviders),
            "unavailable" => Some(AcpRouterReason::Unavailable),
            _ => None,
        });
        AcpRouterRoute {
            id,
            registered: true,
            collision: false,
            models: u32::try_from(models).unwrap_or(u32::MAX),
            reason,
        }
    })
    .collect();
    AcpRouterStatus {
        state: AcpRouterState::Connected,
        routes,
    }
}

pub fn presetChoices() -> Vec<AcpConfigChoice> {
    vec![
        AcpConfigChoice {
            value: "read-only".to_owned(),
            name: "只读".to_owned(),
            description: Some("只能读文件，写文件会被沙箱拦下".to_owned()),
            group: None,
            groupName: None,
        },
        AcpConfigChoice {
            value: defaultPreset.to_owned(),
            name: "工作区可写".to_owned(),
            description: Some("工作区内读写按需审批，越界操作被沙箱拦下后再向你申请".to_owned()),
            group: None,
            groupName: None,
        },
        AcpConfigChoice {
            value: "workspace-auto".to_owned(),
            name: "工作区自动放行".to_owned(),
            description: Some("工作区内读写与命令直接执行，不再逐次询问，仍受工作区沙箱约束".to_owned()),
            group: None,
            groupName: None,
        },
        AcpConfigChoice {
            value: fullAccessPreset.to_owned(),
            name: "完全访问".to_owned(),
            description: Some("不再限制也不再询问，工具调用直接执行".to_owned()),
            group: None,
            groupName: None,
        },
    ]
}

pub fn isValidPreset(preset: &str) -> bool {
    matches!(
        preset,
        "read-only" | "workspace-write" | "workspace-auto" | "danger-full-access"
    )
}

/// 映射权限预设到 Codex 的 `(thread.sandbox, approvalPolicy, turn.sandboxPolicy)`。
pub fn presetToCodexPolicy(preset: &str) -> (&'static str, &'static str, Value) {
    match preset {
        "read-only" => ("read-only", "on-request", json!({ "type": "readOnly" })),
        "workspace-auto" => (
            "workspace-write",
            "never",
            json!({ "type": "workspaceWrite" }),
        ),
        "danger-full-access" => (
            "danger-full-access",
            "never",
            json!({ "type": "dangerFullAccess" }),
        ),
        _ => (
            "workspace-write",
            "on-request",
            json!({ "type": "workspaceWrite" }),
        ),
    }
}

pub fn buildConfigOptions(
    nativeModels: &[NativeModelEntry],
    nativeAuthenticated: bool,
    nativeProviderLabel: &str,
    codaCatalog: &CodexCodaCatalog,
    currentModelValue: &str,
    currentEffortValue: &str,
    currentPreset: &str,
) -> Vec<AcpConfigOption> {
    let mut modelChoices = Vec::new();
    let mut seenValues = HashSet::new();

    for m in &codaCatalog.models {
        let val = encodeModelValue(&m.route, &m.id);
        if !seenValues.insert(val.clone()) {
            continue;
        }
        let groupName = if m.route == codaRouteId {
            "Coda 账号模型"
        } else {
            "Coda 自定义模型"
        };
        modelChoices.push(AcpConfigChoice {
            value: val,
            name: m.name.clone(),
            description: m.description.clone(),
            group: Some(m.route.clone()),
            groupName: Some(groupName.to_owned()),
        });
    }

    if nativeAuthenticated {
        for m in nativeModels {
            let val = encodeModelValue(codexOwnRouteId, &m.model);
            if m.hidden && val != currentModelValue {
                continue;
            }
            if !seenValues.insert(val.clone()) {
                continue;
            }
            modelChoices.push(AcpConfigChoice {
                value: val,
                name: m.displayName.clone(),
                description: m.description.clone(),
                group: Some(codexOwnRouteId.to_owned()),
                groupName: Some(nativeProviderLabel.to_owned()),
            });
        }
    }

    // 保留已选中但当前不在目录里的模型，供前端标注「不可用，请重选」。
    if !currentModelValue.is_empty()
        && !seenValues.contains(currentModelValue)
        && let Some((route, modelId)) = decodeModelValue(currentModelValue)
    {
        let groupName = match route.as_str() {
            codaRouteId => "Coda 账号模型",
            codaCustomRouteId => "Coda 自定义模型",
            _ => nativeProviderLabel,
        };
        modelChoices.insert(
            0,
            AcpConfigChoice {
                value: currentModelValue.to_owned(),
                name: modelId,
                description: None,
                group: Some(route),
                groupName: Some(groupName.to_owned()),
            },
        );
    }

    let mut options = vec![AcpConfigOption {
        id: "model".to_owned(),
        name: "模型".to_owned(),
        category: Some("model".to_owned()),
        currentValue: currentModelValue.to_owned(),
        options: modelChoices,
    }];

    let effortChoices = effortChoicesForModel(nativeModels, codaCatalog, currentModelValue);
    if !effortChoices.is_empty() {
        let effectiveEffort = if effortChoices.iter().any(|c| c.value == currentEffortValue) {
            currentEffortValue.to_owned()
        } else {
            defaultEffortForModel(nativeModels, codaCatalog, currentModelValue)
                .filter(|d| effortChoices.iter().any(|c| c.value == *d))
                .or_else(|| effortChoices.first().map(|c| c.value.clone()))
                .unwrap_or_default()
        };
        options.push(AcpConfigOption {
            id: "reasoning_effort".to_owned(),
            name: "思考强度".to_owned(),
            category: Some("thought_level".to_owned()),
            currentValue: effectiveEffort,
            options: effortChoices,
        });
    }

    let presetValue = if isValidPreset(currentPreset) {
        currentPreset
    } else {
        defaultPreset
    };
    options.push(AcpConfigOption {
        id: "mode".to_owned(),
        name: "权限".to_owned(),
        category: Some("mode".to_owned()),
        currentValue: presetValue.to_owned(),
        options: presetChoices(),
    });

    options
}

pub fn effortChoicesForModel(
    nativeModels: &[NativeModelEntry],
    codaCatalog: &CodexCodaCatalog,
    modelValue: &str,
) -> Vec<AcpConfigChoice> {
    let Some((route, modelId)) = decodeModelValue(modelValue) else {
        return Vec::new();
    };
    if isCodaRoute(&route) {
        if let Some(m) = codaCatalog
            .models
            .iter()
            .find(|m| m.route == route && m.id == modelId)
        {
            return m
                .reasoningLevels
                .iter()
                .map(|(id, name)| AcpConfigChoice {
                    value: id.clone(),
                    name: name.clone(),
                    description: None,
                    group: None,
                    groupName: None,
                })
                .collect();
        }
        return Vec::new();
    }
    if let Some(m) = nativeModels
        .iter()
        .find(|m| m.model == modelId || m.id == modelId)
    {
        return m
            .supportedReasoningEfforts
            .iter()
            .map(|(id, name)| AcpConfigChoice {
                value: id.clone(),
                name: name.clone(),
                description: None,
                group: None,
                groupName: None,
            })
            .collect();
    }
    Vec::new()
}

pub fn defaultEffortForModel(
    nativeModels: &[NativeModelEntry],
    codaCatalog: &CodexCodaCatalog,
    modelValue: &str,
) -> Option<String> {
    let (route, modelId) = decodeModelValue(modelValue)?;
    if isCodaRoute(&route) {
        return codaCatalog
            .models
            .iter()
            .find(|m| m.route == route && m.id == modelId)
            .and_then(|m| m.defaultReasoning.clone());
    }
    nativeModels
        .iter()
        .find(|m| m.model == modelId || m.id == modelId)
        .and_then(|m| m.defaultReasoningEffort.clone())
}

pub fn pickDefaultModelForLane(
    nativeModels: &[NativeModelEntry],
    nativeAuthenticated: bool,
    codaCatalog: &CodexCodaCatalog,
    configDefaultModel: Option<&str>,
    isCodaLane: bool,
) -> String {
    if isCodaLane {
        return codaCatalog
            .models
            .first()
            .map(|m| encodeModelValue(&m.route, &m.id))
            .unwrap_or_default();
    }
    if nativeAuthenticated {
        if let Some(cfg) = configDefaultModel.filter(|s| !s.is_empty())
            && nativeModels.iter().any(|m| m.model == cfg || m.id == cfg)
        {
            return encodeModelValue(codexOwnRouteId, cfg);
        }
        if let Some(def) = nativeModels.iter().find(|m| m.isDefault && !m.hidden) {
            return encodeModelValue(codexOwnRouteId, &def.model);
        }
        if let Some(first) = nativeModels.iter().find(|m| !m.hidden) {
            return encodeModelValue(codexOwnRouteId, &first.model);
        }
    }
    String::new()
}

pub fn pickDefaultModel(
    nativeModels: &[NativeModelEntry],
    nativeAuthenticated: bool,
    codaCatalog: &CodexCodaCatalog,
    configDefaultModel: Option<&str>,
) -> String {
    let native = pickDefaultModelForLane(
        nativeModels,
        nativeAuthenticated,
        codaCatalog,
        configDefaultModel,
        false,
    );
    if !native.is_empty() {
        return native;
    }
    pickDefaultModelForLane(
        nativeModels,
        nativeAuthenticated,
        codaCatalog,
        configDefaultModel,
        true,
    )
}

/// Coda 思考档位 `"off"` 转换为 Codex 兼容的 `"none"`。
pub fn normalizeEffortForCodex(effort: &str) -> &str {
    if effort.eq_ignore_ascii_case("off") {
        "none"
    } else {
        effort
    }
}

// ---------- 工具与轨迹轨道映射 ----------

pub fn classifyCodexToolLane(kind: &str, name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.contains("subagent") || lower.contains("collab") || lower.contains("spawn_agent") {
        return "delegate";
    }
    match kind {
        "execute" => "execute",
        "edit" => "edit",
        "read" => "explore",
        "search" | "fetch" => "search",
        _ => {
            if lower.contains("exec") || lower.contains("shell") || lower.contains("command") || lower.contains("browser") {
                "execute"
            } else if lower.contains("patch") || lower.contains("edit") || lower.contains("write") {
                "edit"
            } else if lower.contains("search") || lower.contains("grep") || lower.contains("web") {
                "search"
            } else if lower.contains("read") || lower.contains("view") || lower.contains("list") {
                "explore"
            } else {
                "execute"
            }
        }
    }
}

fn mapStatus(raw: Option<&str>) -> String {
    match raw.unwrap_or("in_progress") {
        "inProgress" | "in_progress" | "running" | "pending" => "in_progress".to_owned(),
        "completed" | "success" | "succeeded" => "completed".to_owned(),
        "failed" | "error" => "failed".to_owned(),
        "declined" | "cancelled" | "canceled" | "aborted" | "interrupted" => "failed".to_owned(),
        other => other.to_owned(),
    }
}

/// 将 Codex `fileChange` 条目的 `changes` 列表转为 `AcpDiffBlock` 与路径列表。
fn parseFileChanges(changes: &Value) -> (Vec<AcpDiffBlock>, Vec<String>, Vec<AcpLocation>) {
    let mut diffs = Vec::new();
    let mut locations = Vec::new();
    let mut locationDetails = Vec::new();
    for change in changes.as_array().into_iter().flatten() {
        let Some(path) = change["path"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        locations.push(path.to_owned());
        locationDetails.push(AcpLocation {
            path: path.to_owned(),
            line: None,
        });
        let diffText = change["diff"].as_str().unwrap_or("");
        if !diffText.is_empty() {
            let (oldText, newText) = splitUnifiedDiff(diffText);
            diffs.push(AcpDiffBlock {
                path: path.to_owned(),
                oldText,
                newText,
            });
        }
    }
    (diffs, locations, locationDetails)
}

/// 将 unified diff 拆为前后文，供前端现有 Diff 行组件直接渲染增删统计与着色。
fn splitUnifiedDiff(diff: &str) -> (Option<String>, String) {
    let mut oldLines = Vec::new();
    let mut newLines = Vec::new();
    let mut sawHunk = false;
    for line in diff.lines() {
        if line.starts_with("@@") {
            sawHunk = true;
            continue;
        }
        if !sawHunk
            && (line.starts_with("--- ")
                || line.starts_with("+++ ")
                || line.starts_with("diff ")
                || line.starts_with("index ")
                || line.starts_with("*** "))
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix('-') {
            oldLines.push(rest);
        } else if let Some(rest) = line.strip_prefix('+') {
            newLines.push(rest);
        } else if let Some(rest) = line.strip_prefix(' ') {
            oldLines.push(rest);
            newLines.push(rest);
        } else if sawHunk && line != "\\ No newline at end of file" {
            oldLines.push(line);
            newLines.push(line);
        }
    }
    if oldLines.is_empty() && newLines.is_empty() {
        return (None, diff.to_owned());
    }
    let old = if oldLines.is_empty() {
        None
    } else {
        Some(oldLines.join("\n"))
    };
    (old, newLines.join("\n"))
}

fn summarizeMcpResult(item: &Value) -> Option<String> {
    if let Some(err) = item["error"]["message"]
        .as_str()
        .or_else(|| item["error"].as_str())
    {
        return Some(format!("错误：{err}"));
    }
    let result = &item["result"];
    if result.is_null() {
        return None;
    }
    if let Some(blocks) = result["content"].as_array() {
        let texts: Vec<&str> = blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .filter(|s| !s.is_empty())
            .collect();
        if !texts.is_empty() {
            return Some(texts.join("\n"));
        }
    }
    if let Some(s) = result.as_str() {
        return Some(s.to_owned());
    }
    serde_json::to_string_pretty(result).ok()
}

// 单个工具输出的内存上限：超过时只留开头和结尾。两段合计为上限的一半，流式追加时每多出半个上限才整理一次。
const maxToolOutputBytes: usize = 256 * 1024;
const outputHeadBytes: usize = 32 * 1024;
const outputTailBytes: usize = 96 * 1024;

pub(super) fn utf16Len(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

/// 输出超过上限时省略中间部分并注明省略了多少，返回这次是否整理过。
pub(super) fn capToolOutput(tool: &mut AcpToolCall) -> bool {
    let Some(output) = tool.output.as_mut().filter(|o| o.len() > maxToolOutputBytes) else {
        return false;
    };
    let total = tool.outputLength.unwrap_or_else(|| utf16Len(output));
    // 上一次的省略说明落在两段之间，会随中间部分一起换掉。
    let head = output.floor_char_boundary(outputHeadBytes);
    let tail = output.ceil_char_boundary(output.len() - outputTailBytes);
    let omitted = total - utf16Len(&output[..head]) - utf16Len(&output[tail..]);
    output.replace_range(head..tail, &format!("\n\n…（输出过长，已省略中间 {omitted} 个字符）…\n\n"));
    tool.outputLength = Some(total);
    true
}

/// 将 Codex `ThreadItem` 映射为 `AcpToolCall`（仅工具类条目），过长的输出只留开头和结尾。
pub fn mapItemToToolCall(item: &Value, completed: bool) -> Option<AcpToolCall> {
    let mut tool = mapToolItem(item, completed)?;
    capToolOutput(&mut tool);
    Some(tool)
}

fn mapToolItem(item: &Value, completed: bool) -> Option<AcpToolCall> {
    let itemType = item["type"].as_str()?;
    let id = item["id"].as_str().unwrap_or("").to_owned();
    if id.is_empty() {
        return None;
    }
    let startedAt = item["startedAtMs"].as_u64();
    let endedAt = item["completedAtMs"].as_u64();
    let finished = completed || endedAt.is_some();
    match itemType {
        "commandExecution" => {
            let command = item["command"].as_str().unwrap_or("").to_owned();
            let cwd = item["cwd"].as_str().unwrap_or("").to_owned();
            let status = mapStatus(item["status"].as_str());
            let mut output = item["aggregatedOutput"].as_str().map(str::to_owned);
            if output.as_deref().is_none_or(str::is_empty)
                && let Some(code) = item["exitCode"].as_i64()
                && code != 0
            {
                output = Some(format!("退出码：{code}"));
            }
            Some(AcpToolCall {
                toolCallId: id,
                name: "exec_command".to_owned(),
                title: command.clone(),
                kind: "execute".to_owned(),
                status,
                args: json!({ "command": command, "cwd": cwd }),
                output,
                outputLength: None,
                diffs: Vec::new(),
                locations: Vec::new(),
                locationDetails: Vec::new(),
                media: Vec::new(),
                resourceLinks: Vec::new(),
                terminalIds: Vec::new(),
                lane: Some("execute".to_owned()),
                startedAt,
                endedAt,
            })
        }
        "fileChange" => {
            let status = mapStatus(item["status"].as_str());
            let (diffs, locations, locationDetails) = parseFileChanges(&item["changes"]);
            let title = if locations.len() == 1 {
                locations[0].clone()
            } else if !locations.is_empty() {
                format!("修改 {} 个文件", locations.len())
            } else {
                "修改文件".to_owned()
            };
            Some(AcpToolCall {
                toolCallId: id,
                name: "apply_patch".to_owned(),
                title,
                kind: "edit".to_owned(),
                status,
                args: json!({ "files": locations }),
                output: None,
                outputLength: None,
                diffs,
                locations,
                locationDetails,
                media: Vec::new(),
                resourceLinks: Vec::new(),
                terminalIds: Vec::new(),
                lane: Some("edit".to_owned()),
                startedAt,
                endedAt,
            })
        }
        "mcpToolCall" => {
            let server = item["server"].as_str().unwrap_or("mcp");
            let tool = item["tool"].as_str().unwrap_or("tool");
            let name = format!("mcp__{server}__{tool}");
            let status = mapStatus(item["status"].as_str());
            let output = summarizeMcpResult(item);
            let lane = classifyCodexToolLane("other", &name);
            Some(AcpToolCall {
                toolCallId: id,
                name,
                title: format!("{server} · {tool}"),
                kind: "other".to_owned(),
                status,
                args: item["arguments"].clone(),
                output,
                outputLength: None,
                diffs: Vec::new(),
                locations: Vec::new(),
                locationDetails: Vec::new(),
                media: Vec::new(),
                resourceLinks: Vec::new(),
                terminalIds: Vec::new(),
                lane: Some(lane.to_owned()),
                startedAt,
                endedAt,
            })
        }
        "dynamicToolCall" | "subAgentActivity" | "contextCompaction" | "enteredReviewMode"
        | "sleep" => {
            let tool = item["tool"].as_str().unwrap_or(itemType).to_owned();
            let title = match itemType {
                "subAgentActivity" => {
                    let agent = item["agentPath"].as_str().unwrap_or_default();
                    let action = match item["kind"].as_str()? {
                        "started" => "已启动",
                        "interacted" => "已交互",
                        "interrupted" => "已中断",
                        "completed" => "已完成",
                        _ => return None,
                    };
                    format!("{agent} {action}").trim().to_owned()
                }
                "enteredReviewMode" => item["review"].as_str().unwrap_or_default().to_owned(),
                "sleep" => format!("{} ms", item["durationMs"].as_u64()?),
                "contextCompaction" => String::new(),
                _ => tool.clone(),
            };
            let output = item["contentItems"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let status = mapStatus(item["status"].as_str());
            let lane = classifyCodexToolLane("other", &tool);
            Some(AcpToolCall {
                toolCallId: id,
                name: tool,
                title,
                kind: "other".to_owned(),
                status: match itemType {
                    "dynamicToolCall" => status,
                    "subAgentActivity" if item["kind"] == "interrupted" => "failed".to_owned(),
                    "contextCompaction" | "sleep" if !finished => "in_progress".to_owned(),
                    _ => "completed".to_owned(),
                },
                args: item["arguments"].clone(),
                output: (!output.is_empty()).then_some(output),
                outputLength: None,
                diffs: Vec::new(),
                locations: Vec::new(),
                locationDetails: Vec::new(),
                media: Vec::new(),
                resourceLinks: Vec::new(),
                terminalIds: Vec::new(),
                lane: Some(lane.to_owned()),
                startedAt,
                endedAt,
            })
        }
        "webSearch" => {
            let query = item["query"].as_str().unwrap_or("").to_owned();
            let status = if finished || item["results"].is_array() {
                "completed"
            } else {
                "in_progress"
            };
            Some(AcpToolCall {
                toolCallId: id,
                name: "web_search".to_owned(),
                title: query.clone(),
                kind: "search".to_owned(),
                status: status.to_owned(),
                args: json!({ "query": query }),
                output: None,
                outputLength: None,
                diffs: Vec::new(),
                locations: Vec::new(),
                locationDetails: Vec::new(),
                media: Vec::new(),
                resourceLinks: Vec::new(),
                terminalIds: Vec::new(),
                lane: Some("search".to_owned()),
                startedAt,
                endedAt,
            })
        }
        "imageView" => {
            let path = item["path"].as_str().unwrap_or("").to_owned();
            let locations = if path.is_empty() {
                Vec::new()
            } else {
                vec![path.clone()]
            };
            let locationDetails = if path.is_empty() {
                Vec::new()
            } else {
                vec![AcpLocation {
                    path: path.clone(),
                    line: None,
                }]
            };
            Some(AcpToolCall {
                toolCallId: id,
                name: "view_image".to_owned(),
                title: path.clone(),
                kind: "read".to_owned(),
                status: "completed".to_owned(),
                args: json!({ "path": path }),
                output: None,
                outputLength: None,
                diffs: Vec::new(),
                locations,
                locationDetails,
                media: Vec::new(),
                resourceLinks: Vec::new(),
                terminalIds: Vec::new(),
                lane: Some("explore".to_owned()),
                startedAt,
                endedAt,
            })
        }
        "collabAgentToolCall" => {
            let tool = item["tool"].as_str().unwrap_or("subagent").to_owned();
            let prompt = item["prompt"].as_str().unwrap_or("").to_owned();
            let status = mapStatus(item["status"].as_str());
            let title = if !prompt.is_empty() {
                prompt.chars().take(80).collect()
            } else {
                tool.clone()
            };
            let output = item["agentsStates"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(agent, state)| {
                    let status = state["status"].as_str().unwrap_or_default();
                    let message = state["message"].as_str().unwrap_or_default();
                    format!("{agent} · {status}\n{message}")
                        .trim_end()
                        .to_owned()
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            Some(AcpToolCall {
                toolCallId: id,
                name: tool,
                title,
                kind: "other".to_owned(),
                status,
                args: json!({ "prompt": prompt, "model": item["model"] }),
                output: (!output.is_empty()).then_some(output),
                outputLength: None,
                diffs: Vec::new(),
                locations: Vec::new(),
                locationDetails: Vec::new(),
                media: Vec::new(),
                resourceLinks: Vec::new(),
                terminalIds: Vec::new(),
                lane: Some("delegate".to_owned()),
                startedAt,
                endedAt,
            })
        }
        _ => None,
    }
}

fn extractUserMessage(item: &Value, createdAt: u64) -> AcpMessage {
    let mut texts = Vec::new();
    let mut attachments = Vec::new();
    for block in item["content"].as_array().into_iter().flatten() {
        match block["type"].as_str().unwrap_or("") {
            "text" => {
                if let Some(t) = block["text"].as_str() {
                    texts.push(t.to_owned());
                }
            }
            "audio" | "localAudio" => {
                attachments.push(AcpMessageAttachment {
                    kind: "audio".to_owned(),
                    name: "音频".to_owned(),
                    path: None,
                    mimeType: None,
                });
            }
            "localImage" => {
                let path = block["path"].as_str().unwrap_or("").to_owned();
                let name = std::path::Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("image")
                    .to_owned();
                attachments.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name,
                    path: (!path.is_empty()).then_some(path),
                    mimeType: None,
                });
            }
            "image" => {
                attachments.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name: "图片".to_owned(),
                    path: None,
                    mimeType: None,
                });
            }
            _ => {}
        }
    }
    let id = item["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("u-{}", uuid::Uuid::new_v4().simple()));
    AcpMessage {
        id,
        role: "user".to_owned(),
        text: texts.join("\n"),
        parts: Vec::new(),
        attachments,
        createdAt,
    }
}

fn reasoningTextFromItem(item: &Value) -> String {
    let mut lines = Vec::new();
    for entry in item["summary"].as_array().into_iter().flatten() {
        if let Some(s) = entry.as_str().or_else(|| entry["text"].as_str())
            && !s.trim().is_empty()
        {
            lines.push(s.to_owned());
        }
    }
    if lines.is_empty() {
        for entry in item["content"].as_array().into_iter().flatten() {
            if let Some(s) = entry.as_str().or_else(|| entry["text"].as_str())
                && !s.trim().is_empty()
            {
                lines.push(s.to_owned());
            }
        }
    }
    lines.join("\n")
}

pub(super) fn assistantText(item: &Value) -> Option<&str> {
    let field = match item["type"].as_str()? {
        "agentMessage" | "plan" => "text",
        "exitedReviewMode" => "review",
        _ => return None,
    };
    item[field].as_str().filter(|s| !s.is_empty())
}

/// 将 `thread/read(includeTurns: true)` 返回的 `turns[]` 完整回放为 `Vec<AcpMessage>`。
pub fn replayTurns(turns: &[Value]) -> Vec<AcpMessage> {
    let mut messages = Vec::new();
    for turn in turns {
        let turnStartMs = turn["startedAt"]
            .as_i64()
            .and_then(|s| u64::try_from(s).ok())
            .map(|s| s.saturating_mul(1000))
            .unwrap_or(0);
        let turnId = turn["id"].as_str().unwrap_or("");
        let mut assistantParts: Vec<AcpMessagePart> = Vec::new();
        let mut assistantTexts: Vec<String> = Vec::new();
        let mut assistantTime = turnStartMs;

        let flushAssistant = |parts: &mut Vec<AcpMessagePart>,
                              texts: &mut Vec<String>,
                              ts: u64,
                              out: &mut Vec<AcpMessage>| {
            if !parts.is_empty() || !texts.is_empty() {
                out.push(AcpMessage {
                    id: if turnId.is_empty() {
                        format!("a-{}", uuid::Uuid::new_v4().simple())
                    } else {
                        format!("a-{turnId}-{}", out.len())
                    },
                    role: "assistant".to_owned(),
                    text: std::mem::take(texts).join("\n"),
                    parts: std::mem::take(parts),
                    attachments: Vec::new(),
                    createdAt: ts,
                });
            }
        };

        for item in turn["items"].as_array().into_iter().flatten() {
            let itemTs = item["startedAtMs"].as_u64().unwrap_or(turnStartMs);
            match item["type"].as_str().unwrap_or("") {
                "userMessage" => {
                    flushAssistant(&mut assistantParts, &mut assistantTexts, assistantTime, &mut messages);
                    messages.push(extractUserMessage(item, itemTs));
                    assistantTime = itemTs;
                }
                "reasoning" => {
                    let text = reasoningTextFromItem(item);
                    if !text.is_empty() {
                        if assistantParts.is_empty() {
                            assistantTime = itemTs;
                        }
                        assistantParts.push(AcpMessagePart::Thinking {
                            text,
                            startedAt: item["startedAtMs"].as_u64(),
                            endedAt: item["completedAtMs"].as_u64(),
                        });
                    }
                }
                "agentMessage" | "plan" | "exitedReviewMode" => {
                    if let Some(text) = assistantText(item) {
                        if assistantParts.is_empty() {
                            assistantTime = itemTs;
                        }
                        assistantTexts.push(text.to_owned());
                        assistantParts.push(AcpMessagePart::Text {
                            text: text.to_owned(),
                        });
                    }
                }
                _ => {
                    let finished = turn["status"] != "inProgress";
                    if let Some(tool) = mapItemToToolCall(item, finished) {
                        if assistantParts.is_empty() {
                            assistantTime = itemTs;
                        }
                        assistantParts.push(AcpMessagePart::Tool {
                            tool: Box::new(tool),
                        });
                    }
                }
            }
        }
        flushAssistant(&mut assistantParts, &mut assistantTexts, assistantTime, &mut messages);
    }
    messages
}

// ---------- 审批、提问、计划、用量、技能与额度映射 ----------

/// 仅处理 Codex 明确标注的 Bot 工具调用批准。普通 MCP 表单、登录与 URL 挑战不能变成许可。
pub(super) fn botModuleApproval(params: &Value) -> bool {
    matches!(
        (params["serverName"].as_str(), params["_meta"]["tool_name"].as_str()),
        (Some("coda-recall"), Some("readConversation" | "recallMemory"))
            | (Some("coda-actions"), Some("findCodaTools" | "callCodaTool"))
    ) && params["_meta"]["codex_approval_kind"] == "mcp_tool_call"
        && matches!(
            params["mode"].as_str(),
            Some("form" | "openai/form" | "openaiForm")
        )
}

pub fn parseApprovalRequest(
    method: &str,
    params: &Value,
    sessionId: &str,
    requestId: &str,
    tainted: bool,
    existingTool: Option<&AcpToolCall>,
) -> Option<(AcpPermissionRequest, CodexApprovalKind)> {
    let mut options = Vec::new();
    match method {
        "mcpServer/elicitation/request" if botModuleApproval(params) => {
            let meta = &params["_meta"];
            let server = params["serverName"].as_str()?;
            let name = meta["tool_name"].as_str().unwrap_or("MCP");
            let title = match name {
                "readConversation" => "查阅当前单聊记录",
                "recallMemory" => "检索已授权的记忆",
                "findCodaTools" => "查询当前角色的工具目录",
                "callCodaTool" => "向 Coda 提交模块操作，仍需通过工具审查",
                _ => "请检查本次模块工具调用",
            };
            let args = match &meta["tool_params"] {
                Value::Object(_) => meta["tool_params"].clone(),
                Value::String(s) => serde_json::from_str::<Value>(s)
                    .ok()
                    .filter(Value::is_object)
                    .unwrap_or_default(),
                _ => Value::Null,
            };
            Some((
                AcpPermissionRequest {
                    requestId: requestId.to_owned(),
                    sessionId: sessionId.to_owned(),
                    toolCallId: params["itemId"].as_str().unwrap_or(requestId).to_owned(),
                    toolName: format!("{server} · {name}"),
                    title: title.into(),
                    kind: "other".into(),
                    args,
                    diffs: Vec::new(),
                    options: vec![
                        AcpPermissionOption {
                            optionId: "accept".into(),
                            name: "允许一次".into(),
                            kind: "allow_once".into(),
                        },
                        AcpPermissionOption {
                            optionId: "decline".into(),
                            name: "拒绝".into(),
                            kind: "reject_once".into(),
                        },
                    ],
                    tainted,
                },
                CodexApprovalKind::BotModule,
            ))
        }
        "item/commandExecution/requestApproval" => {
            let itemId = params["itemId"].as_str().unwrap_or("").to_owned();
            let command = params["command"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| existingTool.map(|t| t.title.clone()))
                .unwrap_or_else(|| "执行命令".to_owned());
            let cwd = params["cwd"].as_str().unwrap_or("");
            let reason = params["reason"].as_str().unwrap_or("");
            options.push(AcpPermissionOption {
                optionId: "accept".to_owned(),
                name: "允许一次".to_owned(),
                kind: "allow_once".to_owned(),
            });
            if !tainted {
                options.push(AcpPermissionOption {
                    optionId: "acceptForSession".to_owned(),
                    name: "本会话允许".to_owned(),
                    kind: "allow_always".to_owned(),
                });
            }
            options.push(AcpPermissionOption {
                optionId: "decline".to_owned(),
                name: "拒绝".to_owned(),
                kind: "reject_once".to_owned(),
            });
            Some((
                AcpPermissionRequest {
                    requestId: requestId.to_owned(),
                    sessionId: sessionId.to_owned(),
                    toolCallId: itemId,
                    toolName: "exec_command".to_owned(),
                    title: command.clone(),
                    kind: "execute".to_owned(),
                    args: json!({ "command": command, "cwd": cwd, "reason": reason }),
                    diffs: Vec::new(),
                    options,
                    tainted,
                },
                CodexApprovalKind::CommandExecution,
            ))
        }
        "item/fileChange/requestApproval" => {
            let itemId = params["itemId"].as_str().unwrap_or("").to_owned();
            let reason = params["reason"].as_str().unwrap_or("");
            let grantRoot = params["grantRoot"].as_str().unwrap_or("");
            let diffs = existingTool.map(|t| t.diffs.clone()).unwrap_or_default();
            let title = existingTool
                .map(|t| t.title.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if !grantRoot.is_empty() {
                        format!("写入 {grantRoot}")
                    } else {
                        "修改工作区文件".to_owned()
                    }
                });
            options.push(AcpPermissionOption {
                optionId: "accept".to_owned(),
                name: "允许一次".to_owned(),
                kind: "allow_once".to_owned(),
            });
            if !tainted {
                options.push(AcpPermissionOption {
                    optionId: "acceptForSession".to_owned(),
                    name: "本会话允许".to_owned(),
                    kind: "allow_always".to_owned(),
                });
            }
            options.push(AcpPermissionOption {
                optionId: "decline".to_owned(),
                name: "拒绝".to_owned(),
                kind: "reject_once".to_owned(),
            });
            Some((
                AcpPermissionRequest {
                    requestId: requestId.to_owned(),
                    sessionId: sessionId.to_owned(),
                    toolCallId: itemId,
                    toolName: "apply_patch".to_owned(),
                    title,
                    kind: "edit".to_owned(),
                    args: json!({ "reason": reason, "grantRoot": grantRoot }),
                    diffs,
                    options,
                    tainted,
                },
                CodexApprovalKind::FileChange,
            ))
        }
        "item/permissions/requestApproval" => {
            let itemId = params["itemId"].as_str().unwrap_or("").to_owned();
            let reason = params["reason"].as_str().unwrap_or("申请额外权限");
            let permissions = params["permissions"].clone();
            options.push(AcpPermissionOption {
                optionId: "turn".to_owned(),
                name: "本回合允许".to_owned(),
                kind: "allow_once".to_owned(),
            });
            if !tainted {
                options.push(AcpPermissionOption {
                    optionId: "session".to_owned(),
                    name: "本会话允许".to_owned(),
                    kind: "allow_always".to_owned(),
                });
            }
            options.push(AcpPermissionOption {
                optionId: "decline".to_owned(),
                name: "拒绝".to_owned(),
                kind: "reject_once".to_owned(),
            });
            Some((
                AcpPermissionRequest {
                    requestId: requestId.to_owned(),
                    sessionId: sessionId.to_owned(),
                    toolCallId: itemId,
                    toolName: "request_permissions".to_owned(),
                    title: reason.to_owned(),
                    kind: "other".to_owned(),
                    args: json!({ "permissions": permissions, "reason": reason, "cwd": params["cwd"] }),
                    diffs: Vec::new(),
                    options,
                    tainted,
                },
                CodexApprovalKind::Permissions {
                    requested: permissions,
                },
            ))
        }
        _ => None,
    }
}

pub fn buildApprovalReply(kind: &CodexApprovalKind, optionId: Option<&str>, cancelled: bool) -> Value {
    match kind {
        CodexApprovalKind::BotModule => {
            if !cancelled && optionId == Some("accept") {
                json!({"action":"accept","content":{}})
            } else {
                json!({"action":if cancelled{"cancel"}else{"decline"},"content":null})
            }
        }
        CodexApprovalKind::CommandExecution | CodexApprovalKind::FileChange => {
            let decision = if cancelled {
                "cancel"
            } else {
                match optionId.unwrap_or("decline") {
                    "accept" => "accept",
                    "acceptForSession" => "acceptForSession",
                    "cancel" => "cancel",
                    _ => "decline",
                }
            };
            json!({ "decision": decision })
        }
        CodexApprovalKind::Permissions { requested } => {
            if cancelled {
                return json!({ "permissions": {}, "scope": "turn" });
            }
            match optionId.unwrap_or("decline") {
                "turn" => json!({ "permissions": requested, "scope": "turn" }),
                "session" => json!({ "permissions": requested, "scope": "session" }),
                _ => json!({ "permissions": {}, "scope": "turn" }),
            }
        }
    }
}

/// 将 Codex `item/tool/requestUserInput` 映射为前端 `acpQuestionCard.vue` 兼容的 JSON Schema 表单。
pub fn parseUserInputRequest(
    params: &Value,
    sessionId: &str,
    requestId: &str,
) -> Option<(AcpElicitRequest, Vec<CodexQuestionMeta>)> {
    let questions = params["questions"].as_array()?;
    if questions.is_empty() {
        return None;
    }
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut metas = Vec::new();
    for (idx, q) in questions.iter().enumerate() {
        let qId = q["id"].as_str().unwrap_or("").trim();
        if qId.is_empty() {
            continue;
        }
        let fieldKey = format!("q{}", idx + 1);
        let questionText = q["question"].as_str().unwrap_or(qId).trim();
        let header = q["header"].as_str().unwrap_or("").trim();
        let mut field = Map::new();
        field.insert("title".to_owned(), json!(questionText));
        if !header.is_empty() && header != questionText {
            field.insert("description".to_owned(), json!(header));
        }
        let choices: Vec<Value> = q["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|opt| {
                let label = opt["label"].as_str()?.trim();
                if label.is_empty() {
                    return None;
                }
                let desc = opt["description"].as_str().unwrap_or("").trim();
                let title = if desc.is_empty() {
                    label.to_owned()
                } else {
                    format!("{label} — {desc}")
                };
                Some(json!({ "const": label, "title": title }))
            })
            .collect();
        let mut otherKey = None;
        if !choices.is_empty() {
            field.insert("type".to_owned(), json!("string"));
            field.insert("oneOf".to_owned(), Value::Array(choices));
            if q["isOther"] != false {
                let ok = format!("{fieldKey}_other");
                properties.insert(
                    ok.clone(),
                    json!({ "type": "string", "title": "其他回答（可选）" }),
                );
                otherKey = Some(ok);
            }
        } else {
            field.insert("type".to_owned(), json!("string"));
        }
        properties.insert(fieldKey.clone(), Value::Object(field));
        if otherKey.is_none() {
            required.push(json!(fieldKey));
        }
        metas.push(CodexQuestionMeta {
            fieldKey,
            otherKey,
            questionId: qId.to_owned(),
        });
    }
    if metas.is_empty() {
        return None;
    }
    let count = metas.len();
    let schema = json!({
        "type": "object",
        "properties": properties,
        "required": required,
    });
    let toolCallId = params["itemId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some((
        AcpElicitRequest {
            requestId: requestId.to_owned(),
            sessionId: sessionId.to_owned(),
            toolCallId,
            message: format!("Codex 有 {count} 个问题"),
            schema: Some(schema),
        },
        metas,
    ))
}

pub fn buildUserInputReply(
    metas: &[CodexQuestionMeta],
    action: &str,
    content: Option<&Value>,
) -> Value {
    let mut answers = Map::new();
    if action == "accept"
        && let Some(obj) = content.and_then(Value::as_object)
    {
        for meta in metas {
            let mut list = Vec::new();
            if let Some(val) = obj.get(&meta.fieldKey) {
                match val {
                    Value::String(s) if !s.trim().is_empty() => list.push(json!(s.trim())),
                    Value::Array(arr) => {
                        for item in arr {
                            if let Some(s) = item.as_str().filter(|s| !s.trim().is_empty()) {
                                list.push(json!(s.trim()));
                            }
                        }
                    }
                    Value::Number(n) => list.push(json!(n.to_string())),
                    Value::Bool(b) => list.push(json!(if *b { "true" } else { "false" })),
                    _ => {}
                }
            }
            if let Some(ok) = &meta.otherKey
                && let Some(other) = obj
                    .get(ok)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                list.push(json!(other));
            }
            answers.insert(meta.questionId.clone(), json!({ "answers": list }));
        }
    }
    json!({ "answers": answers })
}

pub fn parsePlanUpdate(params: &Value) -> Vec<AcpPlanEntry> {
    params["plan"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let title = entry["step"].as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let status = match entry["status"].as_str().unwrap_or("pending") {
                "inProgress" | "in_progress" => "in_progress",
                "completed" | "done" => "done",
                "failed" => "failed",
                "skipped" => "skipped",
                _ => "pending",
            };
            Some(AcpPlanEntry {
                title: title.to_owned(),
                status: status.to_owned(),
                priority: None,
            })
        })
        .collect()
}

pub fn parseTokenUsage(params: &Value) -> (Option<AcpUsage>, Option<AcpContextUsage>) {
    let tu = &params["tokenUsage"];
    if tu.is_null() {
        return (None, None);
    }
    let total = &tu["total"];
    let last = &tu["last"];
    let usage = if total.is_object() {
        Some(AcpUsage {
            inputTokens: total["inputTokens"].as_u64().unwrap_or(0),
            outputTokens: total["outputTokens"].as_u64().unwrap_or(0),
            cachedReadTokens: total["cachedInputTokens"].as_u64().unwrap_or(0),
            cachedWriteTokens: total["cacheWriteInputTokens"].as_u64().unwrap_or(0),
            thoughtTokens: total["reasoningOutputTokens"].as_u64().unwrap_or(0),
            totalTokens: total["totalTokens"].as_u64().unwrap_or(0),
        })
    } else {
        None
    };
    let size = tu["modelContextWindow"].as_u64().unwrap_or(0);
    let used = last["totalTokens"]
        .as_u64()
        .or_else(|| total["totalTokens"].as_u64())
        .unwrap_or(0);
    let contextUsage = (size > 0).then_some(AcpContextUsage {
        used,
        size,
        costAmount: None,
        costCurrency: None,
    });
    (usage, contextUsage)
}

#[derive(Clone)]
pub(super) struct CodexSkill {
    pub command: AcpSlashCommand,
    path: String,
}

pub(super) fn parseSkills(entry: &Value) -> Vec<CodexSkill> {
    let mut seen = HashSet::new();
    entry["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|skill| skill["enabled"] != false)
        .filter_map(|skill| {
            let name = skill["name"].as_str()?.trim();
            let path = skill["path"].as_str()?;
            if name.is_empty()
                || name.contains(char::is_whitespace)
                || path.trim().is_empty()
                || !seen.insert(name)
            {
                return None;
            }
            let description = [
                &skill["interface"]["shortDescription"],
                &skill["shortDescription"],
                &skill["description"],
            ]
            .into_iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or_default();
            Some(CodexSkill {
                command: AcpSlashCommand {
                    name: name.to_owned(),
                    hint: None,
                    description: description.to_owned(),
                },
                path: path.to_owned(),
            })
        })
        .collect()
}

/// 只解析正文开头连续的 $技能，路径只取该工程的 skills/list，不扫描附件与引用正文。
pub(super) fn skillInputs(text: &str, skills: &[CodexSkill]) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut inputs = Vec::new();
    for token in text.split_whitespace() {
        let Some(name) = token.strip_prefix('$') else {
            break;
        };
        let Some(skill) = skills.iter().find(|s| s.command.name == name) else {
            break;
        };
        if seen.insert(name) {
            inputs.push(json!({ "type": "skill", "name": name, "path": skill.path }));
        }
    }
    inputs
}

pub fn parseAccountInfo(resp: &Value) -> (bool, Option<AcpTierInfo>, Option<String>) {
    let requiresAuth = resp["requiresOpenaiAuth"] != false;
    let account = &resp["account"];
    if account.is_null() {
        return (!requiresAuth, None, None);
    }
    let accType = account["type"].as_str().unwrap_or("");
    let (tierName, authMethod) = match accType {
        "chatgpt" => {
            let plan = account["planType"].as_str().unwrap_or("chatgpt");
            (formatPlanType(plan), Some("chatgpt".to_owned()))
        }
        "apiKey" => ("OpenAI API Key".to_owned(), Some("apiKey".to_owned())),
        "amazonBedrock" => ("Amazon Bedrock".to_owned(), Some("amazonBedrock".to_owned())),
        "gcp" => ("Google Cloud Vertex AI".to_owned(), Some("gcp".to_owned())),
        other if !other.is_empty() => (other.to_owned(), Some(other.to_owned())),
        _ => ("Codex".to_owned(), None),
    };
    (
        true,
        Some(AcpTierInfo {
            name: tierName,
            id: accType.to_owned(),
        }),
        authMethod,
    )
}

fn formatPlanType(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "free" => "ChatGPT Free".to_owned(),
        "plus" => "ChatGPT Plus".to_owned(),
        "pro" => "ChatGPT Pro".to_owned(),
        "team" => "ChatGPT Team".to_owned(),
        "business" => "ChatGPT Business".to_owned(),
        "enterprise" => "ChatGPT Enterprise".to_owned(),
        "edu" => "ChatGPT Edu".to_owned(),
        other => format!("ChatGPT ({other})"),
    }
}

fn unixSecToIso(secs: i64) -> Option<String> {
    if secs <= 0 {
        return None;
    }
    // RFC 3339 UTC 格式化，不引入 chrono 依赖。
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hour = sod / 3600;
    let minute = (sod % 3600) / 60;
    let second = sod % 60;
    let (year, month, day) = civilFromDays(days);
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}

fn civilFromDays(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

fn bucketFromWindow(id: &str, window: &Value) -> Option<QuotaBucket> {
    if window.is_null() {
        return None;
    }
    let used = window["usedPercent"].as_f64()?.clamp(0.0, 100.0);
    let remainingFraction = ((100.0 - used) / 100.0).clamp(0.0, 1.0);
    let mins = window["windowDurationMins"].as_i64().unwrap_or(0);
    let (winKind, name) = if mins > 0 && mins <= 360 {
        ("5h".to_owned(), "5 小时窗口".to_owned())
    } else if mins >= 7200 {
        ("weekly".to_owned(), "每周限额".to_owned())
    } else if id == "primary" {
        ("5h".to_owned(), "短期窗口".to_owned())
    } else {
        ("weekly".to_owned(), "周期限额".to_owned())
    };
    let resetTime = window["resetsAt"].as_i64().and_then(unixSecToIso);
    Some(QuotaBucket {
        id: id.to_owned(),
        name,
        window: winKind,
        remainingFraction: Some(remainingFraction),
        usedPercent: Some(used),
        resetTime,
        resetText: None,
        description: None,
        disabled: false,
    })
}

fn groupFromSnapshot(defaultName: &str, snap: &Value) -> Option<QuotaGroup> {
    let mut buckets = Vec::new();
    if let Some(b) = bucketFromWindow("primary", &snap["primary"]) {
        buckets.push(b);
    }
    if let Some(b) = bucketFromWindow("secondary", &snap["secondary"]) {
        buckets.push(b);
    }
    if buckets.is_empty() {
        return None;
    }
    let name = snap["limitName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(defaultName)
        .to_owned();
    Some(QuotaGroup {
        name,
        description: None,
        buckets,
    })
}

pub fn parseRateLimitsQuota(
    resp: &Value,
    tier: Option<String>,
    authMethod: Option<String>,
) -> AccountQuota {
    let mut groups = Vec::new();
    let mut planTier = tier;

    if let Some(byId) = resp["rateLimitsByLimitId"].as_object() {
        for (limitId, snap) in byId {
            if planTier.is_none()
                && let Some(pt) = snap["planType"].as_str()
            {
                planTier = Some(formatPlanType(pt));
            }
            if let Some(g) = groupFromSnapshot(limitId, snap) {
                groups.push(g);
            }
        }
    }
    if groups.is_empty() {
        let primary = &resp["rateLimits"];
        if planTier.is_none()
            && let Some(pt) = primary["planType"].as_str()
        {
            planTier = Some(formatPlanType(pt));
        }
        if let Some(g) = groupFromSnapshot("Codex 额度", primary) {
            groups.push(g);
        }
    }

    let notice = if resp["ordinaryUsageAllowed"] == false {
        Some("当前额度已达上限，请等待窗口重置".to_owned())
    } else if groups.is_empty() {
        Some("当前账号未返回可用额度桶（API Key 或自定义供应商不提供订阅窗口额度）".to_owned())
    } else {
        None
    };

    AccountQuota {
        source: "acp:codex".to_owned(),
        tier: planTier,
        authMethod,
        description: None,
        notice,
        groups,
        rawLines: Vec::new(),
        fetchedAt: quotaNowMs(),
        cached: false,
    }
}

pub fn buildMcpServersConfig(entries: &[Value]) -> Option<Value> {
    if entries.is_empty() {
        return None;
    }
    let mut map = Map::new();
    for entry in entries {
        let Some(name) = entry["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(command) = entry["command"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let args = entry["args"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut envMap = Map::new();
        if let Some(arr) = entry["env"].as_array() {
            for item in arr {
                if let (Some(k), Some(v)) = (item["name"].as_str(), item["value"].as_str()) {
                    envMap.insert(k.to_owned(), json!(v));
                }
            }
        } else if let Some(obj) = entry["env"].as_object() {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    envMap.insert(k.clone(), json!(s));
                }
            }
        }
        map.insert(
            name.to_owned(),
            json!({
                "command": command,
                "args": args,
                "env": envMap,
            }),
        );
    }
    (!map.is_empty()).then_some(Value::Object(map))
}

pub fn unixSecToRfc3339(secs: i64) -> String {
    unixSecToIso(secs).unwrap_or_default()
}
