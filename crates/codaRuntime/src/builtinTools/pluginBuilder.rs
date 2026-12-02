//! 原生内置工具 `pluginBuilder`：按 Coda 插件规范构建、干跑核验、打包并可选安装自定义 v2 `.tool.js` 插件或技能包。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, badRequest,
    cancelledFailure, forbidden, makeSpec, valueOutput,
};
use crate::plugins::services::builder::{BuilderContext, executeNative};
use coda_contracts::HostFailure;
use coda_host::BoxFuture;
use serde_json::{Map, Value, json};

pub struct PluginBuilderPlugin;
pub(super) static pluginBuilderPlugin: PluginBuilderPlugin = PluginBuilderPlugin;

const builderPrompt: &str = "\
When the user wants to create a plugin or workflow (\"make a plugin\", \"wrap this as a tool\", \"save this process for reuse\", \"always handle this kind of task with this standard process\"), use pluginBuilder to build a dedicated plugin per the Coda plugin spec. If the user only wants something run on a schedule with no new plugin, use routine; if they want both a new capability/workflow and a schedule, build and install with pluginBuilder first, then set up routine.
1. Pick the plugin form by responsibility (keep capability and workflow strictly apart):
   - Tool plugin (kind=\"tool\", output .tool.js): for new executable capability, e.g. calling external HTTP/APIs, parsing, computing or converting data, batch-processing workspace files by rule, calling context.ffmpeg / context.asr / context.media, or persistent config items (configRules such as API Key, service URL, default parameters).
   - Skill package (kind=\"skill\", output SKILL.md + .skill.zip): for turning multi-step order, orchestration of existing tools, checklists, or writing/review/production standards into an SOP. Skills only describe orchestration and domain rules; they contain no executable code and never replace tools.
   - Combined delivery: if the intent lacks a dedicated low-level capability and also includes a multi-step process, build the tool plugin for the atomic capability first, then a skill package to orchestrate it.
2. Clarify and check names:
   - For key gaps that affect core behavior and cannot be determined from the conversation (external endpoint, auth method, input/output contract), confirm briefly or ask with askUser; do not repeatedly ask about details you can determine.
   - Before building or upgrading, you may call pluginBuilder(action=\"inspect\") to see existing workspace plugins, installed names and versions, and reservedToolNames, to avoid clashing with built-in, reserved or existing tool names. When upgrading, bump strict SemVer (e.g. 0.1.0 -> 0.1.1). Never modify, overwrite or uninstall any built-in system plugin; to customize one, build an independent plugin or skill with a new camelCase name.
3. Tool plugin source rules (code for kind=\"tool\", Coda v2 QuickJS ESM format):
   - All identifiers, the plugin name, exported tool names, configRules[].field and file names under src/ must be camelCase.
   - src/index.ts default-exports a ToolPluginV2 ({ validateConfig(config), createTools({ config }) }). Do NOT import zod, node:*, bun:*, or call global fetch/eval/Function/process/require. For host capabilities, use import { call } from \"@coda/host\" and declare matching capabilities (e.g. { fs: [{ root: \"workspace\", access: [\"read\"] }] }, { network: { origins: [\"https://api.example.com\"] } }, { kv: true }); for pure computation tools, omit imports and leave capabilities empty {}.
   - validateConfig(config) validates and returns a plain JSON object with safe defaults matching configRules (so the plugin installs and loads without secrets; check required credentials inside execute and remind the user to fill them in 「设置 → 插件 → 工具」). Sensitive config fields (apiKey, token, secret, password, cookie) must set sensitive: true and props: { type: \"password\", showPassword: true } in configRules.
   - Each tool returned by createTools({ config }) has { name, description, parameters, execute(args, signal) } where parameters is a plain Draft-07 JSON Schema object ({ type: \"object\", properties: { ... }, required: [...], additionalProperties: false }), and execute(args, signal) starts with signal.throwIfAborted() and returns { content: [{ type: \"text\", text }], details }.
4. Delivery and activation:
   - If the user wants to use it in Coda right away, pass install: true to build (after authorization it dry-runs, installs, enables and binds the plugin, and keeps the full source and package in the workspace plugins/<name>/). Pass install: false when only the package file is needed.
   - After building, give links to the workspace artifacts and state accurately: an installed skill takes effect in the current session immediately; a newly installed .tool.js plugin is callable from the next message (if it has required config items, remind the user to fill them in 「设置 → 插件 → 工具」).";

const builderReadme: &str = "\
# 插件构建器（`pluginBuilder`）

## 功能职责

按 Coda 插件规范构建、静态与干跑核验、打包并可选安装自定义工具插件（`.tool.js`）或流程化技能包（`SKILL.md` + `.skill.zip`），同时在工作区 `plugins/<name>/` 保留完整源码与安装包。

## 接口与能力

- `inspect`：只读查看当前工作区 `plugins/` 源码、本地已安装工具/技能及系统保留名称。
- `build`：校验小驼峰命名、SemVer、7 章节 readme 与敏感字段，编译打包为 v2 `.tool.js` 或 `.skill.zip`；传入 `install: true` 时执行能力授权与安装。
- `install`：安装工作区 `plugins/<name>/` 已构建的 `.tool.js` 或 `.skill.zip`（非空宿主能力须经主人授权卡确认）。

## 配置规则

- `allowInstall`（布尔值，默认 `true`）：开启后允许 `install: true` 或 `action=\"install\"`；关闭后仅在工作区输出源码与安装包。";

const allowedArgs: &[&str] = &[
    "action", "kind", "name", "displayName", "description", "version", "author",
    "repository", "license", "code", "files", "prompt", "configRules", "capabilities",
    "readme", "instructions", "references", "install", "skillScope", "force", "config",
];

fn builderParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["inspect", "build", "install"],
                "description": "inspect: list plugins in the current workspace and tools/skills installed locally. build: generate the source directory per the Coda plugin spec, strictly validate the manifest and 7-chapter readme, and package the artifact (optionally install). install: install and enable a built workspace artifact in local Coda."
            },
            "kind": {
                "type": "string",
                "enum": ["tool", "skill"],
                "description": "Plugin type: tool = executable capability (.tool.js); skill = multi-step workflow and domain rules (SKILL.md + .skill.zip). Required for build and install."
            },
            "name": {
                "type": "string",
                "minLength": 1,
                "maxLength": 96,
                "pattern": "^[a-z][a-zA-Z0-9]*$",
                "description": "camelCase plugin id. Required for build and install; optional for inspect to read an existing workspace plugin's source. Max 96 chars for tool, 64 for skill."
            },
            "displayName": {
                "type": "string",
                "minLength": 1,
                "maxLength": 100,
                "description": "Display name, 1–100 chars, e.g. '汇率换算', '周报整理工作流'. Required for build."
            },
            "description": {
                "type": "string",
                "minLength": 1,
                "maxLength": 4000,
                "description": "Description. Required for build; max 4000 chars for tool, 1024 for skill (must state when to trigger and when not to)."
            },
            "version": {
                "type": "string",
                "minLength": 1,
                "maxLength": 64,
                "description": "Strict SemVer 2.0.0 version (default 0.1.0); must exceed the installed version when updating, e.g. 0.1.1."
            },
            "author": { "type": "string", "maxLength": 100, "description": "Author name, optional, max 100 chars." },
            "repository": { "type": "string", "maxLength": 2048, "description": "Repository URL, optional; https:// without credentials." },
            "license": { "type": "string", "minLength": 1, "maxLength": 64, "description": "License identifier. Default MIT." },
            "code": {
                "type": "string",
                "minLength": 1,
                "maxLength": 200000,
                "description": "Required for kind=tool with action=build: full TypeScript source of src/index.ts, default-exporting a v2 ToolPluginV2 ({ validateConfig(config), createTools({ config }) }), using optional `import { call } from \"@coda/host\"` for host capabilities and plain Draft-07 JSON Schema parameters. execute(args, signal) returns { content: [{ type: \"text\", text }], details }."
            },
            "files": {
                "type": "object",
                "additionalProperties": { "type": "string", "maxLength": 200000 },
                "description": "kind=tool only: extra module files under src/ (keys like src/parser.ts; path segments and file names must be camelCase, extensions .ts/.js/.json)."
            },
            "prompt": { "type": "string", "maxLength": 20000, "description": "kind=tool only: static usage-rule prompt embedded in the tool manifest." },
            "configRules": {
                "type": "array",
                "maxItems": 100,
                "items": { "type": "object" },
                "description": "kind=tool only: form-create config rules as plain JSON. Sensitive fields (apiKey/token/secret/password/cookie) must set sensitive: true or props.type = 'password'."
            },
            "capabilities": {
                "type": "object",
                "description": "kind=tool only: optional v2 HostCapabilities declared by the plugin (e.g. { fs, network, kv, services, browser, ffmpeg, asr }); defaults to {} for pure computation tools."
            },
            "readme": {
                "type": "string",
                "maxLength": 100000,
                "description": "kind=tool only: full readme.md with the 7 chapters 清单与标识, 功能职责, 接口与能力, 配置规则, 运行环境与边界, 构建与开发, 仓库与许可 (headings verbatim). Omit to auto-generate a compliant readme."
            },
            "instructions": {
                "type": "string",
                "minLength": 1,
                "maxLength": 100000,
                "description": "Required for kind=skill with action=build: SKILL.md body with the workflow and domain rules, as Markdown; YAML frontmatter is generated automatically."
            },
            "references": {
                "type": "object",
                "additionalProperties": { "type": "string", "maxLength": 200000 },
                "description": "kind=skill only: extra reference files under references/ (keys like references/checklist.md; path segments and file names must be camelCase)."
            },
            "install": {
                "type": "boolean",
                "description": "For action=build: also install and enable in local Coda. Default false; set true when the owner wants it ready to use."
            },
            "skillScope": {
                "type": "string",
                "enum": ["global", "workspace"],
                "description": "Install scope for kind=skill: global (default; local global skills shared by Coda, Work and MCP) or workspace (current workspace skill/ only)."
            },
            "force": {
                "type": "boolean",
                "description": "Force-overwrite a same-name plugin with the same or higher version or local edits. Default false; true only when the owner explicitly asks to overwrite."
            },
            "config": {
                "type": "object",
                "description": "kind=tool install only: initial tool config to validate and save. Never pass [REDACTED] placeholders."
            }
        },
        "required": ["action"],
        "additionalProperties": false
    })
}

impl BuiltinToolPlugin for PluginBuilderPlugin {
    fn id(&self) -> &'static str {
        "pluginBuilder"
    }

    fn displayName(&self) -> &'static str {
        "插件构建器"
    }

    fn description(&self) -> &'static str {
        "在对话中按 Coda 插件规范构建、校验、打包并安装专属工具插件（.tool.js）或流程化技能包（SKILL.md / .skill.zip）。"
    }

    fn readme(&self) -> &'static str {
        builderReadme
    }

    fn prompt(&self) -> &'static str {
        builderPrompt
    }

    fn configRules(&self) -> Vec<Value> {
        vec![json!({
            "type": "switch",
            "field": "allowInstall",
            "title": "允许直接安装构建产物",
            "value": true,
            "info": "开启后可在构建通过且经主人授权后直接安装启用到本机 Coda；关闭后仅在工作区 plugins/ 目录输出源码与安装包文件。"
        })]
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        for key in merged.keys() {
            if key != "allowInstall" {
                return Err("插件构建器配置包含未知字段".into());
            }
        }
        let allowInstall = match merged.get("allowInstall") {
            None => true,
            Some(Value::Bool(val)) => *val,
            Some(_) => return Err("allowInstall 必须是布尔值".into()),
        };
        let mut out = Map::new();
        out.insert("allowInstall".into(), Value::Bool(allowInstall));
        Ok(out)
    }

    fn describeTools(&self, config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        let allowInstall = config
            .get("allowInstall")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let installSuffix = if allowInstall {
            " (install=true also installs and enables it in local Coda)"
        } else {
            " (direct install is disabled by config; only workspace source and package are produced)"
        };
        vec![makeSpec(
            "pluginBuilder",
            Some("插件构建器"),
            &format!(
                "Build and deliver Coda plugins: tool plugins (kind=\"tool\", single-file .tool.js) or workflow skill packages (kind=\"skill\", compliant SKILL.md and .skill.zip). inspect lists workspace plugins and locally installed tools/skills. build writes the full source to plugins/<name>/ in the workspace, strictly validates manifest, 7-chapter readme and config redaction, and packages the artifact{installSuffix}. install installs a built workspace artifact."
            ),
            builderParameters(),
            Vec::new(),
            Some("sequential"),
        )]
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            if toolName != "pluginBuilder" {
                return Err(badRequest("未知的插件构建器工具"));
            }
            if ctx.cancel.is_cancelled() {
                return Err(cancelledFailure());
            }
            if ctx.trusted.restricted {
                return Err(forbidden("受限回合未开放插件构建器服务"));
            }
            for key in args.keys() {
                if !allowedArgs.contains(&key.as_str()) {
                    return Err(badRequest(format!("pluginBuilder 不接受字段 {key}")));
                }
            }
            let Some(action) = args
                .get("action")
                .and_then(Value::as_str)
                .filter(|a| matches!(*a, "inspect" | "build" | "install"))
                .map(str::to_owned)
            else {
                return Err(badRequest("无效的插件构建器操作 action"));
            };
            let allowInstall = ctx
                .config
                .get("allowInstall")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !allowInstall
                && (action == "install" || args.get("install") == Some(&Value::Bool(true)))
            {
                return Err(forbidden(
                    "插件构建器当前已关闭直接安装权限，请将 install 设为 false，仅在工作区输出源码与安装包",
                ));
            }
            let mut payload = Map::new();
            for (key, value) in args {
                if key != "action" && !value.is_null() {
                    payload.insert(key, value);
                }
            }
            let scope = BuilderContext {
                workspaceAccess: ctx.workspaceAccess,
                runtime: ctx.runtime,
                isOwner: ctx.trusted.isOwner,
                restricted: ctx.trusted.restricted,
                capabilityConfirmer: ctx.capabilityConfirmer,
                cancel: &ctx.cancel,
            };
            let result = executeNative(&scope, &action, payload).await?;
            if ctx.cancel.is_cancelled() {
                return Err(cancelledFailure());
            }
            valueOutput(result)
        })
    }
}
