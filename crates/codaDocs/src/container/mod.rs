//! 二进制文档容器层：安全 ZIP / OPC 按需读取与原样拷贝写回，以及 OLE2 / CFBF 只读探测。

pub mod cfbf;
pub mod zipPackage;

pub use cfbf::{CfbfSummary, inspectCfbf, inspectCfbfBytes};
pub use zipPackage::{
    PatchPlan, ZipEntryInfo, ZipPackage, normalizeOpcPartName, parallelDeflateBytes,
};
