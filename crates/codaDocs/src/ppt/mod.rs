//! 原生 PPT 引擎（D5：`codaDocs::ppt`）。
//!
//! 遵循 `docs/codaDocsPptDesign.md`：
//! - `ir`：PresentationIR / SlideIR / SlideElement / TransformEmu 与元素寻址键；
//! - `presetGeom`：基于 ECMA-376 `presetShapeDefinitions.xml` 的全部 187 种数据驱动预设几何与公式求值；
//! - `cascade`：`Slide → SlideLayout → SlideMaster → Theme` 四级继承；
//! - `smartArt`：`ppt/diagrams/drawingN.xml` 已排版 SmartArt 图形读取；
//! - `pptxReader`：安全 ZIP/OPC 读取、按页懒加载与字节区间记录；
//! - `compat`：旧版 `.ppt`/`.pps`/`.pot` 与 `.odp` 只读大纲解析。

pub mod cascade;
pub mod compat;
pub mod ir;
pub mod pptxReader;
pub mod presetGeom;
pub mod smartArt;
