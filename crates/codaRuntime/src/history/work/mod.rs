//! Work 的已保存会话视图。磁盘、锁、实时消息和内核句柄都由调用方持有。
#![allow(non_snake_case, non_upper_case_globals)]

mod attachments;
mod coda;
mod delete;
mod messages;
pub(crate) mod recovery;

pub use delete::{DeleteTarget, deleteMessages};

use chrono::{DateTime, SecondsFormat, Utc};
use coda_kernel::{KernelError, SessionFile};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;

type Result<T> = std::result::Result<T, KernelError>;
const invalid: KernelError = KernelError("INVALID_SESSION_FILE");

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn copyField(target: &mut Value, dst: &str, source: &Value, src: &str) {
    if let Some(value) = source.get(src) {
        target[dst] = value.clone();
    }
}
fn isCustom(row: &Value, name: &str) -> bool {
    row["type"] == "custom" && row["customType"] == name
}
fn isMessage(row: &Value, role: &str) -> bool {
    row["type"] == "message" && row["message"]["role"] == role
}
fn utf16Length(value: &str) -> usize {
    value.encode_utf16().count()
}
fn jsTrim(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}
fn title(value: &str) -> String {
    String::from_utf16_lossy(&value.encode_utf16().take(60).collect::<Vec<_>>())
}
fn blocksText(content: &Value, separator: &str) -> String {
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    array(content)
        .iter()
        .filter(|b| b["type"] == "text")
        .map(|b| text(b, "text"))
        .collect::<Vec<_>>()
        .join(separator)
}

/// 行索引只用于只读宿主视图。持久化改写始终使用传入的 C3 原始行。
#[derive(Clone)]
pub struct WorkHistory {
    rows: Vec<Value>,
    positions: HashMap<String, usize>,
    origins: recovery::Origins,
}

impl WorkHistory {
    pub fn fromCoda(tree: &SessionFile) -> Result<Self> {
        let (rows, origins) = coda::project(tree)?;
        Self::index(rows, origins)
    }

    /// 输入含会话头。旧 pi v1/v2 的稳定 ID 升级与损坏行筛除由旧格式解码器完成。
    pub fn fromHostRows(rows: &[Value]) -> Result<Self> {
        Self::index(rows.to_vec(), recovery::Origins::default())
    }

    fn index(rows: Vec<Value>, origins: recovery::Origins) -> Result<Self> {
        if !rows.first().is_some_and(|h| h["type"] == "session") {
            return Err(invalid);
        }
        let mut positions = HashMap::new();
        for (i, row) in rows.iter().enumerate().skip(1) {
            let id = row["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(invalid)?;
            if row["type"] == "session"
                || !(row.get("parentId") == Some(&Value::Null)
                    || row["parentId"]
                        .as_str()
                        .is_some_and(|p| positions.contains_key(p)))
                || positions.insert(id.to_owned(), i).is_some()
            {
                return Err(invalid);
            }
        }
        Ok(Self { rows, positions, origins })
    }

    /// 第 0 行是宿主会话头，其余行保持全文件顺序，包括不可见的宿主条目。
    pub fn rows(&self) -> &[Value] {
        &self.rows
    }
    pub fn lastLeaf(&self) -> Option<&str> {
        self.rows[1..].last()?.get("id")?.as_str()
    }
    pub fn parentSession(&self) -> Option<&str> {
        self.rows[0]["parentSession"]
            .as_str()
            .filter(|p| !p.is_empty())
    }
    pub fn subAgentInfo(&self) -> Option<&Value> {
        self.rows[1..]
            .iter()
            .find(|r| isCustom(r, "codaSubAgentInfo"))
    }

    /// None 是显式空分支；默认打开文件时，由调用方传入 lastLeaf()。
    pub fn branch(&self, leaf: Option<&str>) -> Result<Vec<&Value>> {
        let mut branch = Vec::new();
        let mut next = leaf;
        while let Some(id) = next {
            let index = *self.positions.get(id).ok_or(KernelError("UNKNOWN_LEAF"))?;
            let row = &self.rows[index];
            branch.push(row);
            next = row["parentId"].as_str();
        }
        branch.reverse();
        Ok(branch)
    }

    fn name(&self) -> Option<&str> {
        self.rows
            .iter()
            .rev()
            .find(|r| r["type"] == "session_info")
            .and_then(|r| r["name"].as_str())
            .map(jsTrim)
            .filter(|s| !s.is_empty())
    }

    pub fn archived(&self) -> bool {
        self.rows
            .iter()
            .rev()
            .find(|r| isCustom(r, "codaArchive"))
            .and_then(|r| r["data"]["archived"].as_bool())
            .unwrap_or(false)
    }

    /// 对应单个列表项。子会话也能生成摘要，顶层列表用 parentSession() 排除它们。
    pub fn summary(&self, file: &str) -> Value {
        let mut count = 0;
        let mut first = None;
        let mut modified = &self.rows[0]["timestamp"];
        for row in self.rows.iter().filter(|r| r["type"] == "message") {
            count += 1;
            modified = &row["timestamp"];
            if first.is_none() && isMessage(row, "user") {
                first = Some(blocksText(&row["message"]["content"], " "));
            }
        }
        let fallback = title(jsTrim(first.as_deref().unwrap_or_default()));
        let name = self.name().unwrap_or(if fallback.is_empty() {
            "新对话"
        } else {
            &fallback
        });
        let modified = modified
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|v| {
                v.with_timezone(&Utc)
                    .to_rfc3339_opts(SecondsFormat::Millis, true)
            });
        json!({"file":file,"name":name,"messageCount":count,"modified":modified,"archived":self.archived()})
    }

    pub fn detail(&self, file: &str, leaf: Option<&str>) -> Result<Value> {
        self.detailWithActivity(file, leaf, false, false, &HashSet::new())
    }

    /// running 表示当前所选叶的运行状态，goalRunning 表示其中运行的是会话目标续跑循环（目标只在此时投影为运行中）；
    /// 子会话活动集合限同一目录。流式块和队列由运行宿主叠加。
    pub fn detailWithActivity(
        &self,
        file: &str,
        leaf: Option<&str>,
        running: bool,
        goalRunning: bool,
        activeChildren: &HashSet<String>,
    ) -> Result<Value> {
        let branch = self.branch(leaf)?;
        let messages = messages::project(&branch);
        let first = messages.iter().find(|m| m["role"] == "user");
        let fallback = first
            .map(|m| {
                let content = jsTrim(text(m, "content"));
                title(if content.is_empty() {
                    text(&m["attachments"][0], "name")
                } else {
                    content
                })
            })
            .unwrap_or_default();
        let parents: HashSet<_> = self.rows[1..]
            .iter()
            .filter_map(|r| r["parentId"].as_str())
            .collect();
        let branches: Vec<_> = self.rows[1..]
            .iter()
            .filter(|r| !parents.contains(text(r, "id")))
            .map(|r| json!({"leafId":r["id"], "timestamp":r["timestamp"]}))
            .collect();
        let receipts: Vec<_> = branch
            .iter()
            .filter(|r| isCustom(r, "codaRequestReceipt"))
            .filter_map(|r| r["data"]["requestId"].as_str())
            .collect();
        let pending = !running && !self.recovery(leaf)?.is_empty();
        let goal = crate::goalState::reduceGoal(&branch, &self.rows).map(|record| {
            crate::goalState::projectGoalWithRecovery(&record, running && goalRunning, pending)
        });
        let mut result = json!({"file":file, "name":self.name().unwrap_or(if fallback.is_empty() {"新对话"} else {&fallback}), "historyId":self.rows[0]["id"], "messages":messages, "leafId":leaf, "branches":branches, "requestReceipts":receipts, "stats":branchStats(&branch), "subAgents":children(&branch,running,activeChildren), "running":running, "archived":self.archived(), "goal":goal});
        if let Some(parent) = self
            .parentSession()
            .filter(|_| self.subAgentInfo().is_some())
            && let Some(name) = Path::new(parent).file_name().and_then(|v| v.to_str())
        {
            result["parentFile"] = json!(name);
        }
        setSelection(&branch, &mut result);
        Ok(result)
    }

    pub fn sessionGoal(&self, leaf: Option<&str>) -> Result<Option<crate::goalState::GoalRecord>> {
        let branch = self.branch(leaf)?;
        Ok(crate::goalState::reduceGoal(&branch, &self.rows))
    }

    /// 读取指定分支上最后生效的模型标识与思考强度（未设置或重置为 null 时思考强度为 `None`）。
    pub fn lastSelection(&self, leaf: Option<&str>) -> Result<(Option<String>, Option<String>)> {
        let branch = self.branch(leaf)?;
        let modelId = branch
            .iter()
            .rev()
            .find(|r| r["type"] == "model_change")
            .and_then(|r| r["modelId"].as_str())
            .or_else(|| {
                branch
                    .iter()
                    .rev()
                    .find(|r| modelReply(r))
                    .and_then(|r| r["message"]["model"].as_str())
            })
            .or_else(|| {
                branch
                    .iter()
                    .rev()
                    .find(|r| r["type"] == "usage")
                    .and_then(|r| r["model"].as_str())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let thinkingLevel = branch
            .iter()
            .rev()
            .find(|r| isCustom(r, "codaReasoning") || r["type"] == "thinking_level_change")
            .and_then(|r| {
                if isCustom(r, "codaReasoning") {
                    r["data"]["thinkingLevel"].as_str()
                } else {
                    r["thinkingLevel"].as_str()
                }
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Ok((modelId, thinkingLevel))
    }

    /// 返回重发目标的父节点及最后一次已保存的有效提及；重发方负责切叶、写选择和失败恢复。
    pub fn resendAnchor(
        &self,
        leaf: Option<&str>,
        entryId: &str,
    ) -> Result<(Option<&str>, Vec<Value>)> {
        let branch = self.branch(leaf)?;
        let index = branch
            .iter()
            .position(|r| r["id"] == entryId && isMessage(r, "user"))
            .ok_or(KernelError("INVALID_RESEND_TARGET"))?;
        // 重发、回退都会切到目标用户消息之前，不能由此剪掉已生效操作的防重放依据。
        if self.appliedAfter(&branch[index..]) {
            return Err(KernelError("TOOL_ALREADY_APPLIED"));
        }
        let target = branch[index];
        let mentions = branch
            .iter()
            .rev()
            .find(|r| isCustom(r, "codaUserMessage") && r["data"]["messageId"] == entryId)
            .and_then(|r| attachments::mentions(&r["data"]["mentions"]))
            .unwrap_or_default();
        Ok((target["parentId"].as_str(), mentions.to_vec()))
    }
}

/// 行 ID 与时刻由调用方在持锁追加时分配。长度沿用 HTTP 层的 UTF-16 计数。
pub fn renameRow(id: &str, parentId: Option<&str>, timestamp: &str, name: &str) -> Result<String> {
    let name = jsTrim(name);
    if name.is_empty() || utf16Length(name) > 80 {
        return Err(KernelError("INVALID_SESSION_NAME"));
    }
    let mut normalized = String::new();
    let mut inBreak = false;
    for c in name.chars() {
        if matches!(c, '\r' | '\n') {
            if !inBreak {
                normalized.push(' ');
            }
            inBreak = true;
        } else {
            normalized.push(c);
            inBreak = false;
        }
    }
    Ok(json!({"id":id,"parentId":parentId,"timestamp":timestamp,"type":"sessionInfo","name":normalized}).to_string())
}

// 外部内核的名称不能作为 Coda 模型选择，也不能被群聊或后台任务当作模型 ID。
fn modelReply(row: &Value) -> bool {
    isMessage(row, "assistant") && row["message"]["api"] != "botLocalKernel"
}

/// 显式模型变更优先。没有变更记录时，取最后一条内置内核的助理消息。
pub(crate) fn modelSelection<'a>(
    branch: &[&'a Value],
) -> (Option<&'a Value>, Option<&'a Value>) {
    if let Some(row) = branch.iter().rev().find(|r| r["type"] == "model_change") {
        (row.get("provider"), row.get("modelId"))
    } else if let Some(row) = branch.iter().rev().find(|r| modelReply(r)) {
        let message = &row["message"];
        (message.get("provider"), message.get("model"))
    } else {
        (None, None)
    }
}

fn setSelection(branch: &[&Value], result: &mut Value) {
    let (provider, model) = modelSelection(branch);
    if let Some(provider) = provider {
        result["providerId"] = provider.clone();
    }
    if let Some(model) = model {
        result["modelId"] = model.clone();
    }
    let reasoning = branch
        .iter()
        .rev()
        .find(|r| isCustom(r, "codaReasoning"))
        .map(|r| &r["data"]);
    if let Some(v) = reasoning.filter(|v| {
        v.get("thinkingLevel").is_some_and(|t| {
            t.is_null()
                || matches!(
                    t.as_str(),
                    Some("off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra")
                )
        }) && ["contextWindow", "maxOutputTokens"].iter().all(|k| {
            v[k].is_null()
                || v[k]
                    .as_f64()
                    .is_some_and(|n| n > 0. && n.fract() == 0. && n <= 9_007_199_254_740_991.)
        })
    }) {
        for k in ["thinkingLevel", "contextWindow", "maxOutputTokens"] {
            if !v[k].is_null() {
                result[k] = v[k].clone();
            }
        }
    } else {
        result["thinkingLevel"] = branch
            .iter()
            .rev()
            .find(|r| r["type"] == "thinking_level_change")
            .map(|r| r["thinkingLevel"].clone())
            .unwrap_or(json!("off"));
    }
}

fn children(branch: &[&Value], running: bool, active: &HashSet<String>) -> Vec<Value> {
    // JS Map 覆盖同一文件的值，同时保留它首次出现的位置。
    let mut positions: HashMap<&str, usize> = HashMap::new();
    let mut children = Vec::new();
    for r in branch.iter().filter(|r| isCustom(r, "codaSubAgent")) {
        let mut agent = r["data"].clone();
        let Some(file) = r["data"]["file"].as_str() else {
            continue;
        };
        if agent["status"] == "running" && !running && !active.contains(file) {
            agent["status"] = json!("cancelled");
            agent["result"] = json!("上次运行已中断");
        }
        if let Some(&i) = positions.get(file) {
            children[i] = agent;
        } else {
            positions.insert(file, children.len());
            children.push(agent);
        }
    }
    children
}

/// 只汇总已选分支的用量和生成速率，不生成页面消息和分支列表。
pub fn branchStats(branch: &[&Value]) -> Value {
    let mut counts = [0.; 4];
    let keys = ["input", "output", "cacheRead", "cacheWrite"];
    let (mut output, mut ms) = (0., 0.);
    for r in branch {
        let usage = if isMessage(r, "assistant") || isMessage(r, "toolResult") {
            &r["message"]["usage"]
        } else if r["type"] == "compaction" || r["type"] == "branch_summary" {
            &r["usage"]
        } else {
            &Value::Null
        };
        if usage.is_object() {
            for (count, key) in counts.iter_mut().zip(keys) {
                *count += usage[key].as_f64().unwrap_or(f64::NAN);
            }
        }
        if isCustom(r, "codaTiming")
            && let (Some(n), Some(t)) = (
                r["data"]["outputTokens"].as_f64(),
                r["data"]["decodeMs"].as_f64(),
            )
            && n > 0.
            && t > 0.
        {
            output += n;
            ms += t;
        }
    }
    let mut tokens = json!({"total":counts.iter().sum::<f64>()});
    for (key, count) in keys.into_iter().zip(counts) {
        tokens[key] = json!(count);
    }
    let mut result = json!({"tokens":tokens});
    if ms > 0. {
        result["tokensPerSecond"] = json!(output * 1000. / ms);
    }
    result
}
