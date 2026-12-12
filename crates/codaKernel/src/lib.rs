//! C3 v2 桌面宿主适配。工作区授权、工具审查与凭据均由宿主提供。
#![allow(non_snake_case, non_upper_case_globals)]
mod history;
mod kernel;
pub mod media;
mod run;
mod schema;
mod session;
mod store;
pub mod transport;

pub use coda::embedded;
/// s6 媒体引擎（图片、TTS、STT、音乐、视频、向量与重排、实时）。凭据源与产物存储由宿主实现。
pub use coda::media as mediaEngine;
pub use kernel::{HistoryWriter, Kernel, KernelError, PromptScope};
pub use run::RunFrame;
pub use session::SessionFile;
pub use store::ToolDispatch;
