//! 例行任务的记录留在会话里供主人翻看，但不随每次触发堆进模型上下文。
//! 过往每一次的任务正文与工具过程对模型隐藏，只留每个任务最近一次有内容的汇报，以及主人紧接着聊过的那次。
//! 最近一次运行在下一次例行触发前保留全过程，主人追问失败原因、批准后补跑都接得上。
//! 用追加式 `context_edit` 表达：原文与界面不变，内核投影、用量估算和压缩遵守同一规则。
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

struct Run<'a> {
    /// 标题可以重复，连同任务正文区分。
    task: (&'a str, &'a str),
    user: &'a Value,
    /// 用户行之后的助手与工具回执。
    replies: Vec<&'a Value>,
    discussed: bool,
}

fn replyText(row: &Value) -> Option<String> {
    let message = &row["message"];
    if message["role"] != "assistant"
        || matches!(message["stopReason"].as_str(), Some("error" | "aborted"))
    {
        return None;
    }
    let blocks = message["content"].as_array()?;
    if blocks.iter().any(|b| b["type"] == "toolCall") {
        return None;
    }
    let text = blocks
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect::<String>();
    (!text.trim().is_empty()).then_some(text)
}

impl Run<'_> {
    /// 有内容的最终汇报。没有回复、中途失败或只说「无新变化」的一次不必留给模型。
    fn report(&self) -> Option<&str> {
        let last = self.replies.last()?;
        let text = replyText(last)?;
        let quiet = text.trim().trim_end_matches(['。', '.', '！', '!']) == "无新变化";
        if quiet { None } else { last["id"].as_str() }
    }
}

/// 当前分支上需要补写的编辑行。在新一轮的用户消息入档前调用，此时所有例行任务回合都已结束。
/// `keepLast`：接下来不是新的例行触发，最近一次运行原样保留。
pub(crate) fn routineEdits(branch: &[&Value], keepLast: bool) -> Vec<Value> {
    let relays: HashMap<&str, &Value> = branch
        .iter()
        .filter(|r| r["customType"] == "codaRelay")
        .filter_map(|r| Some((r["data"]["messageId"].as_str()?, &r["data"])))
        .collect();
    if !relays.values().any(|d| d["kind"] == "timer") {
        return Vec::new();
    }
    // 压缩边界以前的行已不进模型。
    let start = branch
        .iter()
        .rposition(|r| r["type"] == "compaction")
        .map_or(0, |last| {
            branch[..last]
                .iter()
                .position(|r| r["id"] == branch[last]["firstKeptEntryId"])
                .unwrap_or(last)
        });
    let mut runs: Vec<Run> = Vec::new();
    let mut open = false;
    for &row in branch[start..].iter().filter(|r| r["type"] == "message") {
        match row["message"]["role"].as_str() {
            Some("user") => {
                let relay = row["id"].as_str().and_then(|id| relays.get(id));
                let timer = relay.filter(|d| d["kind"] == "timer");
                if relay.is_none()
                    && open
                    && let Some(run) = runs.last_mut()
                {
                    run.discussed = true;
                }
                open = timer.is_some();
                if let Some(data) = timer {
                    runs.push(Run {
                        task: (
                            data["name"].as_str().unwrap_or_default(),
                            data["content"].as_str().unwrap_or_default(),
                        ),
                        user: row,
                        replies: Vec::new(),
                        discussed: false,
                    });
                }
            }
            Some("assistant" | "toolResult") if open => {
                if let Some(run) = runs.last_mut() {
                    run.replies.push(row);
                }
            }
            _ => (),
        }
    }

    let current: HashMap<&str, &Value> = branch[start..]
        .iter()
        .filter(|r| r["type"] == "context_edit")
        .filter_map(|r| Some((r["targetId"].as_str()?, r.get("replacement")?)))
        .collect();
    let mut latest = HashSet::new();
    let mut recent = HashSet::new();
    let mut edits = Vec::new();
    for (age, run) in runs.iter().rev().enumerate() {
        let report = run
            .report()
            .filter(|_| latest.insert(run.task) || run.discussed);
        // 有步骤失败或被拒的一次可能等着批准后补跑，保留到同一任务下次运行。
        let unfinished = recent.insert(run.task)
            && run.replies.iter().any(|r| r["message"]["isError"] == true);
        if keepLast && age == 0 || unfinished {
            continue;
        }
        for row in std::iter::once(&run.user).chain(&run.replies) {
            let Some(id) = row["id"].as_str() else {
                continue;
            };
            let edited = current.get(id);
            if report == Some(id) {
                // 汇报原样保留。曾被隐藏的行不恢复，避免覆盖其他来源的编辑。
                continue;
            }
            let replacement = if report.is_some() && std::ptr::eq(*row, run.user) {
                // 已有任何编辑时沿用，保证同一次汇报的前缀稳定。
                if edited.is_some() {
                    continue;
                }
                let name = json!(run.task.0);
                let at = row["timestamp"].as_str().unwrap_or("an earlier time");
                json!({"content":format!("[Routine {name} ran at {at}. Its instructions and tool output are omitted here; its report follows.]")})
            } else {
                if edited.is_some_and(|e| e.is_null()) {
                    continue;
                }
                Value::Null
            };
            edits.push(json!({"type":"context_edit","targetId":id,"replacement":replacement}));
        }
    }
    edits.reverse();
    edits
}
