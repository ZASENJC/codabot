/**
 * 高性能 HiDPI 2D Canvas 电子表格渲染器（`docs/codaDocsExcelDesign.md` §5，`CDE-D8`）。
 *
 * - 独立 `requestAnimationFrame` 脏重绘调度；
 * - 四象限裁剪绘制冻结窗格（左上固定角、顶部冻结行、左侧冻结列、主滚动正文）；
 * - 完整绘制网格线、背景填充、合并单元格、边框样式、对齐与文本溢出/换行/省略、活动单元格框、选区与填充柄；
 * - `uncalculated`（橙色角标）/ `possiblyStale`（蓝灰提示点）/ `hasComment`（红角标）状态指示。
 */

import type {
  ExcelBorderEdge,
  ExcelDecodedCell,
  ExcelMergeRange,
  ExcelStyleDto,
  ExcelViewportFrame,
} from "../types";
import {
  cellKey,
  colIndexToLetters,
  exvpFlagHasComment,
  exvpFlagPossiblyStale,
  exvpFlagUncalculated,
  rawValTypeBool,
  rawValTypeError,
  rawValTypeNumber,
} from "./wireDecoder";

export const rowHeaderWidth = 48;
export const colHeaderHeight = 26;
export const defaultRowHeight = 24;
export const defaultColWidth = 96;

export interface GridSelection {
  anchorRow: number;
  anchorCol: number;
  focusRow: number;
  focusCol: number;
}

export interface GridRenderState {
  viewport: ExcelViewportFrame | null;
  frozenTop: ExcelViewportFrame | null;
  frozenLeft: ExcelViewportFrame | null;
  frozenCorner: ExcelViewportFrame | null;
  mergeAnchors?: Map<string, ExcelDecodedCell>;
  styles: Map<number, ExcelStyleDto>;
  scrollRow: number;
  scrollCol: number;
  freezeRows: number;
  freezeCols: number;
  rowHeights: Map<number, number>;
  colWidths: Map<number, number>;
  defaultRowH: number;
  defaultColW: number;
  selection: GridSelection;
  readOnly: boolean;
  /** 默认跟随文档根节点，独立宿主可显式指定。 */
  dark?: boolean;
  fillPreviewRange: { r0: number; c0: number; r1: number; c1: number } | null;
}

export interface HitTestResult {
  area: "corner" | "colHeader" | "rowHeader" | "colResize" | "rowResize" | "fillHandle" | "cell";
  row: number;
  col: number;
  rect: { x: number; y: number; w: number; h: number };
}

interface AxisSlot {
  index: number;
  start: number;
  size: number;
}

interface Palette {
  dark: boolean;
  bg: string;
  headerBg: string;
  headerActiveBg: string;
  headerText: string;
  gridLine: string;
  freezeDivider: string;
  cellText: string;
  errorText: string;
  accent: string;
  selectionFill: string;
  fillPreviewStroke: string;
  uncalcBadge: string;
  staleBadge: string;
  commentBadge: string;
}

function resolvePalette(canvas: HTMLCanvasElement, dark: boolean): Palette {
  const cs = typeof window !== "undefined" ? window.getComputedStyle(canvas) : null;
  const tok = (name: string, fallback: string) => cs?.getPropertyValue(name).trim() || fallback;
  return {
    dark,
    bg: tok("--uiBgSurface", dark ? "#17181c" : "#ffffff"),
    headerBg: tok("--uiBgCanvas", dark ? "#1c1f26" : "#f4f6f8"),
    headerActiveBg: tok("--uiBrandContainer", dark ? "#1c334a" : "#deefff"),
    headerText: tok("--uiTextSecondary", dark ? "#9aa4b2" : "#4b5059"),
    gridLine: tok("--uiBorderSubtle", dark ? "#272c36" : "#eaebee"),
    freezeDivider: tok("--uiBorderControl", dark ? "#4b5563" : "#82868e"),
    cellText: tok("--uiTextPrimary", dark ? "#e5e7eb" : "#14171d"),
    errorText: tok("--uiDangerText", dark ? "#f87171" : "#b3241f"),
    accent: tok("--uiBrand", dark ? "#86c5fa" : "#2f8adc"),
    selectionFill: tok("--uiFocusPlate", dark ? "rgba(134, 197, 250, 0.16)" : "rgba(47, 138, 220, 0.14)"),
    fillPreviewStroke: tok("--uiBrand", dark ? "#86c5fa" : "#2f8adc"),
    uncalcBadge: tok("--uiWarningIcon", dark ? "#f59e0b" : "#a96d00"),
    staleBadge: tok("--uiInfoIcon", dark ? "#86c5fa" : "#2f8adc"),
    commentBadge: tok("--uiDangerIcon", dark ? "#ef4444" : "#df2b26"),
  };
}

export class GridCanvasRenderer {
  private canvas: HTMLCanvasElement;
  private ctx: CanvasRenderingContext2D;
  private rafId: number | null = null;
  private state: GridRenderState | null = null;
  private readonly themeObserver: MutationObserver;
  private readonly darkTextCache = new Map<string, string>();
  private textWidthCache = new Map<string, number>();

  private lastColSlots: AxisSlot[] = [];
  private lastRowSlots: AxisSlot[] = [];
  private lastFreezeX = rowHeaderWidth;
  private lastFreezeY = colHeaderHeight;
  private lastFillHandleRect: { x: number; y: number; w: number; h: number } | null = null;

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("无法创建 2D Canvas 上下文");
    this.ctx = context;
    // CSS 主题变化不会使 Canvas 重绘。只复用已有视口，不重新读工作簿。
    this.themeObserver = new MutationObserver(() => {
      this.darkTextCache.clear();
      if (this.state) this.scheduleRender(this.state);
    });
    this.themeObserver.observe(canvas.ownerDocument.documentElement, {
      attributes: true,
      attributeFilter: ["class", "theme-mode", "data-theme"],
    });
  }

  scheduleRender(state: GridRenderState) {
    this.state = state;
    if (this.rafId !== null) return;
    this.rafId = requestAnimationFrame(() => {
      this.rafId = null;
      if (this.state) this.renderNow(this.state);
    });
  }

  destroy() {
    this.themeObserver.disconnect();
    this.state = null;
    this.darkTextCache.clear();
    if (this.rafId !== null) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    this.textWidthCache.clear();
  }

  getRowHeight(state: GridRenderState, row: number): number {
    return state.rowHeights.get(row) ?? state.defaultRowH ?? defaultRowHeight;
  }

  getColWidth(state: GridRenderState, col: number): number {
    return state.colWidths.get(col) ?? state.defaultColW ?? defaultColWidth;
  }

  findMergeCovering(row: number, col: number): ExcelMergeRange | null {
    const st = this.state;
    if (!st) return null;
    const frames = [st.viewport, st.frozenTop, st.frozenLeft, st.frozenCorner];
    for (const f of frames) {
      if (!f) continue;
      for (const m of f.merges) {
        if (row >= m.r0 && row <= m.r1 && col >= m.c0 && col <= m.c1) {
          return m;
        }
      }
    }
    return null;
  }

  getCellRect(row: number, col: number): { x: number; y: number; w: number; h: number } | null {
    const merge = this.findMergeCovering(row, col);
    const targetR = merge ? merge.r0 : row;
    const targetC = merge ? merge.c0 : col;
    const rSlot = this.lastRowSlots.find(s => s.index === targetR);
    const cSlot = this.lastColSlots.find(s => s.index === targetC);
    if (!rSlot || !cSlot) return null;
    if (!merge || !this.state) {
      return { x: cSlot.start, y: rSlot.start, w: cSlot.size, h: rSlot.size };
    }
    let w = 0;
    for (let c = merge.c0; c <= merge.c1; c += 1) {
      w += this.lastColSlots.find(s => s.index === c)?.size ?? this.getColWidth(this.state, c);
    }
    let h = 0;
    for (let r = merge.r0; r <= merge.r1; r += 1) {
      h += this.lastRowSlots.find(s => s.index === r)?.size ?? this.getRowHeight(this.state, r);
    }
    return { x: cSlot.start, y: rSlot.start, w, h };
  }

  hitTest(x: number, y: number): HitTestResult | null {
    if (
      this.lastFillHandleRect &&
      x >= this.lastFillHandleRect.x - 3 &&
      x <= this.lastFillHandleRect.x + this.lastFillHandleRect.w + 3 &&
      y >= this.lastFillHandleRect.y - 3 &&
      y <= this.lastFillHandleRect.y + this.lastFillHandleRect.h + 3
    ) {
      return {
        area: "fillHandle",
        row: this.state?.selection.focusRow ?? 0,
        col: this.state?.selection.focusCol ?? 0,
        rect: this.lastFillHandleRect,
      };
    }

    if (x < rowHeaderWidth && y < colHeaderHeight) {
      return { area: "corner", row: 0, col: 0, rect: { x: 0, y: 0, w: rowHeaderWidth, h: colHeaderHeight } };
    }

    if (y < colHeaderHeight) {
      for (const slot of this.lastColSlots) {
        if (Math.abs(x - (slot.start + slot.size)) <= 4) {
          return {
            area: "colResize",
            row: 0,
            col: slot.index,
            rect: { x: slot.start, y: 0, w: slot.size, h: colHeaderHeight },
          };
        }
        if (x >= slot.start && x < slot.start + slot.size) {
          return {
            area: "colHeader",
            row: 0,
            col: slot.index,
            rect: { x: slot.start, y: 0, w: slot.size, h: colHeaderHeight },
          };
        }
      }
      return null;
    }

    if (x < rowHeaderWidth) {
      for (const slot of this.lastRowSlots) {
        if (Math.abs(y - (slot.start + slot.size)) <= 4) {
          return {
            area: "rowResize",
            row: slot.index,
            col: 0,
            rect: { x: 0, y: slot.start, w: rowHeaderWidth, h: slot.size },
          };
        }
        if (y >= slot.start && y < slot.start + slot.size) {
          return {
            area: "rowHeader",
            row: slot.index,
            col: 0,
            rect: { x: 0, y: slot.start, w: rowHeaderWidth, h: slot.size },
          };
        }
      }
      return null;
    }

    const rSlot = this.lastRowSlots.find(s => y >= s.start && y < s.start + s.size);
    const cSlot = this.lastColSlots.find(s => x >= s.start && x < s.start + s.size);
    if (!rSlot || !cSlot) return null;
    const merge = this.findMergeCovering(rSlot.index, cSlot.index);
    const hitRow = merge ? merge.r0 : rSlot.index;
    const hitCol = merge ? merge.c0 : cSlot.index;
    const mergedRect = this.getCellRect(hitRow, hitCol);
    return {
      area: "cell",
      row: hitRow,
      col: hitCol,
      rect: mergedRect ?? { x: cSlot.start, y: rSlot.start, w: cSlot.size, h: rSlot.size },
    };
  }

  private renderNow(state: GridRenderState) {
    const cssWidth = this.canvas.clientWidth;
    const cssHeight = this.canvas.clientHeight;
    if (cssWidth <= 0 || cssHeight <= 0) return;

    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    const targetW = Math.round(cssWidth * dpr);
    const targetH = Math.round(cssHeight * dpr);
    if (this.canvas.width !== targetW || this.canvas.height !== targetH) {
      this.canvas.width = targetW;
      this.canvas.height = targetH;
    }

    const ctx = this.ctx;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const root = this.canvas.ownerDocument.documentElement;
    const dark = state.dark ?? (root.classList.contains("dark") || root.dataset.theme === "dark" || root.getAttribute("theme-mode") === "dark");
    const pal = resolvePalette(this.canvas, dark);

    ctx.fillStyle = pal.bg;
    ctx.fillRect(0, 0, cssWidth, cssHeight);

    // 1. 计算可见列槽（先冻结列，再滚动列）与可见行槽（先冻结行，再滚动行）
    const frozenColSlots: AxisSlot[] = [];
    const scrollColSlots: AxisSlot[] = [];
    let cx = rowHeaderWidth;
    for (let c = 0; c < state.freezeCols && cx < cssWidth; c += 1) {
      const w = this.getColWidth(state, c);
      if (w <= 0) continue;
      frozenColSlots.push({ index: c, start: cx, size: w });
      cx += w;
    }
    const freezeX = cx;
    const firstScrollCol = Math.max(state.freezeCols, state.scrollCol);
    for (let c = firstScrollCol; c < 16_384 && cx < cssWidth; c += 1) {
      const w = this.getColWidth(state, c);
      if (w <= 0) continue;
      scrollColSlots.push({ index: c, start: cx, size: w });
      cx += w;
    }

    const frozenRowSlots: AxisSlot[] = [];
    const scrollRowSlots: AxisSlot[] = [];
    let ry = colHeaderHeight;
    for (let r = 0; r < state.freezeRows && ry < cssHeight; r += 1) {
      const h = this.getRowHeight(state, r);
      if (h <= 0) continue;
      frozenRowSlots.push({ index: r, start: ry, size: h });
      ry += h;
    }
    const freezeY = ry;
    const firstScrollRow = Math.max(state.freezeRows, state.scrollRow);
    for (let r = firstScrollRow; r < 1_048_576 && ry < cssHeight; r += 1) {
      const h = this.getRowHeight(state, r);
      if (h <= 0) continue;
      scrollRowSlots.push({ index: r, start: ry, size: h });
      ry += h;
    }

    this.lastColSlots = [...frozenColSlots, ...scrollColSlots];
    this.lastRowSlots = [...frozenRowSlots, ...scrollRowSlots];
    this.lastFreezeX = freezeX;
    this.lastFreezeY = freezeY;
    this.lastFillHandleRect = null;

    // 2. 四象限绘制单元格内容（Q3 主区 → Q1 冻结顶行 → Q2 冻结左列 → Q0 冻结左上角）
    this.drawQuadrant(ctx, state, pal, scrollRowSlots, scrollColSlots, state.viewport, freezeX, freezeY, cssWidth - freezeX, cssHeight - freezeY);
    if (frozenRowSlots.length > 0) {
      this.drawQuadrant(ctx, state, pal, frozenRowSlots, scrollColSlots, state.frozenTop ?? state.viewport, freezeX, colHeaderHeight, cssWidth - freezeX, freezeY - colHeaderHeight);
    }
    if (frozenColSlots.length > 0) {
      this.drawQuadrant(ctx, state, pal, scrollRowSlots, frozenColSlots, state.frozenLeft ?? state.viewport, rowHeaderWidth, freezeY, freezeX - rowHeaderWidth, cssHeight - freezeY);
    }
    if (frozenRowSlots.length > 0 && frozenColSlots.length > 0) {
      this.drawQuadrant(ctx, state, pal, frozenRowSlots, frozenColSlots, state.frozenCorner ?? state.viewport, rowHeaderWidth, colHeaderHeight, freezeX - rowHeaderWidth, freezeY - colHeaderHeight);
    }

    // 3. 绘制选区、活动格框与填充柄
    this.drawSelection(ctx, state, pal, cssWidth, cssHeight);

    // 4. 绘制冻结分割线
    ctx.strokeStyle = pal.freezeDivider;
    ctx.lineWidth = 1.5;
    if (state.freezeRows > 0) {
      ctx.beginPath();
      ctx.moveTo(0, freezeY + 0.5);
      ctx.lineTo(cssWidth, freezeY + 0.5);
      ctx.stroke();
    }
    if (state.freezeCols > 0) {
      ctx.beginPath();
      ctx.moveTo(freezeX + 0.5, 0);
      ctx.lineTo(freezeX + 0.5, cssHeight);
      ctx.stroke();
    }

    // 5. 绘制列头、行头与左上角
    this.drawHeaders(ctx, state, pal, cssWidth, cssHeight);
  }

  private drawQuadrant(
    ctx: CanvasRenderingContext2D,
    state: GridRenderState,
    pal: Palette,
    rows: AxisSlot[],
    cols: AxisSlot[],
    frame: ExcelViewportFrame | null,
    clipX: number,
    clipY: number,
    clipW: number,
    clipH: number,
  ) {
    if (!rows.length || !cols.length || clipW <= 0 || clipH <= 0) return;
    ctx.save();
    ctx.beginPath();
    ctx.rect(clipX, clipY, clipW, clipH);
    ctx.clip();

    // 背景
    ctx.fillStyle = pal.bg;
    ctx.fillRect(clipX, clipY, clipW, clipH);

    const rowMap = new Map<number, AxisSlot>(rows.map(s => [s.index, s]));
    const colMap = new Map<number, AxisSlot>(cols.map(s => [s.index, s]));

    // 网格底线
    ctx.strokeStyle = pal.gridLine;
    ctx.lineWidth = 1;
    ctx.beginPath();
    const maxX = Math.min(clipX + clipW, cols[cols.length - 1]!.start + cols[cols.length - 1]!.size);
    const maxY = Math.min(clipY + clipH, rows[rows.length - 1]!.start + rows[rows.length - 1]!.size);
    for (const c of cols) {
      const x = Math.round(c.start + c.size) + 0.5;
      ctx.moveTo(x, clipY);
      ctx.lineTo(x, maxY);
    }
    for (const r of rows) {
      const y = Math.round(r.start + r.size) + 0.5;
      ctx.moveTo(clipX, y);
      ctx.lineTo(maxX, y);
    }
    ctx.stroke();

    if (!frame) {
      ctx.restore();
      return;
    }

    // 构建合并区查找：标记被覆盖的内部单元格，单独按整块合并矩形绘制主格
    const coveredByMerge = new Set<string>();
    const mergeByAnchor = new Map<string, ExcelMergeRange>();
    for (const m of frame.merges) {
      mergeByAnchor.set(cellKey(m.r0, m.c0), m);
      for (let r = m.r0; r <= m.r1; r += 1) {
        for (let c = m.c0; c <= m.c1; c += 1) {
          if (r !== m.r0 || c !== m.c0) coveredByMerge.add(cellKey(r, c));
        }
      }
    }

    // 逐格绘制（含主格在当前象限内的合并单元格）
    const drawnMerges = new Set<string>();
    for (const rSlot of rows) {
      for (const cSlot of cols) {
        const key = cellKey(rSlot.index, cSlot.index);
        if (coveredByMerge.has(key)) continue;

        let rectW = cSlot.size;
        let rectH = rSlot.size;
        const merge = mergeByAnchor.get(key);
        if (merge) {
          drawnMerges.add(key);
          rectW = 0;
          for (let mc = merge.c0; mc <= merge.c1; mc += 1) {
            rectW += colMap.get(mc)?.size ?? this.getColWidth(state, mc);
          }
          rectH = 0;
          for (let mr = merge.r0; mr <= merge.r1; mr += 1) {
            rectH += rowMap.get(mr)?.size ?? this.getRowHeight(state, mr);
          }
          // 合并区用底色覆盖内部网格线
          ctx.fillStyle = pal.bg;
          ctx.fillRect(cSlot.start + 0.5, rSlot.start + 0.5, rectW - 1, rectH - 1);
        }

        const cell = frame.cells.get(key);
        if (!cell) continue;
        this.drawCell(ctx, state, pal, cell, cSlot.start, rSlot.start, rectW, rectH);
      }
    }

    // 绘制主格已滚出视口上方或左侧、但合并区尾部仍在当前象限内可见的跨视口合并块
    const firstVisRow = rows[0]!;
    const lastVisRow = rows[rows.length - 1]!;
    const firstVisCol = cols[0]!;
    const lastVisCol = cols[cols.length - 1]!;
    for (const m of frame.merges) {
      const mKey = cellKey(m.r0, m.c0);
      if (drawnMerges.has(mKey)) continue;
      if (m.r1 < firstVisRow.index || m.r0 > lastVisRow.index) continue;
      if (m.c1 < firstVisCol.index || m.c0 > lastVisCol.index) continue;
      let startX = firstVisCol.start;
      if (m.c0 < firstVisCol.index) {
        for (let c = m.c0; c < firstVisCol.index; c += 1) startX -= this.getColWidth(state, c);
      } else {
        startX = colMap.get(m.c0)?.start ?? firstVisCol.start;
      }
      let startY = firstVisRow.start;
      if (m.r0 < firstVisRow.index) {
        for (let r = m.r0; r < firstVisRow.index; r += 1) startY -= this.getRowHeight(state, r);
      } else {
        startY = rowMap.get(m.r0)?.start ?? firstVisRow.start;
      }
      let rectW = 0;
      for (let mc = m.c0; mc <= m.c1; mc += 1) {
        rectW += colMap.get(mc)?.size ?? this.getColWidth(state, mc);
      }
      let rectH = 0;
      for (let mr = m.r0; mr <= m.r1; mr += 1) {
        rectH += rowMap.get(mr)?.size ?? this.getRowHeight(state, mr);
      }
      ctx.fillStyle = pal.bg;
      ctx.fillRect(startX + 0.5, startY + 0.5, rectW - 1, rectH - 1);
      const anchorCell =
        frame.cells.get(mKey)
        ?? state.viewport?.cells.get(mKey)
        ?? state.frozenTop?.cells.get(mKey)
        ?? state.frozenLeft?.cells.get(mKey)
        ?? state.frozenCorner?.cells.get(mKey)
        ?? state.mergeAnchors?.get(mKey);
      if (anchorCell) {
        this.drawCell(ctx, state, pal, anchorCell, startX, startY, rectW, rectH);
      }
    }

    ctx.restore();
  }

  private drawCell(
    ctx: CanvasRenderingContext2D,
    state: GridRenderState,
    pal: Palette,
    cell: ExcelDecodedCell,
    x: number,
    y: number,
    w: number,
    h: number,
  ) {
    const style = state.styles.get(cell.styleId);

    // 1. 填充背景
    if (style?.bgRgb) {
      ctx.fillStyle = style.bgRgb;
      ctx.fillRect(x + 0.5, y + 0.5, w - 1, h - 1);
    }

    // 2. 边框
    if (style?.border) {
      this.drawEdge(ctx, style.border.top, x, y + 0.5, x + w, y + 0.5, pal);
      this.drawEdge(ctx, style.border.bottom, x, y + h - 0.5, x + w, y + h - 0.5, pal);
      this.drawEdge(ctx, style.border.left, x + 0.5, y, x + 0.5, y + h, pal);
      this.drawEdge(ctx, style.border.right, x + w - 0.5, y, x + w - 0.5, y + h, pal);
    }

    // 3. 状态角标（未重算 / 可能过期 / 批注）
    if (cell.flags & exvpFlagUncalculated) {
      ctx.fillStyle = pal.uncalcBadge;
      ctx.beginPath();
      ctx.moveTo(x + w - 8, y + 1);
      ctx.lineTo(x + w - 1, y + 1);
      ctx.lineTo(x + w - 1, y + 8);
      ctx.closePath();
      ctx.fill();
    } else if (cell.flags & exvpFlagPossiblyStale) {
      ctx.fillStyle = pal.staleBadge;
      ctx.beginPath();
      ctx.arc(x + w - 5, y + 5, 2.5, 0, Math.PI * 2);
      ctx.fill();
    } else if (cell.flags & exvpFlagHasComment) {
      ctx.fillStyle = pal.commentBadge;
      ctx.beginPath();
      ctx.moveTo(x + w - 7, y + 1);
      ctx.lineTo(x + w - 1, y + 1);
      ctx.lineTo(x + w - 1, y + 7);
      ctx.closePath();
      ctx.fill();
    }

    // 4. 格式化文本
    const text = cell.displayText;
    if (!text) return;

    const fontPx = Math.round(((style?.fontSizePt ?? 11) * 96) / 72);
    const weight = style?.bold ? "600" : "400";
    const italic = style?.italic ? "italic " : "";
    const fontFamily = style?.fontName
      ? `"${style.fontName}", -apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif`
      : `-apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif`;
    const fontSpec = `${italic}${weight} ${fontPx}px ${fontFamily}`;

    ctx.save();
    ctx.beginPath();
    ctx.rect(x + 2, y + 1, Math.max(0, w - 4), Math.max(0, h - 2));
    ctx.clip();

    ctx.font = fontSpec;
    ctx.fillStyle =
      cell.rawValType === rawValTypeError
        ? pal.errorText
        : this.cellTextColor(style, pal);
    ctx.textBaseline = "middle";

    // 默认对齐：数字右对齐，布尔/错误居中，文本左对齐
    let align = style?.horizontal || "general";
    if (align === "general") {
      if (cell.rawValType === rawValTypeNumber) align = "right";
      else if (cell.rawValType === rawValTypeBool || cell.rawValType === rawValTypeError) align = "center";
      else align = "left";
    }

    const padX = 6;
    const availW = Math.max(4, w - padX * 2);
    const drawText = this.truncateText(ctx, fontSpec, text, availW);

    let tx = x + padX;
    if (align === "right") {
      ctx.textAlign = "right";
      tx = x + w - padX;
    } else if (align === "center") {
      ctx.textAlign = "center";
      tx = x + w / 2;
    } else {
      ctx.textAlign = "left";
    }

    const ty = y + h / 2;
    ctx.fillText(drawText, tx, ty);

    if (style?.underline || style?.strike) {
      const tw = this.measureTextCached(ctx, fontSpec, drawText);
      const lx = align === "right" ? tx - tw : align === "center" ? tx - tw / 2 : tx;
      ctx.strokeStyle = ctx.fillStyle as string;
      ctx.lineWidth = 1;
      ctx.beginPath();
      if (style.underline) {
        const uy = Math.round(ty + fontPx * 0.48) + 0.5;
        ctx.moveTo(lx, uy);
        ctx.lineTo(lx + tw, uy);
      }
      if (style.strike) {
        const sy = Math.round(ty) + 0.5;
        ctx.moveTo(lx, sy);
        ctx.lineTo(lx + tw, sy);
      }
      ctx.stroke();
    }

    ctx.restore();
  }

  private cellTextColor(style: ExcelStyleDto | undefined, pal: Palette): string {
    const color = style?.colorRgb;
    if (style?.bgRgb) return color || contrastTextForBg(style.bgRgb, pal.cellText);
    if (!color) return pal.cellText;
    if (!pal.dark) return color;

    // Excel 的默认主题字色也可能解析为黑色。仅适配无填充的屏幕显示，保留原样式供写回。
    const cached = this.darkTextCache.get(color);
    if (cached) return cached;
    const adapted = readableOnDark(color, pal.cellText);
    this.darkTextCache.set(color, adapted);
    return adapted;
  }

  private drawEdge(
    ctx: CanvasRenderingContext2D,
    edge: ExcelBorderEdge | null | undefined,
    x1: number,
    y1: number,
    x2: number,
    y2: number,
    pal: Palette,
  ) {
    if (!edge || !edge.style || edge.style === "none") return;
    ctx.save();
    ctx.strokeStyle = edge.colorRgb || pal.cellText;
    ctx.lineWidth = edge.style === "thick" ? 2.5 : edge.style === "medium" ? 1.8 : 1;
    if (edge.style === "dashed") ctx.setLineDash([4, 2]);
    else if (edge.style === "dotted") ctx.setLineDash([1.5, 2]);
    ctx.beginPath();
    ctx.moveTo(x1, y1);
    ctx.lineTo(x2, y2);
    ctx.stroke();
    ctx.restore();
  }

  private drawSelection(
    ctx: CanvasRenderingContext2D,
    state: GridRenderState,
    pal: Palette,
    cssWidth: number,
    cssHeight: number,
  ) {
    const sel = state.selection;
    let r0 = Math.min(sel.anchorRow, sel.focusRow);
    let r1 = Math.max(sel.anchorRow, sel.focusRow);
    let c0 = Math.min(sel.anchorCol, sel.focusCol);
    let c1 = Math.max(sel.anchorCol, sel.focusCol);
    // 若选区覆盖或落在合并单元格内，自动扩展至合并区完整边界，避免选框裁切合并文字
    const frames = [state.viewport, state.frozenTop, state.frozenLeft, state.frozenCorner];
    let expanded = true;
    while (expanded) {
      expanded = false;
      for (const f of frames) {
        if (!f) continue;
        for (const m of f.merges) {
          if (m.r0 <= r1 && m.r1 >= r0 && m.c0 <= c1 && m.c1 >= c0) {
            if (m.r0 < r0) { r0 = m.r0; expanded = true; }
            if (m.r1 > r1) { r1 = m.r1; expanded = true; }
            if (m.c0 < c0) { c0 = m.c0; expanded = true; }
            if (m.c1 > c1) { c1 = m.c1; expanded = true; }
          }
        }
      }
    }

    const rect = this.computeRangeRect(r0, c0, r1, c1);
    if (rect) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(rowHeaderWidth, colHeaderHeight, cssWidth - rowHeaderWidth, cssHeight - colHeaderHeight);
      ctx.clip();

      if (r0 !== r1 || c0 !== c1) {
        ctx.fillStyle = pal.selectionFill;
        ctx.fillRect(rect.x, rect.y, rect.w, rect.h);
      }

      ctx.strokeStyle = pal.accent;
      ctx.lineWidth = 2;
      ctx.strokeRect(rect.x + 0.5, rect.y + 0.5, Math.max(0, rect.w - 1), Math.max(0, rect.h - 1));

      if (!state.readOnly) {
        const hx = rect.x + rect.w - 4;
        const hy = rect.y + rect.h - 4;
        this.lastFillHandleRect = { x: hx, y: hy, w: 7, h: 7 };
        ctx.fillStyle = pal.accent;
        ctx.fillRect(hx, hy, 7, 7);
        ctx.strokeStyle = pal.bg;
        ctx.lineWidth = 1;
        ctx.strokeRect(hx, hy, 7, 7);
      }

      if (state.fillPreviewRange) {
        const pr = this.computeRangeRect(
          state.fillPreviewRange.r0,
          state.fillPreviewRange.c0,
          state.fillPreviewRange.r1,
          state.fillPreviewRange.c1,
        );
        if (pr) {
          ctx.strokeStyle = pal.fillPreviewStroke;
          ctx.lineWidth = 1.5;
          ctx.setLineDash([4, 3]);
          ctx.strokeRect(pr.x + 0.5, pr.y + 0.5, pr.w - 1, pr.h - 1);
          ctx.setLineDash([]);
        }
      }

      ctx.restore();
    }
  }

  private computeRangeRect(
    r0: number,
    c0: number,
    r1: number,
    c1: number,
  ): { x: number; y: number; w: number; h: number } | null {
    let minX = Number.POSITIVE_INFINITY;
    let maxX = Number.NEGATIVE_INFINITY;
    for (const slot of this.lastColSlots) {
      if (slot.index >= c0 && slot.index <= c1) {
        minX = Math.min(minX, slot.start);
        maxX = Math.max(maxX, slot.start + slot.size);
      }
    }
    let minY = Number.POSITIVE_INFINITY;
    let maxY = Number.NEGATIVE_INFINITY;
    for (const slot of this.lastRowSlots) {
      if (slot.index >= r0 && slot.index <= r1) {
        minY = Math.min(minY, slot.start);
        maxY = Math.max(maxY, slot.start + slot.size);
      }
    }
    if (!Number.isFinite(minX) || !Number.isFinite(minY)) return null;
    return { x: minX, y: minY, w: maxX - minX, h: maxY - minY };
  }

  private drawHeaders(
    ctx: CanvasRenderingContext2D,
    state: GridRenderState,
    pal: Palette,
    cssWidth: number,
    cssHeight: number,
  ) {
    const sel = state.selection;
    const selR0 = Math.min(sel.anchorRow, sel.focusRow);
    const selR1 = Math.max(sel.anchorRow, sel.focusRow);
    const selC0 = Math.min(sel.anchorCol, sel.focusCol);
    const selC1 = Math.max(sel.anchorCol, sel.focusCol);

    ctx.font = `500 12px -apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif`;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";

    // 列头背景与文字
    ctx.fillStyle = pal.headerBg;
    ctx.fillRect(rowHeaderWidth, 0, cssWidth - rowHeaderWidth, colHeaderHeight);
    for (const slot of this.lastColSlots) {
      const active = slot.index >= selC0 && slot.index <= selC1;
      if (active) {
        ctx.fillStyle = pal.headerActiveBg;
        ctx.fillRect(slot.start, 0, slot.size, colHeaderHeight);
      }
      ctx.fillStyle = active ? pal.accent : pal.headerText;
      ctx.fillText(colIndexToLetters(slot.index), slot.start + slot.size / 2, colHeaderHeight / 2);
      ctx.strokeStyle = pal.gridLine;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(Math.round(slot.start + slot.size) + 0.5, 0);
      ctx.lineTo(Math.round(slot.start + slot.size) + 0.5, colHeaderHeight);
      ctx.stroke();
    }

    // 行头背景与文字
    ctx.fillStyle = pal.headerBg;
    ctx.fillRect(0, colHeaderHeight, rowHeaderWidth, cssHeight - colHeaderHeight);
    for (const slot of this.lastRowSlots) {
      const active = slot.index >= selR0 && slot.index <= selR1;
      if (active) {
        ctx.fillStyle = pal.headerActiveBg;
        ctx.fillRect(0, slot.start, rowHeaderWidth, slot.size);
      }
      ctx.fillStyle = active ? pal.accent : pal.headerText;
      ctx.fillText(String(slot.index + 1), rowHeaderWidth / 2, slot.start + slot.size / 2);
      ctx.strokeStyle = pal.gridLine;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(0, Math.round(slot.start + slot.size) + 0.5);
      ctx.lineTo(rowHeaderWidth, Math.round(slot.start + slot.size) + 0.5);
      ctx.stroke();
    }

    // 左上角全选块与标题分割线
    ctx.fillStyle = pal.headerBg;
    ctx.fillRect(0, 0, rowHeaderWidth, colHeaderHeight);
    ctx.strokeStyle = pal.gridLine;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(rowHeaderWidth + 0.5, 0);
    ctx.lineTo(rowHeaderWidth + 0.5, cssHeight);
    ctx.moveTo(0, colHeaderHeight + 0.5);
    ctx.lineTo(cssWidth, colHeaderHeight + 0.5);
    ctx.stroke();
  }

  private measureTextCached(ctx: CanvasRenderingContext2D, fontSpec: string, text: string): number {
    const key = `${fontSpec}|${text}`;
    const hit = this.textWidthCache.get(key);
    if (hit !== undefined) return hit;
    const w = ctx.measureText(text).width;
    if (this.textWidthCache.size > 4000) this.textWidthCache.clear();
    this.textWidthCache.set(key, w);
    return w;
  }

  private truncateText(
    ctx: CanvasRenderingContext2D,
    fontSpec: string,
    text: string,
    maxWidth: number,
  ): string {
    if (this.measureTextCached(ctx, fontSpec, text) <= maxWidth) return text;
    const ellipsis = "…";
    let lo = 0;
    let hi = text.length;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (this.measureTextCached(ctx, fontSpec, text.slice(0, mid) + ellipsis) <= maxWidth) {
        lo = mid;
      } else {
        hi = mid - 1;
      }
    }
    return lo > 0 ? text.slice(0, lo) + ellipsis : ellipsis;
  }
}

// 对照深色表面 #17181C（相对亮度约 0.0092），正文目标对比度为 4.5:1。
function readableOnDark(color: string, foreground: string): string {
  if (!/^#[0-9a-f]{6}$/i.test(color)) return color;
  const linear = (offset: number) => {
    const c = Number.parseInt(color.slice(offset, offset + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  const luminance = 0.2126 * linear(1) + 0.7152 * linear(3) + 0.0722 * linear(5);
  if ((luminance + 0.05) / (0.0092 + 0.05) >= 4.5) return color;
  if (color === "#000000") return foreground;
  const lighter = `color-mix(in srgb-linear, ${color}, ${foreground} 35%)`;
  return CSS.supports("color", lighter) ? lighter : foreground;
}

/** 根据显式单元格背景色亮度自动挑选深/浅文字色，防止深色主题下浅色表头出现白底白字。 */
function contrastTextForBg(bgRgb: string, fallback: string): string {
  const m = /^#?([0-9a-f]{6})$/i.exec(bgRgb.trim());
  if (!m || !m[1]) return fallback;
  const hex = m[1];
  const r = Number.parseInt(hex.slice(0, 2), 16);
  const g = Number.parseInt(hex.slice(2, 4), 16);
  const b = Number.parseInt(hex.slice(4, 6), 16);
  const lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
  return lum > 0.55 ? "#14171d" : "#f1f5f9";
}
