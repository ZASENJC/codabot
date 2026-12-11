//! 本机 Codex 模型桥宿主接口：供 `crates/codaHarness/src/codex/` 向 `coda-runtime` 登记本机模型桥、
//! 吊销令牌并查询实时 Coda 模型目录（账号模型与自定义供应商模型）；`coda-harness` 不反向依赖 `coda-runtime`，
//! 也不接触任何上游模型凭据。

use std::future::Future;
use std::pin::Pin;
use zeroize::Zeroizing;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 单条可经 Coda 模型桥供 Codex 调用的模型摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexCodaModel {
    /// `"coda"`（Coda 账号模型）或 `"coda-custom"`（Coda 自定义供应商模型）。
    pub route: String,
    /// Coda 模型标识：账号模型为裸模型 ID，自定义模型为 `custom:<providerId>:<modelId>`。
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub vision: bool,
    pub contextWindow: u64,
    pub maxTokens: u64,
    /// `(档位 ID, 中文显示名)`，空表示该模型不可调节思考强度。
    pub reasoningLevels: Vec<(String, String)>,
    pub defaultReasoning: Option<String>,
}

/// 某工程目录下 Coda 可提供给 Codex 的模型目录与路由可用性摘要。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodexCodaCatalog {
    pub models: Vec<CodexCodaModel>,
    /// `(路由 ID, 可用模型数, 不可用原因: notLoggedIn | noProviders | unavailable)`。
    pub routes: Vec<(String, usize, Option<String>)>,
}

/// 为单个 `coda` 通道的 `codex app-server` 进程签发的模型桥凭据。
#[derive(Clone, Debug)]
pub struct CodexBridgeTicket {
    pub id: String,
    /// 如 `http://127.0.0.1:<port>/codex/v1`（供 Codex 拼 `/responses`）。
    pub baseUrl: String,
    /// 256 位随机运行令牌：只经进程环境变量传入，并用 `shell_environment_policy.exclude` 禁止子 shell 继承。
    pub token: Zeroizing<String>,
    pub catalog: CodexCodaCatalog,
}

/// 由 `crates/codaRuntime/src/modelBridge` 实现的宿主接口。
pub trait CodexModelHost: Send + Sync {
    /// 为指定工程目录的 `coda` 通道 Codex 子进程登记模型桥并签发运行令牌。
    fn register(&self, directory: String) -> BoxFuture<'_, Result<CodexBridgeTicket, String>>;

    /// 进程退出或停服时吊销登记号与令牌，并取消在途生成。
    fn revoke(&self, ticketId: &str);

    /// 计算指定工程目录当前的 Coda 账号模型与自定义模型目录（供模型选择器与目录刷新使用）。
    fn catalog(&self, directory: String) -> BoxFuture<'_, CodexCodaCatalog>;
}
