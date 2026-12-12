#![allow(non_snake_case, non_upper_case_globals)]

use super::{BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, hostFailure};
use crate::{
    driver::toolResult,
    interactions::{PageFailure, pageCallTimeout},
    plugins::services::canvas,
};
use coda_contracts::{HostFailure, ToolDescriptor};
use coda_host::BoxFuture;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

#[derive(Clone, Deserialize)]
pub(crate) struct CanvasOperationSpec {
    pub name: String,
    pub label: String,
    pub description: String,
    pub parameters: Value,
}

pub(crate) fn canvasOperations() -> &'static [CanvasOperationSpec] {
    static ops: LazyLock<Vec<CanvasOperationSpec>> = LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/canvasOperations.json")))
            .expect("内置工作台操作声明无效")
    });
    &ops
}

const canvasPrompt: &str = "getCanvas 默认只读工作台概览，按需用 include 查询工作台列表或可用节点类型。findCanvasNodes 按名称、ID、类型或选择状态定位节点；已知 ID 时直接用 getCanvasNodes 读取必要字段，用 getCanvasEdges 查询局部连线，用 getNodeTools 查询目标节点函数。用户可能同时编辑工作台，状态变化后重新查询，不把旧快照当作当前状态。
所有读取都有条数和体积上限，检查 hasMore/nextCursor 与截断信息；空列表但 hasMore 为 true 仍需继续扫描。继续分页时保留原查询参数，只替换 cursor，游标失效时重新查询。全图任务逐批完成，只保留进度摘要和游标，不将全部节点详情累积到上下文。
使用实际提供的工作台操作工具修改工作台，不直接写入工作台 JSON 代替界面操作。新建或切换工作台后，后续操作针对返回的新工作台。
节点业务参数和执行行为通过已注册的 nodeTools 操作；nodeId、node:functionName 和参数结构以 getNodeTools 返回值为准，args 根据用户任务填写，不能猜测未注册的函数或字段。
连线前核对输出端口、输入端口及类型兼容性；节点位置使用工作台坐标，合理留出内容和连线空间。已有节点能够复用时不要重复创建。
deleteNodes、moveNodes、renameNodes、connectNodes、deleteEdges 均一次接受多个目标，涉及多个节点或连线时合并为一次调用，不要逐个单独调用；任一目标校验失败则整体不生效，需按返回的错误修正后重新提交整批。
每次操作等待返回结果，用 getCanvasNodes/getCanvasEdges 只核对受影响节点、连接和业务输出；节点函数不存在或工作台离线时说明具体问题。";

const canvasReadme: &str = r#"# 工作台操作（`canvas`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"canvas"` |
| `displayName` | `"工作台操作"` |
| `version` | `"0.0.1"` |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]` |
| `components` | `addNode`、`moveNodes`、`renameNodes`、`nodeTools`、`connectNodes`、`deleteEdges`、`selectNodes`、`arrangeCanvas`、`fitCanvas` 均映射至 `nodeFocusCard.vue`（`configComponent: false`） |

## 功能职责

通过宿主画布交互通道操作当前对话绑定的激活工作台，提供工作台分页读取、新增/切换/重命名工作台、批量增删改节点与连线、自动排列布局、视口定位，以及调用节点注册的 `node:<functionName>` 业务函数。

## 接口与能力

在存在画布通道时注册 18 个顺序执行工具（5 个分页读取工具 + 13 个变更与执行工具）：

- **五个分页读取工具（单次响应上限 `64 KiB`，支持 `hasMore` / `nextCursor`）**：
  - `getCanvas`：读取激活工作台概览，可选 `include: ["canvases", "nodeTypes"]`。
  - `findCanvasNodes`：按 `query`、`types`、`selectedOnly` 筛选节点（每页默认 `30`、最多 `100`，每次最多扫描 `2000` 个节点）。
  - `getCanvasNodes`：按最多 `20` 个去重 `nodeIds` 读取投影字段（`label`、`type`、`position`、`ports`、`data`、`outputs`），支持 `dataKeys` 及沿 `path` 以 `textOffset`/`textLimit` 或 `valueOffset`/`valueLimit` 分段读取大值。
  - `getCanvasEdges`：分页读取 `nodeIds` 关联或全图的连线（`direction: "incoming" | "outgoing" | "both"`）。
  - `getNodeTools`：按最多 `20` 个去重 `nodeIds` 查询节点实际注册的函数完整 JSON Schema。
- **十三个工作台变更与执行工具**：
  - 工作台管理：`addCanvas`、`switchCanvas`、`renameCanvas`。
  - 节点与连线批量操作：`addNode`、`deleteNodes`（最多 64 个）、`moveNodes`（最多 64 个）、`renameNodes`（最多 64 个）、`connectNodes`（最多 64 条）、`deleteEdges`（最多 64 条）、`selectNodes`。
  - 布局与视口：`arrangeCanvas`（按尺寸与连线自动排列顶层节点）、`fitCanvas`。
  - 节点函数执行：`nodeTools`（传入 `{ nodeId, name: "node:...", args }`，不受 64 KiB 读取限制）。

## 配置规则

- 本工具无配置项，`validateConfig` 校验配置对象必须为空对象 `{}`。

## 运行环境与边界

- 仅在桌面后端运行；当前轮次没有激活工作台上下文时由工具目录自动隐藏或拒绝调用。
- 所有工作台修改均通过前端活动 Vue Flow 实例执行并等待工作台保存完成，禁止直接读写工作台 JSON 文件绕过校验。
"#;

const canvasComponents: &[&str] = &[
    "addNode",
    "moveNodes",
    "renameNodes",
    "nodeTools",
    "connectNodes",
    "deleteEdges",
    "selectNodes",
    "arrangeCanvas",
    "fitCanvas",
];

fn badRequest(message: impl Into<String>) -> HostFailure {
    hostFailure(400, "INVALID_INPUT", message.into().as_str())
}

pub(crate) struct CanvasPlugin;

pub(crate) static plugin: CanvasPlugin = CanvasPlugin;

impl BuiltinToolPlugin for CanvasPlugin {
    fn id(&self) -> &'static str {
        "canvas"
    }

    fn displayName(&self) -> &'static str {
        "工作台操作"
    }

    fn description(&self) -> &'static str {
        "新增、切换、重命名和自动整理工作台，操作节点、连线和视口，并调用节点注册的函数。"
    }

    fn readme(&self) -> &'static str {
        canvasReadme
    }

    fn prompt(&self) -> &'static str {
        canvasPrompt
    }

    fn components(&self) -> &'static [&'static str] {
        canvasComponents
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        if !merged.is_empty() {
            return Err("工作台操作工具没有配置项".into());
        }
        Ok(Map::new())
    }

    fn describeTools(&self, _config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        canvasOperations()
            .iter()
            .map(|op| {
                let descriptor: ToolDescriptor = serde_json::from_value(json!({
                    "name": op.name,
                    "description": op.description,
                    "parameters": op.parameters
                }))
                .expect("static canvas descriptor");
                BuiltinToolSpec {
                    descriptor,
                    guidelines: Vec::new(),
                    label: Some(op.label.clone()),
                    executionMode: Some("sequential".into()),
                }
            })
            .collect()
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            if ctx.cancel.is_cancelled() {
                return Err(hostFailure(499, "CANCELLED", "工作台调用已取消"));
            }
            let Some(pages) = ctx.pages else {
                return Err(hostFailure(403, "FORBIDDEN", "当前宿主回合未开放工作台服务"));
            };
            if !pages.hasCanvas() {
                return Err(hostFailure(403, "FORBIDDEN", "当前宿主回合未开放工作台服务"));
            }

            let parsed = match canvas::arguments(toolName, args) {
                Some(Ok(v)) => v,
                Some(Err(msg)) => return Err(badRequest(msg)),
                None => return Err(badRequest(format!("未知的工作台操作：{toolName}"))),
            };

            let raw = if let Some(channel) = &pages.canvas {
                let fields = Map::from_iter([
                    ("name".to_owned(), json!(toolName)),
                    ("args".to_owned(), parsed),
                ]);
                channel
                    .call(fields, Some(pageCallTimeout), &ctx.cancel)
                    .await
            } else if let Some(caller) = &pages.canvasCaller {
                caller
                    .call(toolName, parsed, Some(pageCallTimeout), &ctx.cancel)
                    .await
            } else {
                return Err(hostFailure(403, "FORBIDDEN", "当前宿主回合未开放工作台服务"));
            }
            .map_err(|failure| {
                if ctx.cancel.is_cancelled() {
                    hostFailure(499, "CANCELLED", "工作台调用已取消")
                } else {
                    match failure {
                        PageFailure::Rejected(msg) => hostFailure(500, "UPSTREAM_ERROR", msg),
                        PageFailure::Interrupted(msg) => {
                            hostFailure(500, "PAGE_RESULT_UNKNOWN", msg)
                        }
                    }
                }
            })?;

            let text = serde_json::to_string(&raw).map_err(|e| {
                hostFailure(500, "UPSTREAM_ERROR", format!("序列化工作台结果失败：{e}"))
            })?;
            let result = toolResult(json!({
                "content": [{ "type": "text", "text": text }],
                "details": raw
            }))
            .map_err(|e| {
                hostFailure(500, "UPSTREAM_ERROR", format!("构造工作台结果失败：{e}"))
            })?;
            Ok(BuiltinToolOutput::from(result))
        })
    }
}
