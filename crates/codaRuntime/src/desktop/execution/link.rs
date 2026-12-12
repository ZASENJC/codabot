//! 远程联调来信回合（harnessRemoteLinkDesign §9.2、§9.3）：页面带上 `linkMessageId` 发起 Work 回合，
//! 这里按编号向中枢认领来信（原文以中枢为准），回合结束时整理最终回答与执行记录交回中枢过外传闸门后回传。
//! 联调会话的真人回合也经这里登记，联调接管据此随会话延续（`L-D10`）。
use super::*;
use crate::approval::TurnGuard;
use coda_harness::remote::{LinkTurnOutcome, LinkTurnStart, RemoteHub};
use std::collections::HashMap;

/// 一个已在中枢登记的联调回合。
pub(super) struct LinkTurn {
    hub: Arc<RemoteHub>,
    runId: String,
    pub(super) start: Option<LinkTurnStart>,
    done: bool,
}

impl Drop for LinkTurn {
    fn drop(&mut self) {
        // 回合中途出错返回：来信按「回合没有正常结束」回传，接管照常转回联调持有
        if !self.done {
            self.hub.linkTurnFinished(&self.runId, None);
        }
    }
}

/// Harness 页面的 Work 回合开始时调用；不是联调会话、或中枢未启用时返回 `None`（带来信编号时报错）。
pub(super) fn begin(
    host: &DesktopHost,
    req: Option<&TurnRequest>,
    workspace: &Path,
    file: &str,
    runId: &str,
) -> Result<Option<LinkTurn>, TurnError> {
    let Some(request) = req.filter(|r| r.entry == Entry::Work && r.input.harness) else {
        return Ok(None);
    };
    let messageId = request.input.linkMessageId.as_deref();
    let gone = || TurnError::new(StatusCode::CONFLICT, "联调未开启或已停止，来信无法投递");
    let Some(hub) = host.harnessHubForGate()? else {
        return if messageId.is_some() { Err(gone()) } else { Ok(None) };
    };
    let directory = request
        .input
        .directory
        .clone()
        .unwrap_or_else(|| workspace.to_string_lossy().into_owned());
    let name = file.rsplit('/').next().unwrap_or(file);
    let start = hub
        .linkTurnStarted(runId, &directory, name, messageId)
        .map_err(|e| TurnError::new(StatusCode::CONFLICT, e.message))?;
    // 无来信时，只有联调会话的真人回合会登记；仅打开远程面板不影响其他会话。
    if start.is_none() && !hub.isLinkTurn(runId) {
        return Ok(None);
    }
    Ok(Some(LinkTurn {
        hub,
        runId: runId.to_owned(),
        start,
        done: false,
    }))
}

fn blocks(message: &Value) -> &[Value] {
    message["content"].as_array().map_or(&[], Vec::as_slice)
}

fn blockText(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    content
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn clipLine(text: &str, max: usize) -> String {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(max).collect();
    if text.chars().count() > max {
        format!("{line}…")
    } else {
        line
    }
}

/// 从本回合的会话记录里取最终回答与执行记录（本机命令与退出码、被拒或主人不在的卡片）。
fn extract(rows: &[Value]) -> (String, Vec<String>) {
    let from = rows
        .iter()
        .rposition(|r| r["type"] == "message" && r["message"]["role"] == "user")
        .map_or(0, |i| i + 1);
    let mut reply = String::new();
    let mut calls: Vec<(String, String, Value)> = Vec::new();
    let mut results: HashMap<String, (bool, String)> = HashMap::new();
    for row in &rows[from..] {
        if row["type"] != "message" {
            continue;
        }
        let message = &row["message"];
        match message["role"].as_str() {
            Some("assistant") => {
                let text = blocks(message)
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.trim().is_empty() {
                    reply = text;
                }
                for call in blocks(message).iter().filter(|b| b["type"] == "toolCall") {
                    let id = call["id"].as_str().unwrap_or("").to_owned();
                    let name = call["name"].as_str().unwrap_or("").to_owned();
                    calls.push((id, name, call["arguments"].clone()));
                }
            }
            Some("toolResult") => {
                let id = message["toolCallId"].as_str().unwrap_or("").to_owned();
                let failed = message["isError"] == true;
                results.insert(id, (failed, blockText(&message["content"])));
            }
            _ => {}
        }
    }
    let exitCode = regex::Regex::new(r"Command exited with code (-?\d+)").ok();
    let mut records = Vec::new();
    for (id, name, args) in calls {
        let result = results.get(&id);
        let text = result.map_or("", |(_, t)| t.as_str());
        if text.contains("OWNER_UNAVAILABLE") {
            records.push(format!("主人不在，未执行：{name}"));
            continue;
        }
        if text.contains("OWNER_DENIED") || text.contains("主人拒绝") || text.contains("主人未允许") {
            records.push(format!("主人拒绝：{name}"));
            continue;
        }
        if name == "bash" {
            let command = clipLine(args["command"].as_str().unwrap_or(""), 200);
            let outcome = match result {
                None => "未完成".to_owned(),
                Some((failed, text)) => match exitCode.as_ref().and_then(|r| r.captures(text)) {
                    Some(c) => format!("退出码 {}", &c[1]),
                    None if *failed => "失败".to_owned(),
                    None => "退出码 0".to_owned(),
                },
            };
            records.push(format!("本机命令 `{command}` → {outcome}"));
        }
    }
    (reply, records)
}

impl LinkTurn {
    /// 回合收尾：来信回合整理回复交回中枢；联调会话的真人回合只让接管转回联调持有。
    pub(super) fn finish(
        mut self,
        history: Option<&History>,
        guard: &TurnGuard,
        interrupted: bool,
        error: Option<String>,
    ) {
        self.done = true;
        let outcome = self.start.as_ref().map(|_| {
            let rows = history.and_then(|h| h.work().ok()).map(|w| extract(w.rows()));
            let (reply, records) = rows.unwrap_or_default();
            let localHits = guard.localContentHits(&format!("{reply}\n{}", records.join("\n")));
            LinkTurnOutcome {
                reply,
                records,
                interrupted,
                localHits,
                error,
            }
        });
        self.hub.linkTurnFinished(&self.runId, outcome);
    }
}
