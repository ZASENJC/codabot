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
