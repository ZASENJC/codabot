import type { Ref } from "vue";

export type DocSource =
  | { kind: "workspaceFile"; directory: string; path: string }
  | { kind: "workspaceAttachment"; workspaceId: string; attachmentId: string }
  | { kind: "sciencePaper"; directory: string; slug: string };

export interface DocOpenOptions {
  /** 预览和缩略图只持有只读引用，关闭时必须带回同一标记。 */
  preview?: boolean;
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

export interface PdfSignatureSummary {
  hasSignatures: boolean;
  signatureCount: number;
  docMdpPermission?: number | null;
  fieldNames: string[];
  warning?: string | null;
}

export type PdfAnnotKind =
  | "highlight"
  | "underline"
  | "strikeout"
  | "ink"
  | "freeText"
  | "rect"
  | "ellipse"
  | "line"
  | "stamp"
  | "note";

export type PdfEditorTool = "select" | PdfAnnotKind;

export interface PdfWatermarkDraft {
  text?: string;
  imageBase64?: string;
  imageMime?: string;
  opacity: number;
  angleDeg: number;
  fontSizePt: number;
  color: [number, number, number];
  pages: number[];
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

export interface WordPageSetup {
  widthTwips: number;
  heightTwips: number;
  marginTopTwips: number;
  marginBottomTwips: number;
  marginLeftTwips: number;
  marginRightTwips: number;
  landscape: boolean;
}

export interface WordRunStyle {
  fontFamily?: string | null;
  fontSizeHalfPt?: number | null;
  bold?: boolean | null;
  italic?: boolean | null;
  underline?: boolean | null;
  strike?: boolean | null;
  color?: string | null;
  highlight?: string | null;
  superscript?: boolean | null;
  subscript?: boolean | null;
  code?: boolean | null;
  charStyleId?: string | null;
}

export interface WordListBinding {
  numId: number;
  ilvl: number;
  ordered: boolean;
  format?: string | null;
}

export interface WordParagraphIndent {
  leftTwips: number;
  rightTwips: number;
  firstLineTwips: number;
  hangingTwips: number;
}

export interface WordParagraphSpacing {
  beforeTwips?: number | null;
  afterTwips?: number | null;
  lineTwips?: number | null;
  lineRule?: string | null;
}

export type WordInline =
  | { type: "run"; text: string; style?: WordRunStyle }
  | {
      type: "image";
      assetId: string;
      relId?: string | null;
      target?: string | null;
      widthEmu: number;
      heightEmu: number;
      alt?: string;
    }
  | { type: "hyperlink"; href: string; relId?: string | null; children: WordInline[] }
  | { type: "revisionIns"; revId: number; author: string; dateIso: string; children: WordInline[] }
  | { type: "revisionDel"; revId: number; author: string; dateIso: string; children: WordInline[] }
  | { type: "anchor"; kind: string; anchorId: number; edge: "start" | "end" | "point"; name?: string | null }
  | { type: "footnoteRef"; id: number }
  | { type: "tab" }
  | { type: "lineBreak" };

export interface WordTableCell {
  blocks: WordBlock[];
  gridSpan: number;
  vMerge: "none" | "restart" | "continue";
  widthTwips?: number | null;
  shading?: string | null;
}

export interface WordTableRow {
  cells: WordTableCell[];
  isHeader?: boolean;
}

export interface WordTableBorders {
  color?: string | null;
  sizeEighthPt?: number | null;
  style?: string | null;
}

export type WordBlock =
  | {
      type: "paragraph";
      id: string;
      styleId?: string | null;
      headingLevel?: number | null;
      listInfo?: WordListBinding | null;
      align: "left" | "center" | "right" | "justify";
      indent: WordParagraphIndent;
      spacing: WordParagraphSpacing;
      sectionBreak?: boolean;
      inlines: WordInline[];
    }
  | {
      type: "table";
      id: string;
      colWidthsTwips: number[];
      rows: WordTableRow[];
      borders: WordTableBorders;
    }
  | {
      type: "contentControl";
      id: string;
      tag?: string | null;
      alias?: string | null;
      children: WordBlock[];
    }
  | { type: "pageBreak"; id: string }
  | {
      type: "preservedOpaque";
      id: string;
      reason: string;
      fallbackText?: string | null;
      revisionIds?: number[];
    };

export interface WordCommentEntry {
  id: number;
  author: string;
  initials?: string | null;
  dateIso: string;
  text: string;
  paraId?: string | null;
  durableId?: string | null;
}

export interface WordCommentThread {
  id: number;
  root: WordCommentEntry;
  replies: WordCommentEntry[];
  resolved: boolean;
  anchorBlockId?: string | null;
}

export interface WordRevisionMeta {
  revId: number;
  kind: "insert" | "delete" | "format" | "table" | "move";
  author: string;
  dateIso: string;
  blockId: string;
  summary: string;
}

export interface WordOutlineEntry {
  blockId: string;
  blockIndex: number;
  level: number;
  title: string;
}

export interface WordBlocksRangeResult {
  kind: "wordBlocks";
  totalBlocks: number;
  startIndex: number;
  hasMore: boolean;
  blocks: WordBlock[];
  comments: WordCommentThread[];
  revisions: WordRevisionMeta[];
  trackChangesEnabled: boolean;
  pageSetup: WordPageSetup;
  roundtripBlockers: string[];
}

export interface WordMetaRangeResult {
  kind: "wordMeta";
  blockCount: number;
  pageSetup: WordPageSetup;
  comments: WordCommentThread[];
  revisions: WordRevisionMeta[];
  trackChangesEnabled: boolean;
  roundtripBlockers: string[];
  outline: WordOutlineEntry[];
  isTemplate: boolean;
  isMacroEnabled: boolean;
}

export type DocOp =
  | ({ op: "setDocProps" } & DocPropsPatch)
  | { op: "undo" }
  | { op: "redo" }
  | { op: "word.replaceBlock"; blockId: string; block: WordBlock }
  | { op: "word.insertBlocks"; afterBlockId?: string | null; blocks: WordBlock[] }
  | { op: "word.deleteBlocks"; blockIds: string[]; allowOpaque?: boolean; allowSectionBreakDelete?: boolean }
  | {
      op: "word.updateTableCell";
      blockId: string;
      row: number;
      col: number;
      inlines: WordInline[];
      mergeAction?: "mergeRight" | "mergeDown" | "split";
    }
  | {
      op: "word.insertImage";
      blockId: string;
      offset?: number;
      assetBytesBase64: string;
      widthEmu?: number;
      heightEmu?: number;
      alt?: string;
    }
  | {
      op: "word.addComment";
      startBlockId: string;
      startOffset?: number;
      endBlockId?: string;
      endOffset?: number;
      text: string;
      author?: string;
    }
  | { op: "word.replyComment"; commentId: number; text: string; author?: string }
  | { op: "word.resolveComment"; commentId: number; resolved: boolean }
  | { op: "word.resolveRevision"; revId?: number; all?: boolean; action: "accept" | "reject" }
  | { op: "word.updatePageSetup"; pageSetup: WordPageSetup }
  | { op: "word.setTrackChanges"; enabled: boolean; author?: string }
  | {
      op: "word.proposeChange";
      blockId: string;
      originalText: string;
      replacement: string;
      rationale?: string;
      author?: string;
    }
  | ({ op: `excel.${string}` } & Record<string, unknown>)
  | ({ op: `pdf.${string}` } & Record<string, unknown>)
  | ({ op: `ppt.${string}` } & Record<string, unknown>);

export interface DocPatchRequest {
  sessionId: string;
  sessionVersion: number;
  transaction?: string;
  ops: DocOp[];
}

export interface ExcelSheetMeta {
  index: number;
  id: string;
  name: string;
  loaded: boolean;
  hidden: boolean;
  rowCount: number;
  colCount: number;
  freezeRows: number;
  freezeCols: number;
  defaultRowHeightPx: number;
  defaultColWidthPx: number;
  mergeCount: number;
  hasAutoFilter: boolean;
}

export interface ExcelMetaResult {
  kind: "excel";
  format: string;
  activeSheet: number;
  date1904: boolean;
  readOnly: boolean;
  readOnlyReason: string | null;
  isTemplate: boolean;
  isCsv: boolean;
  csvDelimiter: string;
  csvEncoding: string;
  hasVbaProject: boolean;
  sheets: ExcelSheetMeta[];
}

export interface ExcelBorderEdge {
  style: string;
  colorRgb?: string | null;
}

export interface ExcelBorderStyle {
  left?: ExcelBorderEdge | null;
  right?: ExcelBorderEdge | null;
  top?: ExcelBorderEdge | null;
  bottom?: ExcelBorderEdge | null;
}

export interface ExcelStyleDto {
  id: number;
  numFmtId: number;
  numFmtCode: string;
  fontName: string;
  fontSizePt: number;
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  colorRgb?: string | null;
  bgRgb?: string | null;
  horizontal?: string | null;
  vertical?: string | null;
  wrapText: boolean;
  border: ExcelBorderStyle;
}

export interface ExcelCellDetail {
  sheetId: string;
  row: number;
  col: number;
  cellRef: string;
  input: string;
  display: string;
  styleId: number;
  formula?: string | null;
  uncalculated: boolean;
  possiblyStale: boolean;
  circular: boolean;
  comment?: string | null;
}

export interface ExcelMergeRange {
  r0: number;
  c0: number;
  r1: number;
  c1: number;
}

export interface ExcelDecodedCell {
  row: number;
  col: number;
  flags: number;
  rawValType: number;
  styleId: number;
  displayText: string;
}

export interface ExcelViewportFrame {
  rowStart: number;
  rowEnd: number;
  colStart: number;
  colEnd: number;
  rowHeights: Float32Array;
  colWidths: Float32Array;
  merges: ExcelMergeRange[];
  cells: Map<string, ExcelDecodedCell>;
}

export interface ExcelSearchHit {
  sheetId: string;
  sheetName: string;
  row: number;
  col: number;
  cellRef: string;
  snippet: string;
  formula?: string | null;
}

export interface PptThemePalette {
  name: string;
  dk1: string;
  lt1: string;
  dk2: string;
  lt2: string;
  accent1: string;
  accent2: string;
  accent3: string;
  accent4: string;
  accent5: string;
  accent6: string;
  hlink: string;
  folHlink: string;
  majorFontLatin: string;
  majorFontEa: string;
  minorFontLatin: string;
  minorFontEa: string;
}

export interface PptLayoutSummary {
  id: string;
  name: string;
  kind: string;
}

export interface PptSlideSummary {
  slideId: number;
  index: number;
  titlePreview: string;
  hasNotes: boolean;
  layoutName: string;
  hasPreservedAnimations: boolean;
  preservedObjectCount: number;
}

export interface PptPresentationIr {
  slideWidthEmu: number;
  slideHeightEmu: number;
  themePalette: PptThemePalette;
  layouts: PptLayoutSummary[];
  slides: PptSlideSummary[];
  isTemplate: boolean;
  isLegacyReadOnly: boolean;
  format: string;
}

export interface PptGradientStop {
  position: number;
  color: string;
  alpha: number;
}

export type PptSlideBackground =
  | { kind: "solid"; color: string; alpha: number }
  | { kind: "linearGradient"; angleDeg: number; stops: PptGradientStop[] }
  | { kind: "radialGradient"; stops: PptGradientStop[] }
  | { kind: "image"; assetId: string; alpha: number };

export interface PptElementKey {
  shapeId: number;
  order: number;
}

export interface PptTransformEmu {
  x: number;
  y: number;
  cx: number;
  cy: number;
  rotDeg: number;
  flipH: boolean;
  flipV: boolean;
}

export interface PptChildTransformSpace {
  chX: number;
  chY: number;
  chCx: number;
  chCy: number;
}

export type PptPathFillMode = "norm" | "none" | "lighten" | "lightenLess" | "darken" | "darkenLess";

export interface PptComputedSubPath {
  d: string;
  fillMode: PptPathFillMode;
  stroke: boolean;
}

export interface PptNormalizedRectBox {
  l: number;
  t: number;
  r: number;
  b: number;
}

export interface PptShapeGeometry {
  preset: string;
  adjustValues: Record<string, number>;
  paths: PptComputedSubPath[];
  viewBoxW: number;
  viewBoxH: number;
  textRect: PptNormalizedRectBox;
  isCustom: boolean;
}

export type PptFillStyle =
  | { kind: "none" }
  | { kind: "solid"; color: string; alpha: number }
  | { kind: "linearGradient"; angleDeg: number; stops: PptGradientStop[] }
  | { kind: "radialGradient"; stops: PptGradientStop[] }
  | { kind: "picture"; assetId: string; alpha: number };

export interface PptStrokeStyle {
  color: string;
  alpha: number;
  widthEmu: number;
  dash: string;
}

export type PptTextAlign = "left" | "center" | "right" | "justify";
export type PptTextAnchor = "top" | "middle" | "bottom";
export type PptTextAutofit =
  | "none"
  | "shapeAutofit"
  | { normAutofit: { fontScalePct: number } };

export type PptBulletStyle =
  | { kind: "none" }
  | { kind: "char"; ch: string; font?: string | null; color?: string | null }
  | { kind: "autoNum"; scheme: string; startAt: number };

export interface PptTextRunIr {
  text: string;
  fontFamily?: string | null;
  fontFamilyEa?: string | null;
  fontSizePt?: number | null;
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  color?: string | null;
  alpha: number;
}

export interface PptTextParagraphIr {
  level: number;
  align: PptTextAlign;
  bullet?: PptBulletStyle | null;
  spaceBeforePt: number;
  spaceAfterPt: number;
  lineSpacingPct?: number | null;
  marLEmu: number;
  indentEmu: number;
  runs: PptTextRunIr[];
}

export interface PptTextBodyIr {
  anchor: PptTextAnchor;
  autofit: PptTextAutofit;
  insetLeftEmu: number;
  insetRightEmu: number;
  insetTopEmu: number;
  insetBottomEmu: number;
  wrap: boolean;
  paragraphs: PptTextParagraphIr[];
}

export interface PptCropRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface PptTableCell {
  textBody: PptTextBodyIr;
  fill?: PptFillStyle | null;
  gridSpan: number;
  rowSpan: number;
  hMerge: boolean;
  vMerge: boolean;
  borderColor?: string | null;
}

export interface PptTableRow {
  heightEmu: number;
  cells: PptTableCell[];
}

export interface PptPlaceholderRef {
  phType?: string | null;
  phIdx?: number | null;
}

export type PptSlideElement =
  | {
      kind: "shape";
      key: PptElementKey;
      name: string;
      placeholder?: PptPlaceholderRef | null;
      transform: PptTransformEmu;
      geometry: PptShapeGeometry;
      fill?: PptFillStyle | null;
      stroke?: PptStrokeStyle | null;
      textBody?: PptTextBodyIr | null;
      isTextBox: boolean;
    }
  | {
      kind: "image";
      key: PptElementKey;
      name: string;
      transform: PptTransformEmu;
      assetId: string;
      cropRect?: PptCropRect | null;
      alt: string;
    }
  | {
      kind: "table";
      key: PptElementKey;
      name: string;
      transform: PptTransformEmu;
      colWidthsEmu: number[];
      rows: PptTableRow[];
    }
  | {
      kind: "group";
      key: PptElementKey;
      name: string;
      transform: PptTransformEmu;
      childSpace: PptChildTransformSpace;
      children: PptSlideElement[];
    }
  | {
      kind: "smartArt";
      key: PptElementKey;
      name: string;
      transform: PptTransformEmu;
      drawing?: PptSlideElement[] | null;
    }
  | {
      kind: "preservedObject";
      key: PptElementKey;
      name: string;
      transform: PptTransformEmu;
      kindLabel: string;
      fallbackAssetId?: string | null;
    };

export interface PptSlideIr {
  slideId: number;
  index: number;
  layoutName: string;
  background: PptSlideBackground;
  elements: PptSlideElement[];
  notesText: string;
  hasPreservedAnimations: boolean;
  hasDuplicateShapeIds: boolean;
}

export interface PptSearchHit {
  slideId: number;
  slideIndex: number;
  source: string;
  key?: PptElementKey | null;
  snippet: string;
  matchText: string;
}

export interface PptPresetsCatalog {
  count: number;
  names: string[];
}

export interface DocPatchResult {
  sessionId: string;
  sessionVersion: number;
  affected: string[];
  docProps: DocProps;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  recalc?: {
    recalculated?: Array<{ sheetId: string; row: number; col: number; ref: string; display: string }>;
    uncalculatedCells?: string[];
    possiblyStaleCells?: string[];
    circularCells?: string[];
  };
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

export interface DocSearchResult<THit = PdfSearchHit> {
  query?: string;
  totalHits?: number;
  hits?: THit[];
  matches?: Array<Record<string, unknown>>;
  truncated: boolean;
}

export interface DocExportRequest {
  sessionId?: string;
  format: string;
  targetPath?: string;
  overwrite?: boolean;
  directory?: string;
  path?: string;
  password?: string;
  pages?: number[];
  ranges?: number[][];
  targetPaths?: string[];
  sources?: Array<{
    path?: string;
    sessionId?: string;
    password?: string;
    pages?: number[];
  }>;
}

export interface DocExportResult {
  path?: string;
  format?: string;
  sizeBytes?: number;
  revision?: string;
  pageCount?: number;
  sourceCount?: number;
  outputs?: Array<{
    path: string;
    sizeBytes: number;
    revision: string;
    pageCount: number;
  }>;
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
  image?: unknown;
  list?: unknown;
  subscript?: unknown;
  superscript?: unknown;
  textAlign?: unknown;
}

export interface DocTransport {
  open(source: DocSource, options?: AbortSignal | DocOpenOptions): Promise<DocOpenResult>;
  close(sessionId: string, options?: { force?: boolean; preview?: boolean }): Promise<DocCloseResult>;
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
