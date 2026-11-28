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
pub use kernel::{Kernel, KernelError};
pub use run::RunFrame;
pub use session::SessionFile;
