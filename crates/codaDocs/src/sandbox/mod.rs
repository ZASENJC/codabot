//! 桌面文档会话子进程协议与宿主调度器（`--coda-doc-session-worker`）。
//!
//! - 桌面构建（启用 `session` + `desktopWorker`）下提供常驻会话子进程、长度前缀帧协议、
//!   每 2 秒心跳/堆用量上报与 30 秒无进度强杀看门狗；
//! - 精简构建档（如 `product-harness` 只启 `read` + `desktopWorker`）或非桌面平台上，
//!   `tryRunDocSessionWorker()` 返回 `None`，不链接 OOXML / 会话逻辑。

/// 隐藏文档会话子进程命令行参数。
pub const docSessionWorkerArg: &str = "--coda-doc-session-worker";

#[cfg(all(
    feature = "session",
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
))]
pub mod sessionWorker;

#[cfg(all(
    feature = "session",
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
))]
pub use sessionWorker::{
    SessionWorkerClient, WorkerCallError, WorkerOpenOptions, WorkerOpenOutput, WorkerPatchOutput,
    WorkerPdfMergeSource, WorkerPdfTransformSpec, WorkerReadAssetOutput, WorkerRenderTileOutput,
    WorkerReplayOp, WorkerSerializeMode, WorkerSerializeOutcome, tryRunDocSessionWorker,
};

#[cfg(not(all(
    feature = "session",
    feature = "sessionWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "ios")
)))]
pub fn tryRunDocSessionWorker() -> Option<i32> {
    None
}
