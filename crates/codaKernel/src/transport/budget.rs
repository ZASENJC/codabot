use crate::KernelError;
use anyhow::Result;
use coda::embedded::{Block, Content, Message, ModelRequest, ModelTransport, RequestPurpose};
use coda_core::model::ModelProtocol;
use serde_json::Value;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

// 与 pi estimateTokens 一致：JS String.length 计 UTF-16 单元，每条消息单独向上取整。
fn chars(text: &str) -> usize {
    text.encode_utf16().count()
}

pub(super) fn promptTokens(request: &ModelRequest) -> Result<usize> {
    measure(request, |_, _| {})
}

fn measure(request: &ModelRequest, mut visit: impl FnMut(usize, usize)) -> Result<usize> {
    let tools = if request.tools.is_empty() {
        0
    } else {
        chars(&serde_json::to_string(&request.tools)?)
    };
    let mut tokens = (chars(&request.system_prompt) + tools).div_ceil(4);
    for (index, message) in request.messages.iter().enumerate() {
        let length = match message {
            Message::Custom(crate::embedded::CustomMessage { content, .. })
            | Message::User { content }
            | Message::System { content }
            | Message::Tool {
                result: coda::embedded::ToolResult { content, .. },
                ..
            } => content
                .iter()
                .map(|part| match part {
                    Content::Text { text } => chars(text),
                    Content::Image { .. } => 4800,
                    // 与 s6 estimate_message_tokens 相同的保守估算，高于占位文本的实际长度。
                    Content::Audio { .. } | Content::Video { .. } | Content::Resource { .. } => {
                        crate::media::estimatedChars(part).unwrap_or_default()
                    }
                })
                .sum(),
            Message::Assistant { blocks }
            | Message::Aborted {
                partial: blocks, ..
            } => {
                let mut length = 0;
                for block in blocks {
                    length += match block {
                        Block::Text { text } | Block::Thinking { text } => chars(text),
                        Block::ToolCall { call } => {
                            chars(&call.name) + chars(&serde_json::to_string(&call.args)?)
                        }
                        Block::Image { .. } => 4800,
                        Block::Audio { .. } | Block::Video { .. } | Block::Resource { .. } => {
                            crate::media::blockChars(block).unwrap_or_default()
                        }
                    };
                }
                length
            }
            Message::Summary { text } => chars(text),
        };
        visit(index, length);
        tokens += length.div_ceil(4);
    }
    Ok(tokens)
}

// 已知的文件工具统计字段不参与模型正文。其他非空 details（含宿主图片、审批和
// structuredContent）没有足够信息确认可以摘录，保留原样。
fn plainDetails(name: &str, details: &Value) -> bool {
    if details.is_null() {
        return true;
    }
    let Some(fields) = details.as_object() else {
        return false;
    };
    fields
        .iter()
        .all(|(key, value)| match (name, key.as_str()) {
            ("glob" | "grep", "total") | ("ls", "entryLimitReached") => value.is_u64(),
            ("glob" | "grep", "truncated") => value.is_boolean(),
            ("glob", "paths") => value
                .as_array()
                .is_some_and(|paths| paths.iter().all(Value::is_string)),
            ("read" | "ls", "truncation") => {
                value["truncated"] == true && value["content"].is_string()
            }
            _ => false,
        })
}

/// 历史估算和内核请求共用。调用方还须核对调用配对、成功状态和单一无签名文字块。
pub fn plainToolText(name: &str, details: &Value, text: &str) -> bool {
    let details = if details["codaHostToolResult"] == 1
        && details.get("details").is_some()
        && details.as_object().is_some_and(|fields| {
            fields
                .keys()
                .all(|k| matches!(k.as_str(), "codaHostToolResult" | "details" | "usage"))
        }) {
        &details["details"]
    } else {
        details
    };
    let text = text.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}');
    !name.trim().is_empty()
        && !matches!(name, "askUser" | "askPermission" | "permissionConnector")
        && plainDetails(name, details)
        && !text.is_empty()
        && !text.starts_with(['{', '[', '"', '<', '`'])
        && !text.starts_with("data:")
        && !text.starts_with("---")
        && serde_json::from_str::<&serde_json::value::RawValue>(text).is_err()
}

pub fn minimumModelOutput(protocol: ModelProtocol, model: &str, level: Option<&str>) -> usize {
    let model = model
        .strip_prefix("custom:")
        .and_then(|id| id.split_once(':'))
        .map_or(model, |(_, upstream)| upstream);
    match protocol {
        ModelProtocol::OpenAiResponses => 16,
        ModelProtocol::AnthropicMessages
            if level.is_some_and(|l| l != "off") && super::adaptiveClaude(model).is_none() =>
        {
            2048
        }
        _ => 1,
    }
}

/// 窗口或输出配置本身不足时，调整输入无法修复，保留原协议预检诊断。
pub fn toolOutputReserve(window: usize, maxOutput: usize, minimum: usize) -> Option<usize> {
    (window.min(maxOutput) >= minimum).then_some(maxOutput.min(window / 4).min(16_384).max(minimum))
}

/// sizes 按回执出现顺序排列，单位为逐条向上取整的 token。最低片段含省略说明，
/// 总额度不足时由宿主压缩，绝不通过移除调用或结果来腾出空间。
pub fn toolAllowances(
    window: usize,
    reserve: usize,
    protected: usize,
    sizes: &[usize],
) -> Option<Vec<usize>> {
    let mut left = (window / 3).min(window.saturating_sub(protected).saturating_sub(reserve));
    let cap = (window / 8).min(10_000);
    let mut allowed = Vec::with_capacity(sizes.len());
    for &size in sizes {
        let minimum = size.min(64).min(cap);
        left = left.checked_sub(minimum)?;
        allowed.push(minimum);
    }
    for (limit, size) in allowed.iter_mut().zip(sizes).rev() {
        let extra = (cap.min(*size) - *limit).min(left);
        *limit += extra;
        left -= extra;
        // 极小窗口下，至少留出说明和首尾各一个 Unicode 纯量。
        if *limit < *size && *limit * 4 < notice(size.saturating_mul(4)).len() + 4 {
            return None;
        }
    }
    Some(allowed)
}

fn notice(omitted: usize) -> String {
    format!("\n[... {omitted} UTF-16 units omitted ...]\n")
}

fn edge(chars: impl Iterator<Item = char>, limit: usize) -> usize {
    let (mut bytes, mut units) = (0, 0);
    for ch in chars {
        if units + ch.len_utf16() > limit {
            break;
        }
        bytes += ch.len_utf8();
        units += ch.len_utf16();
    }
    bytes
}

// 协议脱敏只能识别完整工作区路径。仅检查切点两侧各一个路径长度，避免暴露残片。
fn crossing(text: &str, at: usize, path: &str) -> Option<usize> {
    let radius = path.len() - 1;
    let start = text.ceil_char_boundary(at.saturating_sub(radius));
    let end = text.floor_char_boundary(at + radius);
    text[start..end].find(path).map(|offset| start + offset)
}

fn prefix<'a>(text: &'a str, units: usize, paths: [&str; 3]) -> &'a str {
    let mut end = edge(text.chars(), units);
    for path in paths.into_iter().filter(|p| p.len() > 1) {
        if let Some(start) = crossing(text, end, path) {
            end = start;
        }
    }
    &text[..end]
}

/// 旧工具回执裁剪与模型请求摘录共用 UTF-16 边界和工作区路径保护。
pub fn toolOutputPrefix<'a>(text: &'a str, units: usize, workspace: &str) -> &'a str {
    let [forward, back] = super::workspaceVariants(workspace);
    prefix(text, units, [workspace, &forward, &back])
}

struct Clip {
    index: usize,
    units: usize,
    tokens: usize,
}

impl Clip {
    fn excerpt(&self, text: &str, paths: [&str; 3]) -> String {
        // 用总长度的位数预留说明，遇到代理对时向内收，省略量按实际边界计算。
        let room = self.tokens * 4 - notice(self.units).len();
        let head = prefix(text, room / 2, paths);
        let mut tail = text.len() - edge(text.chars().rev(), room.div_ceil(2));
        for path in paths.into_iter().filter(|p| p.len() > 1) {
            if let Some(start) = crossing(text, tail, path) {
                tail = start + path.len();
            }
        }
        let note = notice(self.units - chars(head) - chars(&text[tail..]));
        format!("{head}{note}{}", &text[tail..])
    }
}

/// 旧摘要裁剪和逐请求预算都要求完整、不歧义的调用与回执配对。
pub fn pairedToolResults(messages: &[Message]) -> bool {
    let mut pending = HashMap::new();
    let mut seen = HashSet::new();
    for message in messages {
        match message {
            Message::Tool { call_id, name, .. } => {
                if pending.remove(call_id.as_str()) != Some(name.as_str()) {
                    return false;
                }
            }
            _ if !pending.is_empty() => return false,
            Message::Assistant { blocks } => {
                for block in blocks {
                    if let Block::ToolCall { call } = block {
                        if call.id.trim().is_empty() || !seen.insert(call.id.as_str()) {
                            return false;
                        }
                        pending.insert(call.id.as_str(), call.name.as_str());
                    }
                }
            }
            _ => {}
        }
    }
    pending.is_empty()
}

fn plan(
    request: &ModelRequest,
    window: usize,
    maxOutput: usize,
    protocol: ModelProtocol,
    progress: &HashSet<String>,
) -> Result<Vec<Clip>> {
    if !request
        .messages
        .iter()
        .any(|m| matches!(m, Message::Tool { .. }))
        || !pairedToolResults(&request.messages)
    {
        return Ok(Vec::new());
    }
    let (window, maxOutput) = modelRequestLimits(request, window, maxOutput);
    let minimum = minimumModelOutput(
        protocol,
        &request.model.id,
        request.settings.thinking_level.as_deref(),
    );
    let Some(reserve) = toolOutputReserve(window, maxOutput, minimum) else {
        return Ok(Vec::new());
    };
    let mut candidates = Vec::new();
    let mut sizes = Vec::new();
    let mut rounding = 0;
    let total = measure(request, |index, units| {
        if let Message::Tool {
            call_id,
            name,
            result,
        } = &request.messages[index]
        {
            let (text, note) = match result.content.as_slice() {
                [Content::Text { text }] => (text, 0),
                [Content::Text { text }, Content::Text { text: note }]
                    if progress.contains(call_id) =>
                {
                    (text, chars(note))
                }
                _ => return,
            };
            if !result.is_error && plainToolText(name, &result.details, text) {
                // 只有本次投影明确追加的进度块才可拆分。进度整块计入固定预算，
                // 避免摘录改变正文长度后跨过原消息的取整边界。
                let body = units - note;
                rounding += body.div_ceil(4) + note.div_ceil(4) - units.div_ceil(4);
                candidates.push((index, body));
                sizes.push(body.div_ceil(4));
            }
        }
    })?;
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let protected = total + rounding - sizes.iter().sum::<usize>();
    let limits = toolAllowances(window, reserve, protected, &sizes)
        .ok_or(KernelError("MODEL_CONTEXT_LIMIT"))?;
    Ok(candidates
        .into_iter()
        .zip(limits)
        .filter_map(|((index, units), tokens)| {
            (units > tokens * 4).then_some(Clip {
                index,
                units,
                tokens,
            })
        })
        .collect())
}

fn apply<'a>(
    mut request: Cow<'a, ModelRequest>,
    clips: Vec<Clip>,
    workspace: &str,
) -> Cow<'a, ModelRequest> {
    if clips.is_empty() {
        return request;
    }
    let [forward, back] = super::workspaceVariants(workspace);
    for clip in clips {
        if let Message::Tool { result, .. } = &mut request.to_mut().messages[clip.index]
            && let Some(Content::Text { text }) = result.content.first_mut()
        {
            *text = clip.excerpt(text, [workspace, &forward, &back]);
        }
    }
    request
}

pub fn modelRequestLimits(
    request: &ModelRequest,
    window: usize,
    maxOutput: usize,
) -> (usize, usize) {
    let settings = &request.settings;
    (
        settings.context_window.unwrap_or(window).min(window),
        settings
            .max_output_tokens
            .unwrap_or(maxOutput)
            .min(maxOutput),
    )
}

// 独立压缩由引擎使用默认设置创建。即使没有工具正文，预检和实发也须遵守会话上限。
fn limitSummary(
    mut request: Cow<'_, ModelRequest>,
    window: usize,
    maxOutput: usize,
) -> Cow<'_, ModelRequest> {
    if request.purpose == RequestPurpose::Compaction && request.run_id.is_none() {
        let (window, output) = modelRequestLimits(&request, window, maxOutput);
        if request.settings.context_window != Some(window)
            || request.settings.max_output_tokens != Some(output)
        {
            let settings = &mut request.to_mut().settings;
            settings.context_window = Some(window);
            settings.max_output_tokens = Some(output);
        }
    }
    request
}

/// 仅供原生回合使用。先完整检查原请求；只有明确的预算错误、且确实能缩短正文时
/// 才对临时副本重做预检。原请求已通过时只检查最低片段是否放得下。
pub fn preflightToolOutputs(
    model: &impl ModelTransport,
    request: &ModelRequest,
    window: usize,
    maxOutput: usize,
    protocol: ModelProtocol,
    workspace: &str,
) -> Result<()> {
    let request = limitSummary(Cow::Borrowed(request), window, maxOutput);
    let raw = model.preflight(&request);
    if let Err(error) = &raw
        && !matches!(
            error.downcast_ref::<KernelError>().map(|e| e.0),
            Some("MODEL_CONTEXT_LIMIT" | "MODEL_RESPONSES_MIN_OUTPUT" | "MODEL_THINKING_BUDGET")
        )
    {
        return raw;
    }
    let clips = plan(&request, window, maxOutput, protocol, &HashSet::new())?;
    if raw.is_ok() || clips.is_empty() {
        return raw;
    }
    model.preflight(&apply(request, clips, workspace))
}

/// 在宿主投影之后执行。生成请求复用已拥有的投影，摘要在补齐限制或需要摘录时复制。
pub fn budgetToolOutputs<'a>(
    request: Cow<'a, ModelRequest>,
    window: usize,
    maxOutput: usize,
    protocol: ModelProtocol,
    workspace: &str,
    progress: &HashSet<String>,
) -> Result<Cow<'a, ModelRequest>> {
    let request = limitSummary(request, window, maxOutput);
    let clips = plan(&request, window, maxOutput, protocol, progress)?;
    Ok(apply(request, clips, workspace))
}
