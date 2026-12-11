//! 轨迹图语义轨道分类（由后端依据工具真实名称与 action 参数判定，供 `codacli` 实时/历史投影与 Science 单模型研讨共用）。
#![allow(non_snake_case)]

use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn nowEpochMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn actionArg(args: &Value) -> &str {
    args.get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
}

/// 将工具调用按真实执行语义归类到 5 条工具轨道之一：
/// - `explore`：只读查看、列目录、读取文献/文稿/文件
/// - `search`：代码检索、网页抓取/搜索、学术信源与知识库检索
/// - `edit`：文件写入/编辑/删除、文稿修改建议、知识卡/记忆写入
/// - `execute`：终端命令、Python/R 绘图脚本与 OCR 流程运行
/// - `delegate`：子代理委派、协作任务、MCP 与外部扩展调用
pub fn toolTrajectoryLane(name: &str, args: &Value) -> &'static str {
    let trimmed = name.trim();
    let leaf = trimmed
        .rsplit_once("__")
        .map(|(_, tail)| tail)
        .unwrap_or(trimmed);
    let lower = leaf.to_ascii_lowercase();
    let action = actionArg(args).to_ascii_lowercase();

    match lower.as_str() {
        // Science 科研工具族
        "literaturesearch" | "literaturefeed" | "zoterolibrary" => "search",
        "scienceknowledge" => match action.as_str() {
            "search" | "list" => "search",
            "savecard" | "importpaper" => "edit",
            _ => "explore",
        },
        "sciencemanuscript" => match action.as_str() {
            "create" | "proposeedit" => "edit",
            _ => "explore",
        },
        "runsciencefigure" => match action.as_str() {
            "list" | "inspect" => "explore",
            _ => "execute",
        },
        "scienceocrworkflow" => match action.as_str() {
            "run" | "export" => "execute",
            _ => "explore",
        },
        "listscienceprojects" => "explore",
        "createscienceproject" => "edit",

        // Harness / codacli 核心文件、检索与终端工具
        "read" | "read_file" | "list" | "ls" | "list_dir" | "list_resources" | "read_resource"
        | "inspect" | "view" => "explore",
        "files" => match action.as_str() {
            "write" | "edit" | "delete" | "remove" | "rename" | "mkdir" | "copy" | "move" => "edit",
            "search" | "grep" | "find" | "glob" => "search",
            _ => "explore",
        },
        "edit" | "edit_file" | "write" | "write_file" | "multiedit" | "multi_edit"
        | "notebookedit" | "notebook_edit" | "delete" | "remove" | "move" | "apply_patch" => "edit",
        "grep" | "glob" | "find" | "search" | "search_web" | "websearch" | "web_search"
        | "webfetch" | "web_fetch" | "fetch" | "search_marketplace" | "bilieyes" => "search",
        "bash" | "shell" | "run_command" | "terminal" | "exec" | "ffmpeg" => "execute",

        // 记忆系统
        "memory" | "othermemory" => match action.as_str() {
            "save" | "write" | "update" | "delete" | "forget" | "pin" | "unpin" | "archive"
            | "consolidate" => "edit",
            _ => "search",
        },

        // 子代理与委派
        "subagent" | "subagent_fork" | "invoke_subagent" | "define_subagent"
        | "manage_subagents" | "send_message" | "swarm" | "run_workflow" | "schedule"
        | "manage_task" | "task" | "agent" => "delegate",

        _ => {
            if lower.starts_with("vps") {
                if lower.contains("terminal")
                    || lower.contains("exec")
                    || lower.contains("run")
                    || lower.contains("command")
                    || lower.contains("build")
                {
                    "execute"
                } else if lower.contains("write")
                    || lower.contains("edit")
                    || lower.contains("sync")
                    || lower.contains("upload")
                    || lower.contains("delete")
                    || lower.contains("mkdir")
                {
                    "edit"
                } else if lower.contains("read")
                    || lower.contains("list")
                    || lower.contains("stat")
                    || lower.contains("info")
                    || lower.contains("status")
                {
                    "explore"
                } else {
                    "delegate"
                }
            } else if lower.starts_with("workspace") {
                if lower.contains("search") {
                    "search"
                } else if lower.contains("create")
                    || lower.contains("update")
                    || lower.contains("delete")
                    || lower.contains("move")
                    || lower.contains("merge")
                    || lower.contains("submit")
                    || lower.contains("publish")
                    || lower.contains("deploy")
                    || lower.contains("write")
                {
                    "edit"
                } else if lower.contains("list")
                    || lower.contains("get")
                    || lower.contains("read")
                    || lower.contains("preflight")
                {
                    "explore"
                } else {
                    "delegate"
                }
            } else {
                "delegate"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::toolTrajectoryLane;
    use serde_json::json;

    #[test]
    fn classifiesHarnessAndScienceTools() {
        assert_eq!(toolTrajectoryLane("read", &json!({})), "explore");
        assert_eq!(toolTrajectoryLane("grep", &json!({})), "search");
        assert_eq!(toolTrajectoryLane("edit", &json!({})), "edit");
        assert_eq!(toolTrajectoryLane("bash", &json!({})), "execute");
        assert_eq!(toolTrajectoryLane("subAgent", &json!({})), "delegate");
        assert_eq!(
            toolTrajectoryLane("scienceKnowledge", &json!({"action": "search"})),
            "search"
        );
        assert_eq!(
            toolTrajectoryLane("scienceKnowledge", &json!({"action": "read"})),
            "explore"
        );
        assert_eq!(
            toolTrajectoryLane("scienceKnowledge", &json!({"action": "saveCard"})),
            "edit"
        );
        assert_eq!(
            toolTrajectoryLane("runScienceFigure", &json!({"action": "run"})),
            "execute"
        );
        assert_eq!(
            toolTrajectoryLane("runScienceFigure", &json!({"action": "inspect"})),
            "explore"
        );
        assert_eq!(
            toolTrajectoryLane("scienceManuscript", &json!({"action": "proposeEdit"})),
            "edit"
        );
        assert_eq!(
            toolTrajectoryLane("memory", &json!({"action": "save"})),
            "edit"
        );
        assert_eq!(
            toolTrajectoryLane("memory", &json!({"action": "search"})),
            "search"
        );
    }
}
