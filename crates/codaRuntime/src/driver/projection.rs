use crate::context::{ProjectedMessage, RequestHistory};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(crate) fn snapshot(branch: Vec<Value>) -> RequestHistory {
    let mut selected = Vec::new();
    if let Some(last) = branch.iter().rposition(|r| r["type"] == "compaction") {
        selected.push(&branch[last]);
        if let Some(first) = branch[..last]
            .iter()
            .position(|r| r["id"] == branch[last]["firstKeptEntryId"])
        {
            selected.extend(branch[first..last].iter().filter(|r| {
                r["type"] != "compaction"
                    && !(r["type"] == "message" && r["message"]["role"] == "system")
            }));
        }
        selected.extend(&branch[last + 1..]);
    } else {
        selected.extend(&branch);
    }
    let edits: HashMap<_, _> = selected
        .iter()
        .filter(|r| r["type"] == "context_edit")
        .filter_map(|r| Some((r["targetId"].as_str()?, r.get("replacement")?)))
        .collect();
    let mut messages = Vec::new();
    for row in selected {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        let edit = edits.get(id).copied();
        if edit.is_some_and(Value::is_null) {
            continue;
        }
        let timestamp = row["timestamp"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp_millis());
        let mut message = match row["type"].as_str() {
            Some("message") => row["message"].clone(),
            Some("custom_message") => {
                json!({"role":"custom","customType":row["customType"],"details":row["details"],"display":row["display"],"content":row["content"],"timestamp":timestamp})
            }
            Some("branch_summary") if row["summary"].as_str().is_some_and(|s| !s.is_empty()) => {
                json!({"role":"branchSummary","summary":row["summary"],"fromId":row["fromId"],"timestamp":timestamp})
            }
            Some("compaction") => {
                if row["systemMessage"].is_object() {
                    messages.push(ProjectedMessage {
                        entryId: id.into(),
                        message: row["systemMessage"].clone(),
                    });
                }
                json!({"role":"compactionSummary","summary":row["summary"],"tokensBefore":row["tokensBefore"],"timestamp":timestamp})
            }
            _ => continue,
        };
        let role = message["role"].as_str().unwrap_or("").to_owned();
        if matches!(
            role.as_str(),
            "user" | "assistant" | "toolResult" | "custom"
        ) {
            if let Some(content) = edit.and_then(|e| e.get("content")) {
                message["content"] =
                    if content.is_string() && matches!(role.as_str(), "assistant" | "toolResult") {
                        json!([{"type":"text","text":content}])
                    } else {
                        content.clone()
                    };
            }
            if message["content"].is_null() {
                message["content"] = json!([]);
            }
        } else if role == "system" && message["content"].is_null() {
            message["content"] = json!("");
        }
        messages.push(ProjectedMessage {
            entryId: id.into(),
            message,
        });
    }
    RequestHistory { branch, messages }
}
