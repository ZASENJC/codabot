export { installDocHost, provideDocHost, useDocHost, hasDocHost, docHostKey } from "./host";
export { createHttpDocTransport, type HttpDocTransportOptions } from "./transport";
export {
  DocApiError,
  type DocCapabilities,
  type DocCloseResult,
  type DocEvent,
  type DocExportRequest,
  type DocExportResult,
  type DocHost,
  type DocMeta,
  type DocOp,
  type DocOpenOptions,
  type DocOpenResult,
  type DocPatchRequest,
  type DocPatchResult,
  type DocProps,
  type DocPropsPatch,
  type DocRangeRequest,
  type DocSaveRequest,
  type DocSaveResult,
  type DocSearchRequest,
  type DocSearchResult,
  type DocSource,
  type DocTileRequest,
  type DocTiptapModules,
  type DocTransport,
  type DocViewportSignals,
  type NormalizedRect,
  type PdfAnnotKind,
  type PdfAnnotation,
  type PdfEditorTool,
  type PdfFormField,
  type PdfLinkRegion,
  type PdfLinkTarget,
  type PdfOutlineNode,
  type PdfOutlineResult,
  type PdfPageMeta,
  type PdfPageOverlay,
  type PdfSearchHit,
  type PdfSignatureSummary,
  type PdfTextLayer,
  type PdfTextLine,
  type PdfTextWord,
  type PdfWatermarkDraft,
  type WordBlock,
  type WordBlocksRangeResult,
  type WordCommentEntry,
  type WordCommentThread,
  type WordInline,
  type WordListBinding,
  type WordMetaRangeResult,
  type WordOutlineEntry,
  type WordPageSetup,
  type WordParagraphIndent,
  type WordParagraphSpacing,
  type WordRevisionMeta,
  type WordRunStyle,
  type WordTableBorders,
  type WordTableCell,
  type WordTableRow,
  type ExcelBorderEdge,
  type ExcelBorderStyle,
  type ExcelCellDetail,
  type ExcelDecodedCell,
  type ExcelMergeRange,
  type ExcelMetaResult,
  type ExcelSearchHit,
  type ExcelSheetMeta,
  type ExcelStyleDto,
  type ExcelViewportFrame,
  type PptBulletStyle,
  type PptChildTransformSpace,
  type PptComputedSubPath,
  type PptCropRect,
  type PptElementKey,
  type PptFillStyle,
  type PptGradientStop,
  type PptLayoutSummary,
  type PptNormalizedRectBox,
  type PptPathFillMode,
  type PptPlaceholderRef,
  type PptPresentationIr,
  type PptPresetsCatalog,
  type PptSearchHit,
  type PptShapeGeometry,
  type PptSlideBackground,
  type PptSlideElement,
  type PptSlideIr,
  type PptSlideSummary,
  type PptStrokeStyle,
  type PptTableCell,
  type PptTableRow,
  type PptTextAlign,
  type PptTextAnchor,
  type PptTextAutofit,
  type PptTextBodyIr,
  type PptTextParagraphIr,
  type PptTextRunIr,
  type PptThemePalette,
  type PptTransformEmu,
} from "./types";

export function loadDocCore() {
  return import("./core/index");
}

export function loadDocViewer() {
  return import("./viewer/index");
}

export function loadDocWord() {
  return import("./word/index");
}

export function loadDocExcel() {
  return import("./excel/index");
}

export function loadDocPdf() {
  return import("./pdf/index");
}

export function loadDocPpt() {
  return import("./ppt/index");
}
