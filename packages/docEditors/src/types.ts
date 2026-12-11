import type { Ref } from "vue";

export type DocSource =
  | { kind: "workspaceFile"; directory: string; path: string }
  | { kind: "workspaceAttachment"; workspaceId: string; attachmentId: string }
  | { kind: "sciencePaper"; directory: string; slug: string };

export interface DocOpenOptions {
  signal?: AbortSignal;
  password?: string;
}

export interface NormalizedRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface PdfPageMeta {
  page: number;
  widthPt: number;
  heightPt: number;
  rotation: number;
  label?: string | null;
  suspectedScan: boolean;
}

export interface PdfTextWord {
  text: string;
  rect: NormalizedRect;
  charStart: number;
  charEnd: number;
}

export interface PdfTextLine {
  text: string;
  rect: NormalizedRect;
  column: number;
  words: PdfTextWord[];
}

export type PdfLinkTarget =
  | { kind: "internalPage"; page: number }
  | { kind: "externalUri"; uri: string };

export interface PdfLinkRegion {
  rect: NormalizedRect;
  target: PdfLinkTarget;
}

export interface PdfTextLayer {
  page: number;
  widthPt: number;
  heightPt: number;
  suspectedScan: boolean;
  plainText: string;
  lines: PdfTextLine[];
  links: PdfLinkRegion[];
}

export interface PdfOutlineNode {
  title: string;
  page?: number | null;
  children: PdfOutlineNode[];
}

export interface PdfOutlineResult {
  items: PdfOutlineNode[];
  pageLabels: string[];
}

export interface PdfAnnotation {
  id: string;
  subtype: string;
  rect: NormalizedRect;
  quadRects: NormalizedRect[];
  contents?: string | null;
  author?: string | null;
  color?: [number, number, number] | null;
  opacity: number;
}

export interface PdfFormField {
  fieldId: string;
  name: string;
  kind: "text" | "checkbox" | "radio" | "choice" | "signature" | "button" | "unknown";
  value?: string | null;
  options: string[];
  readOnly: boolean;
  required: boolean;
  page?: number | null;
  rect?: NormalizedRect | null;
}

export interface PdfPageOverlay {
  page: number;
  annotations: PdfAnnotation[];
  formFields: PdfFormField[];
}

export interface PdfSearchHit {
  page: number;
  lineIndex: number;
  snippet: string;
  rects: NormalizedRect[];
}

export interface DocCapabilities {
  canPreview: boolean;
  canEditInPlace: boolean;
  canExport: string[];
  canSearch: boolean;
  readOnlyReason: string | null;
  roundtripBlockers: string[];
}

export interface DocProps {
  title?: string | null;
  creator?: string | null;
  subject?: string | null;
  keywords?: string | null;
  description?: string | null;
  lastModifiedBy?: string | null;
  created?: string | null;
  modified?: string | null;
  application?: string | null;
  company?: string | null;
  pages?: number | null;
  words?: number | null;
  slides?: number | null;
}

export interface DocPropsPatch {
  title?: string;
  creator?: string;
  subject?: string;
  keywords?: string;
  description?: string;
  lastModifiedBy?: string;
}

export interface DocMeta {
  title?: string | null;
  creator?: string | null;
  subject?: string | null;
  keywords?: string | null;
  description?: string | null;
  lastModifiedBy?: string | null;
  pageCount?: number | null;
  sheets: Array<Record<string, unknown>>;
  slideCount?: number | null;
  partCount: number;
}

export interface DocOpenResult {
  sessionId: string;
  format: string;
  kind: "word" | "excel" | "pdf" | "ppt" | "other" | string;
  revision: string;
  sessionVersion: number;
  sizeBytes: number;
  tileSize: number;
  capabilities: DocCapabilities;
  meta: DocMeta;
  docProps: DocProps;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
}

export interface DocCloseResult {
  sessionId: string;
  closed: boolean;
  refCount: number;
  hadUnsavedChanges: boolean;
}

export interface DocRangeRequest {
  sessionId: string;
  range?: Record<string, unknown>;
  binary?: boolean;
}

export interface DocTileRequest {
  sessionId: string;
  page: number;
  zoom: number;
  dpr: 1 | 2 | 3;
  tileX: number;
  tileY: number;
  preview?: boolean;
  format?: "rgba" | "png" | "jpeg";
}

export type DocOp =
  | ({ op: "setDocProps" } & DocPropsPatch)
  | { op: "undo" }
  | { op: "redo" };

export interface DocPatchRequest {
  sessionId: string;
  sessionVersion: number;
  transaction?: string;
  ops: DocOp[];
}

export interface DocPatchResult {
  sessionId: string;
  sessionVersion: number;
  affected: string[];
  docProps: DocProps;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
}

export interface DocSaveRequest {
  sessionId: string;
  mode: "inPlace" | "saveAs";
  targetPath?: string;
  overwrite?: boolean;
  acceptLossy?: boolean;
}

export interface DocSaveResult {
  sessionId: string;
  revision: string;
  sizeBytes: number;
  savedPath: string;
  backupPath?: string;
  backupWarning?: string;
}

export interface DocSearchRequest {
  sessionId: string;
  query: string;
  regex?: boolean;
  caseSensitive?: boolean;
  maxHits?: number;
}

export interface DocSearchResult {
  query?: string;
  totalHits?: number;
  hits?: PdfSearchHit[];
  matches?: Array<Record<string, unknown>>;
  truncated: boolean;
}

export interface DocExportRequest {
  sessionId: string;
  format: string;
  targetPath?: string;
}

export interface DocExportResult {
  path?: string;
  blob?: Blob;
}

export type DocEvent =
  | {
      type: "changed";
      sessionId: string;
      sessionVersion: number;
      origin: "human" | "agent";
      toolCallId?: string;
      affected: string[];
    }
  | {
      type: "saved";
      sessionId: string;
      revision: string;
    }
  | {
      type: "externalChange";
      sessionId: string;
      sizeBytes: number;
      mtime: number;
    }
  | {
      type: "recalculated";
      sessionId: string;
      ranges: Array<Record<string, unknown>>;
    }
  | {
      type: "workerLost";
      sessionId: string;
      reason: string;
    }
  | {
      type: "workerRecovered";
      sessionId: string;
      reason: string;
    }
  | {
      type: "closed";
      sessionId: string;
      reason: string;
    };

export interface DocTiptapModules {
  core: unknown;
  vue3: unknown;
  starterKit: unknown;
  markdown?: unknown;
  table?: unknown;
  highlight?: unknown;
  list?: unknown;
  subscript?: unknown;
  superscript?: unknown;
  textAlign?: unknown;
}

export interface DocTransport {
  open(source: DocSource, options?: AbortSignal | DocOpenOptions): Promise<DocOpenResult>;
  close(sessionId: string, options?: { force?: boolean }): Promise<DocCloseResult>;
  readRange<T = unknown>(req: DocRangeRequest, signal?: AbortSignal): Promise<T | ArrayBuffer>;
  fetchTile(req: DocTileRequest, signal?: AbortSignal): Promise<{ bitmap: ImageBitmap; revision: string }>;
  fetchAsset(sessionId: string, assetId: string, signal?: AbortSignal): Promise<Blob>;
  patch(req: DocPatchRequest, signal?: AbortSignal): Promise<DocPatchResult>;
  save(req: DocSaveRequest, signal?: AbortSignal): Promise<DocSaveResult>;
  search(req: DocSearchRequest, signal?: AbortSignal): Promise<DocSearchResult>;
  exportDoc(req: DocExportRequest, signal?: AbortSignal): Promise<DocExportResult>;
  subscribe(onEvent: (event: DocEvent) => void): () => void;
}

export interface DocViewportSignals {
  narrowScreen: Readonly<Ref<boolean>>;
  touchInput: Readonly<Ref<boolean>>;
  keyboardOpen: Readonly<Ref<boolean>>;
}

export interface DocHost {
  transport: DocTransport;
  viewport: DocViewportSignals;
  loadTiptap(): Promise<DocTiptapModules>;
  openExternally(path: string, directory?: string): Promise<void>;
  notify(message: string, tone?: "info" | "warning" | "danger"): void;
}

export class DocApiError extends Error {
  readonly status: number;
  readonly code?: string;
  readonly data?: Record<string, unknown>;

  constructor(status: number, message: string, code?: string, data?: Record<string, unknown>) {
    super(message);
    this.name = "DocApiError";
    this.status = status;
    this.code = code;
    this.data = data;
  }
}
