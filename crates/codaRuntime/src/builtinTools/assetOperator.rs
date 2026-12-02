//! 原生内置工具 `assetOperator`：直接复用 `plugins::services::assets::execute`（8 个动作）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, badRequest,
    cancelledFailure, forbidden, hostFailure, makeSpec, valueOutput,
};
use crate::plugins::services::assets;
use coda_contracts::HostFailure;
use coda_host::BoxFuture;
use serde_json::{Map, Value, json};

pub struct AssetOperatorPlugin;
pub(super) static assetOperatorPlugin: AssetOperatorPlugin = AssetOperatorPlugin;

const assetPrompt: &str = "\
Query and manage the global asset library with assetOperator; it is separate from the current workspace assets folder.
Query and read relevant assets before maintaining them as requested. Reuse authorization already given in this session; ask only when a delete or overwrite is outside it.
Use sourcePath to archive workspace results into the library. Before using a global asset in the workbench or as a generation reference, import it into the current workspace and use the returned real path.";

const assetReadme: &str = "\
# 全局资产管理（`assetOperator`）

## 功能职责

提供 `assetOperator` 工具统一查询、读取和维护全局素材库，支持将全局素材导入当前工作区副本，或将工作区内的生成结果归档入库（单文件上限 100 MB）。

## 接口与能力

- `list`：分页查询全局素材和文件夹（每页最多 50 项）。
- `read`：读取文本、支持的图片、CSV 与文档元信息并返回 SHA-256 `revision`。
- `create` / `update` / `mkdir` / `move` / `delete`：维护全局素材库（更新校验 `revision`）。
- `import`：将全局素材复制到当前工作区副本（不修改全局原件）。

## 配置规则

- `readOnly`（布尔值，默认 `false`）：开启后仅允许 `list`、`read`、`import`，拒绝任何修改全局素材库的操作。";

fn assetParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": { "type": "string", "enum": ["list", "read", "create", "update", "mkdir", "move", "delete", "import"] },
            "path": { "type": "string", "maxLength": 4096, "description": "Path relative to the global asset library. Optional or empty for list (library root); required for other actions." },
            "query": { "type": "string", "maxLength": 500, "description": "list only: recursively filter files under path by name or path; omit to list only the current directory." },
            "cursor": { "type": "string", "maxLength": 1024, "description": "list only: the nextCursor from the previous response; never construct it." },
            "offset": { "type": "integer", "minimum": 1, "description": "read only: 1-based start line." },
            "limit": { "type": "integer", "minimum": 1, "maximum": 2000, "description": "Page size: max 50 items for list, max 2000 lines for read." },
            "content": { "type": "string", "maxLength": 200000, "description": "Full text content for create/update; exclusive with sourcePath. Not for fabricated Base64 media." },
            "sourcePath": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Source file for create/update: an existing path relative to the current workspace, max 100 MB; exclusive with content." },
            "revision": { "type": "string", "pattern": "^[a-f\\d]{64}$", "description": "Required for update: the SHA-256 revision from the latest read, to avoid overwriting changed assets." },
            "target": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "move (required): destination path in the global library. import (optional): destination path in the current workspace; omit to create a unique new file." }
        },
        "required": ["action"],
        "additionalProperties": false
    })
}

impl BuiltinToolPlugin for AssetOperatorPlugin {
    fn id(&self) -> &'static str {
        "assetOperator"
    }

    fn displayName(&self) -> &'static str {
        "全局资产管理"
    }

    fn description(&self) -> &'static str {
        "查询、读取和维护全局素材库，将素材导入工作区或将生成结果归档入库。"
    }

    fn readme(&self) -> &'static str {
        assetReadme
    }

    fn prompt(&self) -> &'static str {
        assetPrompt
    }

    fn configRules(&self) -> Vec<Value> {
        vec![json!({
            "type": "switch",
            "field": "readOnly",
            "title": "只读模式",
            "value": false,
            "info": "开启后禁止修改全局素材库；仍可查询、读取，以及复制素材到当前工作区。"
        })]
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        for key in merged.keys() {
            if key != "readOnly" {
                return Err("全局资产管理配置包含未知字段".into());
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
        let tail = if readOnly {
            "Read-only mode: only list, read and import are allowed; import writes only a workspace copy."
        } else {
            "Before modifying a file, read it and pass its revision."
        };
        vec![makeSpec(
            "assetOperator",
            Some("全局资产管理"),
            &format!(
                "Manage the global asset library. list: paginated listing. read: text, supported images and documents (Office, OpenDocument, RTF, EPUB, CSV, PDF converted to Markdown; offset/limit count parsed lines; scanned PDFs need OCR first); other formats return file info; all reads return a revision. create: new file, never overwrites. update: replace an asset with full text or a workspace file. mkdir: create a folder. move: move or rename, never overwrites. delete: delete a file or empty folder. import: copy an asset into the current workspace, never overwrites. path is always relative to the global library; sourcePath is relative to the current workspace; files up to 100 MB. {tail}"
            ),
            assetParameters(),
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
            if toolName != "assetOperator" {
                return Err(badRequest("未知的全局资产工具"));
            }
            if ctx.cancel.is_cancelled() {
                return Err(cancelledFailure());
            }
            if ctx.trusted.restricted {
                return Err(forbidden("受限回合未开放全局资产服务"));
            }
            let Some(workspace) = ctx.workspaceAccess.cloned() else {
                return Err(forbidden("当前宿主回合未开放全局资产服务"));
            };
            let Some(action) = args
                .get("action")
                .and_then(Value::as_str)
                .filter(|a| {
                    matches!(
                        *a,
                        "list" | "read" | "create" | "update" | "mkdir" | "move" | "delete" | "import"
                    )
                })
                .map(str::to_owned)
            else {
                return Err(badRequest("无效的资产操作 action"));
            };
            let readOnly = ctx
                .config
                .get("readOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if readOnly && !matches!(action.as_str(), "list" | "read" | "import") {
                return Err(forbidden(
                    "全局资产管理处于只读模式，仅允许查询、读取或导入工作区副本",
                ));
            }
            let mut payload = Map::new();
            for (key, value) in args {
                if key != "action" && !value.is_null() {
                    payload.insert(key, value);
                }
            }
            let dataRoot = ctx.dataRoot.to_path_buf();
            let cancel = ctx.cancel.clone();
            let result = tokio::task::spawn_blocking(move || {
                assets::execute(&dataRoot, &workspace, &action, payload, &cancel)
            })
            .await
            .map_err(|_| hostFailure(500, "UPSTREAM_ERROR", "全局资产服务被中断"))??;
            if ctx.cancel.is_cancelled() {
                return Err(cancelledFailure());
            }
            valueOutput(result)
        })
    }
}
