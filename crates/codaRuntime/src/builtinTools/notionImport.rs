//! Coda for Work 协作空间「Notion 导入」原生内置插件（`id = "notionImport"`，受 `#[cfg(feature = "work")]` 门控）：
//! - 在「设置 → 插件与 MCP → 插件市场」及「Coda for Work 设置」中提供独立启停开关（状态落盘于 `<data>/tools/notionImport.disabled`）；
//! - 停用时立即清空内存中全部 Notion 导入会话与令牌，后端硬拦截 `/api/workspace/notion/*`（除 `abort` 清理外），前端同步隐藏协作空间导入入口；
//! - 本插件不向大模型或 MCP 暴露任何工具（`describeTools` 为空），确保 Notion Integration Token 与批量写入严格仅限本机桌面真人操作。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, hostFailure};
use coda_contracts::HostFailure;
use coda_host::BoxFuture;
use serde_json::{Map, Value};

pub struct NotionImportPlugin;

const notionImportReadme: &str = "\
# Notion 导入（Coda for Work）\n\n\
为 Coda for Work 协作空间提供双轨一键导入能力，支持离线本地空间与在线自定义 Cloudflare Worker（D1 + 可选 R2）。\n\n\
## 支持的导入方式\n\n\
- **Notion API 直连（`Notion-Version: 2025-09-03`）**：输入 Internal Integration Token，自动扫描已授权页面与数据库（含多数据源 `data_source`），转存图片与附件并写入协作空间。令牌仅驻留本机 Rust 内存，不落盘、不进入 AI 对话，导入完成、关闭向导或停用插件时立即擦除。\n\
- **Notion 导出 ZIP（`Markdown & CSV`）**：支持自动解包外层嵌套 `Export-*.zip`、ZIP64、剥离 32 位 Notion ID、优先读取 `_all.csv`、配对数据库行页面、提取本地图片附件并重写相对内链。\n\n\
## 入口与启停\n\n\
- 启用后，在协作空间左侧导航栏底部及「空间设置 → 归档与离线」展示「从 Notion 导入」入口。\n\
- 停用后，立即隐藏界面入口、清空进行中的临时会话并拒绝导入接口调用；已导入到协作空间的文档、知识库、TODO 与附件不受影响。\n";

impl BuiltinToolPlugin for NotionImportPlugin {
    fn id(&self) -> &'static str {
        "notionImport"
    }

    fn displayName(&self) -> &'static str {
        "Notion 导入（Coda for Work）"
    }

    fn description(&self) -> &'static str {
        "为 Coda for Work 协作空间提供从 Notion 导入功能（API 直连与 Markdown & CSV ZIP 双轨），支持页面树、运维知识库、TODO 便签与附件转存。"
    }

    fn readme(&self) -> &'static str {
        notionImportReadme
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        if merged.is_empty() {
            Ok(merged)
        } else {
            Err("Notion 导入插件不需要额外配置项，请在协作空间内打开导入向导使用".into())
        }
    }

    fn describeTools(&self, _config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        // 凭据与批量导入仅限本机桌面真人界面，不向 LLM / MCP 暴露工具。
        Vec::new()
    }

    fn execute<'a>(
        &'a self,
        _ctx: BuiltinCallContext<'a>,
        _toolName: &'a str,
        _args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async {
            Err(hostFailure(
                403,
                "FORBIDDEN",
                "Notion 导入插件仅支持在 Coda for Work 协作空间界面由本机真人操作",
            ))
        })
    }
}
