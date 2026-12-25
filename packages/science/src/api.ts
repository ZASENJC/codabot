import { clientApi } from "@coda/contracts/clientApi";
import type { ScienceSeat } from "@coda/contracts/clientPolicy";
import axios from "axios";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { TrajectoryLane } from "@coda/contracts/agent/toolCalls";
import { tryUseScienceHost } from "./host";
import type { DiffLine, LiteratureSource } from "./presets";
import type { ScienceQuote } from "./quote";

const scienceHeaders = { "x-coda-workspace": "1" } as const;

function resolveLeaseClientId(): string | undefined {
  const fromHost = tryUseScienceHost()?.clientId?.();
  if (fromHost) return fromHost;
  try {
    return typeof sessionStorage !== "undefined" ? (sessionStorage.getItem("coda.leaseClientId") || undefined) : undefined;
  } catch {
    return undefined;
  }
}

function buildScienceHeaders(extra?: Record<string, string>): Record<string, string> {
  const leaseClientId = resolveLeaseClientId();
  return {
    ...scienceHeaders,
    ...(leaseClientId ? { "x-coda-lease": leaseClientId } : {}),
    ...extra,
  };
}

export type ApiEnvelope<T> = {
  code: number;
  data: T;
  message: string;
};

export type PaperParseStatus = "ready" | "ocrRunning" | "metadataOnly";

export type ScienceProjectSummary = {
  directory: string;
  title: string;
  name?: string;
  projectId?: string;
  topicSeed?: string;
  literatureCount: number;
  knowledgeCount: number;
  figureCount: number;
  manuscriptCount?: number;
  updatedAt: number | string;
  missing?: boolean;
};

export type CreateScienceProjectRequest = {
  directory: string;
  parentDirectory?: string;
  title: string;
  topicSeed?: string;
};

export type SciencePaperOcrProgress = {
  currentPage: number;
  totalPages: number;
  status: "running" | "completed" | "failed" | "cancelled";
  error?: string;
};

export type SciencePaper = {
  slug: string;
  citeKey?: string;
  title: string;
  authors: string[];
  year?: number;
  venue?: string;
  doi?: string;
  arxivId?: string;
  pmid?: string;
  pmcid?: string;
  openAlexId?: string;
  sourceType: LiteratureSource | "zotero" | "localPdf" | "manual";
  abstractText?: string;
  parseStatus: PaperParseStatus;
  hasPdf: boolean;
  pdfHash?: string;
  pageCount?: number;
  ocrProgress?: SciencePaperOcrProgress;
  addedAt?: string;
};

export type RoundtableSeatMeta = {
  seatId?: string;
  roleName: string;
  modelId: string;
  thinkingLevel?: ThinkingLevel;
};

export type ScienceMarkdownItem = {
  path: string;
  slug: string;
  title: string;
  kind: "knowledge" | "manuscript";
  format?: string;
  readOnlyOriginal?: boolean;
  nativeRich?: boolean;
  /** 左栏「其他文件」里的用户文件：只读预览，不参与编辑、固定、修改建议与三审三校。 */
  workspaceFile?: boolean;
  updatedAt?: number | string;
  createdAt?: string;
  citedPapers?: string[];
  sourceSessionId?: string;
  sourceEntryId?: string;
  seats?: RoundtableSeatMeta[];
  voteSummary?: string;
};

export type ManuscriptEditMode = "text" | "nativeRich" | "ole2Upgrade" | "readOnly";

export type ManuscriptExportFormat =
  | "docx"
  | "docxTrackChanges"
  | "doc"
  | "rtf"
  | "html"
  | "tex"
  | "md"
  | "txt";

export type SuggestionStatus = "pending" | "accepted" | "rejected";

export type ManuscriptSuggestion = {
  id: string;
  path: string;
  baseRevision: string;
  originalText: string;
  replacement: string;
  contextBefore?: string;
  contextAfter?: string;
  rationale: string;
  category?: string;
  source?: string;
  sessionId?: string;
  status: SuggestionStatus;
  createdAt: string;
  resolvedAt?: string;
  anchorStatus: "matched" | "drifted";
};

export type ManuscriptSuggestionsResponse = {
  path: string;
  revision: string;
  pendingCount: number;
  suggestions: ManuscriptSuggestion[];
};

export type ResolveManuscriptSuggestionsResponse = {
  path: string;
  updatedIds: string[];
  pendingCount: number;
};

export type SciencePaperExcerpt = {
  slug: string;
  citeKey: string;
  title: string;
  authors: string[];
  year?: number;
  venue?: string;
  doi?: string;
  parseStatus: PaperParseStatus;
  hasPdf: boolean;
  hasFulltext: boolean;
  page?: number;
  pageEnd?: number;
  totalPages: number;
  matchedPage: boolean;
  excerpt: string;
};

export type FigureIntegrityDetail = {
  path: string;
  expectedSha256: string;
  actualSha256?: string;
  status: "verified" | "modified" | "missing";
  bytes?: number;
};

export type FigureIntegrityStatus = {
  status: "verified" | "modified" | "missing";
  checkedAt?: string;
  details?: FigureIntegrityDetail[];
};

export type ScienceFigureSummary = {
  figId: string;
  title: string;
  currentVersion: string;
  versionCount: number;
  integrityStatus: "verified" | "modified" | "missing";
  updatedAt?: string;
};

export type FigureVersionRecord = {
  version: string;
  createdAt: string;
  summary?: string;
  sessionId?: string;
  entryId?: string;
  interpreter?: string;
  packages?: Record<string, string> | string[];
  scriptPath?: string;
  scriptLanguage?: string;
  scriptContent?: string;
  svgFile?: string;
  previewFile?: string;
  pdfFile?: string;
  integrity?: FigureIntegrityStatus;
  inputs?: Array<{ path: string; sha256: string; bytes?: number }>;
};

export type FigureDetail = {
  figId: string;
  title: string;
  currentVersion: string;
  versions: FigureVersionRecord[];
  integrity: FigureIntegrityStatus;
  baseVersion?: string;
  targetVersion?: string;
  scriptDiff?: DiffLine[];
  scriptContent?: string;
};

export type WorkspaceFileEntry = {
  name: string;
  relPath: string;
  kind: "dir" | "file";
  size?: number;
};

export type WorkspaceFileListing = {
  path: string;
  entries: WorkspaceFileEntry[];
  truncated: boolean;
};

export type ScienceWorkspaceTree = {
  directory: string;
  title: string;
  literature: SciencePaper[];
  knowledge: ScienceMarkdownItem[];
  figures: ScienceFigureSummary[];
  manuscripts: ScienceMarkdownItem[];
};

export type ZoteroStatus = {
  detected: boolean;
  dataDir?: string;
  localApiAvailable?: boolean;
  collectionCount?: number;
  itemCount?: number;
  message?: string;
};

export type ZoteroCollection = {
  key: string;
  name: string;
  parentKey?: string | null;
  itemCount?: number;
};

export type ZoteroItem = {
  key: string;
  title: string;
  authors: string[];
  year?: number;
  venue?: string;
  doi?: string;
  itemType?: string;
  hasPdf: boolean;
  pdfPath?: string;
  pdfName?: string;
  abstractText?: string;
  tags?: string[];
};

export type PublicLiteratureItem = {
  id: string;
  source: LiteratureSource;
  title: string;
  authors: string[];
  year?: number;
  publishedAt?: string;
  venue?: string;
  category?: string;
  doi?: string;
  arxivId?: string;
  pmid?: string;
  pmcid?: string;
  openAlexId?: string;
  citedByCount?: number;
  abstractText?: string;
  isOpenAccess?: boolean;
  oaUrl?: string;
  landingUrl?: string;
};

export type LiteratureFeedRequest = {
  source: LiteratureSource;
  category?: string;
  journal?: string;
  query?: string;
  cursor?: string;
  limit?: number;
  directory?: string;
};

export type LiteratureFeedResponse = {
  items: PublicLiteratureItem[];
  nextCursor?: string;
  total?: number;
};

export type LiteratureSearchRequest = {
  sources: LiteratureSource[];
  query: string;
  category?: string;
  yearFrom?: number;
  yearTo?: number;
  limit?: number;
  openAccessOnly?: boolean;
};

export type ImportLiteratureRequest = {
  directory: string;
  source: "public" | "zotero" | "localPdf";
  item?: PublicLiteratureItem;
  zoteroKey?: string;
  zoteroDataDir?: string;
  localPdfPath?: string;
  runOcr?: boolean;
  ocrMode?: "textLayer" | "system" | "vision" | "none";
  language?: string;
  visionModelId?: string;
};

export type OcrCapabilitiesResponse = {
  platform: string;
  canConfigure: boolean;
  systemOcr: {
    supported: boolean;
    engine: string;
    platform: string;
    label: string;
    languages: string[];
    reason?: string;
  };
  config: {
    engine: "system" | "vision";
    language: string;
    proofreadEnabled: boolean;
    visionModelId?: string;
    visionCustomProviderId?: string;
    threePassEnabled: boolean;
    consensusRule: "majority" | "unanimous";
    threePassSeats: Array<{
      seatId: string;
      role: string;
      modelId: string;
      customProviderId?: string;
    }>;
  };
};

export type ProofreadAnnotation = {
  id: string;
  page: number;
  severity: "red" | "yellow";
  category: string;
  quote: string;
  suggestion: string;
  reason: string;
  status: "pending" | "accepted" | "rejected";
};

export type ThreePassSeatConfig = {
  seatId: string;
  role: string;
  modelId: string;
  customProviderId?: string;
  thinkingLevel?: ThinkingLevel;
};

export type ThreePassVote = {
  seatId: string;
  role: string;
  modelId: string;
  approve: boolean;
  reason: string;
};

export type ThreePassProposal = {
  id: string;
  proposedBySeatId: string;
  proposedByRole: string;
  severity: "red" | "yellow";
  quote: string;
  proposed: string;
  reason: string;
  votes: ThreePassVote[];
  approveCount: number;
  rejectCount: number;
  verdict: "unanimous" | "majority" | "contested";
  applied: boolean;
};

export type ThreePassResult = {
  consensusRule: "majority" | "unanimous";
  seats: ThreePassSeatConfig[];
  baseTextUsed: string;
  proposals: ThreePassProposal[];
  consensusText: string;
  totalProposals: number;
  unanimousCount: number;
  majorityCount: number;
  contestedCount: number;
  appliedCount: number;
  completedAt: string;
};

export type OcrWorkflowWarning = {
  stage: string;
  code: string;
  message: string;
};

export type OcrWorkflowRecord = {
  workflowId: string;
  title: string;
  sourceKind: "paper" | "markdown" | "pdf" | "text";
  paperSlug?: string;
  relativePath?: string;
  language: string;
  baseText: string;
  pages: Array<{ page: number; text: string; confidence: number; imageRelPath?: string }>;
  systemOcrStatus: string;
  proofreadStatus: string;
  proofreadModelId?: string;
  annotations: ProofreadAnnotation[];
  proofreadText: string;
  threePassStatus: string;
  threePass?: ThreePassResult;
  warnings: OcrWorkflowWarning[];
  createdAt: string;
  updatedAt: string;
};

export type OcrWorkflowSummary = {
  workflowId: string;
  title: string;
  sourceKind: "paper" | "markdown" | "pdf" | "text";
  paperSlug?: string;
  relativePath?: string;
  pageCount: number;
  redCount: number;
  yellowCount: number;
  threePassAppliedCount: number;
  systemOcrStatus: string;
  proofreadStatus: string;
  threePassStatus: string;
  updatedAt: string;
};

export type OcrWorkflowStreamEvent =
  | { type: "stage"; workflowId: string; stage: string; status: string; message: string }
  | { type: "warning"; workflowId: string; stage: string; code: string; message: string }
  | { type: "systemOcrDone"; workflowId: string; pageCount: number; charCount: number }
  | { type: "proofreadProgress"; workflowId: string; completed: number; total: number; foundSoFar: number }
  | { type: "threePassPhase"; workflowId: string; phase: string; message: string }
  | { type: "done"; workflow: OcrWorkflowRecord }
  | { type: "error"; code?: string; message: string };

export function isAbortError(error: unknown): boolean {
  if (!error) return false;
  if (axios.isCancel(error)) return true;
  if (typeof error === "object") {
    const e = error as { name?: string; code?: string };
    if (e.name === "AbortError" || e.name === "CanceledError" || e.code === "ERR_CANCELED") {
      return true;
    }
  }
  return false;
}

export type TopicRadarConfig = {
  directory: string;
  keywords: string[];
  sources: LiteratureSource[];
  categories: string[];
  lastCheckedAt?: string;
};

export type PinnedReference = {
  kind: "paper" | "knowledge" | "manuscript";
  id: string;
  title: string;
  path?: string;
  slug?: string;
};

export type RoundtableOpeningMode = "parallel" | "sequential";

export type RoundtableSeatStage = "blind" | "revise" | "review";

export type RoundtableStage = RoundtableSeatStage | "synthesis";

export type RoundtableWorkflowConfig = {
  openingMode: RoundtableOpeningMode;
  enablePeerReview: boolean;
  enableSynthesis: boolean;
  maxIterations: number;
  stopOnConsensus: boolean;
  workflowInstructions?: string;
};

export type RoundtableSeatConfig = ScienceSeat & {
  thinkingLevel: ThinkingLevel;
};

export type RoundtableModeratorConfig = {
  modelId: string;
  thinkingLevel: ThinkingLevel;
};

export type RoundtableVote = "approve" | "reserve" | "reject";

export type PeerVoteItem = {
  targetAlias: string;
  targetSeatId: string | null;
  stance: "approve" | "reserve" | "oppose";
  reason: string;
};

export type RoundtableSeatState = {
  seatId: string;
  roleName: string;
  modelId: string;
  modelLabel?: string;
  thinkingLevel: ThinkingLevel;
  status: "pending" | "thinking" | "streaming" | "done" | "error" | "cancelled";
  thinking: string;
  thinkingDuration?: number;
  thinkingCollapsed?: boolean;
  content: string;
  error?: string | null;
  reviewTargetLabel?: string | null;
  reviewThinking?: string | null;
  reviewContent?: string | null;
  vote?: RoundtableVote | null;
  voteReason?: string | null;
  votes?: PeerVoteItem[];
};

export type RoundtableModeratorState = {
  modelId: string;
  modelLabel?: string;
  thinkingLevel: ThinkingLevel;
  status: "pending" | "thinking" | "streaming" | "done" | "skipped" | "error" | "cancelled";
  thinking: string;
  thinkingCollapsed?: boolean;
  content: string;
  consensus?: string[] | null;
  divergences?: Array<{ topic: string; positions: string[]; assessment?: string | null }> | null;
  openQuestions?: string[] | null;
  error?: string | null;
};

export type RoundtableIterationTurn = {
  iteration: number;
  consensusReached: boolean;
  seats: RoundtableSeatState[];
};

export type RoundtableSteerItem = {
  id: string;
  content: string;
  quotes?: ScienceQuote[];
  targetSeatId?: string | null;
  targetSeatName?: string | null;
  createdAt: string;
};

export type RoundtableFollowUpItem = {
  id: string;
  prompt: string;
  quotes?: ScienceQuote[];
  targetSeatId: string;
  targetSeatName: string;
  modelId: string;
  thinkingLevel: ThinkingLevel;
  status: "streaming" | "done" | "error" | "cancelled";
  thinking: string;
  thinkingCollapsed?: boolean;
  content: string;
  error?: string | null;
  createdAt: string;
};

export type RoundtableTurnData = {
  roundId: string;
  entryId?: string | null;
  status: "blind" | "revise" | "review" | "synthesis" | "done" | "cancelled" | "error";
  openingMode?: RoundtableOpeningMode;
  enablePeerReview: boolean;
  enableSynthesis?: boolean;
  maxIterations?: number;
  stopOnConsensus?: boolean;
  workflowInstructions?: string | null;
  completedIterations?: number;
  converged?: boolean;
  currentIteration?: number;
  iterations?: RoundtableIterationTurn[];
  seats: RoundtableSeatState[];
  moderator: RoundtableModeratorState;
  steers: RoundtableSteerItem[];
  followUps: RoundtableFollowUpItem[];
  error?: string | null;
};

export type ScienceChatApprovalRequest = {
  title?: string;
  header?: string;
  question?: string;
  options?: string[];
  permission?: boolean;
};

export type ScienceChatApprovalEvent = {
  toolCallId: string;
  request: ScienceChatApprovalRequest;
};

export type ScienceToolCall = {
  id: string;
  name: string;
  status: "running" | "awaitingApproval" | "success" | "error" | "interrupted";
  args?: unknown;
  result?: unknown;
  /** 后端依据科研工具与 action 判定的真实轨迹轨道。 */
  lane?: TrajectoryLane;
  /** 后端记录的开始时间戳（Unix ms）。 */
  startedAt?: number;
  /** 后端记录的执行耗时（ms）。 */
  durationMs?: number;
  approval?: {
    toolCallId: string;
    request: ScienceChatApprovalRequest;
    submitting?: string;
  };
};

export type ScienceMessagePart =
  | {
    id: string;
    type: "thinking";
    content: string;
    startedAt?: number;
    durationMs?: number;
    collapsed?: boolean;
  }
  | {
    id: string;
    type: "text";
    content: string;
  }
  | {
    id: string;
    type: "tool";
    tool: ScienceToolCall;
    startedAt?: number;
    durationMs?: number;
  };

export type ScienceChatMessage = {
  id: string;
  entryId?: string;
  role: "user" | "assistant" | "roundtable";
  content: string;
  thinking?: string;
  thinkingDuration?: number;
  thinkingCollapsed?: boolean;
  tools?: ScienceToolCall[];
  /** 真实按时间序交错的思考 / 工具 / 正文部件（新消息实时记录并持久化；旧历史缺省时由前端兼容组装）。 */
  parts?: ScienceMessagePart[];
  modelId?: string;
  modelLabel?: string;
  thinkingLevel?: ThinkingLevel;
  pinnedRefs?: PinnedReference[];
  quotes?: ScienceQuote[];
  roundtable?: RoundtableTurnData;
  streaming?: boolean;
  cancelled?: boolean;
  error?: string;
  createdAt: string;
};

export type ScienceSessionSummary = {
  sessionId: string;
  title: string;
  mode?: "single" | "roundtable";
  updatedAt: string | number;
  messageCount?: number;
  archived?: boolean;
  archivedAt?: string;
};

export type ScienceChatStreamEvent =
  | { type: "session"; sessionId: string }
  | { type: "entry"; entryId: string; role?: string }
  | { type: "thinking"; blockId?: string; delta?: string; content?: string; startedAt?: number; durationMs?: number; done?: boolean }
  | { type: "text"; blockId?: string; delta?: string; content?: string; done?: boolean }
  | { type: "tool"; blockId?: string; tool: ScienceToolCall }
  | { type: "approval"; approval: ScienceChatApprovalEvent }
  | { type: "error"; message: string; code?: string }
  | { type: "done"; cancelled?: boolean; entryId?: string };

export type RoundtableStreamEvent =
  | { type: "session"; sessionId: string }
  | {
    type: "roundStarted";
    roundId: string;
    entryId?: string;
    openingMode?: RoundtableOpeningMode;
    enablePeerReview?: boolean;
    enableSynthesis?: boolean;
    maxIterations?: number;
    stopOnConsensus?: boolean;
  }
  | {
    type: "stageChanged";
    stage: RoundtableStage;
    iteration?: number;
    maxIterations?: number;
  }
  | {
    type: "seatThinking";
    seatId: string;
    delta?: string;
    content?: string;
    stage?: RoundtableSeatStage;
    iteration?: number;
    done?: boolean;
  }
  | {
    type: "seatText";
    seatId: string;
    delta?: string;
    content?: string;
    stage?: RoundtableSeatStage;
    iteration?: number;
    targetLabel?: string | null;
    done?: boolean;
  }
  | {
    type: "seatVote";
    seatId: string;
    vote: RoundtableVote;
    reason?: string | null;
    iteration?: number;
    votes?: PeerVoteItem[];
  }
  | {
    type: "seatStatus";
    seatId: string;
    status: RoundtableSeatState["status"];
    stage?: RoundtableSeatStage;
    iteration?: number;
    error?: string;
  }
  | {
    type: "iterationCompleted";
    iteration: number;
    maxIterations: number;
    consensusReached: boolean;
    willContinue: boolean;
  }
  | { type: "moderatorThinking"; delta?: string; content?: string; done?: boolean }
  | { type: "moderatorText"; delta?: string; content?: string; done?: boolean }
  | {
    type: "moderatorStructured";
    consensus?: string[] | null;
    divergences?: Array<{ topic: string; positions: string[]; assessment?: string | null }> | null;
    openQuestions?: string[] | null;
  }
  | { type: "steerAccepted"; id: string; content: string; targetSeatId?: string | null; targetSeatName?: string | null; createdAt?: string }
  | { type: "followUpThinking"; followUpId?: string; seatId: string; delta?: string; content?: string }
  | { type: "followUpText"; followUpId?: string; seatId: string; delta?: string; content?: string }
  | { type: "error"; message: string; code?: string }
  | {
    type: "done";
    cancelled?: boolean;
    entryId?: string | null;
    completedIterations?: number;
    maxIterations?: number;
    converged?: boolean;
  };

export type OcrStreamEvent =
  | { type: "progress"; currentPage: number; totalPages: number; status?: SciencePaperOcrProgress["status"] }
  | { type: "pageDone"; page: number; totalPages: number; markdownSnippet?: string }
  | { type: "error"; message: string }
  | { type: "done"; cancelled?: boolean; fulltext?: string };

export type SaveKnowledgeCardRequest = {
  directory: string;
  title: string;
  slug?: string;
  content: string;
  sessionId?: string;
  entryId?: string;
  seats?: RoundtableSeatMeta[];
  voteSummary?: string;
  paperSlugs?: string[];
};

export function scienceErrorMessage(error: unknown, fallback: string): string {
  if (axios.isAxiosError<{ message?: string }>(error)) {
    return error.response?.data?.message || error.message || fallback;
  }
  if (error instanceof Error && error.message) return error.message;
  return fallback;
}

function unwrapEnvelope<T>(payload: ApiEnvelope<T> | T): T {
  if (payload && typeof payload === "object" && "code" in payload && "data" in payload) {
    const envelope = payload as ApiEnvelope<T>;
    if (envelope.code !== 200) {
      throw new Error(envelope.message || `请求失败（${envelope.code}）`);
    }
    return envelope.data;
  }
  return payload as T;
}

async function scienceGet<T>(url: string, params?: Record<string, unknown>, signal?: AbortSignal): Promise<T> {
  const { data } = await axios.get<ApiEnvelope<T>>(url, {
    params,
    headers: buildScienceHeaders(),
    signal,
  });
  return unwrapEnvelope(data);
}

async function sciencePost<T>(url: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  try {
    const { data } = await axios.post<ApiEnvelope<T>>(url, body ?? {}, {
      headers: buildScienceHeaders(),
      signal,
    });
    return unwrapEnvelope(data);
  } catch (error) {
    tryUseScienceHost()?.confirmLeaseAfterRejection?.(error);
    throw error;
  }
}

// 兼容 application/x-ndjson 与 text/event-stream (SSE) 的流式读取器。
export async function* readScienceStream<T extends { type: string; message?: string }>(
  url: string,
  body: unknown,
  signal: AbortSignal,
): AsyncGenerator<T> {
  const response = await fetch(url, {
    method: "POST",
    headers: buildScienceHeaders({
      "Content-Type": "application/json",
      Accept: "application/x-ndjson, text/event-stream, application/json",
    }),
    body: JSON.stringify(body ?? {}),
    signal,
  });

  if (!response.ok) {
    const errorBody = await response.json().catch(() => null) as { message?: string; data?: { code?: string } } | null;
    const message = errorBody?.message || `请求失败（${response.status}）`;
    if (response.status === 409 && errorBody?.data?.code === "leaseLost") {
      const leaseHost = tryUseScienceHost();
      if (leaseHost?.confirmLeaseAfterRejection) {
        leaseHost.confirmLeaseAfterRejection({
          isAxiosError: true,
          response: { status: 409, data: errorBody },
        });
      } else if (typeof window !== "undefined") {
        window.dispatchEvent(new CustomEvent("coda:lease-lost", { detail: { message } }));
      }
    }
    throw new Error(message);
  }

  const contentType = response.headers.get("content-type")?.toLowerCase() ?? "";
  if (contentType.includes("application/json")) {
    const json = await response.json() as ApiEnvelope<T> | T;
    yield unwrapEnvelope(json);
    return;
  }

  if (!response.body) {
    throw new Error("未收到流式响应");
  }

  const isSse = contentType.includes("text/event-stream");
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = "";
  let sseEventName = "";
  let sseDataLines: string[] = [];

  const parseJsonEvent = (raw: string): T | null => {
    const trimmed = raw.trim();
    if (!trimmed || trimmed === "[DONE]") return null;
    const parsed = JSON.parse(trimmed) as T;
    if (parsed.type === "error") {
      throw new Error(parsed.message || "流式处理失败");
    }
    return parsed;
  };

  try {
    while (true) {
      const { value, done } = await reader.read();
      signal.throwIfAborted();
      buffer += value ?? "";
      const lines = buffer.split(/\r?\n/);
      buffer = lines.pop() ?? "";

      if (isSse) {
        for (const line of lines) {
          if (line === "") {
            if (sseDataLines.length) {
              const rawPayload = sseDataLines.join("\n");
              sseDataLines = [];
              const parsed = parseJsonEvent(rawPayload);
              if (parsed) {
                if (!parsed.type && sseEventName) {
                  (parsed as { type: string }).type = sseEventName;
                }
                yield parsed;
                if (parsed.type === "done") return;
              }
            }
            sseEventName = "";
            continue;
          }
          if (line.startsWith(":")) continue;
          if (line.startsWith("event:")) {
            sseEventName = line.slice(6).trim();
          } else if (line.startsWith("data:")) {
            sseDataLines.push(line.slice(5).trimStart());
          }
        }
        if (done) {
          if (buffer.startsWith("data:")) sseDataLines.push(buffer.slice(5).trimStart());
          if (sseDataLines.length) {
            const parsed = parseJsonEvent(sseDataLines.join("\n"));
            if (parsed) yield parsed;
          }
          return;
        }
      } else {
        if (done && buffer.trim()) {
          lines.push(buffer);
          buffer = "";
        }
        for (const line of lines) {
          const parsed = parseJsonEvent(line);
          if (!parsed) continue;
          yield parsed;
          if (parsed.type === "done") return;
        }
        if (done) return;
      }
    }
  } finally {
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

export function answerScienceChatApproval(
  payload: {
    directory: string;
    sessionId: string;
    toolCallId: string;
    answer?: string;
    values?: Record<string, unknown>;
    skipped?: boolean;
  },
  signal?: AbortSignal,
) {
  return sciencePost<{ accepted: boolean }>(clientApi.scienceChatAnswer.path, payload, signal);
}

export const scienceApi = {
  // 工程列表与工作区初始化
  listProjects: (signal?: AbortSignal) =>
    scienceGet<ScienceProjectSummary[]>(clientApi.scienceProjects.path, undefined, signal),
  createProject: (payload: CreateScienceProjectRequest, signal?: AbortSignal) =>
    sciencePost<ScienceProjectSummary>("/api/science/projects/create", payload, signal),
  openProject: (directory: string, signal?: AbortSignal) =>
    sciencePost<ScienceProjectSummary>(clientApi.scienceProjectsOpen.path, { directory }, signal),
  removeProject: (directory: string, signal?: AbortSignal) =>
    sciencePost<{ removed: boolean }>("/api/science/projects/remove", { directory }, signal),
  getWorkspaceTree: (directory: string, signal?: AbortSignal) =>
    scienceGet<ScienceWorkspaceTree>(clientApi.scienceWorkspaceTree.path, { directory }, signal),
  inspectDirectory: (directory: string, signal?: AbortSignal) =>
    scienceGet<{ hasContent: boolean; hasWorkspaces: boolean; isWorkspace: boolean }>(
      "/api/science/workspace/inspect",
      { directory },
      signal,
    ),
  listWorkspaceFiles: (directory: string, path: string, signal?: AbortSignal) =>
    scienceGet<WorkspaceFileListing>("/api/science/workspace/files", { directory, path }, signal),
  readWorkspaceFile: (directory: string, path: string, signal?: AbortSignal) =>
    scienceGet<{
      path: string;
      content: string;
      sourceFormat: string;
      readOnlyOriginal: boolean;
      editMode: ManuscriptEditMode;
      editableTargetPath?: string;
    }>("/api/science/workspace/file", { directory, path }, signal),

  // Zotero 只读桥接
  getZoteroStatus: (dataDir?: string, signal?: AbortSignal) =>
    scienceGet<ZoteroStatus>("/api/science/zotero/status", dataDir ? { dataDir } : undefined, signal),
  getZoteroCollections: (dataDir?: string, signal?: AbortSignal) =>
    scienceGet<ZoteroCollection[]>("/api/science/zotero/collections", dataDir ? { dataDir } : undefined, signal),
  getZoteroItems: (params: { dataDir?: string; collectionKey?: string; query?: string }, signal?: AbortSignal) =>
    scienceGet<ZoteroItem[]>("/api/science/zotero/items", params, signal),
  syncZoteroItems: (
    payload: { directory: string; dataDir?: string; itemKeys: string[]; runOcr?: boolean; visionModelId?: string },
    signal?: AbortSignal,
  ) => sciencePost<{ imported: SciencePaper[]; skipped?: number }>("/api/science/zotero/sync", payload, signal),

  // 公开文献检索、订阅收件箱、雪球与入库 OCR
  fetchFeed: (payload: LiteratureFeedRequest, signal?: AbortSignal) =>
    sciencePost<LiteratureFeedResponse>("/api/science/literature/feed", payload, signal),
  searchLiterature: (payload: LiteratureSearchRequest, signal?: AbortSignal) =>
    sciencePost<{ items: PublicLiteratureItem[] }>("/api/science/literature/search", payload, signal),
  snowballLiterature: (
    payload: { directory?: string; paperSlug?: string; doi?: string; openAlexId?: string; direction: "citedBy" | "references" },
    signal?: AbortSignal,
  ) => sciencePost<{ items: PublicLiteratureItem[] }>("/api/science/literature/snowball", payload, signal),
  importLiterature: (payload: ImportLiteratureRequest, signal?: AbortSignal) =>
    sciencePost<{ paper: SciencePaper; jobId?: string }>("/api/science/literature/import", payload, signal),
  getPaperDetail: (directory: string, slug: string, signal?: AbortSignal) =>
    scienceGet<{ paper: SciencePaper; fulltext?: string; hasPdf: boolean }>(clientApi.scienceLiteraturePaper.path, { directory, slug }, signal),
  paperPdfUrl: (directory: string, slug: string, page?: number) => {
    const base = `/api/science/literature/pdf?directory=${encodeURIComponent(directory)}&slug=${encodeURIComponent(slug)}`;
    return page && page > 0 ? `${base}#page=${page}` : base;
  },
  streamPaperOcr: (
    payload: { directory: string; slug: string; ocrMode?: "system" | "vision"; language?: string; visionModelId?: string; startPage?: number; endPage?: number },
    signal: AbortSignal,
  ) => readScienceStream<OcrStreamEvent>("/api/science/literature/ocr", payload, signal),
  cancelPaperOcr: (directory: string, slug: string) =>
    sciencePost<{ cancelled: boolean }>("/api/science/literature/ocr/cancel", { directory, slug }),

  // 全局系统 OCR 能力与可编排三审三校工作流
  getOcrCapabilities: (signal?: AbortSignal) =>
    scienceGet<OcrCapabilitiesResponse>("/api/ocr/capabilities", undefined, signal),
  listOcrWorkflows: (directory: string, signal?: AbortSignal) =>
    scienceGet<{ workflows: OcrWorkflowSummary[] }>("/api/science/ocrWorkflow/list", { directory }, signal),
  getOcrWorkflow: (directory: string, workflowId: string, signal?: AbortSignal) =>
    scienceGet<{ workflow: OcrWorkflowRecord }>("/api/science/ocrWorkflow/detail", { directory, workflowId }, signal),
  runOcrWorkflow: (
    payload: {
      directory: string;
      workflowId?: string;
      title?: string;
      sourceKind: "paper" | "markdown" | "pdf" | "text";
      paperSlug?: string;
      relativePath?: string;
      baseText?: string;
      startPage?: number;
      endPage?: number;
      language?: string;
      runSystemOcr: boolean;
      writePaperFulltext?: boolean;
      runMultimodalProofread: boolean;
      visionModelId?: string;
      visionCustomProviderId?: string;
      runThreePassReview: boolean;
      threePassSeats?: ThreePassSeatConfig[];
      consensusRule?: "majority" | "unanimous";
      useProofreadBase?: boolean;
    },
    signal: AbortSignal,
  ) => readScienceStream<OcrWorkflowStreamEvent>("/api/science/ocrWorkflow/run", payload, signal),
  applyOcrWorkflow: (
    payload: {
      directory: string;
      workflowId: string;
      action: "setAnnotationStatus" | "acceptAllProofread" | "setProposalApplied" | "export";
      annotationId?: string;
      status?: "pending" | "accepted" | "rejected";
      redOnly?: boolean;
      proposalId?: string;
      applied?: boolean;
      version?: "base" | "proofread" | "consensus";
      target?: "manuscript" | "knowledge" | "paper";
      slug?: string;
    },
    signal?: AbortSignal,
  ) => sciencePost<{ workflow: OcrWorkflowRecord; exportedPath?: string }>("/api/science/ocrWorkflow/apply", payload, signal),
  cancelOcrWorkflow: (directory: string, workflowId: string) =>
    sciencePost<{ cancelled: boolean }>("/api/science/ocrWorkflow/cancel", { directory, workflowId }),

  // 课题文献雷达
  getRadarConfig: (directory: string, signal?: AbortSignal) =>
    scienceGet<TopicRadarConfig>("/api/science/radar/config", { directory }, signal),
  saveRadarConfig: (payload: TopicRadarConfig, signal?: AbortSignal) =>
    sciencePost<TopicRadarConfig>("/api/science/radar/config", payload, signal),
  refreshRadar: (directory: string, signal?: AbortSignal) =>
    sciencePost<{ items: PublicLiteratureItem[]; newCount: number }>("/api/science/literature/radar/refresh", { directory }, signal),

  // 知识卡与文稿
  readKnowledge: (directory: string, path: string, signal?: AbortSignal) =>
    scienceGet<{
      path: string;
      content: string;
      revision?: string;
      sourceFormat?: string;
      readOnlyOriginal?: boolean;
      nativeRich?: boolean;
      editMode?: ManuscriptEditMode;
      hasBackup?: boolean;
      lossyBlockers?: string[];
      editableTargetPath?: string;
      upgradeTargetPath?: string;
    }>(clientApi.scienceKnowledgeRead.path, { directory, path }, signal),
  saveKnowledge: (
    payload: { directory: string; path: string; content: string; expectedRevision?: string; createOnly?: boolean },
    signal?: AbortSignal,
  ) =>
    sciencePost<{ path: string; revision?: string; backupPath?: string | null }>("/api/science/knowledge/save", payload, signal),
  saveKnowledgeCard: (payload: SaveKnowledgeCardRequest, signal?: AbortSignal) =>
    sciencePost<{ item: ScienceMarkdownItem; path: string }>(clientApi.scienceKnowledgeSaveCard.path, payload, signal),
  importManuscript: (
    payload: { directory: string; filename: string; contentBase64: string },
    signal?: AbortSignal,
  ) =>
    sciencePost<{
      item: ScienceMarkdownItem;
      path: string;
      sourceFormat: string;
      extractedChars: number;
      editMode?: ManuscriptEditMode;
    }>("/api/science/manuscript/import", payload, signal),
  exportManuscript: (
    payload: { directory: string; path: string; format: ManuscriptExportFormat; content?: string },
    signal?: AbortSignal,
  ) =>
    sciencePost<{
      filename: string;
      mimeType: string;
      contentBase64: string;
      bytes: number;
      trackChangesCount?: number;
    }>("/api/science/manuscript/export", payload, signal),
  applyManuscriptTrackChanges: (
    payload: {
      directory: string;
      path: string;
      content?: string;
      expectedRevision?: string;
      ids?: string[];
      markResolved?: boolean;
    },
    signal?: AbortSignal,
  ) =>
    sciencePost<{
      path: string;
      appliedCount: number;
      resolvedIds: string[];
      pendingCount: number;
      revision: string;
      backupPath?: string | null;
    }>("/api/science/manuscript/applyTrackChanges", payload, signal),
  upgradeManuscriptToDocx: (
    payload: { directory: string; path: string; content?: string },
    signal?: AbortSignal,
  ) =>
    sciencePost<{
      item: ScienceMarkdownItem;
      path: string;
      revision: string;
      backupPath?: string | null;
    }>("/api/science/manuscript/upgradeDocx", payload, signal),
  getPaperExcerpt: (
    directory: string,
    params: { citeKey?: string; slug?: string; page?: number; pageEnd?: number },
    signal?: AbortSignal,
  ) => scienceGet<SciencePaperExcerpt>("/api/science/literature/excerpt", { directory, ...params }, signal),
  listManuscriptSuggestions: (directory: string, path: string, includeResolved = false, signal?: AbortSignal) =>
    scienceGet<ManuscriptSuggestionsResponse>("/api/science/manuscript/suggestions", { directory, path, includeResolved }, signal),
  resolveManuscriptSuggestions: (
    payload: { directory: string; path: string; ids: string[]; status: "accepted" | "rejected" },
    signal?: AbortSignal,
  ) => sciencePost<ResolveManuscriptSuggestionsResponse>("/api/science/manuscript/suggestions/resolve", payload, signal),

  // 会话、单模型对话与异构圆桌
  listSessions: (directory: string, signal?: AbortSignal) =>
    scienceGet<ScienceSessionSummary[]>(clientApi.scienceSessions.path, { directory }, signal),
  createSession: (payload: { directory: string; title?: string; mode?: "single" | "roundtable" }, signal?: AbortSignal) =>
    sciencePost<ScienceSessionSummary>(clientApi.scienceSessionsCreate.path, payload, signal),
  getSessionHistory: (directory: string, sessionId: string, signal?: AbortSignal) =>
    scienceGet<{ session: ScienceSessionSummary; messages: ScienceChatMessage[] }>(clientApi.scienceSessionsHistory.path, { directory, sessionId }, signal),
  archiveSession: (payload: { directory: string; sessionId: string; archived: boolean }, signal?: AbortSignal) =>
    sciencePost<ScienceSessionSummary>("/api/science/sessions/archive", payload, signal),
  renameSession: (payload: { directory: string; sessionId: string; title: string }, signal?: AbortSignal) =>
    sciencePost<ScienceSessionSummary>("/api/science/sessions/rename", payload, signal),
  deleteSession: (payload: { directory: string; sessionId: string }, signal?: AbortSignal) =>
    sciencePost<{ deleted: boolean; sessionId: string }>("/api/science/sessions/delete", payload, signal),
  streamChat: (
    payload: {
      directory: string;
      sessionId: string;
      prompt: string;
      modelId: string;
      thinkingLevel: ThinkingLevel;
      pinnedRefs: PinnedReference[];
      quotes?: ScienceQuote[];
    },
    signal: AbortSignal,
  ) => readScienceStream<ScienceChatStreamEvent>(clientApi.scienceChatStream.path, payload, signal),
  answerChatApproval: answerScienceChatApproval,
  answerScienceChatApproval,
  stopChat: (directory: string, sessionId: string) =>
    sciencePost<{ stopped: boolean }>(clientApi.scienceChatStop.path, { directory, sessionId }),
  streamRoundtable: (
    payload: {
      directory: string;
      sessionId: string;
      prompt: string;
      seats: RoundtableSeatConfig[];
      moderator?: RoundtableModeratorConfig | null;
      openingMode?: RoundtableOpeningMode;
      enablePeerReview?: boolean;
      enableSynthesis?: boolean;
      maxIterations?: number;
      stopOnConsensus?: boolean;
      workflowInstructions?: string | null;
      pinnedRefs: PinnedReference[];
      quotes?: ScienceQuote[];
    },
    signal: AbortSignal,
  ) => {
    const enableSynthesis = payload.enableSynthesis ?? true;
    const trimmedInstructions = payload.workflowInstructions?.trim();
    const maxIterations = Math.max(1, Math.min(5, Math.trunc(payload.maxIterations ?? 1)));
    return readScienceStream<RoundtableStreamEvent>(
      clientApi.scienceRoundtableStart.path,
      {
        ...payload,
        moderator: enableSynthesis ? payload.moderator : null,
        openingMode: payload.openingMode ?? "parallel",
        enablePeerReview: payload.enablePeerReview ?? true,
        enableSynthesis,
        maxIterations,
        stopOnConsensus: payload.stopOnConsensus ?? true,
        workflowInstructions: trimmedInstructions ? trimmedInstructions : null,
      },
      signal,
    );
  },
  steerRoundtable: (
    payload: {
      directory: string;
      sessionId: string;
      roundId?: string;
      content: string;
      quotes?: ScienceQuote[];
      targetSeatId?: string;
      targetSeatName?: string;
    },
    signal?: AbortSignal,
  ) => sciencePost<{ accepted: boolean; id?: string }>(clientApi.scienceRoundtableSteer.path, payload, signal),
  streamRoundtableFollowUp: (
    payload: {
      directory: string;
      sessionId: string;
      roundId: string;
      targetSeatId: string;
      targetSeatName: string;
      prompt: string;
      pinnedRefs: PinnedReference[];
      quotes?: ScienceQuote[];
    },
    signal: AbortSignal,
  ) => readScienceStream<RoundtableStreamEvent>(clientApi.scienceRoundtableFollowUp.path, payload, signal),
  stopRoundtable: (directory: string, sessionId: string, roundId?: string) =>
    sciencePost<{ stopped: boolean }>(clientApi.scienceRoundtableStop.path, { directory, sessionId, roundId }),

  // 科研绘图版本留痕
  getFigureDetail: (
    directory: string,
    figId: string,
    options?: { baseVersion?: string; targetVersion?: string },
    signal?: AbortSignal,
  ) => scienceGet<FigureDetail>("/api/science/figures/detail", { directory, figId, ...options }, signal),
  figureAssetUrl: (directory: string, figId: string, version: string, file: string) =>
    `/api/science/figures/asset?directory=${encodeURIComponent(directory)}&figId=${encodeURIComponent(figId)}&version=${encodeURIComponent(version)}&file=${encodeURIComponent(file)}`,
  activateFigureVersion: (directory: string, figId: string, version: string, signal?: AbortSignal) =>
    sciencePost<{ currentVersion: string }>("/api/science/figures/activate", { directory, figId, version }, signal),
  rerunFigureVersion: (directory: string, figId: string, baseVersion: string, notes?: string, signal?: AbortSignal) =>
    sciencePost<{ version: FigureVersionRecord; currentVersion: string }>("/api/science/figures/rerun", { directory, figId, baseVersion, notes }, signal),
};
