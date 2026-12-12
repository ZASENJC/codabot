//! 文档会话管理、权威操作日志、事件流、安全写回与原件备份。

pub mod backup;
pub mod events;
pub mod manager;
pub mod opLog;
pub mod safeWrite;

use crate::{error::DocError, ooxml::DocProps};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use backup::{BackupOutcome, backupFileName, ensureOriginalBackupFromFile, isProjectWorkspace};
pub use events::{DocEvent, DocEventBus, EventOrigin};
pub use manager::{
    DocRangeOutput, DocSessionManager, OpenAttachmentInput, OpenReadOnlyPathInput,
    OpenWorkspaceInput, PatchSessionInput, PdfFileSplitWorker, PdfMergeSourceInput,
    PdfMergeSourceRef, RenderTileInput, SaveSessionInput, SearchSessionInput, defaultTileSize,
    maxResidentWorkers, maxTotalWorkerHeapBytes,
};
pub use opLog::{CommittedOp, DocOp, DocOpLog, OpLogEntry, OpOrigin};
pub use safeWrite::DocSaveMode;

/// 打开文档的来源联合类型（与 `POST /api/docs/open` 请求体一致）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DocSource {
    WorkspaceFile {
        directory: String,
        path: String,
    },
    WorkspaceAttachment {
        workspaceId: String,
        attachmentId: String,
    },
    SciencePaper {
        directory: String,
        slug: String,
    },
}

/// 文档能力矩阵（驱动前端查看/编辑控件与只读降级提示）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocCapabilities {
    pub canPreview: bool,
    pub canEditInPlace: bool,
    pub canExport: Vec<String>,
    pub canSearch: bool,
    pub readOnlyReason: Option<String>,
    pub roundtripBlockers: Vec<String>,
}

/// 文档基础元信息（D1–D5 随各格式后端扩展页数 / 工作表 / 幻灯片摘要）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocMeta {
    pub title: Option<String>,
    pub creator: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub description: Option<String>,
    pub lastModifiedBy: Option<String>,
    pub pageCount: Option<u32>,
    pub sheets: Vec<Value>,
    pub slideCount: Option<u32>,
    pub partCount: usize,
}

impl DocMeta {
    pub fn fromDocProps(props: &DocProps, partCount: usize) -> Self {
        Self {
            title: props.title.clone(),
            creator: props.creator.clone(),
            subject: props.subject.clone(),
            keywords: props.keywords.clone(),
            description: props.description.clone(),
            lastModifiedBy: props.lastModifiedBy.clone(),
            pageCount: props.pages,
            sheets: Vec::new(),
            slideCount: props.slides,
            partCount,
        }
    }
}

/// `POST /api/docs/open` 返回负载。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocOpenResult {
    pub sessionId: String,
    pub format: String,
    pub kind: String,
    pub revision: String,
    pub sessionVersion: u64,
    pub sizeBytes: u64,
    pub tileSize: u32,
    pub capabilities: DocCapabilities,
    pub meta: DocMeta,
    pub docProps: DocProps,
    pub dirty: bool,
    pub canUndo: bool,
    pub canRedo: bool,
    /// 是否复用了已打开的活会话（原子返回给调用方，避免 open 前后 TOCTOU）。
    #[serde(default)]
    pub reused: bool,
}

/// `POST /api/docs/patch` 返回负载。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocPatchResult {
    pub sessionId: String,
    pub sessionVersion: u64,
    pub affected: Vec<String>,
    pub docProps: DocProps,
    pub dirty: bool,
    pub canUndo: bool,
    pub canRedo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recalc: Option<Value>,
}

/// `POST /api/docs/save` 返回负载。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocSaveResult {
    pub sessionId: String,
    pub revision: String,
    pub sizeBytes: u64,
    pub savedPath: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backupPath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backupWarning: Option<String>,
}

/// `POST /api/docs/close` 返回负载。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocCloseResult {
    pub sessionId: String,
    pub closed: bool,
    pub refCount: usize,
    pub hadUnsavedChanges: bool,
}

/// `GET /api/docs/asset` 返回负载。
#[derive(Debug, Clone)]
pub struct DocAssetResult {
    pub contentType: String,
    pub bytes: Vec<u8>,
}

/// `GET /api/docs/tile` 返回负载。
#[derive(Debug, Clone)]
pub struct DocTileResult {
    pub width: u32,
    pub height: u32,
    pub contentType: String,
    pub revision: String,
    pub bytes: Vec<u8>,
}

/// 后续 D1–D5 各格式文档会话后端的统一抽象接口（宿主经子进程或内部适配器调用）。
pub trait DocSession: Send {
    fn formatTag(&self) -> &str;
    fn readRange(&mut self, range: &Value) -> Result<Value, DocError>;
    fn applyOps(&mut self, ops: &[CommittedOp]) -> Result<Vec<String>, DocError>;
}
