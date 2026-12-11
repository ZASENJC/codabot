//! Coda for Science 原生科研核心（论文独立工作区、本地混合索引、四大公开信源、Zotero 只读桥接、多模态 OCR、异构多模型圆桌与科研绘图留痕）。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod bibtex;
pub mod error;
pub mod feed;
pub mod figures;
pub mod manuscript;
pub mod manuscriptFormat;
pub mod ocr;
pub mod ocrWorkflow;
pub mod outbound;
pub mod paperIndex;
pub mod process;
pub mod prompts;
pub mod roundtable;
pub mod sources;
pub mod systemOcr;
pub mod tools;
pub mod workspace;
pub mod zotero;

pub use error::{ScienceError, ScienceResult};
pub use feed::{
    FeedLedger, FeedSubscription, FeedTarget, LiteratureFeedRequest, LiteratureFeedResponse,
    listSubscriptions, runLiteratureFeed,
};
pub use figures::{
    DataIntegrityState, FigureArtifacts, FigureEnvFingerprint, FigureInputCheck, FigureInputRecord,
    FigureInspectResponse, FigureLanguage, FigureManifest, FigureVersionRecord,
    RollbackFigureRequest, RollbackMode, RunScienceFigureRequest, checkFigureDataIntegrity,
    computeUnifiedDiff, inspectFigure, listFigures, rollbackFigure, runScienceFigure,
};
pub use manuscript::{
    ApplyTrackChangesResult, DocumentHeading, ManuscriptCreateResult, ManuscriptReadResult,
    ManuscriptSuggestion, ManuscriptSuggestionView, PaperPageExcerpt, ProposeEditResult,
    ProposedHunkInput, SuggestionStatus, SuggestionsListResult, SuggestionsResolveResult,
    applyPendingTrackChangesToDocx, createManuscriptDoc, listManuscriptSuggestions,
    proposeManuscriptEdit, readManuscriptDoc, readPaperPageExcerpt, resolveManuscriptSuggestions,
    validateEditableDocPath,
};
pub use ocr::{
    BoxFuture, ImportPaperOptions, ImportPaperResult, OcrMode, OcrProgressCallback,
    OcrProgressUpdate, PaperImportServices, PaperImportSource, PdfBookmark, PdfInspection,
    ScienceVisionClient, VisionPageOutput, VisionPageRequest, extractPdfTextLayerMarkdown,
    importPaperIntoWorkspace, inspectPdfBytes,
};
pub use outbound::ScienceOutbound;
pub use paperIndex::{
    IndexSearchFilter, IndexSearchResponse, IndexSourceKind, IndexSyncStats, IndexedChunkHit,
    ScienceEmbedder, backfillIndexEmbeddings, readPaperMarkdownSegment, readWorkspaceMarkdownFile,
    searchTerms, searchWorkspaceIndex, syncWorkspaceIndex,
};
pub use prompts::{scienceSystemPromptGuidelines, scienceSystemPromptText, visionOcrSystemPrompt};
pub use roundtable::{
    ActiveRoundtableHandle, ChatMessage, ChatRequest, ChatResponse, ChatStreamCallback,
    ChatStreamDelta, FollowUpRecord, ModeratorConfig, PeerVoteItem, PinnedReference,
    RoundtableCoordinator, RoundtableEvent, RoundtableIterationRecord, RoundtableOpeningMode,
    RoundtablePresetInfo, RoundtablePresetSlot, RoundtableRoundRecord, RoundtableRunRequest,
    RoundtableSeatConfig, SaveKnowledgeCardRequest, SaveKnowledgeCardResult, ScienceChatClient,
    SeatOutputRecord, SteeringReceipt, SteeringRecord, VoteStance, buildPinnedContext,
    listRoundtableSessions, loadRoundtableSession, maxRoundtableIterations,
    maxWorkflowInstructionsChars, parseSteeringInput, roundtablePresets, saveKnowledgeCard,
    validateRoundtableConfig,
};
pub use sources::{
    AcademicSource, PaperCandidate, SnowballMode, SourceSearchQuery, SourceSearchResult,
    SourceSearchWarning, deduplicateCandidates, searchAcademicSources,
};
pub use tools::{
    DirectoryAuthorizer, ScienceToolContext, ScienceWorkspaceOpener, ToolCatalogMode,
    executeScienceTool, scienceBotToolGroupEntry, scienceMcpDescriptors, scienceToolDescriptors,
    scienceToolDescriptorsForMode,
};
pub use workspace::{
    CreateScienceProjectRequest, KnownScienceProjectRecord, PaperMeta, ProjectManifest,
    ProjectManifestAsset, ScienceProjectMeta, ScienceProjectSummary, ScienceWorkspaceSnapshot,
    WorkspaceItemEntry, createScienceProject, ensureWorkspaceDirs, listMarkdownEntries,
    listPaperMetas, listScienceProjects, openScienceProject, parseStrictProjectManifest,
    readPaperMeta, readProjectManifest, readWorkspaceBytes, readWorkspaceText,
    removeScienceProject, removeWorkspaceDir, removeWorkspaceFile, requireValidProjectManifest,
    resolveExistingDirectory, resolveSafeWorkspacePath, sanitizeSlug, sha256Hex,
    splitFrontmatter, validateRelativeSegments, validateSlug, writePaperMeta,
    writeWorkspaceBytes, writeWorkspaceText,
};
pub use zotero::{
    ZoteroAttachment, ZoteroCollection, ZoteroItem, ZoteroSearchResponse, ZoteroStatus,
    detectZoteroDataDir, probeZoteroLocalApi, queryZoteroLibrary, readZoteroAttachmentPdfBytes,
    zoteroStatus,
};

/// Coda for Science 前端模块包规格（与 `@coda/contracts/desktop` 的 `scienceHostVersion = 5` 同步）。
pub const scienceSpec: coda_core::update::ModuleSpec<'static> = coda_core::update::ModuleSpec {
    kind: "science",
    expectedHostVersion: 6,
    jsName: "science.js",
    cssName: "science.css",
};

/// 判定请求路径是否属于 Coda for Science 专属路由前缀（`/api/science`）。
pub fn isScienceRoutePath(path: &str) -> bool {
    let normalized = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
    normalized == "/api/science" || normalized.starts_with("/api/science/")
}
