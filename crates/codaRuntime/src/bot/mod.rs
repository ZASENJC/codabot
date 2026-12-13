//! Bot 登记与资料操作。HTTP 管理和协作工具均复用同一份注册表和输入校验。
#![allow(non_snake_case, non_upper_case_globals)]
#![cfg_attr(not(feature = "bot"), allow(dead_code))]

pub(crate) mod avatar;
pub(crate) mod characterCard;
pub(crate) mod files;
#[cfg(feature = "bot")]
pub(crate) mod inbound;
#[cfg(feature = "harness")]
pub(crate) mod kernelAccess;
pub mod registry;
