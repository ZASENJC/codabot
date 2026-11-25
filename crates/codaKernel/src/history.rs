use crate::{
    kernel::{KernelError, Record, Result},
    run::content,
    schema,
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
    Ok(decode::<Vec<KernelContent>>(raw)?
        .into_iter()
        .map(content)
        .collect())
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
                SessionBlock::Variant0(KernelContent::Text { text }) => Block::Text { text },
                SessionBlock::Variant0(KernelContent::Image { mime_type, data }) => Block::Image {
                    mime_type,
                    data: data.into(),
                },
                SessionBlock::Variant1 { type_, text } if type_ == "thinking" => {
                    Block::Thinking { text }
                }
                _ => return Err(invalid),
            })
        })
        .collect()
}
fn systemExtras(raw: Option<&RawValue>) -> Result<()> {
    // 上游协议只有纯 system 内容。不能把旧工具声明重新授权，也不能吞掉分段提示词变更。
    for key in ["sections", "toolsAdded", "toolsRemoved"] {
        if let Some(v) = nested(raw, &[key])? {
            let empty = match key {
                "sections" => {
                    serde_json::from_str::<Fields>(v.get()).is_ok_and(|map| map.is_empty())
                }
                _ => serde_json::from_str::<Vec<&RawValue>>(v.get())
                    .is_ok_and(|array| array.is_empty()),
            };
            if !empty {
                return Err(KernelError("UNSUPPORTED_SYSTEM_HISTORY"));
            }
        }
    }
    Ok(())
}
fn assistant(row: &Row, body: Option<&RawValue>) -> Result<Option<Message>> {
    let kernel = nested(row.metadata, &["kernel"])?;
    let pi = nested(row.metadata, &["pi", "message"])?;
    let reason = nested(kernel, &["stopReason"])?
        .or(nested(pi, &["stopReason"])?)
        .map(|v| decode::<String>(Some(v)))
        .transpose()?;
    match reason.as_deref() {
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
                systemExtras(nested(row.metadata, &["pi", "message"])?)?;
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
        "customMessage" => Message::User {
            content: contents(body)?,
        },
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
            if let Some(system) = nested(row.metadata, &["pi", "entry", "systemMessage"])? {
                if decode::<String>(nested(Some(system), &["role"])?)? != "system" {
                    return Err(invalid);
                }
                systemExtras(Some(system))?;
                let raw = nested(Some(system), &["content"])?;
                let content = if raw.is_some_and(|v| v.get().starts_with('"')) {
                    vec![Content::Text { text: decode(raw)? }]
                } else {
                    contents(raw)?
                };
                result.push(Message::System { content });
            }
            Message::Summary {
                text: decode(row.summary)?,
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
pub(crate) fn messages(record: &Record, compacting: bool) -> Result<Vec<Message>> {
    let Some(leaf) = record.leaf.as_deref() else {
        return Ok(Vec::new());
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
    for row in selected {
        if isSnapshot(row) && (compacting || latest != Some(row.id.as_str())) {
            continue;
        }
        let body = match edits.get(row.id.as_str()) {
            Some(None) => continue,
            Some(replacement) => *replacement,
            None => row.content,
        };
        if row.kind == "custom"
            && matches!(
                row.name.as_deref(),
                Some(
                    "codaImageAttachment"
                        | "codaImageOffload"
                        | "codaToolProgressNote"
                        | "codaPrune"
                )
            )
        {
            return Err(KernelError("UNSUPPORTED_HOST_PROJECTION"));
        }
        requireRepresentableBlocks(row)?;
        project(row, body, &mut result)?;
    }
    Ok(result)
}
