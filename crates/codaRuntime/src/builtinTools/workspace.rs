//! 原生内置工具 `workspace`：读取、列出、查找和编辑当前工作区内的文件，以及下载公开远程图片到工作区。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, badRequest,
    cancelledFailure, forbidden, makeSpec, toolErrorOutput, valueOutput,
};
use crate::files::{FilePolicy, ImageOptions, WorkspaceMode};
use coda_contracts::HostFailure;
use coda_host::BoxFuture;
use serde_json::{Map, Value, json};

pub struct WorkspacePlugin;
pub(super) static workspacePlugin: WorkspacePlugin = WorkspacePlugin;

const workspacePrompt: &str = "\
Paths resolve against the current workspace. Never change files outside the workspace; global skill folders are read-only (skills and their bundled files).
Read the relevant part of an existing file before changing it so you do not overwrite the user's edits.
When an available skill matches the task, read its SKILL.md first and then only the local references it points to as needed; never load every skill at once or guess a skill's content from its name.";

const workspaceReadme: &str = "\
# 工作区文件（`workspace`）

## 功能职责

提供当前工作区内的文件读取、目录列表、文件写入、局部编辑、按路径/正则搜索以及公开远程图片下载能力，并支持只读访问全局技能目录。

## 接口与能力

- 始终提供只读工具：`read`、`ls`、`glob`、`grep`。
- 非只读模式（`readOnly: false`）额外提供：`write`、`edit`、`downloadImage`（顺序执行，最大 20 MB，校验公网 HTTPS 与图片魔数，拒绝 SVG 与私网/本机地址）。

## 配置规则

- `readOnly`（布尔值，默认 `false`）：开启后仅注册只读工具，拒绝写入、编辑和下载图片。";

const readOnlyGuideline: &str = "The file tools are read-only in this session; they cannot write or edit files. Other tools keep their own capabilities.";

fn readParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Path to the file to read (relative or absolute)." },
            "offset": { "type": "integer", "minimum": 1, "description": "Line number to start reading from (1-indexed)." },
            "limit": { "type": "integer", "minimum": 1, "maximum": 5000, "description": "Maximum number of lines to read." }
        },
        "required": ["path"],
        "additionalProperties": false
    })
}

fn writeParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Path to the file to write (relative or absolute)." },
            "content": { "type": "string", "description": "Content to write to the file." }
        },
        "required": ["path", "content"],
        "additionalProperties": false
    })
}

fn editParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Path to the file to edit (relative or absolute)." },
            "edits": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["oldText", "newText"],
                    "properties": {
                        "oldText": {
                            "type": "string",
                            "description": "Exact text for one targeted replacement. It must be unique in the original file and must not overlap with any other edits[].oldText in the same call."
                        },
                        "newText": {
                            "type": "string",
                            "description": "Replacement text for this targeted edit."
                        }
                    },
                    "additionalProperties": false
                },
                "description": "One or more targeted replacements. Each edit is matched against the original file, not incrementally."
            }
        },
        "required": ["path", "edits"],
        "additionalProperties": false
    })
}

fn lsParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "maxLength": 4096, "description": "Directory to list (default: current directory)." },
            "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "description": "Maximum number of entries to return (default: 500)." }
        },
        "additionalProperties": false
    })
}

fn globParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "pattern": { "type": "string", "minLength": 1, "maxLength": 1000, "description": "Glob pattern such as \"**/*.md\" or \"assets/*.png\". A pattern without \"/\" matches file names at any depth." },
            "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Directory to search, relative to the workspace. Defaults to the workspace root." }
        },
        "required": ["pattern"],
        "additionalProperties": false
    })
}

fn grepParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "pattern": { "type": "string", "minLength": 1, "maxLength": 1000, "description": "JavaScript regular expression to search for." },
            "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "File or directory to search, relative to the workspace. Defaults to the workspace root." },
            "include": { "type": "string", "minLength": 1, "maxLength": 1000, "description": "One glob filter for files to search, such as \"*.md\" or \"scripts/**/*.txt\"." },
            "ignoreCase": { "type": "boolean", "description": "Case-insensitive search. Defaults to false." }
        },
        "required": ["pattern"],
        "additionalProperties": false
    })
}

fn downloadImageParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "url": { "type": "string", "minLength": 1, "maxLength": 8192, "description": "Public HTTP(S) direct image URL." }
        },
        "required": ["url"],
        "additionalProperties": false
    })
}

impl BuiltinToolPlugin for WorkspacePlugin {
    fn id(&self) -> &'static str {
        "workspace"
    }

    fn displayName(&self) -> &'static str {
        "工作区文件"
    }

    fn description(&self) -> &'static str {
        "读取、列出和编辑当前工作区内的文件，下载远程图片到工作区。"
    }

    fn readme(&self) -> &'static str {
        workspaceReadme
    }

    fn prompt(&self) -> &'static str {
        workspacePrompt
    }

    fn configRules(&self) -> Vec<Value> {
        vec![json!({
            "type": "switch",
            "field": "readOnly",
            "title": "只读模式",
            "value": false,
            "info": "开启后只允许读取文件和列出目录。"
        })]
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        for key in merged.keys() {
            if key != "readOnly" {
                return Err("工作区文件配置包含未知字段".into());
            }
        }
        let readOnly = match merged.get("readOnly") {
            None => false,
            Some(Value::Bool(val)) => *val,
            Some(_) => return Err("readOnly 必须是布尔值".into()),
        };
        let mut out = Map::new();
        out.insert("readOnly".into(), Value::Bool(readOnly));
        Ok(out)
    }

    fn describeTools(&self, config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        let readOnly = config
            .get("readOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let note = if readOnly {
            " Read-only mode: this session cannot write, edit or download files."
        } else {
            ""
        };
        let withRoGuideline = |mut list: Vec<String>| {
            if readOnly {
                list.push(readOnlyGuideline.to_owned());
            }
            list
        };

        let mut tools = vec![makeSpec(
            "read",
            Some("read"),
            &format!(
                "Read a file in the current workspace (text with line pagination or supported raster image).{note}"
            ),
            readParameters(),
            withRoGuideline(vec![
                "Use read to examine files instead of cat or sed.".to_owned(),
            ]),
            None,
        )];

        if !readOnly {
            tools.push(makeSpec(
                "write",
                Some("write"),
                "Write UTF-8 text content to a file in the current workspace, creating parent directories as needed.",
                writeParameters(),
                vec!["Use write only for new files or complete rewrites.".to_owned()],
                None,
            ));
            tools.push(makeSpec(
                "edit",
                Some("edit"),
                "Edit a single file using exact text replacement. Every edits[].oldText must match a unique, non-overlapping region of the original file.",
                editParameters(),
                vec![
                    "Use edit for targeted changes. Batch changes to one file in a single call.".to_owned(),
                    "Each edits[].oldText must exactly and uniquely match the original file. Keep matches short and non-overlapping; merge nearby changes without including large unchanged regions.".to_owned(),
                ],
                None,
            ));
        }

        tools.push(makeSpec(
            "ls",
            Some("ls"),
            &format!("List directory contents in the current workspace.{note}"),
            lsParameters(),
            withRoGuideline(Vec::new()),
            None,
        ));
        tools.push(makeSpec(
            "glob",
            Some("按路径查找文件"),
            &format!(
                "Find files matching a glob pattern inside the current workspace, sorted by modification time.{note}"
            ),
            globParameters(),
            withRoGuideline(vec![
                "Use glob, not shell find or ls -R, to discover files by path pattern.".to_owned(),
            ]),
            Some("parallel"),
        ));
        tools.push(makeSpec(
            "grep",
            Some("搜索文件内容"),
            &format!(
                "Search text file contents in the current workspace by regular expression.{note}"
            ),
            grepParameters(),
            withRoGuideline(vec![
                "Use grep, not shell grep or rg, to search file contents; use read on a matched file when you need surrounding context.".to_owned(),
            ]),
            Some("parallel"),
        ));

        if !readOnly {
            tools.push(makeSpec(
                "downloadImage",
                Some("下载图片"),
                "Download a public HTTPS image into the current workspace and return its workspace-relative path and MIME type. Supports PNG, JPEG, WebP, GIF, AVIF and BMP up to 20 MB each; rejects images behind a login, SVG, or local and private-network addresses.",
                downloadImageParameters(),
                Vec::new(),
                Some("sequential"),
            ));
        }

        tools
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            if ctx.cancel.is_cancelled() {
                return Err(cancelledFailure());
            }
            if matches!(toolName, "write" | "edit" | "downloadImage")
                && ctx.config.get("readOnly").and_then(Value::as_bool) == Some(true)
            {
                return Err(forbidden("工作区已只读"));
            }
            let Some(access) = ctx.workspaceAccess else {
                return Err(forbidden("此对话未提供工作目录，无法使用文件或媒体操作"));
            };
            match toolName {
                "read" | "write" | "edit" | "ls" | "glob" | "grep" => {
                    let files = access.files.clone();
                    let policyFn = access.policy.clone();
                    let image = ImageOptions {
                        vision: access.vision,
                        ..Default::default()
                    };
                    let name = toolName.to_owned();
                    let params = Value::Object(args);
                    let runCancel = ctx.cancel.clone();
                    let outcome = tokio::task::spawn_blocking(move || {
                        let current = policyFn().map_err(|e| e.to_string())?;
                        if matches!(name.as_str(), "write" | "edit")
                            && current.mode != WorkspaceMode::ReadWrite
                        {
                            return Err("工作区已只读".to_owned());
                        }
                        files.execute(
                            &name,
                            &params,
                            &FilePolicy {
                                mode: current.mode,
                                protectedPaths: &current.protectedPaths,
                                openDocuments: &current.openDocuments,
                                builtinSkills: &current.builtinSkills,
                            },
                            &image,
                            &runCancel,
                        )
                    })
                    .await
                    .map_err(|_| super::hostFailure(500, "INTERNAL_ERROR", "文件任务中断"))?;
                    if ctx.cancel.is_cancelled() {
                        return Err(cancelledFailure());
                    }
                    match outcome {
                        Ok(value) => valueOutput(value),
                        Err(message) if message == "Operation aborted" => Err(cancelledFailure()),
                        Err(message) => toolErrorOutput(message),
                    }
                }
                "downloadImage" => {
                    let outcome = crate::plugins::executor::executeDownloadImage(
                        access,
                        &Value::Object(args),
                        &ctx.cancel,
                    )
                    .await;
                    if ctx.cancel.is_cancelled() {
                        return Err(cancelledFailure());
                    }
                    match outcome {
                        Ok(value) => valueOutput(value),
                        Err(message) if message == "Operation aborted" => Err(cancelledFailure()),
                        Err(message) => toolErrorOutput(message),
                    }
                }
                _ => Err(badRequest("未知的工作区工具")),
            }
        })
    }
}
