/**
 * `@coda/doc-editors/excel`：原生 Excel / CSV 编辑器子入口（D3）。
 */

export { docShell, docPropsPanel } from "../core/index";
export { default as excelEditor } from "./excelEditor.vue";
export {
  GridCanvasRenderer,
  defaultColWidth,
  defaultRowHeight,
  rowHeaderWidth,
  colHeaderHeight,
  type GridRenderState,
  type GridSelection,
  type HitTestResult,
} from "./gridCanvas";
export {
  decodeExvpFrame,
  cellKey,
  colIndexToLetters,
  formatA1,
  formatRangeA1,
  exvpFlagHasFormula,
  exvpFlagUncalculated,
  exvpFlagPossiblyStale,
  exvpFlagHasComment,
  exvpFlagCircular,
} from "./wireDecoder";
export const excelEditorStage = "D3" as const;
