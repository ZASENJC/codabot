//! 联调需要宿主（`crates/codaRuntime`）提供的能力：`coda-harness` 不反向依赖 `coda-runtime`，经此接口注入。

use std::path::PathBuf;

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

pub trait LinkHost: Send + Sync {
    /// 密钥特征扫描：返回命中的特征类别（不含原文）。
    fn secretHits(&self, text: &str) -> Vec<String>;

    /// 阻塞执行命令（调用方放进 `spawn_blocking`）：输出（标准输出与标准错误合并）经 `output` 回调，`cancelled` 为真时停止整组进程。
    fn run(&self, request: LinkRunRequest, output: &mut dyn FnMut(&[u8]), cancelled: &dyn Fn() -> bool) -> LinkRunOutcome;
}
