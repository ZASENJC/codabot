use crate::{
    kernel::{KernelError, Record, Result},
    media, schema,
};
use coda_contracts::{KernelContent, SessionBlock};
use coda_protocol::embedded::{Block, Content, Message, ToolCall, ToolResult};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, value::RawValue};
use std::collections::HashMap;

const invalid: KernelError = KernelError("UNSUPPORTED_HISTORY");
type Fields<'a> = HashMap<String, &'a RawValue>;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    role: Option<String>,
    name: Option<String>,
    target_id: Option<String>,
    first_kept_entry_id: Option<String>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    #[serde(borrow)]
    replacement: Option<&'a RawValue>,
    #[serde(borrow)]
    summary: Option<&'a RawValue>,
    #[serde(borrow)]
    metadata: Option<&'a RawValue>,
    display: Option<bool>,
    #[serde(borrow)]
    details: Option<&'a RawValue>,
    call_id: Option<String>,
    is_error: Option<bool>,
}
// 不把整列或整份审计资料解成 Value。任意深的自定义数据在 E1 中始终原样保留。
fn nested<'a>(mut raw: Option<&'a RawValue>, keys: &[&str]) -> Result<Option<&'a RawValue>> {
    for key in keys {
        let Some(value) = raw else {
            return Ok(None);
        };
        let fields: Fields = serde_json::from_str(value.get()).map_err(|_| invalid)?;
        raw = fields.get(*key).copied();
    }
    Ok(raw)
}
fn decode<T: DeserializeOwned>(raw: Option<&RawValue>) -> Result<T> {
    serde_json::from_str(raw.ok_or(invalid)?.get()).map_err(|_| invalid)
}
fn contents(raw: Option<&RawValue>) -> Result<Vec<Content>> {
    decode::<Vec<KernelContent>>(raw)?
        .into_iter()
        .map(media::content)
        .collect()
}
fn blocks(raw: Option<&RawValue>) -> Result<Vec<Block>> {
    let values: Vec<&RawValue> =
        serde_json::from_str(raw.ok_or(invalid)?.get()).map_err(|_| invalid)?;
    values
        .into_iter()
        .map(|value| {
            // SessionFile 已经校验区块形状。单独解码调用参数可保留原始键并拒绝重复键。
            let fields: Fields = serde_json::from_str(value.get()).map_err(|_| invalid)?;
            if decode::<String>(fields.get("type").copied())? == "toolCall" {
                let Value::Object(args) =
                    schema::args(fields.get("args").ok_or(invalid)?.get()).map_err(|_| invalid)?
                else {
                    return Err(invalid);
                };
                return Ok(Block::ToolCall {
                    call: ToolCall {
                        id: decode(fields.get("callId").copied())?,
                        name: decode(fields.get("name").copied())?,
                        args,
                    },
                });
            }
            Ok(match decode::<SessionBlock>(Some(value))? {
                // 文字、图片与 codaKernel/1.1 媒体引用共用契约块。
                SessionBlock::Variant0(part) => media::block(part)?,
                SessionBlock::Variant1 { type_, text } if type_ == "thinking" => {
                    Block::Thinking { text }
                }
                _ => return Err(invalid),
            })
        })
        .collect()
}
fn assistant(row: &Row, body: Option<&RawValue>) -> Result<Option<Message>> {
    let kernel = nested(row.metadata, &["kernel"])?;
    let pi = nested(row.metadata, &["pi", "message"])?;
    let reason = nested(kernel, &["stopReason"])?
        .or(nested(pi, &["stopReason"])?)
        .map(|v| decode::<String>(Some(v)))
        .transpose()?;
    match reason.as_deref() {
        // pi 的 Chat/Messages 编码器跳过旧 pi 的失败和中止助手消息；原生中止仍用内核取消标记。
        Some("aborted") if kernel.is_none() && pi.is_some() => Ok(None),
        Some("aborted") => {
            let run_id = nested(kernel, &["runId"])?
                .or(nested(pi, &["runId"])?)
                .map(|v| decode(Some(v)))
                .transpose()?
                .unwrap_or_else(|| row.id.clone());
            Ok(Some(Message::Aborted {
                run_id,
                partial: blocks(body)?,
            }))
        }
        // 与 pi 的模型投影一致，失败的半截回复只保留在原始存档。
        Some("error") => Ok(None),
        None | Some("stop" | "length" | "toolUse") => Ok(Some(Message::Assistant {
            blocks: blocks(body)?,
        })),
        _ => Err(invalid),
    }
}
fn project(row: &Row, body: Option<&RawValue>, result: &mut Vec<Message>) -> Result<()> {
    let message = match row.kind.as_str() {
        "message" => match row.role.as_deref() {
            Some("user") => Message::User {
                content: contents(body)?,
            },
            Some("system") => {
                // Coda 的 before_agent_start 强制本轮提示词；pi 在发送前折叠全部历史 system 行。
                // 工具由本轮宿主声明及授权，不能把存档的增删差分重新注册为可执行工具。
                if nested(row.metadata, &["pi", "message"])?.is_some() {
                    return Ok(());
                }
                Message::System {
                    content: contents(body)?,
                }
            }
            Some("assistant") => {
                if let Some(m) = assistant(row, body)? {
                    result.push(m);
                }
                return Ok(());
            }
            _ => return Err(invalid),
        },
        "customMessage" => Message::Custom(crate::embedded::CustomMessage {
            custom_type: row.name.clone().ok_or(invalid)?,
            display: row.display.ok_or(invalid)?,
            content: contents(body)?,
            details: nested(row.details, &["value"])?
                .map(|v| decode(Some(v)))
                .transpose()?,
        }),
        "toolResult" => Message::Tool {
            call_id: row.call_id.clone().ok_or(invalid)?,
            name: row.name.clone().ok_or(invalid)?,
            result: ToolResult {
                content: contents(body)?,
                is_error: row.is_error.ok_or(invalid)?,
                details: nested(row.metadata, &["details"])?
                    .or(nested(row.metadata, &["pi", "message", "details"])?)
                    .map(|v| decode(Some(v)))
                    .transpose()?
                    .unwrap_or(Value::Null),
            },
        },
        "branchSummary" => {
            let summary: String = decode(row.summary)?;
            if summary.is_empty() {
                return Ok(());
            }
            Message::User {
                content: vec![Content::Text {
                    text: format!(
                        "The following is a summary of a branch that this conversation came back from:\n\n<summary>\n{summary}</summary>"
                    ),
                }],
            }
        }
        "compaction" => {
            // pi 将压缩保存的 systemMessage 也纳入上述折叠；摘要请求本身排除系统历史。
            if let Some(system) = nested(row.metadata, &["pi", "entry", "systemMessage"])?
                && decode::<String>(nested(Some(system), &["role"])?)? != "system"
            {
                return Err(invalid);
            }
            let summary: String = decode(row.summary)?;
            Message::Summary {
                text: format!(
                    "The conversation history before this point was compacted into the following summary:\n\n<summary>\n{summary}\n</summary>"
                ),
            }
        }
        "usage" | "model" | "thinkingLevel" | "custom" | "label" | "sessionInfo"
        | "contextEdit" => return Ok(()),
        _ => return Err(invalid),
    };
    result.push(message);
    Ok(())
}
fn requireRepresentableBlocks(row: &Row) -> Result<()> {
    if let Some(blocks) = nested(row.metadata, &["pi", "blocks"])? {
        let fields: Fields = serde_json::from_str(blocks.get()).map_err(|_| invalid)?;
        for extras in fields.values() {
            if nested(Some(extras), &["codaImage"])?.is_some() {
                return Err(KernelError("UNSUPPORTED_IMAGE_REFERENCE"));
            }
        }
    }
    Ok(())
}
/// 选中分支 → 最新压缩及其保留区间 → 最后一次有效编辑 → 模型消息。
/// 第二项仅标记末批有待核对的回执缺口，真正补写前还须检查完整历史配对。
pub(crate) fn messages(record: &Record, compacting: bool) -> Result<(Vec<Message>, bool)> {
    let Some(leaf) = record.leaf.as_deref() else {
        return Ok((Vec::new(), false));
    };
    let path = record
        .tree
        .branch(Some(leaf))
        .map_err(|_| invalid)?
        .into_iter()
        .map(|s| serde_json::from_str::<Row>(s).map_err(|_| invalid))
        .collect::<Result<Vec<_>>>()?;
    let mut positions = HashMap::new();
    for (i, row) in path.iter().enumerate() {
        if row.kind == "contextEdit" {
            let index: usize = *positions
                .get(row.target_id.as_deref().ok_or(invalid)?)
                .ok_or(invalid)?;
            let target = &path[index];
            if !matches!(
                target.kind.as_str(),
                "message" | "customMessage" | "toolResult"
            ) || target.role.as_deref() == Some("system")
            {
                return Err(invalid);
            }
        }
        positions.insert(row.id.as_str(), i);
    }
    let compact = path.iter().rposition(|r| r.kind == "compaction");
    let mut selected = Vec::new();
    if let Some(i) = compact {
        selected.push(&path[i]);
        let kept = *positions
            .get(path[i].first_kept_entry_id.as_deref().ok_or(invalid)?)
            .ok_or(invalid)?;
        selected.extend(
            path[kept..i]
                .iter()
                .filter(|r| r.role.as_deref() != Some("system") && r.kind != "compaction"),
        );
        selected.extend(&path[i + 1..]);
    } else {
        selected.extend(&path);
    }
    let edits: HashMap<_, _> = selected
        .iter()
        .filter(|r| r.kind == "contextEdit")
        .map(|r| (r.target_id.as_deref().unwrap(), r.replacement))
        .collect();
    let isSnapshot =
        |r: &Row| r.kind == "customMessage" && r.name.as_deref() == Some("codaRuntimeContext");
    let latest = selected
        .iter()
        .rev()
        .find(|r| isSnapshot(r) && !matches!(edits.get(r.id.as_str()), Some(None)))
        .map(|r| r.id.as_str());
    let mut result = Vec::new();
    let mut missing = 0usize;
    for row in selected {
        if isSnapshot(row) && (compacting || latest != Some(row.id.as_str())) {
            continue;
        }
        let edit = edits.get(row.id.as_str());
        // contextEdit 隐藏的回执仍在原始 C3 中；新一批独立判断，不受早期编辑影响。
        if row.kind == "toolResult" {
            missing = if matches!(edit, Some(None)) {
                0
            } else {
                missing.saturating_sub(1)
            };
        }
        let body = match edit {
            Some(None) => continue,
            Some(replacement) => *replacement,
            None => row.content,
        };
        if row.kind == "custom" && row.name.as_deref() == Some("codaImageAttachment") {
            return Err(KernelError("UNSUPPORTED_HOST_PROJECTION"));
        }
        // 工具图片引用与 codaImageOffload 由宿主在逐请求覆盖里投影。
        if row.kind != "toolResult" {
            requireRepresentableBlocks(row)?;
        }
        let index = result.len();
        project(row, body, &mut result)?;
        if let Some(Message::Tool { result: tool, .. }) = result.get_mut(index)
            && (edit.is_some()
                || nested(row.metadata, &["pi", "blocks"])?.is_some()
                || nested(row.metadata, &["pi", "message", "structuredContent"])?.is_some())
        {
            // 旧 pi 的签名、图片引用等不在 Content 中。仅在加载的模型快照里保留保护信息，
            // 不改原始 details，也不把标记交给协议编码器或写回 C3。
            let mut protected = serde_json::json!({"codaProtectedToolResult":true});
            protected["details"] = tool.details.take();
            tool.details = protected;
        }
        if let Some(Message::Assistant { blocks }) = result.get(index) {
            missing = if edit.is_none() {
                blocks.iter().filter(|b| matches!(b, Block::ToolCall { .. })).count()
            } else {
                0
            };
        }
    }
    Ok((result, missing > 0))
}
