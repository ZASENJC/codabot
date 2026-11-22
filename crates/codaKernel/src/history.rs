use crate::kernel::{KernelError, Record, Result};
use coda_contracts::KernelContent;
use coda_core::model::{Message, ToolCall};
use serde_json::value::RawValue;
use std::collections::HashMap;

type Fields<'a> = HashMap<String, &'a RawValue>;
const invalid: KernelError = KernelError("UNSUPPORTED_HISTORY");
fn field<'a>(fields: &Fields<'a>, name: &str) -> Result<&'a str> {
    fields.get(name).map(|v| v.get()).ok_or(invalid)
}
fn string(fields: &Fields, name: &str) -> Result<String> {
    serde_json::from_str(field(fields, name)?).map_err(|_| invalid)
}
pub(crate) fn toolText(content: &[KernelContent]) -> Result<String> {
    let mut parts = Vec::new();
    for part in content {
        let KernelContent::Text { text } = part else {
            return Err(KernelError("UNSUPPORTED_TOOL_IMAGE"));
        };
        parts.push(text.as_str());
    }
    Ok(parts.join("\n"))
}

/// Project only the selected parent chain. Never turn metadata into a message or a routing key.
pub(crate) fn messages(record: &Record, system: &str) -> Result<Vec<Message>> {
    let mut result = Vec::new();
    if !system.is_empty() {
        result.push(Message::System(system.to_owned()));
    }
    let mut pending = HashMap::new();
    for row in record
        .tree
        .branch(record.leaf.as_deref())
        .map_err(|_| invalid)?
    {
        let entry: Fields = serde_json::from_str(row).map_err(|_| invalid)?;
        let kind = string(&entry, "type")?;
        let content = || {
            serde_json::from_str::<Vec<KernelContent>>(field(&entry, "content")?)
                .map_err(|_| invalid)
        };
        match kind.as_str() {
            "usage" | "model" | "thinkingLevel" | "custom" | "label" | "sessionInfo" => continue,
            "toolResult" => {
                let id = string(&entry, "callId")?;
                if pending.remove(&id) != Some(string(&entry, "name")?) {
                    return Err(KernelError("INCOMPLETE_TOOL_TURN"));
                }
                let text = toolText(&content()?)?;
                let failed =
                    serde_json::from_str::<bool>(field(&entry, "isError")?).map_err(|_| invalid)?;
                result.push(Message::Tool {
                    callId: id,
                    text: if failed {
                        format!("[tool error]\n{text}")
                    } else {
                        text
                    },
                });
            }
            _ if !pending.is_empty() => return Err(KernelError("INCOMPLETE_TOOL_TURN")),
            "customMessage" => result.push(Message::User(content()?)),
            "message" => match string(&entry, "role")?.as_str() {
                "system" => result.push(Message::System(toolText(&content()?)?)),
                "user" => result.push(Message::User(content()?)),
                "assistant" => {
                    let blocks: Vec<Fields> =
                        serde_json::from_str(field(&entry, "content")?).map_err(|_| invalid)?;
                    let (mut text, mut calls) = (String::new(), Vec::new());
                    for block in blocks {
                        match string(&block, "type")?.as_str() {
                            "text" => text.push_str(&string(&block, "text")?),
                            // B4's OpenAI request replays assistant text and calls, not private reasoning.
                            "thinking" => {}
                            "toolCall" => {
                                let id = string(&block, "callId")?;
                                let name = string(&block, "name")?;
                                if pending.insert(id.clone(), name.clone()).is_some() {
                                    return Err(KernelError("DUPLICATE_CALL"));
                                }
                                calls.push(ToolCall {
                                    id,
                                    name,
                                    arguments: field(&block, "args")?.to_owned(),
                                });
                            }
                            _ => return Err(invalid),
                        }
                    }
                    result.push(Message::Assistant {
                        text: (!text.is_empty()).then_some(text),
                        calls,
                    });
                }
                _ => return Err(invalid),
            },
            // Summaries and edits need the pi-equivalent context projection in E3.
            _ => return Err(invalid),
        }
    }
    if !pending.is_empty() {
        return Err(KernelError("INCOMPLETE_TOOL_TURN"));
    }
    Ok(result)
}
