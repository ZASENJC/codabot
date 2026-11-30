//! N3-C：一份原生工具注册、页面控制、对外 `/mcp` 包装与团队调度。
//!
//! 仅在开发构建且设置 `CODA_N3_NATIVE_REGISTRY=1` 时启用，正式构建忽略该环境变量，
//! 产品缺省路径保持不变。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod collab;
pub mod control;
pub mod groupBus;
pub mod mcpSource;
pub mod media;
pub mod operations;
pub mod otherMemory;
pub mod skills;
pub mod teams;
pub mod tools;

/// 开发期开关环境变量名（仅 `cfg!(debug_assertions)` 读取）。
pub const switchVariable: &str = "CODA_N3_NATIVE_REGISTRY";
