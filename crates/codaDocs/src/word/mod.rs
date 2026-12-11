//! 原生 Word 文档引擎（`docs/codaDocsWordDesign.md`，`word` feature）。
//!
//! - `ir`：结构化 `WordDocumentIr`、顶层块、行内元素、批注线程、修订元数据与 `WordOp`；
//! - `ids`：稳定块 ID 分配（`w14:paraId` 优先，存在重复时整篇回退顺序号 `o:<n>`）；
//! - `styles`：`styles.xml` / `numbering.xml` 解析与 ECMA-376 样式级联；
//! - `docxReader`：`.docx`/`.docm`/`.dotx` 安全解析、字节区间绑定、`PreservedOpaque` 与批注线程重建；
//! - `compat`：编码检测、`.doc` 变体嗅探、`.rtf`/`.odt`/HTML-Word/OLE2 `.doc` 读取与 `.docm` 宏剥离。

pub mod compat;
pub mod docxReader;
pub mod ids;
pub mod ir;
pub mod styles;
