//! 联调需要宿主（`crates/codaRuntime`）提供的能力：`coda-harness` 不反向依赖 `coda-runtime`，经此接口注入。

use crate::remote::linkApi::LinkCommandMode;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

/// 宿主异步能力的返回类型。
pub type LinkFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 在本机执行一条远端触发的命令（设计 §7.2）。
pub struct LinkRunRequest {
    pub command: String,
    /// 映射后的本机执行目录（已核对在工作区内）。
    pub cwd: PathBuf,
    /// 整条命令的时限（秒）；未申明时由宿主按默认 600 秒，并启用「连续 120 秒无输出即停」。
    pub timeoutSecs: Option<u64>,
}

/// 命令的结束方式。
pub enum LinkRunOutcome {
    Exited(i32),
    TimedOut(u64),
    /// 连续 120 秒没有输出。
    Idle,
    Cancelled,
    Failed(String),
}

/// 规则判定的请求（设计 §16.3）。
pub struct LinkReviewRequest {
    pub command: String,
    /// 本机执行目录（真实路径）。
    pub cwd: PathBuf,
    /// 相对本机工作区的执行目录（根为空）。
    pub cwdRel: String,
    /// 本机工作区根（真实路径）。
    pub workspace: PathBuf,
    pub mode: LinkCommandMode,
}

/// 规则判定的结果。
pub enum LinkCommandReview {
    /// 硬性禁止：任何模式都不执行。
    Blocked(String),
    /// 请主人确认（原因可为空，如逐条确认模式）。
    Confirm(String),
    /// 直接执行（完全访问）。
    Allow,
    /// 交给判断模型（智能允许）。
    Model { systemPrompt: String, prompt: String },
}

/// 判断模型的回答。
pub struct LinkJudgement {
    pub allow: bool,
    /// 要确认时给主人看的原因。
    pub reason: String,
}

pub trait LinkHost: Send + Sync {
    /// 密钥特征扫描：返回命中的特征类别（不含原文）。
    fn secretHits(&self, text: &str) -> Vec<String>;

    /// 阻塞执行命令（调用方放进 `spawn_blocking`）：输出（标准输出与标准错误合并）经 `output` 回调，`cancelled` 为真时停止整组进程。
    fn run(&self, request: LinkRunRequest, output: &mut dyn FnMut(&[u8]), cancelled: &dyn Fn() -> bool) -> LinkRunOutcome;

    /// 规则判定（与 Bot 自动模式同一份命令清单，§16.3）；出错时调用方按「请主人确认」处理。
    fn review(&self, request: LinkReviewRequest) -> LinkFuture<'_, Result<LinkCommandReview, String>>;

    /// 用主人选的判断模型回答（§16.4）；模型不可用、调用失败返回 `Err`，时限由调用方控制（丢弃即取消）。
    fn judge(&self, modelId: String, systemPrompt: String, prompt: String) -> LinkFuture<'_, Result<LinkJudgement, String>>;
}
