//! 工具包注入（设计 harnessRemoteToolkitDesign §6、workWorkspaceToolkitDesign §6、harnessAcpDesign `A-D11`）：`AcpHub` 在
//! `session/new` / `session/load` / `session/resume` 的 `mcpServers` 里注入 stdio MCP 条目（Coda 自身可执行文件的 stdio 桥，
//! 凭本会话授权令牌连回本机 `/mcp`）：远程工具包 `coda-remote`、协作空间工具包 `coda-workspace` 与受控浏览器工具包
//! `coda-browser` 各一条，按各自开关签发。
//! 实现由 `crates/codaRuntime` 提供，本 crate 不反向依赖它。
//! `mcpServers` 是 ACP v1 公开字段：不改 `agy` 启动参数、不读其凭据，`C-1`～`C-6` 不受影响。

use serde_json::Value;
use std::sync::Arc;

/// 浏览器工具包会话活动通知：`grantId`（对应会话的 `toolkitGrant`）+ 当前活跃的受控浏览器会话 ID（关闭时为 `None`）。
/// 即便 `agy` 把 `coda-browser` 委派给 Flash 子代理执行，父 ACP 会话也能借此立即联动内嵌画面与右侧边栏浏览器标签页。
pub type BrowserActivitySink = Arc<dyn Fn(&str, Option<String>) + Send + Sync>;

/// 一次已签发的注入：`grantId` 用于之后吊销与查询污点（一个会话一个），`entries` 原样放进 `mcpServers`
/// （含令牌，只经 agy 子进程环境变量传递，不落盘、不广播）。
pub struct InjectedServer {
    pub grantId: String,
    pub entries: Vec<Value>,
}

/// 本次注入哪些工具包（ACP 设置里的开关）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InjectOptions {
    pub remoteToolkit: bool,
    pub workspaceToolkit: bool,
    pub browserToolkit: bool,
}

pub trait McpInjector: Send + Sync {
    /// 建会话或载入会话前为该会话签发授权；远程功能不可用时返回 `None`（照常传空 `mcpServers`）。
    /// `cwd` 是会话目录，也是该授权的本机路径范围。
    fn issue(&self, cwd: &str, options: InjectOptions) -> Option<InjectedServer>;
    /// 会话关闭、建会话失败、重新载入或 agy 断开时吊销：取消在途调用、撤下待批卡片、交还接管。
    fn revoke(&self, grantId: &str);
    /// 该授权下是否调用过读取远端不可信内容的工具（之后该会话的 agy 授权卡标出提示并去掉「总是允许」）。
    fn tainted(&self, grantId: &str) -> bool;
    /// 只有实际签发本轮 Bot 工具的宿主可以确认这一身份。Harness 及用户同名服务保持独立。
    fn hasBotGrant(&self, _grantId: &str) -> bool { false }
    /// 注册受控浏览器会话活动回调（由 `AcpHub::setMcpInjector` 调用），缺省忽略。
    fn setBrowserSink(&self, _sink: BrowserActivitySink) {}
}
