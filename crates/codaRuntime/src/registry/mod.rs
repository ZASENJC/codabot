//! N3-C / N3-D：一份原生工具注册、页面控制、对外 `/mcp` 包装与团队调度（桌面缺省启用）。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod collab;
pub mod control;
pub(crate) mod device;
pub(crate) mod discovery;
pub(crate) mod mcpSource;
pub(crate) mod mcpTarget;
pub mod media;
pub mod operations;
pub mod otherMemory;
pub mod skills;
pub mod teams;
pub mod tools;
