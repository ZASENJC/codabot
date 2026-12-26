use crate::{
    error::{ScienceError, ScienceResult},
    feed::{FeedTarget, LiteratureFeedRequest, listSubscriptions, runLiteratureFeed},
    figures::{
        FigureLanguage, RollbackFigureRequest, RollbackMode, RunScienceFigureRequest,
        inspectFigure, listFigures, rollbackFigure, runScienceFigure,
    },
    manuscript::{
        ProposedHunkInput, createManuscriptDoc, listManuscriptSuggestions, proposeManuscriptEdit,
        readManuscriptDoc,
    },
    ocr::{
        ImportPaperOptions, OcrMode, PaperImportServices, PaperImportSource, ScienceVisionClient,
        importPaperIntoWorkspace,
    },
    ocrWorkflow::{
        ConsensusRule, OcrWorkflowApplyAction, OcrWorkflowRunRequest, OcrWorkflowServices,
        ThreePassSeatConfig, WorkflowSourceKind, applyOcrWorkflowAction, listOcrWorkflows,
        loadOcrWorkflow, runOcrWorkflow,
    },
    outbound::ScienceOutbound,
    paperIndex::{
        IndexSearchFilter, IndexSourceKind, ScienceEmbedder, readPaperMarkdownSegment,
        readWorkspaceMarkdownFile, searchWorkspaceIndex,
    },
    prompts::scienceSystemPromptGuidelines,
    roundtable::{SaveKnowledgeCardRequest, ScienceChatClient, saveKnowledgeCard},
    sources::{AcademicSource, SnowballMode, SourceSearchQuery, searchAcademicSources},
    systemOcr::probeSystemOcr,
    workspace::{
        CreateScienceProjectRequest, createScienceProject, listScienceProjects, listWorkspaceDir,
        openScienceProject, workspaceRelativePath,
    },
    zotero::{queryZoteroLibrary, zoteroStatus},
};
use async_trait::async_trait;
use coda_contracts::ToolDescriptor;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolCatalogMode {
    ScienceWorkspace,
    BotGroup,
    Mcp,
}

#[async_trait]
pub trait ScienceWorkspaceOpener: Send + Sync {
    async fn openWorkspace(
        &self,
        directory: &Path,
        projectId: &str,
        cancel: &CancellationToken,
    ) -> ScienceResult<()>;
}

pub type DirectoryAuthorizer = Arc<dyn Fn(&str) -> ScienceResult<PathBuf> + Send + Sync>;

#[derive(Clone)]
pub struct ScienceToolContext {
    pub dataRoot: PathBuf,
    pub workspace: Option<PathBuf>,
    pub clientId: Option<String>,
    pub outbound: Arc<ScienceOutbound>,
    pub embedder: Option<(Arc<dyn ScienceEmbedder>, String)>,
    pub visionClient: Option<Arc<dyn ScienceVisionClient>>,
    pub chatClient: Option<Arc<dyn ScienceChatClient>>,
    pub systemOcrBin: Option<PathBuf>,
    pub visionModelId: Option<String>,
    pub visionCustomProviderId: Option<String>,
    pub zoteroDirOverride: Option<PathBuf>,
    pub resolveDirectory: Option<DirectoryAuthorizer>,
    pub openWorkspaceHandler: Option<Arc<dyn ScienceWorkspaceOpener>>,
}

impl ScienceToolContext {
    pub fn new(dataRoot: PathBuf) -> ScienceResult<Self> {
        Ok(Self {
            dataRoot,
            workspace: None,
            clientId: None,
            outbound: Arc::new(ScienceOutbound::new()?),
            embedder: None,
            visionClient: None,
            chatClient: None,
            systemOcrBin: None,
            visionModelId: None,
            visionCustomProviderId: None,
            zoteroDirOverride: None,
            resolveDirectory: None,
            openWorkspaceHandler: None,
        })
    }
}

fn directorySchemaProp(requiredDesc: &str) -> Value {
    json!({
        "type": "string",
        "minLength": 1,
        "maxLength": 4096,
        "description": requiredDesc
    })
}

fn buildDescriptor(name: &str, description: &str, parameters: Value) -> ToolDescriptor {
    serde_json::from_value(json!({
        "name": name,
        "description": description,
        "parameters": parameters,
    }))
    .expect("static science tool descriptor must be valid")
}

fn literatureSearchDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "literatureSearch",
        "Search public academic sources (arXiv, bioRxiv, medRxiv, PubMed/PMC, OpenAlex/Crossref) or perform forward/backward citation snowballing.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "sources": {
                    "type": "array",
                    "items": { "type": "string", "enum": ["arxiv", "biorxiv", "medrxiv", "pubmed", "openalex"] },
                    "maxItems": 5
                },
                "query": { "type": "string", "maxLength": 1000 },
                "category": { "type": "string", "maxLength": 200 },
                "journal": { "type": "string", "maxLength": 200 },
                "issn": { "type": "string", "maxLength": 32 },
                "author": { "type": "string", "maxLength": 200 },
                "doi": { "type": "string", "maxLength": 256 },
                "yearFrom": { "type": "integer", "minimum": 1500, "maximum": 2100 },
                "yearTo": { "type": "integer", "minimum": 1500, "maximum": 2100 },
                "sinceDays": { "type": "integer", "minimum": 1, "maximum": 3650 },
                "startDate": { "type": "string", "pattern": "^\\d{4}-\\d{2}-\\d{2}$" },
                "endDate": { "type": "string", "pattern": "^\\d{4}-\\d{2}-\\d{2}$" },
                "sortBy": { "type": "string", "enum": ["relevance", "date", "citations"] },
                "snowballMode": { "type": "string", "enum": ["citedBy", "references"] },
                "targetWorkId": { "type": "string", "maxLength": 256 },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10 }
            },
            "additionalProperties": false
        }),
    )
}

fn literatureFeedDescriptor(inWorkspace: bool) -> ToolDescriptor {
    let mut props = Map::new();
    props.insert(
        "action".into(),
        json!({ "type": "string", "enum": ["fetch", "listSubscriptions"], "default": "fetch" }),
    );
    props.insert("subscriptionId".into(), json!({ "type": "string", "maxLength": 128 }));
    props.insert(
        "sources".into(),
        json!({
            "type": "array",
            "items": { "type": "string", "enum": ["arxiv", "biorxiv", "medrxiv", "pubmed", "openalex"] },
            "maxItems": 5
        }),
    );
    props.insert("query".into(), json!({ "type": "string", "maxLength": 1000 }));
    props.insert("category".into(), json!({ "type": "string", "maxLength": 200 }));
    props.insert("journal".into(), json!({ "type": "string", "maxLength": 200 }));
    props.insert("issn".into(), json!({ "type": "string", "maxLength": 32 }));
    props.insert("sinceDays".into(), json!({ "type": "integer", "minimum": 1, "maximum": 365 }));
    props.insert("limit".into(), json!({ "type": "integer", "minimum": 1, "maximum": 50, "default": 20 }));
    props.insert("markSeen".into(), json!({ "type": "boolean", "default": true }));
    if !inWorkspace {
        props.insert(
            "directory".into(),
            directorySchemaProp("Optional paper workspace directory for workspace-scoped radar"),
        );
    }

    buildDescriptor(
        "literatureFeed",
        "Fetch incremental new papers from academic sources with local cursor & seen-DOI/arXiv/PMID deduplication (supports host routine briefs and workspace radar).",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": props,
            "additionalProperties": false
        }),
    )
}

fn zoteroLibraryDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "zoteroLibrary",
        "Read-only bridge to the local Zotero library (via snapshot copy of zotero.sqlite): inspect status, list collections, or search items & PDF attachments.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["status", "collections", "search"], "default": "search" },
                "dataDir": { "type": "string", "maxLength": 4096 },
                "collectionKey": { "type": "string", "maxLength": 64 },
                "query": { "type": "string", "maxLength": 500 },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 25 }
            },
            "additionalProperties": false
        }),
    )
}

fn listScienceProjectsDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "listScienceProjects",
        "List registered local Coda for Science paper workspaces with live paper/knowledge/figure/manuscript counts.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "includeMissing": { "type": "boolean", "default": false }
            },
            "additionalProperties": false
        }),
    )
}

fn createScienceProjectDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "createScienceProject",
        "Initialize a standalone paper workspace directory with .coda.json, literature/, knowledge/, figures/, manuscript/, and .coda/science/.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "directory": directorySchemaProp("Absolute target directory for the new paper workspace"),
                "name": { "type": "string", "minLength": 1, "maxLength": 200 },
                "topic": { "type": "string", "maxLength": 8000 },
                "createOutline": { "type": "boolean", "default": true }
            },
            "required": ["directory"],
            "additionalProperties": false
        }),
    )
}

fn scienceKnowledgeDescriptor(inWorkspace: bool) -> ToolDescriptor {
    let mut props = Map::new();
    if !inWorkspace {
        props.insert(
            "directory".into(),
            directorySchemaProp("Absolute path of the target paper workspace"),
        );
    }
    props.insert(
        "action".into(),
        json!({ "type": "string", "enum": ["search", "read", "list", "saveCard", "importPaper"] }),
    );
    props.insert("query".into(), json!({ "type": "string", "maxLength": 1000 }));
    props.insert(
        "sourceKinds".into(),
        json!({
            "type": "array",
            "items": { "type": "string", "enum": ["literature", "knowledge", "manuscript"] },
            "maxItems": 3
        }),
    );
    props.insert(
        "paperSlugs".into(),
        json!({ "type": "array", "items": { "type": "string", "maxLength": 96 }, "maxItems": 50 }),
    );
    props.insert("limit".into(), json!({ "type": "integer", "minimum": 1, "maximum": 50 }));
    props.insert("paperSlug".into(), json!({ "type": "string", "maxLength": 96 }));
    props.insert(
        "relPath".into(),
        json!({
            "type": "string",
            "maxLength": 512,
            "description": "Path relative to the paper workspace root, '/'-separated (e.g. `AGENTS.md`, `reference/notes.md`). `read` takes any UTF-8 text file in the workspace; `list` takes a directory (omit for the root). An absolute path inside this workspace is accepted too."
        }),
    );
    props.insert("startPage".into(), json!({ "type": "integer", "minimum": 1, "maximum": 10000 }));
    props.insert("endPage".into(), json!({ "type": "integer", "minimum": 1, "maximum": 10000 }));
    props.insert("startLine".into(), json!({ "type": "integer", "minimum": 1, "maximum": 1000000 }));
    props.insert("endLine".into(), json!({ "type": "integer", "minimum": 1, "maximum": 1000000 }));
    props.insert("maxChars".into(), json!({ "type": "integer", "minimum": 500, "maximum": 120000 }));
    props.insert("title".into(), json!({ "type": "string", "maxLength": 300 }));
    props.insert("cardSlug".into(), json!({ "type": "string", "maxLength": 96 }));
    props.insert("content".into(), json!({ "type": "string", "maxLength": 500000 }));
    props.insert("sourceSessionId".into(), json!({ "type": "string", "maxLength": 96 }));
    props.insert("sourceEntryId".into(), json!({ "type": "string", "maxLength": 96 }));
    props.insert(
        "citedPapers".into(),
        json!({ "type": "array", "items": { "type": "string", "maxLength": 96 }, "maxItems": 100 }),
    );
    props.insert("doi".into(), json!({ "type": "string", "maxLength": 256 }));
    props.insert("arxivId".into(), json!({ "type": "string", "maxLength": 64 }));
    props.insert("zoteroItemKey".into(), json!({ "type": "string", "maxLength": 64 }));
    props.insert("zoteroAttachmentKey".into(), json!({ "type": "string", "maxLength": 64 }));
    props.insert("zoteroDataDir".into(), json!({ "type": "string", "maxLength": 4096 }));
    props.insert("localPdfPath".into(), json!({ "type": "string", "maxLength": 4096 }));
    props.insert(
        "ocrMode".into(),
        json!({ "type": "string", "enum": ["textLayer", "vision", "none"], "default": "textLayer" }),
    );
    props.insert("visionModelId".into(), json!({ "type": "string", "maxLength": 200 }));
    props.insert("concurrency".into(), json!({ "type": "integer", "minimum": 1, "maximum": 6 }));
    props.insert("forceReocr".into(), json!({ "type": "boolean", "default": false }));
    props.insert("copyPdf".into(), json!({ "type": "boolean", "default": true }));

    let required = if inWorkspace {
        json!(["action"])
    } else {
        json!(["directory", "action"])
    };

    buildDescriptor(
        "scienceKnowledge",
        "Operate on a paper workspace's literature & knowledge base: hybrid search over literature/knowledge/manuscript (`search`), read a paper by page (`read` + `paperSlug`) or any UTF-8 text file in the workspace by line (`read` + `relPath`, e.g. AGENTS.md or reference/notes.md), list a workspace directory to find files (`list`, optional `relPath`), save provenance knowledge card (`saveCard`), or import paper via OA/Zotero/local PDF + text-layer or multimodal vision OCR (`importPaper`).",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false
        }),
    )
}

fn runScienceFigureDescriptor(inWorkspace: bool) -> ToolDescriptor {
    let mut props = Map::new();
    if !inWorkspace {
        props.insert(
            "directory".into(),
            directorySchemaProp("Absolute path of the target paper workspace"),
        );
    }
    props.insert(
        "action".into(),
        json!({ "type": "string", "enum": ["run", "inspect", "rollback", "list"], "default": "run" }),
    );
    props.insert("figId".into(), json!({ "type": "string", "maxLength": 96 }));
    props.insert("title".into(), json!({ "type": "string", "maxLength": 200 }));
    props.insert("language".into(), json!({ "type": "string", "enum": ["python", "r"], "default": "python" }));
    props.insert("script".into(), json!({ "type": "string", "maxLength": 1048576 }));
    props.insert(
        "inputFiles".into(),
        json!({ "type": "array", "items": { "type": "string", "maxLength": 1024 }, "maxItems": 64 }),
    );
    props.insert("snapshotInputs".into(), json!({ "type": "boolean", "default": true }));
    props.insert("timeoutSecs".into(), json!({ "type": "integer", "minimum": 1, "maximum": 180, "default": 60 }));
    props.insert("summary".into(), json!({ "type": "string", "maxLength": 1000 }));
    props.insert("sessionId".into(), json!({ "type": "string", "maxLength": 96 }));
    props.insert("entryId".into(), json!({ "type": "string", "maxLength": 96 }));
    props.insert("version".into(), json!({ "type": "string", "maxLength": 32 }));
    props.insert("compareAgainst".into(), json!({ "type": "string", "maxLength": 32 }));
    props.insert("targetVersion".into(), json!({ "type": "string", "maxLength": 32 }));
    props.insert("mode".into(), json!({ "type": "string", "enum": ["pointer", "rerun"] }));

    let required = if inWorkspace {
        json!([])
    } else {
        json!(["directory"])
    };

    buildDescriptor(
        "runScienceFigure",
        "Execute a Python or R plotting script in an isolated supervised process and record an immutable versioned snapshot in figures/<figId>/vNNN/ (script, input SHA-256, environment, outputs, diff), or inspect/list/losslessly rollback versions.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false
        }),
    )
}

fn openInScienceDescriptor(name: &str) -> ToolDescriptor {
    buildDescriptor(
        name,
        "Open the target paper workspace in Coda for Science.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "directory": directorySchemaProp("Absolute path of the paper workspace to open")
            },
            "required": ["directory"],
            "additionalProperties": false
        }),
    )
}

pub fn scienceToolDescriptors(inWorkspace: bool) -> Vec<ToolDescriptor> {
    if inWorkspace {
        scienceToolDescriptorsForMode(ToolCatalogMode::ScienceWorkspace)
    } else {
        scienceToolDescriptorsForMode(ToolCatalogMode::BotGroup)
    }
}

pub fn scienceMcpDescriptors() -> Vec<ToolDescriptor> {
    scienceToolDescriptorsForMode(ToolCatalogMode::Mcp)
}

fn scienceOcrWorkflowDescriptor(workspaceBound: bool) -> ToolDescriptor {
    let mut props = Map::new();
    if !workspaceBound {
        props.insert(
            "directory".to_owned(),
            directorySchemaProp("Paper workspace directory (required for list/read/run/export)."),
        );
    }
    props.insert(
        "action".to_owned(),
        json!({
            "type": "string",
            "enum": ["status", "list", "read", "run", "export"],
            "description": "status probes macOS System OCR availability; list/read inspect workflows; run executes the composable 3-stage OCR/proofread/three-pass workflow; export writes base/proofread/consensus markdown into workspace."
        }),
    );
    props.insert("workflowId".to_owned(), json!({ "type": "string", "maxLength": 80 }));
    props.insert("title".to_owned(), json!({ "type": "string", "maxLength": 160 }));
    props.insert(
        "sourceKind".to_owned(),
        json!({ "type": "string", "enum": ["paper", "markdown", "pdf", "text"] }),
    );
    props.insert("paperSlug".to_owned(), json!({ "type": "string", "maxLength": 120 }));
    props.insert("relativePath".to_owned(), json!({ "type": "string", "maxLength": 512 }));
    props.insert("baseText".to_owned(), json!({ "type": "string", "maxLength": 60000 }));
    props.insert("language".to_owned(), json!({ "type": "string", "maxLength": 32 }));
    props.insert("startPage".to_owned(), json!({ "type": "integer", "minimum": 1, "maximum": 500 }));
    props.insert("endPage".to_owned(), json!({ "type": "integer", "minimum": 1, "maximum": 500 }));
    props.insert("runSystemOcr".to_owned(), json!({ "type": "boolean" }));
    props.insert("runMultimodalProofread".to_owned(), json!({ "type": "boolean" }));
    props.insert("visionModelId".to_owned(), json!({ "type": "string", "maxLength": 128 }));
    props.insert("visionCustomProviderId".to_owned(), json!({ "type": "string", "maxLength": 128 }));
    props.insert("runThreePassReview".to_owned(), json!({ "type": "boolean" }));
    props.insert(
        "threePassSeats".to_owned(),
        json!({
            "type": "array",
            "maxItems": 3,
            "items": {
                "type": "object",
                "properties": {
                    "seatId": { "type": "string" },
                    "role": { "type": "string" },
                    "modelId": { "type": "string" },
                    "customProviderId": { "type": "string" }
                },
                "required": ["modelId"]
            }
        }),
    );
    props.insert(
        "consensusRule".to_owned(),
        json!({ "type": "string", "enum": ["majority", "unanimous"] }),
    );
    props.insert("version".to_owned(), json!({ "type": "string", "enum": ["base", "proofread", "consensus"] }));
    props.insert("target".to_owned(), json!({ "type": "string", "enum": ["manuscript", "knowledge", "paper"] }));
    props.insert("slug".to_owned(), json!({ "type": "string", "maxLength": 120 }));

    buildDescriptor(
        "scienceOcrWorkflow",
        "Run or inspect the composable 3-stage OCR & Chinese proofreading workflow: (1) macOS Vision System OCR or existing base text, (2) optional multimodal red/yellow Chinese wording proofreading, (3) optional 3-model three-pass consensus voting.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": Value::Object(props),
            "required": ["action"],
            "additionalProperties": false
        }),
    )
}

fn scienceManuscriptDescriptor(workspaceBound: bool) -> ToolDescriptor {
    let mut props = Map::new();
    let mut required = vec!["action"];
    if !workspaceBound {
        props.insert(
            "directory".to_owned(),
            directorySchemaProp("Absolute path to the paper workspace directory."),
        );
        required.push("directory");
    }
    props.insert(
        "action".to_owned(),
        json!({ "type": "string", "enum": ["read", "listSuggestions", "proposeEdit", "create"] }),
    );
    props.insert(
        "path".to_owned(),
        json!({
            "type": "string",
            "maxLength": 512,
            "description": "Path relative to the paper workspace root, under manuscript/ or knowledge/ (e.g. manuscript/outline.md). For other workspace files use scienceKnowledge `read` / `list`."
        }),
    );
    props.insert("startLine".to_owned(), json!({ "type": "integer", "minimum": 1, "maximum": 200000 }));
    props.insert("endLine".to_owned(), json!({ "type": "integer", "minimum": 1, "maximum": 200000 }));
    props.insert("heading".to_owned(), json!({ "type": "string", "maxLength": 240 }));
    props.insert("includeResolved".to_owned(), json!({ "type": "boolean" }));
    props.insert(
        "edits".to_owned(),
        json!({
            "type": "array",
            "minItems": 1,
            "maxItems": 20,
            "items": {
                "type": "object",
                "properties": {
                    "originalText": { "type": "string", "minLength": 1, "maxLength": 40000 },
                    "replacement": { "type": "string", "maxLength": 60000 },
                    "rationale": { "type": "string", "minLength": 1, "maxLength": 2000 },
                    "contextBefore": { "type": "string", "maxLength": 240 },
                    "contextAfter": { "type": "string", "maxLength": 240 },
                    "category": { "type": "string", "maxLength": 64 }
                },
                "required": ["originalText", "replacement", "rationale"],
                "additionalProperties": false
            }
        }),
    );
    props.insert(
        "source".to_owned(),
        json!({ "type": "string", "enum": ["chat", "roundtable", "mcp", "bot"] }),
    );
    props.insert("sessionId".to_owned(), json!({ "type": "string", "maxLength": 96 }));
    props.insert("title".to_owned(), json!({ "type": "string", "maxLength": 200 }));
    props.insert("slug".to_owned(), json!({ "type": "string", "maxLength": 96 }));
    props.insert("content".to_owned(), json!({ "type": "string", "maxLength": 500000 }));

    buildDescriptor(
        "scienceManuscript",
        "Read paper manuscripts/knowledge cards, create a new manuscript file, list pending edit suggestions, or propose non-destructive tracked edit suggestions (diff hunks with rationale) without overwriting the original Markdown.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": Value::Object(props),
            "required": required,
            "additionalProperties": false
        }),
    )
}

pub fn scienceToolDescriptorsForMode(mode: ToolCatalogMode) -> Vec<ToolDescriptor> {
    match mode {
        ToolCatalogMode::ScienceWorkspace => vec![
            literatureSearchDescriptor(),
            literatureFeedDescriptor(true),
            zoteroLibraryDescriptor(),
            scienceKnowledgeDescriptor(true),
            scienceManuscriptDescriptor(true),
            runScienceFigureDescriptor(true),
            scienceOcrWorkflowDescriptor(true),
        ],
        ToolCatalogMode::BotGroup => vec![
            literatureSearchDescriptor(),
            literatureFeedDescriptor(false),
            zoteroLibraryDescriptor(),
            listScienceProjectsDescriptor(),
            createScienceProjectDescriptor(),
            scienceKnowledgeDescriptor(false),
            scienceManuscriptDescriptor(false),
            scienceOcrWorkflowDescriptor(false),
            openInScienceDescriptor("openInScience"),
        ],
        ToolCatalogMode::Mcp => vec![
            literatureSearchDescriptor(),
            literatureFeedDescriptor(false),
            zoteroLibraryDescriptor(),
            listScienceProjectsDescriptor(),
            createScienceProjectDescriptor(),
            scienceKnowledgeDescriptor(false),
            scienceManuscriptDescriptor(false),
            runScienceFigureDescriptor(false),
            scienceOcrWorkflowDescriptor(false),
            openInScienceDescriptor("openScienceProject"),
        ],
    }
}

/// 只读查阅论文工作区时开放的工具与动作（圆桌席位用）：知识库检索、读取与列目录，文稿读取与列出待审修改建议。
const workspaceLookupActions: [(&str, &[&str], &[&str]); 2] = [
    (
        "scienceKnowledge",
        &["search", "read", "list"],
        &[
            "action", "query", "sourceKinds", "paperSlugs", "limit", "paperSlug", "relPath",
            "startPage", "endPage", "startLine", "endLine", "maxChars",
        ],
    ),
    (
        "scienceManuscript",
        &["read", "listSuggestions"],
        &["action", "path", "startLine", "endLine", "heading", "includeResolved"],
    ),
];

/// 只读查阅当前论文工作区的工具描述：在工作区模式描述上收窄 `action` 并去掉写入参数。
/// 执行仍走 `ToolCatalogMode::ScienceWorkspace`，宿主须先用 [`isWorkspaceLookupCall`] 拒绝其余工具与动作。
pub fn scienceWorkspaceLookupDescriptors() -> Vec<ToolDescriptor> {
    let full = scienceToolDescriptorsForMode(ToolCatalogMode::ScienceWorkspace);
    workspaceLookupActions
        .iter()
        .filter_map(|(name, actions, keep)| {
            let desc = full.iter().find(|d| d.name.as_str() == *name)?;
            let mut params = serde_json::to_value(&desc.parameters).ok()?;
            let props = params.get_mut("properties")?.as_object_mut()?;
            props.retain(|key, _| keep.contains(&key.as_str()));
            props.insert("action".to_owned(), json!({ "type": "string", "enum": actions }));
            let description = match *name {
                "scienceKnowledge" => "Read-only lookup in the current paper workspace: hybrid search over literature/knowledge/manuscript (`search`), read a paper by page (`read` + `paperSlug`) or any UTF-8 text file in the workspace by line (`read` + `relPath`, e.g. AGENTS.md or reference/notes.md), or list a workspace directory to find files (`list`, optional `relPath`). Files outside the workspace cannot be read.",
                _ => "Read-only: read a manuscript or knowledge card under manuscript/ or knowledge/ (`read`, optional line range or heading), or list its pending edit suggestions (`listSuggestions`). Editing is not available here.",
            };
            Some(buildDescriptor(name, description, params))
        })
        .collect()
}

/// 调用是否落在只读查阅集合内（工具名与 `action` 都要匹配）。
pub fn isWorkspaceLookupCall(name: &str, args: &Value) -> bool {
    let action = args.get("action").and_then(Value::as_str).unwrap_or_default();
    workspaceLookupActions
        .iter()
        .any(|(tool, actions, _)| *tool == name && actions.contains(&action))
}

pub fn scienceBotToolGroupEntry() -> Value {
    json!({
        "name": "science",
        "label": "科研与文献工具",
        "description": "检索 arXiv/bioRxiv/PubMed/OpenAlex 文献、同步 Zotero、管理论文工作区、文献知识库、文稿审阅修改建议与可编排系统 OCR / 三审三校工作流",
        "tools": [
            "literatureSearch",
            "literatureFeed",
            "zoteroLibrary",
            "listScienceProjects",
            "createScienceProject",
            "scienceKnowledge",
            "scienceManuscript",
            "scienceOcrWorkflow",
            "openInScience"
        ],
        "guidelines": scienceSystemPromptGuidelines()
    })
}

fn validatorsFor(mode: ToolCatalogMode) -> &'static HashMap<String, jsonschema::Validator> {
    static wsVals: LazyLock<HashMap<String, jsonschema::Validator>> =
        LazyLock::new(|| compileValidators(ToolCatalogMode::ScienceWorkspace));
    static botVals: LazyLock<HashMap<String, jsonschema::Validator>> =
        LazyLock::new(|| compileValidators(ToolCatalogMode::BotGroup));
    static mcpVals: LazyLock<HashMap<String, jsonschema::Validator>> =
        LazyLock::new(|| compileValidators(ToolCatalogMode::Mcp));

    match mode {
        ToolCatalogMode::ScienceWorkspace => &wsVals,
        ToolCatalogMode::BotGroup => &botVals,
        ToolCatalogMode::Mcp => &mcpVals,
    }
}

fn compileValidators(mode: ToolCatalogMode) -> HashMap<String, jsonschema::Validator> {
    let mut map = HashMap::new();
    for desc in scienceToolDescriptorsForMode(mode) {
        if let Ok(schemaVal) = serde_json::to_value(&desc.parameters)
            && let Ok(val) = jsonschema::draft7::new(&schemaVal)
        {
            map.insert(desc.name.to_string(), val);
        }
    }
    map
}

fn authorizeDirectory(ctx: &ScienceToolContext, raw: &str) -> ScienceResult<PathBuf> {
    if let Some(auth) = &ctx.resolveDirectory {
        auth(raw)
    } else {
        let path = PathBuf::from(raw);
        if !path.is_absolute() {
            return Err(ScienceError::bad("directory 必须是绝对路径"));
        }
        Ok(path)
    }
}

fn resolveTargetWorkspace(
    ctx: &ScienceToolContext,
    mode: ToolCatalogMode,
    args: &Value,
) -> ScienceResult<PathBuf> {
    if mode == ToolCatalogMode::ScienceWorkspace {
        return ctx
            .workspace
            .clone()
            .ok_or_else(|| ScienceError::bad("当前未打开论文工作区"));
    }
    let dirStr = args
        .get("directory")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ScienceError::bad("缺少有效的 directory 参数"))?;
    authorizeDirectory(ctx, dirStr)
}

pub async fn executeScienceTool(
    ctx: &ScienceToolContext,
    mode: ToolCatalogMode,
    name: &str,
    args: &Value,
    cancel: &CancellationToken,
) -> ScienceResult<Value> {
    if cancel.is_cancelled() {
        return Err(ScienceError::cancelled());
    }
    let Some(validator) = validatorsFor(mode).get(name) else {
        return Err(ScienceError::notFound(format!("当前模式未开放科研工具：{name}")));
    };
    if let Err(err) = validator.validate(args) {
        return Err(ScienceError::bad(format!("工具参数校验失败：{err}")));
    }

    match name {
        "literatureSearch" => execLiteratureSearch(ctx, args, cancel).await,
        "literatureFeed" => execLiteratureFeed(ctx, mode, args, cancel).await,
        "zoteroLibrary" => execZoteroLibrary(ctx, args).await,
        "listScienceProjects" => execListScienceProjects(ctx, args),
        "createScienceProject" => execCreateScienceProject(ctx, args),
        "scienceKnowledge" => execScienceKnowledge(ctx, mode, args, cancel).await,
        "scienceManuscript" => execScienceManuscript(ctx, mode, args, cancel).await,
        "runScienceFigure" => execRunScienceFigure(ctx, mode, args, cancel).await,
        "scienceOcrWorkflow" => execScienceOcrWorkflow(ctx, mode, args, cancel).await,
        "openInScience" | "openScienceProject" => execOpenInScience(ctx, args, cancel).await,
        _ => Err(ScienceError::notFound(format!("未知科研工具：{name}"))),
    }
}

fn parseSourcesArray(val: Option<&Value>) -> ScienceResult<Vec<AcademicSource>> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let raw = item
            .as_str()
            .ok_or_else(|| ScienceError::bad("sources 成员必须是字符串"))?;
        let parsed = AcademicSource::fromStr(raw)
            .ok_or_else(|| ScienceError::bad(format!("不支持的学术信源：{raw}")))?;
        if !out.contains(&parsed) {
            out.push(parsed);
        }
    }
    Ok(out)
}

async fn execLiteratureSearch(
    ctx: &ScienceToolContext,
    args: &Value,
    cancel: &CancellationToken,
) -> ScienceResult<Value> {
    let snowballMode = match args.get("snowballMode").and_then(Value::as_str) {
        Some("citedBy") => Some(SnowballMode::CitedBy),
        Some("references") => Some(SnowballMode::References),
        _ => None,
    };
    let q = SourceSearchQuery {
        sources: parseSourcesArray(args.get("sources"))?,
        query: args.get("query").and_then(Value::as_str).map(str::to_owned),
        category: args.get("category").and_then(Value::as_str).map(str::to_owned),
        journal: args.get("journal").and_then(Value::as_str).map(str::to_owned),
        issn: args.get("issn").and_then(Value::as_str).map(str::to_owned),
        author: args.get("author").and_then(Value::as_str).map(str::to_owned),
        doi: args.get("doi").and_then(Value::as_str).map(str::to_owned),
        yearFrom: args.get("yearFrom").and_then(Value::as_i64).map(|v| v as i32),
        yearTo: args.get("yearTo").and_then(Value::as_i64).map(|v| v as i32),
        sinceDays: args.get("sinceDays").and_then(Value::as_u64).map(|v| v as u32),
        startDate: args.get("startDate").and_then(Value::as_str).map(str::to_owned),
        endDate: args.get("endDate").and_then(Value::as_str).map(str::to_owned),
        sortBy: args.get("sortBy").and_then(Value::as_str).map(str::to_owned),
        snowballMode,
        targetWorkId: args
            .get("targetWorkId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        limit: args.get("limit").and_then(Value::as_u64).map(|v| v as usize),
    };
    let res = searchAcademicSources(&ctx.outbound, &q, cancel).await?;
    Ok(serde_json::to_value(res)?)
}

async fn execLiteratureFeed(
    ctx: &ScienceToolContext,
    mode: ToolCatalogMode,
    args: &Value,
    cancel: &CancellationToken,
) -> ScienceResult<Value> {
    let wsDir: Option<PathBuf> = if mode == ToolCatalogMode::ScienceWorkspace {
        ctx.workspace.clone()
    } else if let Some(raw) = args.get("directory").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
        Some(authorizeDirectory(ctx, raw)?)
    } else {
        None
    };

    let target = match wsDir.as_deref() {
        Some(ws) => FeedTarget::Workspace {
            workspace: ws,
            clientId: ctx.clientId.as_deref(),
        },
        None => FeedTarget::Host {
            dataRoot: &ctx.dataRoot,
        },
    };

    if args.get("action").and_then(Value::as_str) == Some("listSubscriptions") {
        let subs = listSubscriptions(&target)?;
        return Ok(json!({ "subscriptions": subs }));
    }

    let req = LiteratureFeedRequest {
        subscriptionId: args
            .get("subscriptionId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        sources: parseSourcesArray(args.get("sources"))?,
        query: args.get("query").and_then(Value::as_str).map(str::to_owned),
        category: args.get("category").and_then(Value::as_str).map(str::to_owned),
        journal: args.get("journal").and_then(Value::as_str).map(str::to_owned),
        issn: args.get("issn").and_then(Value::as_str).map(str::to_owned),
        sinceDays: args.get("sinceDays").and_then(Value::as_u64).map(|v| v as u32),
        limit: args.get("limit").and_then(Value::as_u64).map(|v| v as usize),
        markSeen: args.get("markSeen").and_then(Value::as_bool).unwrap_or(true),
    };
    let res = runLiteratureFeed(&ctx.outbound, &target, req, cancel).await?;
    Ok(serde_json::to_value(res)?)
}

async fn execZoteroLibrary(ctx: &ScienceToolContext, args: &Value) -> ScienceResult<Value> {
    let explicitDir = args
        .get("dataDir")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| ctx.zoteroDirOverride.clone());
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("search");

    if action == "status" {
        let st = zoteroStatus(explicitDir.as_deref()).await;
        return Ok(serde_json::to_value(st)?);
    }

    let collectionKey = args.get("collectionKey").and_then(Value::as_str);
    let query = args.get("query").and_then(Value::as_str);
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(25);
    let mut resp = queryZoteroLibrary(explicitDir.as_deref(), collectionKey, query, limit).await?;
    if action == "collections" {
        resp.items.clear();
    }
    Ok(serde_json::to_value(resp)?)
}

fn execListScienceProjects(ctx: &ScienceToolContext, args: &Value) -> ScienceResult<Value> {
    let includeMissing = args
        .get("includeMissing")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let projects = listScienceProjects(&ctx.dataRoot, includeMissing)?;
    Ok(json!({ "projects": projects }))
}

fn execCreateScienceProject(ctx: &ScienceToolContext, args: &Value) -> ScienceResult<Value> {
    let rawDir = args
        .get("directory")
        .and_then(Value::as_str)
        .ok_or_else(|| ScienceError::bad("缺少 directory 参数"))?;
    let directory = if let Some(auth) = &ctx.resolveDirectory {
        let p = PathBuf::from(rawDir);
        if p.exists() {
            auth(rawDir)?
        } else {
            if !p.is_absolute() {
                return Err(ScienceError::bad("directory 必须是绝对路径"));
            }
            let mut ancestor = p.as_path();
            while !ancestor.exists() {
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| ScienceError::bad("directory 缺少已存在的授权父目录"))?;
            }
            let authAncestor = auth(&ancestor.to_string_lossy())?;
            let relTail = p
                .strip_prefix(ancestor)
                .map_err(|_| ScienceError::bad("directory 路径解析无效"))?;
            authAncestor.join(relTail)
        }
    } else {
        PathBuf::from(rawDir)
    };
    let req = CreateScienceProjectRequest {
        directory,
        name: args.get("name").and_then(Value::as_str).map(str::to_owned),
        topic: args.get("topic").and_then(Value::as_str).map(str::to_owned),
        createOutline: args
            .get("createOutline")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    };
    let summary = createScienceProject(&ctx.dataRoot, ctx.clientId.as_deref(), req)?;
    Ok(serde_json::to_value(summary)?)
}

async fn execScienceKnowledge(
    ctx: &ScienceToolContext,
    mode: ToolCatalogMode,
    args: &Value,
    cancel: &CancellationToken,
) -> ScienceResult<Value> {
    let workspace = resolveTargetWorkspace(ctx, mode, args)?;
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| ScienceError::bad("缺少 scienceKnowledge action 参数"))?;

    match action {
        "search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut kinds = Vec::new();
            if let Some(arr) = args.get("sourceKinds").and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str().and_then(IndexSourceKind::fromStr) {
                        kinds.push(s);
                    }
                }
            }
            let paperSlugs = args.get("paperSlugs").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            });
            let filter = IndexSearchFilter {
                sourceKinds: kinds,
                paperSlugs,
                limit: args.get("limit").and_then(Value::as_u64).map(|v| v as usize),
            };
            let embRef = ctx
                .embedder
                .as_ref()
                .map(|(client, model)| (client.as_ref(), model.as_str()));
            let resp = searchWorkspaceIndex(&workspace, query, filter, embRef).await?;
            Ok(serde_json::to_value(resp)?)
        }
        "read" => {
            let maxChars = args
                .get("maxChars")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(24_000);
            if let Some(slug) = args.get("paperSlug").and_then(Value::as_str) {
                let startPage = args.get("startPage").and_then(Value::as_u64).map(|v| v as u32);
                let endPage = args.get("endPage").and_then(Value::as_u64).map(|v| v as u32);
                let text = readPaperMarkdownSegment(&workspace, slug, startPage, endPage, maxChars)?;
                Ok(json!({
                    "paperSlug": slug,
                    "startPage": startPage,
                    "endPage": endPage,
                    "content": text,
                }))
            } else if let Some(rawPath) = args.get("relPath").and_then(Value::as_str) {
                let relPath = workspaceRelativePath(&workspace, rawPath)?;
                if relPath.is_empty() {
                    return Err(ScienceError::bad(
                        "relPath 指向工作区根目录；请给出文件路径，或用 list 浏览目录",
                    ));
                }
                let startLine = args.get("startLine").and_then(Value::as_u64).map(|v| v as u32);
                let endLine = args.get("endLine").and_then(Value::as_u64).map(|v| v as u32);
                let text =
                    readWorkspaceMarkdownFile(&workspace, &relPath, startLine, endLine, maxChars)?;
                Ok(json!({
                    "relPath": relPath,
                    "startLine": startLine,
                    "endLine": endLine,
                    "content": text,
                }))
            } else {
                Err(ScienceError::bad("read 操作必须提供 paperSlug 或 relPath"))
            }
        }
        "list" => {
            let dir = match args.get("relPath").and_then(Value::as_str) {
                Some(raw) => workspaceRelativePath(&workspace, raw)?,
                None => String::new(),
            };
            Ok(serde_json::to_value(listWorkspaceDir(&workspace, &dir)?)?)
        }
        "saveCard" => {
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .ok_or_else(|| ScienceError::bad("saveCard 必须提供 title"))?;
            let citedPapers = args
                .get("citedPapers")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let req = SaveKnowledgeCardRequest {
                title: title.to_owned(),
                cardSlug: args.get("cardSlug").and_then(Value::as_str).map(str::to_owned),
                content: args.get("content").and_then(Value::as_str).map(str::to_owned),
                sourceSessionId: args
                    .get("sourceSessionId")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                sourceEntryId: args
                    .get("sourceEntryId")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                citedPapers,
            };
            let res = saveKnowledgeCard(&workspace, ctx.clientId.as_deref(), req)?;
            Ok(serde_json::to_value(res)?)
        }
        "importPaper" => {
            let source = if let Some(doi) = args.get("doi").and_then(Value::as_str) {
                PaperImportSource::Doi(doi.to_owned())
            } else if let Some(arxivId) = args.get("arxivId").and_then(Value::as_str) {
                PaperImportSource::ArxivId(arxivId.to_owned())
            } else if let Some(itemKey) = args.get("zoteroItemKey").and_then(Value::as_str) {
                PaperImportSource::Zotero {
                    zoteroDir: args
                        .get("zoteroDataDir")
                        .and_then(Value::as_str)
                        .map(PathBuf::from)
                        .or_else(|| ctx.zoteroDirOverride.clone()),
                    itemKey: itemKey.to_owned(),
                    attachmentKey: args
                        .get("zoteroAttachmentKey")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }
            } else if let Some(localPdf) = args.get("localPdfPath").and_then(Value::as_str) {
                PaperImportSource::LocalPdf {
                    pdfPath: PathBuf::from(localPdf),
                    title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                    doi: args.get("doi").and_then(Value::as_str).map(str::to_owned),
                }
            } else if let Some(slug) = args.get("paperSlug").and_then(Value::as_str) {
                PaperImportSource::ExistingPaper {
                    paperSlug: slug.to_owned(),
                }
            } else {
                return Err(ScienceError::bad(
                    "importPaper 必须提供 doi、arxivId、zoteroItemKey、localPdfPath 或 paperSlug 之一",
                ));
            };

            let ocrMode = args
                .get("ocrMode")
                .and_then(Value::as_str)
                .and_then(OcrMode::fromStr)
                .unwrap_or(OcrMode::TextLayer);
            let options = ImportPaperOptions {
                ocrMode,
                visionModelId: args
                    .get("visionModelId")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| ctx.visionModelId.clone()),
                visionCustomProviderId: ctx.visionCustomProviderId.clone(),
                systemOcrBin: ctx.systemOcrBin.clone(),
                ocrLanguage: args.get("language").and_then(Value::as_str).map(str::to_owned),
                startPage: args.get("startPage").and_then(Value::as_u64).map(|v| v as u32),
                endPage: args.get("endPage").and_then(Value::as_u64).map(|v| v as u32),
                concurrency: args
                    .get("concurrency")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize),
                forceReocr: args
                    .get("forceReocr")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                copyPdfToWorkspace: args
                    .get("copyPdf")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            };
            let res = importPaperIntoWorkspace(
                &workspace,
                ctx.clientId.as_deref(),
                source,
                options,
                PaperImportServices {
                    outbound: Some(&ctx.outbound),
                    visionClient: ctx.visionClient.as_deref(),
                    progress: None,
                },
                cancel,
            )
            .await?;
            Ok(serde_json::to_value(res)?)
        }
        other => Err(ScienceError::bad(format!("未知 scienceKnowledge 操作：{other}"))),
    }
}

async fn execRunScienceFigure(
    ctx: &ScienceToolContext,
    mode: ToolCatalogMode,
    args: &Value,
    cancel: &CancellationToken,
) -> ScienceResult<Value> {
    let workspace = resolveTargetWorkspace(ctx, mode, args)?;
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("run");

    match action {
        "list" => {
            let figs = listFigures(&workspace)?;
            Ok(json!({ "figures": figs }))
        }
        "inspect" => {
            let figId = args
                .get("figId")
                .and_then(Value::as_str)
                .ok_or_else(|| ScienceError::bad("inspect 操作必须提供 figId"))?;
            let version = args.get("version").and_then(Value::as_str);
            let compareAgainst = args.get("compareAgainst").and_then(Value::as_str);
            let res = inspectFigure(&workspace, figId, version, compareAgainst)?;
            Ok(serde_json::to_value(res)?)
        }
        "rollback" => {
            let figId = args
                .get("figId")
                .and_then(Value::as_str)
                .ok_or_else(|| ScienceError::bad("rollback 操作必须提供 figId"))?;
            let targetVersion = args
                .get("targetVersion")
                .and_then(Value::as_str)
                .ok_or_else(|| ScienceError::bad("rollback 操作必须提供 targetVersion"))?;
            let rbMode = args
                .get("mode")
                .and_then(Value::as_str)
                .and_then(RollbackMode::fromStr)
                .ok_or_else(|| ScienceError::bad("rollback 操作必须提供 mode（pointer | rerun）"))?;
            let manifest = rollbackFigure(
                &workspace,
                ctx.clientId.as_deref(),
                RollbackFigureRequest {
                    figId: figId.to_owned(),
                    targetVersion: targetVersion.to_owned(),
                    mode: rbMode,
                    summary: args.get("summary").and_then(Value::as_str).map(str::to_owned),
                    sessionId: args.get("sessionId").and_then(Value::as_str).map(str::to_owned),
                    entryId: args.get("entryId").and_then(Value::as_str).map(str::to_owned),
                    timeoutSecs: args.get("timeoutSecs").and_then(Value::as_u64),
                },
                cancel,
            )
            .await?;
            Ok(serde_json::to_value(manifest)?)
        }
        "run" => {
            let figId = args
                .get("figId")
                .and_then(Value::as_str)
                .ok_or_else(|| ScienceError::bad("run 操作必须提供 figId"))?;
            let script = args
                .get("script")
                .and_then(Value::as_str)
                .ok_or_else(|| ScienceError::bad("run 操作必须提供 script"))?;
            let language = args
                .get("language")
                .and_then(Value::as_str)
                .and_then(FigureLanguage::fromStr)
                .unwrap_or(FigureLanguage::Python);
            let inputFiles = args
                .get("inputFiles")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();

            let rec = runScienceFigure(
                &workspace,
                ctx.clientId.as_deref(),
                RunScienceFigureRequest {
                    figId: figId.to_owned(),
                    title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                    language,
                    script: script.to_owned(),
                    inputFiles,
                    snapshotInputs: args
                        .get("snapshotInputs")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    timeoutSecs: args.get("timeoutSecs").and_then(Value::as_u64),
                    summary: args.get("summary").and_then(Value::as_str).map(str::to_owned),
                    sessionId: args.get("sessionId").and_then(Value::as_str).map(str::to_owned),
                    entryId: args.get("entryId").and_then(Value::as_str).map(str::to_owned),
                    derivedFrom: None,
                },
                cancel,
            )
            .await?;
            Ok(serde_json::to_value(rec)?)
        }
        other => Err(ScienceError::bad(format!("未知 runScienceFigure 操作：{other}"))),
    }
}

async fn execOpenInScience(
    ctx: &ScienceToolContext,
    args: &Value,
    cancel: &CancellationToken,
) -> ScienceResult<Value> {
    let rawDir = args
        .get("directory")
        .and_then(Value::as_str)
        .ok_or_else(|| ScienceError::bad("缺少 directory 参数"))?;
    let directory = authorizeDirectory(ctx, rawDir)?;
    let snapshot = openScienceProject(&ctx.dataRoot, &directory)?;
    if let Some(opener) = &ctx.openWorkspaceHandler {
        opener
            .openWorkspace(&directory, &snapshot.project.projectId, cancel)
            .await?;
    }
    Ok(json!({
        "directory": snapshot.project.directory,
        "projectId": snapshot.project.projectId,
        "name": snapshot.project.name,
        "topic": snapshot.project.topic,
        "paperCount": snapshot.project.paperCount,
        "knowledgeCount": snapshot.project.knowledgeCount,
        "figureCount": snapshot.project.figureCount,
        "manuscriptCount": snapshot.project.manuscriptCount,
    }))
}

async fn execScienceOcrWorkflow(
    ctx: &ScienceToolContext,
    mode: ToolCatalogMode,
    args: &Value,
    cancel: &CancellationToken,
) -> ScienceResult<Value> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| ScienceError::bad("缺少 action 参数"))?;
    if action == "status" {
        let status = probeSystemOcr(ctx.systemOcrBin.as_deref()).await;
        return Ok(serde_json::to_value(status)?);
    }
    let workspace = resolveTargetWorkspace(ctx, mode, args)?;
    match action {
        "list" => {
            let items = listOcrWorkflows(&workspace)?;
            Ok(json!({ "workflows": items }))
        }
        "read" => {
            let id = args
                .get("workflowId")
                .and_then(Value::as_str)
                .ok_or_else(|| ScienceError::bad("read 操作必须提供 workflowId"))?;
            let rec = loadOcrWorkflow(&workspace, id)?;
            Ok(serde_json::to_value(rec)?)
        }
        "export" => {
            let id = args
                .get("workflowId")
                .and_then(Value::as_str)
                .ok_or_else(|| ScienceError::bad("export 操作必须提供 workflowId"))?;
            let version = args
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("consensus")
                .to_owned();
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("manuscript")
                .to_owned();
            let slug = args.get("slug").and_then(Value::as_str).map(str::to_owned);
            let res = applyOcrWorkflowAction(
                &workspace,
                ctx.clientId.as_deref(),
                id,
                OcrWorkflowApplyAction::Export {
                    version,
                    target,
                    slug,
                },
            )?;
            Ok(serde_json::to_value(res)?)
        }
        "run" => {
            let sourceKind = match args.get("sourceKind").and_then(Value::as_str).unwrap_or("paper") {
                "paper" => WorkflowSourceKind::Paper,
                "markdown" => WorkflowSourceKind::Markdown,
                "pdf" => WorkflowSourceKind::Pdf,
                "text" => WorkflowSourceKind::Text,
                other => return Err(ScienceError::bad(format!("不支持的 sourceKind：{other}"))),
            };
            let runSystemOcr = args
                .get("runSystemOcr")
                .and_then(Value::as_bool)
                .unwrap_or(
                    cfg!(not(target_os = "linux"))
                        && matches!(sourceKind, WorkflowSourceKind::Paper | WorkflowSourceKind::Pdf),
                );
            let runMultimodalProofread = args
                .get("runMultimodalProofread")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let runThreePassReview = args
                .get("runThreePassReview")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let defaultRoles = ["一审·校勘忠实", "二审·遣词逻辑", "三审·终审统一"];
            let seats = args
                .get("threePassSeats")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .enumerate()
                        .filter_map(|(i, item)| {
                            let obj = item.as_object()?;
                            let modelId = obj.get("modelId")?.as_str()?.trim().to_owned();
                            if modelId.is_empty() {
                                return None;
                            }
                            let seatId = obj
                                .get("seatId")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                                .unwrap_or_else(|| format!("pass{}", i + 1));
                            let role = obj
                                .get("role")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                                .unwrap_or_else(|| {
                                    defaultRoles.get(i).copied().unwrap_or("审校席位").to_owned()
                                });
                            let customProviderId = obj
                                .get("customProviderId")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            Some(ThreePassSeatConfig {
                                seatId,
                                role,
                                modelId,
                                customProviderId,
                                thinkingLevel: None,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let consensusRule = match args.get("consensusRule").and_then(Value::as_str) {
                Some("unanimous") => ConsensusRule::Unanimous,
                _ => ConsensusRule::Majority,
            };
            let visionModelId = args
                .get("visionModelId")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| ctx.visionModelId.clone());
            let visionCustomProviderId = args
                .get("visionCustomProviderId")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| ctx.visionCustomProviderId.clone());

            let rec = runOcrWorkflow(
                &workspace,
                ctx.clientId.as_deref(),
                OcrWorkflowRunRequest {
                    workflowId: args.get("workflowId").and_then(Value::as_str).map(str::to_owned),
                    title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                    sourceKind,
                    paperSlug: args.get("paperSlug").and_then(Value::as_str).map(str::to_owned),
                    relativePath: args.get("relativePath").and_then(Value::as_str).map(str::to_owned),
                    localPdfPath: None,
                    baseText: args.get("baseText").and_then(Value::as_str).map(str::to_owned),
                    startPage: args.get("startPage").and_then(Value::as_u64).map(|v| v as u32),
                    endPage: args.get("endPage").and_then(Value::as_u64).map(|v| v as u32),
                    language: args.get("language").and_then(Value::as_str).map(str::to_owned),
                    runSystemOcr,
                    writePaperFulltext: false,
                    runMultimodalProofread,
                    visionModelId,
                    visionCustomProviderId,
                    runThreePassReview,
                    threePassSeats: seats,
                    consensusRule,
                    useProofreadBase: true,
                },
                OcrWorkflowServices {
                    systemOcrBin: ctx.systemOcrBin.as_deref(),
                    vision: ctx.visionClient.as_deref(),
                    chat: ctx.chatClient.as_deref(),
                },
                None,
                cancel,
            )
            .await?;
            Ok(serde_json::to_value(rec)?)
        }
        other => Err(ScienceError::bad(format!("未知 scienceOcrWorkflow 操作：{other}"))),
    }
}

/// scienceManuscript 的 path：先化成工作区相对路径，不在 manuscript/、knowledge/ 下时指明该用哪个工具。
fn manuscriptToolPath(workspace: &Path, raw: &str) -> ScienceResult<String> {
    let rel = workspaceRelativePath(workspace, raw)?;
    if !matches!(rel.split('/').next(), Some("manuscript" | "knowledge")) {
        return Err(ScienceError::bad(format!(
            "scienceManuscript 只处理 manuscript/ 与 knowledge/ 下的文稿（收到 {}）；读取工作区里的其他文本文件请用 scienceKnowledge 的 read（relPath），浏览目录用 list",
            raw.trim()
        )));
    }
    Ok(rel)
}

async fn execScienceManuscript(
    ctx: &ScienceToolContext,
    mode: ToolCatalogMode,
    args: &Value,
    cancel: &CancellationToken,
) -> ScienceResult<Value> {
    if cancel.is_cancelled() {
        return Err(ScienceError::cancelled());
    }
    let workspace = resolveTargetWorkspace(ctx, mode, args)?;
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| ScienceError::bad("缺少 scienceManuscript action 参数"))?;

    match action {
        "read" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ScienceError::bad("read 操作缺少 path 参数"))?;
            let path = manuscriptToolPath(&workspace, path)?;
            let startLine = args.get("startLine").and_then(Value::as_u64).map(|n| n as usize);
            let endLine = args.get("endLine").and_then(Value::as_u64).map(|n| n as usize);
            let heading = args.get("heading").and_then(Value::as_str).map(str::to_owned);
            let res = tokio::task::spawn_blocking(move || {
                readManuscriptDoc(&workspace, &path, startLine, endLine, heading.as_deref())
            })
            .await
            .map_err(|_| ScienceError::bad("读取文稿后台任务中断"))??;
            if cancel.is_cancelled() {
                return Err(ScienceError::cancelled());
            }
            Ok(serde_json::to_value(res)?)
        }
        "listSuggestions" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ScienceError::bad("listSuggestions 操作缺少 path 参数"))?;
            let path = manuscriptToolPath(&workspace, path)?;
            let includeResolved = args
                .get("includeResolved")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let res = listManuscriptSuggestions(&workspace, &path, includeResolved)?;
            Ok(serde_json::to_value(res)?)
        }
        "proposeEdit" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ScienceError::bad("proposeEdit 操作缺少 path 参数"))?;
            let path = manuscriptToolPath(&workspace, path)?;
            let editsVal = args
                .get("edits")
                .cloned()
                .ok_or_else(|| ScienceError::bad("proposeEdit 操作缺少 edits 参数"))?;
            let edits: Vec<ProposedHunkInput> = serde_json::from_value(editsVal)?;
            let defaultSource = match mode {
                ToolCatalogMode::Mcp => Some("mcp"),
                ToolCatalogMode::BotGroup => Some("bot"),
                ToolCatalogMode::ScienceWorkspace => Some("chat"),
            };
            let source = args
                .get("source")
                .and_then(Value::as_str)
                .or(defaultSource)
                .map(str::to_owned);
            let sessionId = args.get("sessionId").and_then(Value::as_str).map(str::to_owned);
            let clientId = ctx.clientId.clone();
            let res = tokio::task::spawn_blocking(move || {
                proposeManuscriptEdit(
                    &workspace,
                    clientId.as_deref(),
                    &path,
                    edits,
                    source.as_deref(),
                    sessionId.as_deref(),
                )
            })
            .await
            .map_err(|_| ScienceError::bad("提交文稿建议后台任务中断"))??;
            if cancel.is_cancelled() {
                return Err(ScienceError::cancelled());
            }
            Ok(serde_json::to_value(res)?)
        }
        "create" => {
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ScienceError::bad("create 操作缺少 title 参数"))?;
            let slug = args.get("slug").and_then(Value::as_str);
            let content = args.get("content").and_then(Value::as_str);
            let res = createManuscriptDoc(
                &workspace,
                ctx.clientId.as_deref(),
                title,
                slug,
                content,
            )?;
            Ok(serde_json::to_value(res)?)
        }
        other => Err(ScienceError::bad(format!("未知 scienceManuscript 操作：{other}"))),
    }
}
