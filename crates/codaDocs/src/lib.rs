//! Coda 通用原生文档引擎（`coda-docs`）。
//!
//! 基础能力层独立 crate，只依赖 `coda-core`，不依赖任何产品 crate：
//! - D0a（`read` / `desktopWorker`）：格式识别、纯文本严格解码、桌面受限子进程文档抽取（24 种扩展名，含 OOXML 模板）、
//!   进程内有界短缓存与 Science PDF 探测 / 文本层 / DOI 抽取。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod error;
#[cfg(feature = "read")]
pub mod extract;
pub mod format;
