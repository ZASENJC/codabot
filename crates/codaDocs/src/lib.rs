//! Coda 通用原生文档引擎（`coda-docs`）。
//!
//! 基础能力层独立 crate，只依赖 `coda-core`，不依赖任何产品 crate：
//! - D0a（`read` / `desktopWorker`）：格式识别、纯文本严格解码、桌面受限子进程文档抽取（24 种扩展名，含 OOXML 模板）、
//!   进程内有界短缓存与 Science PDF 探测 / 文本层 / DOI 抽取；
//! - D0c（`ooxml` / `session`）：ZIP/CFBF 安全容器与原样拷贝写回、OPC 与字节区间局部 XML 写回、文档属性、主题单位、
//!   会话子进程与安全写回骨架；
//! - D1（`render`）：跨平台系统字体发现与回退、HarfRust/Skrifa 字形整形、UAX #9/#14 断行与中文避头尾、
//!   基于 `vello_cpu` 的 `Rasterizer` / `DisplayList` 与 128 MiB Tile 缓存调度。
#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(feature = "ooxml")]
pub mod container;
pub mod error;
#[cfg(feature = "excel")]
pub mod excel;
#[cfg(feature = "read")]
pub mod extract;
pub mod format;
#[cfg(feature = "excel")]
pub mod formula;
#[cfg(feature = "ooxml")]
pub mod ooxml;
#[cfg(feature = "pdf")]
pub mod pdf;
#[cfg(feature = "ppt")]
pub mod ppt;
#[cfg(feature = "render")]
pub mod render;
pub mod sandbox;
#[cfg(feature = "session")]
pub mod session;
#[cfg(feature = "render")]
pub mod text;
#[cfg(feature = "word")]
pub mod word;
