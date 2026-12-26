<template>
  <docShell
    :title="displayTitle"
    :dirty="dirty"
    :readOnly="readOnly"
    :showUndoRedo="false"
    :showSave="false"
    :showOpenExternal="source.kind === 'workspaceFile'"
    :defaultLeftOpen="false"
    :defaultRightOpen="false"
    @openExternal="openExternal"
  >
    <template #toolbarCenter>
      <div class="excelToolbar" role="toolbar" aria-label="表格编辑工具栏">
        <button type="button" class="toolBtn" :disabled="readOnly || !canUndo" :title="`撤销 (${undoShortcut})`" @click="runUndoRedo('undo')">撤销</button>
        <button type="button" class="toolBtn" :disabled="readOnly || !canRedo" :title="`重做 (${redoShortcut})`" @click="runUndoRedo('redo')">重做</button>
        <span class="toolSep" aria-hidden="true" />
        <button type="button" class="toolBtn" :disabled="readOnly" title="加粗" @click="toggleSelectionStyle('bold')"><strong>B</strong></button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="斜体" @click="toggleSelectionStyle('italic')"><em>I</em></button>
        <select
          class="toolSelect"
          :disabled="readOnly"
          aria-label="数字格式"
          @change="onNumFmtChange"
        >
          <option value="">数字格式</option>
          <option value="General">常规</option>
          <option value="#,##0.00">千分位 0.00</option>
          <option value="0.0%">百分比 0.0%</option>
          <option value="¥#,##0.00">人民币 ¥</option>
          <option value="yyyy-mm-dd">日期 yyyy-mm-dd</option>
          <option value="[DBNum2]General">中文大写</option>
        </select>
        <span class="toolSep" aria-hidden="true" />
        <button type="button" class="toolBtn" :disabled="readOnly" title="合并选区" @click="mergeSelection(true)">合并</button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="取消合并" @click="mergeSelection(false)">拆合</button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="冻结至当前单元格" @click="toggleFreezeAtActive">
          {{ activeSheetMeta && (activeSheetMeta.freezeRows > 0 || activeSheetMeta.freezeCols > 0) ? "取消冻结" : "冻结窗格" }}
        </button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="在当前行上方插入行" @click="editAxis('insertRows')">+行</button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="删除当前行" @click="editAxis('deleteRows')">-行</button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="在当前列左侧插入列" @click="editAxis('insertCols')">+列</button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="删除当前列" @click="editAxis('deleteCols')">-列</button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="按当前列升序排列" @click="sortActiveColumn(false)">升序</button>
        <button type="button" class="toolBtn" :disabled="readOnly" title="按当前列降序排列" @click="sortActiveColumn(true)">降序</button>
        <span class="toolSep" aria-hidden="true" />
        <button v-if="meta?.isCsv" type="button" class="toolBtn" @click="toggleCsvRawMode">
          {{ csvRawMode ? "表格视图" : "纯文本视图" }}
        </button>
        <button type="button" class="toolBtn" @click="exportWorkbook('xlsx')">导出 .xlsx</button>
        <button type="button" class="toolBtn" @click="exportWorkbook('csv')">导出 .csv</button>
        <button type="button" class="toolBtn" title="导出为打印排版 PDF" @click="exportWorkbook('pdf')">导出 PDF</button>
        <button
          v-if="!readOnly"
          type="button"
          class="toolBtn primary"
          :disabled="!dirty || saving"
          @click="saveInPlace()"
        >
          {{ saving ? "保存中…" : "保存" }}
        </button>
      </div>
    </template>

    <div ref="workspaceRef" class="excelWorkspace" @keydown="onWorkspaceKeydown" @paste="onWorkspacePaste">
      <!-- 状态提示条 -->
      <div v-if="externalChangeBanner" class="excelBanner warning" role="status">
        <span>磁盘文件已被外部程序修改，建议重新载入或导出副本。</span>
        <div class="bannerActions">
          <button type="button" class="bannerBtn" @click="exportWorkbook('xlsx')">导出副本</button>
          <button type="button" class="bannerBtn" @click="openAndLoad">重新载入</button>
        </div>
      </div>
      <div v-if="lossyConfirmBlockers.length" class="excelBanner warning" role="alert">
        <span>工作簿包含可能无法完全无损往返的特性（{{ lossyConfirmBlockers.join("、") }}），可确认原位保存或导出副本。</span>
        <div class="bannerActions">
          <button type="button" class="bannerBtn" @click="exportWorkbook('xlsx')">导出副本</button>
          <button type="button" class="bannerBtn" @click="saveInPlace(true)">仍原位保存</button>
        </div>
      </div>
      <div v-if="meta?.isTemplate" class="excelBanner info" role="note">
        <span>当前打开的是 Excel 模板（.xltx），建议导出为 .xlsx 副本使用。</span>
        <button type="button" class="bannerBtn" @click="exportWorkbook('xlsx')">导出 .xlsx</button>
      </div>
      <div v-if="readOnly && meta?.readOnlyReason" class="excelBanner info" role="note">
        <span>{{ meta.readOnlyReason }}</span>
        <button type="button" class="bannerBtn" @click="exportWorkbook('xlsx')">另存为 .xlsx</button>
      </div>

      <!-- 名称框 + fx 公式栏 -->
      <div v-if="!csvRawMode" class="formulaBar">
        <span class="nameBox" title="当前活动选区">{{ selectionLabel }}</span>
        <span class="fxBadge" aria-hidden="true">fx</span>
        <input
          ref="formulaInputRef"
          v-model="formulaBarText"
          type="text"
          class="formulaInput"
          :readonly="readOnly"
          placeholder="输入数值、文本或 =公式（如 =SUM(A1:A10)）"
          aria-label="公式编辑栏"
          @focus="onFormulaBarFocus"
          @keydown="onFormulaBarKeydown"
        />
        <span
          v-if="activeCellDetail?.uncalculated"
          class="cellStatusChip warning"
          title="该公式包含未支持函数、外部链接或联网函数，已保留磁盘缓存值并标记未重算"
        >
          未重算（保留缓存值）
        </span>
        <span
          v-else-if="activeCellDetail?.possiblyStale"
          class="cellStatusChip subtle"
          title="该公式依赖未重算单元格，结果可能已过期"
        >
          可能过期
        </span>
        <span
          v-else-if="activeCellDetail?.circular"
          class="cellStatusChip warning"
          title="检测到循环引用，保留缓存值"
        >
          循环引用
        </span>
      </div>

      <!-- 主体：CSV 纯文本模式 或 HiDPI Canvas 虚拟网格 -->
      <div v-if="loadError" class="excelState" role="alert">
        <p>{{ loadError }}</p>
        <button type="button" class="bannerBtn" @click="openAndLoad">重试</button>
      </div>
      <div v-else-if="loading" class="excelState">正在加载原生表格引擎…</div>
      <div v-else-if="csvRawMode" class="csvRawWrap">
        <textarea
          v-model="csvRawText"
          class="csvRawArea"
          :readonly="readOnly"
          spellcheck="false"
          aria-label="CSV 纯文本编辑器"
        />
        <div v-if="!readOnly" class="csvRawActions">
          <button type="button" class="bannerBtn" @click="commitCsvRawText">应用并切回表格视图</button>
        </div>
      </div>
      <div
        v-else
        ref="canvasWrapRef"
        class="gridStage"
        tabindex="0"
        @wheel.prevent="onWheel"
        @pointerdown="onPointerDown"
        @pointermove="onPointerMove"
        @pointerup="onPointerUp"
        @pointercancel="onPointerUp"
        @dblclick="onCanvasDblClick"
      >
        <canvas ref="canvasRef" class="gridCanvas" />

        <!-- 唯一悬浮单元格输入框（IME 组合守卫防误跳格） -->
        <input
          v-if="inlineEditor.visible"
          ref="inlineInputRef"
          v-model="inlineEditor.text"
          type="text"
          class="floatingCellInput"
          :style="inlineEditorStyle"
          aria-label="单元格编辑器"
          @keydown="onInlineInputKeydown"
          @blur="commitInlineEdit(false)"
        />

        <!-- 垂直滚动条 -->
        <div class="vScrollTrack" aria-label="垂直滚动" @pointerdown.stop="onVScrollTrack">
          <div class="vScrollThumb" :style="vThumbStyle" />
        </div>
        <!-- 水平滚动条 -->
        <div class="hScrollTrack" aria-label="水平滚动" @pointerdown.stop="onHScrollTrack">
          <div class="hScrollThumb" :style="hThumbStyle" />
        </div>
      </div>

      <!-- 底部 Sheet 标签栏 + 状态栏 -->
      <footer class="excelFooter">
        <div class="sheetTabs" role="tablist" aria-label="工作表标签">
          <template v-for="(sh, idx) in meta?.sheets ?? []" :key="sh.id">
            <input
              v-if="renamingSheetId === sh.id"
              ref="renameSheetInputRef"
              v-model="renamingSheetName"
              type="text"
              class="sheetRenameInput"
              aria-label="重命名工作表"
              @keydown.enter.prevent="commitRenameSheet(sh)"
              @keydown.escape.prevent="cancelRenameSheet"
              @blur="commitRenameSheet(sh)"
            />
            <button
              v-else
              type="button"
              role="tab"
              class="sheetTab"
              :class="{ active: idx === activeSheetIndex }"
              :aria-selected="idx === activeSheetIndex"
              @click="switchSheet(idx)"
              @dblclick="startRenameSheet(sh)"
            >
              {{ sh.name }}
            </button>
          </template>
          <button
            v-if="!readOnly && !meta?.isCsv"
            type="button"
            class="sheetAddBtn"
            title="新建工作表"
            aria-label="新建工作表"
            @click="addNewSheet"
          >
            +
          </button>
        </div>
        <div class="statusStats">
          <span v-if="selectionStats.count > 0">计数: {{ selectionStats.count }}</span>
          <span v-if="selectionStats.numCount > 0">求和: {{ formatStatNum(selectionStats.sum) }}</span>
          <span v-if="selectionStats.numCount > 0">平均: {{ formatStatNum(selectionStats.sum / selectionStats.numCount) }}</span>
          <span v-if="activeSheetMeta" class="dimHint">
            {{ activeSheetMeta.rowCount }} 行 × {{ activeSheetMeta.colCount }} 列
          </span>
        </div>
      </footer>
    </div>
  </docShell>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { createImeGuard, docShell } from "../core/index";
import { useDocHost } from "../host";
import {
  DocApiError,
  type DocEvent,
  type DocOp,
  type DocSource,
  type ExcelCellDetail,
  type ExcelDecodedCell,
  type ExcelMetaResult,
  type ExcelSheetMeta,
  type ExcelStyleDto,
  type ExcelViewportFrame,
} from "../types";
import {
  GridCanvasRenderer,
  defaultColWidth,
  defaultRowHeight,
  type GridSelection,
} from "./gridCanvas";
import { cellKey, decodeExvpFrame, formatRangeA1, rawValTypeNumber } from "./wireDecoder";

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
    readOnlyMode?: boolean;
  }>(),
  { title: "", readOnlyMode: false },
);

const emit = defineEmits<{
  dirtyChange: [dirty: boolean];
}>();

const host = useDocHost();
const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const undoShortcut = isLinux ? "Ctrl+Z" : "Ctrl/Cmd+Z";
const redoShortcut = isLinux ? "Ctrl+Shift+Z" : "Ctrl/Cmd+Shift+Z";
const workspaceRef = ref<HTMLElement | null>(null);
const canvasRef = ref<HTMLCanvasElement | null>(null);
const canvasWrapRef = ref<HTMLElement | null>(null);
const inlineInputRef = ref<HTMLInputElement | null>(null);
const formulaInputRef = ref<HTMLInputElement | null>(null);

const sessionId = ref("");
let previewRef = false;
const sessionVersion = ref(0);
const dirty = ref(false);
const saving = ref(false);
const canUndo = ref(false);
const canRedo = ref(false);
const loading = ref(false);
const loadError = ref("");
const externalChangeBanner = ref(false);
const lossyConfirmBlockers = ref<string[]>([]);
const renamingSheetId = ref<string | null>(null);
const renamingSheetName = ref("");
const renameSheetInputRef = ref<HTMLInputElement[] | HTMLInputElement | null>(null);

const meta = ref<ExcelMetaResult | null>(null);
const activeSheetIndex = ref(0);
const stylesMap = new Map<number, ExcelStyleDto>();
const rowHeightsMap = new Map<number, number>();
const colWidthsMap = new Map<number, number>();

const viewportFrame = ref<ExcelViewportFrame | null>(null);
const frozenTopFrame = ref<ExcelViewportFrame | null>(null);
const frozenLeftFrame = ref<ExcelViewportFrame | null>(null);
const frozenCornerFrame = ref<ExcelViewportFrame | null>(null);

const scrollRow = ref(0);
const scrollCol = ref(0);
let wheelAccY = 0;
let wheelAccX = 0;
const selection = reactive<GridSelection>({
  anchorRow: 0,
  anchorCol: 0,
  focusRow: 0,
  focusCol: 0,
});
const activeCellDetail = ref<ExcelCellDetail | null>(null);
const formulaBarText = ref("");

const csvRawMode = ref(false);
const csvRawText = ref("");

const inlineEditor = reactive({
  visible: false,
  row: 0,
  col: 0,
  text: "",
  x: 0,
  y: 0,
  w: 120,
  h: 24,
});

const fillPreviewRange = ref<{ r0: number; c0: number; r1: number; c1: number } | null>(null);

let renderer: GridCanvasRenderer | null = null;
let resizeObserver: ResizeObserver | null = null;
let activeAbort: AbortController | null = null;
let viewportAbort: AbortController | null = null;
let unsubscribeEvents: (() => void) | null = null;
let openSeq = 0;
let detailSeq = 0;
let localPatchInFlight = 0;
let autoSaveTimer: ReturnType<typeof setTimeout> | null = null;
const mergeAnchorsMap = new Map<string, ExcelDecodedCell>();
const resolvedMergeAnchors = new Set<string>();

const imeGuard = createImeGuard();
let detachInlineIme: (() => void) | undefined;
let detachFormulaIme: (() => void) | undefined;

type DragKind = "none" | "select" | "fill" | "colResize" | "rowResize";
let dragMode: DragKind = "none";
let dragTargetAxis = 0;
let dragStartPx = 0;
let dragStartSize = 0;

const readOnly = computed(() => props.readOnlyMode || Boolean(meta.value?.readOnly));

const activeSheetMeta = computed<ExcelSheetMeta | null>(() => {
  const list = meta.value?.sheets ?? [];
  return list[activeSheetIndex.value] ?? list[0] ?? null;
});

const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split(/[\\/]/).at(-1) || "电子表格";
  }
  return "电子表格";
});

const selectionLabel = computed(() =>
  formatRangeA1(selection.anchorRow, selection.anchorCol, selection.focusRow, selection.focusCol),
);

const inlineEditorStyle = computed(() => ({
  left: `${inlineEditor.x}px`,
  top: `${inlineEditor.y}px`,
  minWidth: `${Math.max(inlineEditor.w, 80)}px`,
  height: `${Math.max(inlineEditor.h, 24)}px`,
}));

const maxVirtualRows = computed(() => Math.max(200, (activeSheetMeta.value?.rowCount ?? 0) + 100));
const maxVirtualCols = computed(() => Math.max(40, (activeSheetMeta.value?.colCount ?? 0) + 20));

const vThumbStyle = computed(() => {
  const ratio = Math.min(1, scrollRow.value / Math.max(1, maxVirtualRows.value - 30));
  return { top: `${ratio * 82}%`, height: "18%" };
});

const hThumbStyle = computed(() => {
  const ratio = Math.min(1, scrollCol.value / Math.max(1, maxVirtualCols.value - 12));
  return { left: `${ratio * 82}%`, width: "18%" };
});

function lookupCellAcrossFrames(r: number, c: number) {
  const key = cellKey(r, c);
  return (
    viewportFrame.value?.cells.get(key)
    ?? frozenTopFrame.value?.cells.get(key)
    ?? frozenLeftFrame.value?.cells.get(key)
    ?? frozenCornerFrame.value?.cells.get(key)
    ?? mergeAnchorsMap.get(key)
  );
}

const selectionStats = computed(() => {
  if (!viewportFrame.value && !frozenTopFrame.value && !frozenLeftFrame.value && !frozenCornerFrame.value) {
    return { count: 0, numCount: 0, sum: 0 };
  }
  const r0 = Math.min(selection.anchorRow, selection.focusRow);
  const r1 = Math.max(selection.anchorRow, selection.focusRow);
  const c0 = Math.min(selection.anchorCol, selection.focusCol);
  const c1 = Math.max(selection.anchorCol, selection.focusCol);
  if ((r1 - r0 + 1) * (c1 - c0 + 1) > 10_000) return { count: 0, numCount: 0, sum: 0 };

  let count = 0;
  let numCount = 0;
  let sum = 0;
  for (let r = r0; r <= r1; r += 1) {
    for (let c = c0; c <= c1; c += 1) {
      const cell = lookupCellAcrossFrames(r, c);
      if (!cell || !cell.displayText) continue;
      count += 1;
      if (cell.rawValType === rawValTypeNumber) {
        const cleaned = cell.displayText.replace(/[,¥￥$€£%\s]/g, "");
        const parsed = Number(cleaned);
        if (Number.isFinite(parsed)) {
          numCount += 1;
          sum += parsed;
        }
      }
    }
  }
  return { count, numCount, sum };
});

watch(dirty, val => emit("dirtyChange", val));

watch(inlineInputRef, el => {
  detachInlineIme?.();
  detachInlineIme = el ? imeGuard.attach(el) : undefined;
});

watch(formulaInputRef, el => {
  detachFormulaIme?.();
  detachFormulaIme = el ? imeGuard.attach(el) : undefined;
});

function formatStatNum(n: number): string {
  return Number.isInteger(n) ? n.toLocaleString() : n.toFixed(2);
}

function schedulePaint() {
  if (!renderer) return;
  const sh = activeSheetMeta.value;
  renderer.scheduleRender({
    viewport: viewportFrame.value,
    frozenTop: frozenTopFrame.value,
    frozenLeft: frozenLeftFrame.value,
    frozenCorner: frozenCornerFrame.value,
    mergeAnchors: mergeAnchorsMap,
    styles: stylesMap,
    scrollRow: scrollRow.value,
    scrollCol: scrollCol.value,
    freezeRows: sh?.freezeRows ?? 0,
    freezeCols: sh?.freezeCols ?? 0,
    rowHeights: rowHeightsMap,
    colWidths: colWidthsMap,
    defaultRowH: sh?.defaultRowHeightPx ?? defaultRowHeight,
    defaultColW: sh?.defaultColWidthPx ?? defaultColWidth,
    selection,
    readOnly: readOnly.value,
    fillPreviewRange: fillPreviewRange.value,
  });
}

function initRenderer() {
  if (!canvasRef.value) return;
  renderer?.destroy();
  renderer = new GridCanvasRenderer(canvasRef.value);
  resizeObserver?.disconnect();
  resizeObserver = new ResizeObserver(() => {
    void fetchViewport();
  });
  if (canvasWrapRef.value) {
    resizeObserver.observe(canvasWrapRef.value);
  }
  schedulePaint();
}

watch(canvasRef, el => {
  if (el) initRenderer();
});

async function fetchStyles(signal?: AbortSignal) {
  if (!sessionId.value) return;
  const res = (await host.transport.readRange<{ styles?: ExcelStyleDto[] }>(
    {
      sessionId: sessionId.value,
      range: { kind: "excelStyles" },
    },
    signal,
  )) as { styles?: ExcelStyleDto[] };
  if (signal?.aborted) return;
  stylesMap.clear();
  for (const st of res.styles ?? []) {
    stylesMap.set(st.id, st);
  }
}

async function fetchMeta(signal?: AbortSignal) {
  if (!sessionId.value) return;
  const res = (await host.transport.readRange<ExcelMetaResult>(
    {
      sessionId: sessionId.value,
      range: { kind: "excelMeta" },
    },
    signal,
  )) as ExcelMetaResult;
  if (signal?.aborted) return;
  meta.value = res;
  if (activeSheetIndex.value >= (res.sheets?.length ?? 1)) {
    activeSheetIndex.value = Math.max(0, (res.sheets?.length ?? 1) - 1);
  }
}

async function fetchBinaryRect(
  sheetId: string,
  rowStart: number,
  rowEnd: number,
  colStart: number,
  colEnd: number,
  signal?: AbortSignal,
): Promise<ExcelViewportFrame | null> {
  if (!sessionId.value || rowEnd < rowStart || colEnd < colStart) return null;
  const raw = await host.transport.readRange<ArrayBuffer>(
    {
      sessionId: sessionId.value,
      binary: true,
      range: {
        kind: "excelViewport",
        sheetId,
        rowStart,
        rowEnd,
        colStart,
        colEnd,
      },
    },
    signal,
  );
  if (!(raw instanceof ArrayBuffer)) return null;
  const frame = decodeExvpFrame(raw);
  for (let i = 0; i < frame.rowHeights.length; i += 1) {
    const h = frame.rowHeights[i];
    if (h !== undefined && h >= 0) rowHeightsMap.set(frame.rowStart + i, h);
  }
  for (let i = 0; i < frame.colWidths.length; i += 1) {
    const w = frame.colWidths[i];
    if (w !== undefined && w >= 0) colWidthsMap.set(frame.colStart + i, w);
  }
  return frame;
}

async function fetchViewport() {
  const sh = activeSheetMeta.value;
  if (!sessionId.value || !sh || csvRawMode.value) return;
  viewportAbort?.abort();
  const ctrl = new AbortController();
  viewportAbort = ctrl;

  const wrap = canvasWrapRef.value;
  const viewH = wrap?.clientHeight ?? 600;
  const viewW = wrap?.clientWidth ?? 960;
  const visRows = Math.min(180, Math.ceil(viewH / 20) + 12);
  const visCols = Math.min(80, Math.ceil(viewW / 64) + 8);

  const mainR0 = Math.max(sh.freezeRows, scrollRow.value);
  const mainC0 = Math.max(sh.freezeCols, scrollCol.value);

  try {
    const tasks: [
      Promise<ExcelViewportFrame | null>,
      Promise<ExcelViewportFrame | null>,
      Promise<ExcelViewportFrame | null>,
      Promise<ExcelViewportFrame | null>,
    ] = [
      fetchBinaryRect(sh.id, mainR0, mainR0 + visRows, mainC0, mainC0 + visCols, ctrl.signal),
      sh.freezeRows > 0
        ? fetchBinaryRect(sh.id, 0, sh.freezeRows - 1, mainC0, mainC0 + visCols, ctrl.signal)
        : Promise.resolve(null),
      sh.freezeCols > 0
        ? fetchBinaryRect(sh.id, mainR0, mainR0 + visRows, 0, sh.freezeCols - 1, ctrl.signal)
        : Promise.resolve(null),
      sh.freezeRows > 0 && sh.freezeCols > 0
        ? fetchBinaryRect(sh.id, 0, sh.freezeRows - 1, 0, sh.freezeCols - 1, ctrl.signal)
        : Promise.resolve(null),
    ];
    const [mainF, topF, leftF, cornerF] = await Promise.all(tasks);
    if (ctrl.signal.aborted) return;
    viewportFrame.value = mainF;
    frozenTopFrame.value = topF;
    frozenLeftFrame.value = leftF;
    frozenCornerFrame.value = cornerF;
    schedulePaint();
    void hydrateOffscreenMergeAnchors(sh.id, [mainF, topF, leftF, cornerF], ctrl.signal);
  } catch {
    // 取消或瞬态刷新错误忽略
  }
}

function clearMergeAnchorCache() {
  mergeAnchorsMap.clear();
  resolvedMergeAnchors.clear();
}

async function hydrateOffscreenMergeAnchors(
  sheetId: string,
  frames: Array<ExcelViewportFrame | null>,
  signal: AbortSignal,
) {
  const missing: Array<{ r: number; c: number; key: string }> = [];
  const queued = new Set<string>();
  for (const frame of frames) {
    if (!frame) continue;
    for (const m of frame.merges) {
      const mKey = cellKey(m.r0, m.c0);
      if (queued.has(mKey) || resolvedMergeAnchors.has(mKey)) continue;
      const loaded = lookupCellAcrossFrames(m.r0, m.c0);
      if (loaded) {
        mergeAnchorsMap.set(mKey, loaded);
        resolvedMergeAnchors.add(mKey);
        continue;
      }
      queued.add(mKey);
      missing.push({ r: m.r0, c: m.c0, key: mKey });
      if (missing.length >= 24) break;
    }
    if (missing.length >= 24) break;
  }
  if (missing.length === 0) return;

  await Promise.all(
    missing.map(async item => {
      try {
        const anchorFrame = await fetchBinaryRect(sheetId, item.r, item.r, item.c, item.c, signal);
        if (signal.aborted || activeSheetMeta.value?.id !== sheetId) return;
        const cell = anchorFrame?.cells.get(item.key);
        if (cell) {
          mergeAnchorsMap.set(item.key, cell);
        }
        resolvedMergeAnchors.add(item.key);
      } catch {
        // 取消或瞬态失败忽略
      }
    }),
  );
  if (!signal.aborted && activeSheetMeta.value?.id === sheetId) {
    schedulePaint();
  }
}

async function fetchActiveCellDetail() {
  const sh = activeSheetMeta.value;
  if (!sessionId.value || !sh) return;
  const mySeq = ++detailSeq;
  const targetRow = selection.anchorRow;
  const targetCol = selection.anchorCol;
  // 先清空旧格详情避免快敲提交时错用上一格基线
  if (activeCellDetail.value && (activeCellDetail.value.row !== targetRow || activeCellDetail.value.col !== targetCol)) {
    activeCellDetail.value = null;
  }
  try {
    const detail = (await host.transport.readRange<ExcelCellDetail>({
      sessionId: sessionId.value,
      range: {
        kind: "excelCellDetail",
        sheetId: sh.id,
        row: targetRow,
        col: targetCol,
      },
    })) as ExcelCellDetail;
    if (mySeq !== detailSeq) return;
    activeCellDetail.value = detail;
    if (!inlineEditor.visible) {
      formulaBarText.value = detail.input ?? "";
    }
  } catch {
    // 忽略单个单元格详情瞬态失败
  }
}

async function closeCurrentSession() {
  unsubscribeEvents?.();
  unsubscribeEvents = null;
  if (autoSaveTimer) {
    clearTimeout(autoSaveTimer);
    autoSaveTimer = null;
  }
  const sid = sessionId.value;
  sessionId.value = "";
  if (sid) {
    try {
      await host.transport.close(sid, { force: true, preview: previewRef });
    } catch {
      // 关闭失败不阻断卸载
    }
  }
}

async function openAndLoad() {
  const seq = ++openSeq;
  activeAbort?.abort();
  const ctrl = new AbortController();
  activeAbort = ctrl;

  await closeCurrentSession();
  loading.value = true;
  loadError.value = "";
  externalChangeBanner.value = false;
  lossyConfirmBlockers.value = [];
  csvRawMode.value = false;
  rowHeightsMap.clear();
  colWidthsMap.clear();
  clearMergeAnchorCache();
  localPatchInFlight = 0;

  try {
    const preview = props.readOnlyMode;
    const opened = await host.transport.open(props.source, { signal: ctrl.signal, preview });
    if (seq !== openSeq || ctrl.signal.aborted) {
      void host.transport.close(opened.sessionId, { force: true, preview }).catch(() => {});
      return;
    }
    previewRef = preview;
    sessionId.value = opened.sessionId;
    sessionVersion.value = opened.sessionVersion;
    dirty.value = opened.dirty;
    canUndo.value = opened.canUndo;
    canRedo.value = opened.canRedo;

    await Promise.all([fetchMeta(ctrl.signal), fetchStyles(ctrl.signal)]);
    if (seq !== openSeq || ctrl.signal.aborted) return;
    activeSheetIndex.value = meta.value?.activeSheet ?? 0;
    scrollRow.value = 0;
    scrollCol.value = 0;
    wheelAccY = 0;
    wheelAccX = 0;
    selection.anchorRow = 0;
    selection.anchorCol = 0;
    selection.focusRow = 0;
    selection.focusCol = 0;

    await nextTick();
    if (seq !== openSeq || ctrl.signal.aborted) return;
    await Promise.all([fetchViewport(), fetchActiveCellDetail()]);
    if (seq !== openSeq || ctrl.signal.aborted) return;

    unsubscribeEvents = host.transport.subscribe((event: DocEvent) => {
      if (event.sessionId !== sessionId.value) return;
      if (event.type === "externalChange") {
        externalChangeBanner.value = true;
      } else if (event.type === "saved") {
        dirty.value = false;
      } else if (event.type === "changed") {
        if (event.sessionVersion > sessionVersion.value) {
          if (localPatchInFlight > 0 && event.origin === "human") {
            sessionVersion.value = event.sessionVersion;
            dirty.value = true;
            return;
          }
          sessionVersion.value = event.sessionVersion;
          dirty.value = true;
          canUndo.value = true;
          clearMergeAnchorCache();
          void Promise.all([fetchMeta(), fetchStyles(), fetchViewport(), fetchActiveCellDetail()]);
        }
      } else if (event.type === "recalculated" && localPatchInFlight === 0) {
        clearMergeAnchorCache();
        void Promise.all([fetchViewport(), fetchActiveCellDetail()]);
      }
    });
  } catch (err) {
    if (ctrl.signal.aborted) return;
    loadError.value = err instanceof Error ? err.message : "打开电子表格失败";
  } finally {
    if (seq === openSeq) loading.value = false;
  }
}

async function applyOps(ops: DocOp[], transaction?: string) {
  if (!sessionId.value || readOnly.value) return;
  localPatchInFlight += 1;
  try {
    const res = await host.transport.patch({
      sessionId: sessionId.value,
      sessionVersion: sessionVersion.value,
      transaction,
      ops,
    });
    sessionVersion.value = Math.max(sessionVersion.value, res.sessionVersion);
    dirty.value = res.dirty;
    canUndo.value = res.canUndo;
    canRedo.value = res.canRedo;
    clearMergeAnchorCache();

    await Promise.all([fetchMeta(), fetchStyles(), fetchViewport(), fetchActiveCellDetail()]);
    scheduleAutoSave();
  } catch (err) {
    if (err instanceof DocApiError && err.code === "SESSION_VERSION") {
      host.notify("表格会话版本已更新，正在重新同步最新状态", "warning");
      await openAndLoad();
      return;
    }
    host.notify(err instanceof Error ? err.message : "表格编辑失败", "danger");
    await Promise.all([fetchMeta(), fetchViewport()]);
  } finally {
    localPatchInFlight = Math.max(0, localPatchInFlight - 1);
  }
}

function scheduleAutoSave() {
  if (readOnly.value || meta.value?.isTemplate) return;
  if (autoSaveTimer) clearTimeout(autoSaveTimer);
  autoSaveTimer = setTimeout(() => {
    autoSaveTimer = null;
    if (dirty.value && !saving.value) {
      void saveInPlace();
    }
  }, 2000);
}

async function saveInPlace(acceptLossy = false) {
  if (!sessionId.value || readOnly.value || saving.value) return;
  saving.value = true;
  try {
    await host.transport.save({ sessionId: sessionId.value, mode: "inPlace", acceptLossy });
    dirty.value = false;
    externalChangeBanner.value = false;
    lossyConfirmBlockers.value = [];
  } catch (err) {
    if (err instanceof DocApiError && err.code === "ESTALE") {
      externalChangeBanner.value = true;
      host.notify("磁盘文件已被外部程序修改，请重新载入或导出副本", "warning");
    } else if (err instanceof DocApiError && err.code === "LOSSY_ROUNDTRIP_BLOCKED") {
      const data = err.data as { blockers?: string[] } | undefined;
      lossyConfirmBlockers.value = Array.isArray(data?.blockers) && data.blockers.length
        ? data.blockers
        : ["复杂表格特性"];
      host.notify("工作簿存在不可无损特性，请在上方横幅确认原位覆盖或导出副本", "warning");
    } else {
      host.notify(err instanceof Error ? err.message : "保存电子表格失败", "danger");
    }
  } finally {
    saving.value = false;
  }
}

async function runUndoRedo(action: "undo" | "redo") {
  if (!sessionId.value || readOnly.value) return;
  if (inlineEditor.visible) await commitInlineEdit(false);
  await applyOps([{ op: action }]);
}

function setSelectionSingle(row: number, col: number) {
  const clampedR = Math.max(0, Math.min(1_048_575, row));
  const clampedC = Math.max(0, Math.min(16_383, col));
  const merge = renderer?.findMergeCovering(clampedR, clampedC);
  const r = merge ? merge.r0 : clampedR;
  const c = merge ? merge.c0 : clampedC;
  selection.anchorRow = r;
  selection.anchorCol = c;
  selection.focusRow = r;
  selection.focusCol = c;
  ensureCellVisible(r, c);
  schedulePaint();
  void fetchActiveCellDetail();
}

function ensureCellVisible(r: number, c: number) {
  const sh = activeSheetMeta.value;
  const fRows = sh?.freezeRows ?? 0;
  const fCols = sh?.freezeCols ?? 0;
  let moved = false;
  if (r >= fRows) {
    if (r < scrollRow.value) {
      scrollRow.value = r;
      moved = true;
    } else if (r > scrollRow.value + 24) {
      scrollRow.value = Math.max(fRows, r - 20);
      moved = true;
    }
  }
  if (c >= fCols) {
    if (c < scrollCol.value) {
      scrollCol.value = c;
      moved = true;
    } else if (c > scrollCol.value + 12) {
      scrollCol.value = Math.max(fCols, c - 10);
      moved = true;
    }
  }
  if (moved) void fetchViewport();
}

function openInlineEditor(initialChar?: string) {
  if (readOnly.value || !renderer) return;
  const rect = renderer.getCellRect(selection.anchorRow, selection.anchorCol);
  if (!rect) return;
  inlineEditor.visible = true;
  inlineEditor.row = selection.anchorRow;
  inlineEditor.col = selection.anchorCol;
  inlineEditor.x = rect.x;
  inlineEditor.y = rect.y;
  inlineEditor.w = rect.w;
  inlineEditor.h = rect.h;
  inlineEditor.text = initialChar !== undefined ? initialChar : (activeCellDetail.value?.input ?? "");
  void nextTick(() => {
    inlineInputRef.value?.focus();
    if (initialChar === undefined) {
      inlineInputRef.value?.select();
    }
  });
}

async function commitInlineEdit(moveNextRow: boolean) {
  if (!inlineEditor.visible) return;
  const sh = activeSheetMeta.value;
  const r = inlineEditor.row;
  const c = inlineEditor.col;
  const val = inlineEditor.text;
  inlineEditor.visible = false;
  const baselineMatchesCell = activeCellDetail.value?.row === r && activeCellDetail.value?.col === c;
  if (sh && (!baselineMatchesCell || val !== (activeCellDetail.value?.input ?? ""))) {
    await applyOps([
      {
        op: "excel.setCells",
        sheetId: sh.id,
        edits: [{ row: r, col: c, input: val }],
      },
    ]);
  }
  if (moveNextRow) {
    setSelectionSingle(r + 1, c);
  }
  canvasWrapRef.value?.focus();
}

function onInlineInputKeydown(event: KeyboardEvent) {
  if (imeGuard.shouldBlockKey(event)) return;
  if (event.key === "Enter") {
    event.preventDefault();
    void commitInlineEdit(true);
  } else if (event.key === "Tab") {
    event.preventDefault();
    const targetCol = selection.anchorCol + (event.shiftKey ? -1 : 1);
    void commitInlineEdit(false).then(() => setSelectionSingle(selection.anchorRow, targetCol));
  } else if (event.key === "Escape") {
    event.preventDefault();
    inlineEditor.visible = false;
    canvasWrapRef.value?.focus();
  }
}

function onFormulaBarFocus() {
  if (inlineEditor.visible) {
    inlineEditor.visible = false;
  }
}

function onFormulaBarKeydown(event: KeyboardEvent) {
  if (imeGuard.shouldBlockKey(event)) return;
  if (event.key === "Enter" && !readOnly.value) {
    event.preventDefault();
    const sh = activeSheetMeta.value;
    if (sh) {
      void applyOps([
        {
          op: "excel.setCells",
          sheetId: sh.id,
          edits: [{ row: selection.anchorRow, col: selection.anchorCol, input: formulaBarText.value }],
        },
      ]).then(() => setSelectionSingle(selection.anchorRow + 1, selection.anchorCol));
    }
    canvasWrapRef.value?.focus();
  } else if (event.key === "Escape") {
    formulaBarText.value = activeCellDetail.value?.input ?? "";
    canvasWrapRef.value?.focus();
  }
}

function onWheel(event: WheelEvent) {
  const sh = activeSheetMeta.value;
  const minR = sh?.freezeRows ?? 0;
  const minC = sh?.freezeCols ?? 0;
  if (!isLinux) {
    const dRows = Math.round(event.deltaY / 28);
    const dCols = Math.round(event.deltaX / 64);
    const nextR = Math.max(minR, Math.min(1_048_500, scrollRow.value + dRows));
    const nextC = Math.max(minC, Math.min(16_350, scrollCol.value + dCols));
    if (nextR !== scrollRow.value || nextC !== scrollCol.value) {
      scrollRow.value = nextR;
      scrollCol.value = nextC;
      void fetchViewport();
    }
    return;
  }
  const rowStepPx = Math.max(16, sh?.defaultRowHeightPx ?? defaultRowHeight);
  const colStepPx = Math.max(32, sh?.defaultColWidthPx ?? defaultColWidth);
  const pageH = Math.max(rowStepPx, canvasWrapRef.value?.clientHeight ?? 600);
  const pageW = Math.max(colStepPx, canvasWrapRef.value?.clientWidth ?? 960);

  let pxY = event.deltaY;
  let pxX = event.deltaX;
  if (event.deltaMode === WheelEvent.DOM_DELTA_LINE) {
    pxY *= rowStepPx;
    pxX *= colStepPx;
  } else if (event.deltaMode === WheelEvent.DOM_DELTA_PAGE) {
    pxY *= pageH;
    pxX *= pageW;
  }

  if (pxY !== 0 && wheelAccY !== 0 && Math.sign(pxY) !== Math.sign(wheelAccY)) wheelAccY = 0;
  if (pxX !== 0 && wheelAccX !== 0 && Math.sign(pxX) !== Math.sign(wheelAccX)) wheelAccX = 0;

  wheelAccY += pxY;
  wheelAccX += pxX;

  const dRows = Math.trunc(wheelAccY / rowStepPx);
  const dCols = Math.trunc(wheelAccX / colStepPx);
  wheelAccY -= dRows * rowStepPx;
  wheelAccX -= dCols * colStepPx;

  const nextR = Math.max(minR, Math.min(1_048_500, scrollRow.value + dRows));
  const nextC = Math.max(minC, Math.min(16_350, scrollCol.value + dCols));
  if ((nextR === minR && wheelAccY < 0) || (nextR === 1_048_500 && wheelAccY > 0)) wheelAccY = 0;
  if ((nextC === minC && wheelAccX < 0) || (nextC === 16_350 && wheelAccX > 0)) wheelAccX = 0;

  if (nextR !== scrollRow.value || nextC !== scrollCol.value) {
    scrollRow.value = nextR;
    scrollCol.value = nextC;
    void fetchViewport();
  }
}

function onVScrollTrack(event: PointerEvent) {
  const el = event.currentTarget as HTMLElement;
  const rect = el.getBoundingClientRect();
  const ratio = Math.max(0, Math.min(1, (event.clientY - rect.top) / Math.max(1, rect.height)));
  const minR = activeSheetMeta.value?.freezeRows ?? 0;
  scrollRow.value = Math.max(minR, Math.round(ratio * Math.max(0, maxVirtualRows.value - 30)));
  void fetchViewport();
}

function onHScrollTrack(event: PointerEvent) {
  const el = event.currentTarget as HTMLElement;
  const rect = el.getBoundingClientRect();
  const ratio = Math.max(0, Math.min(1, (event.clientX - rect.left) / Math.max(1, rect.width)));
  const minC = activeSheetMeta.value?.freezeCols ?? 0;
  scrollCol.value = Math.max(minC, Math.round(ratio * Math.max(0, maxVirtualCols.value - 12)));
  void fetchViewport();
}

function canvasLocalCoords(event: PointerEvent | MouseEvent): { x: number; y: number } {
  const rect = canvasRef.value?.getBoundingClientRect();
  if (!rect) return { x: 0, y: 0 };
  return { x: event.clientX - rect.left, y: event.clientY - rect.top };
}

function onPointerDown(event: PointerEvent) {
  if (event.button !== 0 || !renderer) return;
  if (inlineEditor.visible) void commitInlineEdit(false);
  canvasWrapRef.value?.focus();
  const { x, y } = canvasLocalCoords(event);
  const hit = renderer.hitTest(x, y);
  if (!hit) return;

  if (hit.area === "fillHandle" && !readOnly.value) {
    dragMode = "fill";
    try { (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId); } catch { /* 合成或失效指针静默忽略 */ }
    fillPreviewRange.value = {
      r0: Math.min(selection.anchorRow, selection.focusRow),
      c0: Math.min(selection.anchorCol, selection.focusCol),
      r1: Math.max(selection.anchorRow, selection.focusRow),
      c1: Math.max(selection.anchorCol, selection.focusCol),
    };
    return;
  }
  if (hit.area === "colResize" && !readOnly.value) {
    dragMode = "colResize";
    try { (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId); } catch { /* 合成或失效指针静默忽略 */ }
    dragTargetAxis = hit.col;
    dragStartPx = event.clientX;
    dragStartSize = colWidthsMap.get(hit.col) ?? defaultColWidth;
    return;
  }
  if (hit.area === "rowResize" && !readOnly.value) {
    dragMode = "rowResize";
    try { (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId); } catch { /* 合成或失效指针静默忽略 */ }
    dragTargetAxis = hit.row;
    dragStartPx = event.clientY;
    dragStartSize = rowHeightsMap.get(hit.row) ?? defaultRowHeight;
    return;
  }
  if (hit.area === "colHeader") {
    selection.anchorRow = 0;
    selection.focusRow = Math.max(0, (activeSheetMeta.value?.rowCount ?? 1) - 1);
    selection.anchorCol = hit.col;
    selection.focusCol = hit.col;
    schedulePaint();
    void fetchActiveCellDetail();
    return;
  }
  if (hit.area === "rowHeader") {
    selection.anchorRow = hit.row;
    selection.focusRow = hit.row;
    selection.anchorCol = 0;
    selection.focusCol = Math.max(0, (activeSheetMeta.value?.colCount ?? 1) - 1);
    schedulePaint();
    void fetchActiveCellDetail();
    return;
  }
  if (hit.area === "cell") {
    dragMode = "select";
    try { (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId); } catch { /* 合成或失效指针静默忽略 */ }
    if (event.shiftKey) {
      selection.focusRow = hit.row;
      selection.focusCol = hit.col;
    } else {
      selection.anchorRow = hit.row;
      selection.anchorCol = hit.col;
      selection.focusRow = hit.row;
      selection.focusCol = hit.col;
    }
    schedulePaint();
    void fetchActiveCellDetail();
  }
}

function onPointerMove(event: PointerEvent) {
  if (dragMode === "none" || !renderer) return;
  if (dragMode === "colResize") {
    const nextW = Math.max(24, Math.min(600, dragStartSize + (event.clientX - dragStartPx)));
    colWidthsMap.set(dragTargetAxis, nextW);
    schedulePaint();
    return;
  }
  if (dragMode === "rowResize") {
    const nextH = Math.max(16, Math.min(320, dragStartSize + (event.clientY - dragStartPx)));
    rowHeightsMap.set(dragTargetAxis, nextH);
    schedulePaint();
    return;
  }
  const { x, y } = canvasLocalCoords(event);
  const hit = renderer.hitTest(x, y);
  if (!hit || hit.area !== "cell") return;
  if (dragMode === "select") {
    selection.focusRow = hit.row;
    selection.focusCol = hit.col;
    schedulePaint();
  } else if (dragMode === "fill") {
    const r0 = Math.min(selection.anchorRow, selection.focusRow);
    const c0 = Math.min(selection.anchorCol, selection.focusCol);
    const r1 = Math.max(selection.anchorRow, selection.focusRow);
    const c1 = Math.max(selection.anchorCol, selection.focusCol);
    fillPreviewRange.value = {
      r0: Math.min(r0, hit.row),
      c0: Math.min(c0, hit.col),
      r1: Math.max(r1, hit.row),
      c1: Math.max(c1, hit.col),
    };
    schedulePaint();
  }
}

async function onPointerUp(event?: PointerEvent) {
  if (event) {
    try {
      (event.currentTarget as HTMLElement | null)?.releasePointerCapture?.(event.pointerId);
    } catch {
      // 未捕获时静默忽略
    }
  }
  const mode = dragMode;
  dragMode = "none";
  const sh = activeSheetMeta.value;
  if (mode === "colResize" && sh) {
    const sizePx = colWidthsMap.get(dragTargetAxis) ?? defaultColWidth;
    await applyOps([{ op: "excel.resize", sheetId: sh.id, axis: "col", index: dragTargetAxis, sizePx }]);
  } else if (mode === "rowResize" && sh) {
    const sizePx = rowHeightsMap.get(dragTargetAxis) ?? defaultRowHeight;
    await applyOps([{ op: "excel.resize", sheetId: sh.id, axis: "row", index: dragTargetAxis, sizePx }]);
  } else if (mode === "fill" && fillPreviewRange.value && sh) {
    const target = fillPreviewRange.value;
    fillPreviewRange.value = null;
    await executeFillHandle(sh.id, target);
  }
}

async function executeFillHandle(
  sheetId: string,
  target: { r0: number; c0: number; r1: number; c1: number },
) {
  const baseInput = activeCellDetail.value?.input ?? "";
  if (!baseInput) return;
  const srcR0 = Math.min(selection.anchorRow, selection.focusRow);
  const srcC0 = Math.min(selection.anchorCol, selection.focusCol);
  const srcR1 = Math.max(selection.anchorRow, selection.focusRow);
  const srcC1 = Math.max(selection.anchorCol, selection.focusCol);
  const baseNum = !baseInput.startsWith("=") && baseInput.trim() !== "" ? Number(baseInput) : Number.NaN;

  const edits: Array<{ row: number; col: number; input: string }> = [];
  let step = 1;
  for (let r = target.r0; r <= target.r1; r += 1) {
    for (let c = target.c0; c <= target.c1; c += 1) {
      if (r >= srcR0 && r <= srcR1 && c >= srcC0 && c <= srcC1) continue;
      if (Number.isFinite(baseNum)) {
        edits.push({ row: r, col: c, input: String(baseNum + step) });
        step += 1;
      } else {
        edits.push({ row: r, col: c, input: baseInput });
      }
    }
  }
  if (edits.length > 0) {
    await applyOps([{ op: "excel.setCells", sheetId, edits }]);
    selection.anchorRow = target.r0;
    selection.anchorCol = target.c0;
    selection.focusRow = target.r1;
    selection.focusCol = target.c1;
    schedulePaint();
  }
}

function onCanvasDblClick() {
  if (!readOnly.value) openInlineEditor();
}

function onWorkspaceKeydown(event: KeyboardEvent) {
  // 若焦点在公式栏或悬浮输入框，交由对应输入处理器
  const target = event.target as HTMLElement | null;
  if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT")) {
    return;
  }
  if (imeGuard.isComposingEvent(event)) return;

  const mod = event.metaKey || event.ctrlKey;
  const key = event.key;

  if (mod && key.toLowerCase() === "z" && !readOnly.value) {
    event.preventDefault();
    event.stopPropagation();
    void runUndoRedo(event.shiftKey ? "redo" : "undo");
    return;
  }
  if (mod && key.toLowerCase() === "y" && !readOnly.value) {
    event.preventDefault();
    event.stopPropagation();
    void runUndoRedo("redo");
    return;
  }
  if (mod && key.toLowerCase() === "s" && !readOnly.value) {
    event.preventDefault();
    event.stopPropagation();
    void saveInPlace();
    return;
  }
  if (mod && key.toLowerCase() === "c") {
    event.preventDefault();
    void copySelectionToClipboard();
    return;
  }
  if (mod && key.toLowerCase() === "x" && !readOnly.value) {
    event.preventDefault();
    void copySelectionToClipboard().then(() => clearSelectionCells());
    return;
  }
  // Linux 下 Ctrl+V 不在 keydown 截断：交由浏览器触发原生 DOM paste 事件，在 WebKitGTK 下无需剪贴板读取授权即可读到系统剪贴板文本。
  if (mod && key.toLowerCase() === "v" && (isLinux || !readOnly.value)) {
    if (!isLinux) {
      event.preventDefault();
      void pasteClipboardIntoSelection();
    }
    return;
  }

  const moveDelta = (dr: number, dc: number) => {
    event.preventDefault();
    if (event.shiftKey) {
      selection.focusRow = Math.max(0, Math.min(1_048_575, selection.focusRow + dr));
      selection.focusCol = Math.max(0, Math.min(16_383, selection.focusCol + dc));
      ensureCellVisible(selection.focusRow, selection.focusCol);
      schedulePaint();
    } else {
      setSelectionSingle(selection.anchorRow + dr, selection.anchorCol + dc);
    }
  };

  const stepR = mod ? Math.max(1, (activeSheetMeta.value?.rowCount ?? 1) - 1) : 1;
  const stepC = mod ? Math.max(1, (activeSheetMeta.value?.colCount ?? 1) - 1) : 1;

  if (key === "ArrowUp") moveDelta(-stepR, 0);
  else if (key === "ArrowDown") moveDelta(stepR, 0);
  else if (key === "ArrowLeft") moveDelta(0, -stepC);
  else if (key === "ArrowRight") moveDelta(0, stepC);
  else if (key === "Tab") {
    event.preventDefault();
    setSelectionSingle(selection.anchorRow, selection.anchorCol + (event.shiftKey ? -1 : 1));
  } else if (key === "Enter") {
    event.preventDefault();
    setSelectionSingle(selection.anchorRow + (event.shiftKey ? -1 : 1), selection.anchorCol);
  } else if ((key === "Delete" || key === "Backspace") && !readOnly.value) {
    event.preventDefault();
    void clearSelectionCells();
  } else if (key === "F2" && !readOnly.value) {
    event.preventDefault();
    openInlineEditor();
  } else if (!mod && !event.altKey && key.length === 1 && !readOnly.value) {
    event.preventDefault();
    openInlineEditor(key);
  }
}

async function clearSelectionCells() {
  const sh = activeSheetMeta.value;
  if (!sh || readOnly.value) return;
  const r0 = Math.min(selection.anchorRow, selection.focusRow);
  const r1 = Math.max(selection.anchorRow, selection.focusRow);
  const c0 = Math.min(selection.anchorCol, selection.focusCol);
  const c1 = Math.max(selection.anchorCol, selection.focusCol);
  const edits: Array<{ row: number; col: number; input: string }> = [];
  for (let r = r0; r <= r1 && edits.length < 5000; r += 1) {
    for (let c = c0; c <= c1 && edits.length < 5000; c += 1) {
      edits.push({ row: r, col: c, input: "" });
    }
  }
  if (edits.length > 0) {
    await applyOps([{ op: "excel.setCells", sheetId: sh.id, edits }]);
  }
}

async function copySelectionToClipboard() {
  if (typeof navigator === "undefined" || !navigator.clipboard) return;
  const r0 = Math.min(selection.anchorRow, selection.focusRow);
  const r1 = Math.max(selection.anchorRow, selection.focusRow);
  const c0 = Math.min(selection.anchorCol, selection.focusCol);
  const c1 = Math.max(selection.anchorCol, selection.focusCol);

  const tsvLines: string[] = [];
  const htmlRows: string[] = [];
  for (let r = r0; r <= r1; r += 1) {
    const cols: string[] = [];
    const tds: string[] = [];
    for (let c = c0; c <= c1; c += 1) {
      const txt = lookupCellAcrossFrames(r, c)?.displayText ?? "";
      cols.push(txt);
      tds.push(`<td>${txt.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;")}</td>`);
    }
    tsvLines.push(cols.join("\t"));
    htmlRows.push(`<tr>${tds.join("")}</tr>`);
  }
  const tsv = tsvLines.join("\n");
  const html = `<table>${htmlRows.join("")}</table>`;
  try {
    if (typeof ClipboardItem !== "undefined" && navigator.clipboard.write) {
      await navigator.clipboard.write([
        new ClipboardItem({
          "text/plain": new Blob([tsv], { type: "text/plain" }),
          "text/html": new Blob([html], { type: "text/html" }),
        }),
      ]);
    } else {
      await navigator.clipboard.writeText(tsv);
    }
  } catch {
    try {
      await navigator.clipboard.writeText(tsv);
    } catch {
      // 忽略剪贴板权限拒绝
    }
  }
}

function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

function onBeforePaste(event: Event) {
  if (readOnly.value || csvRawMode.value) return;
  const root = workspaceRef.value;
  const active = document.activeElement;
  if (!root || !active || !root.contains(active) || isEditableElement(active)) return;
  // WKWebView / WebKitGTK 依赖 beforepaste 放行非输入区域的原生粘贴事件。
  event.preventDefault();
}

function onWorkspacePaste(event: ClipboardEvent) {
  if (!isLinux || readOnly.value || csvRawMode.value) return;
  if (isEditableElement(event.target)) return;
  const raw = event.clipboardData?.getData("text/plain") ?? "";
  if (!raw) return;
  event.preventDefault();
  event.stopPropagation();
  void applyPastedTextToSelection(raw);
}

async function applyPastedTextToSelection(raw: string) {
  const sh = activeSheetMeta.value;
  if (!sh || readOnly.value || !raw) return;
  const lines = raw.replace(/\r\n/g, "\n").replace(/\r/g, "\n").split("\n");
  if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop();
  const baseR = Math.min(selection.anchorRow, selection.focusRow);
  const baseC = Math.min(selection.anchorCol, selection.focusCol);
  const edits: Array<{ row: number; col: number; input: string }> = [];
  for (let dr = 0; dr < lines.length; dr += 1) {
    const parts = lines[dr]!.split("\t");
    for (let dc = 0; dc < parts.length; dc += 1) {
      edits.push({ row: baseR + dr, col: baseC + dc, input: parts[dc] ?? "" });
    }
  }
  if (edits.length > 0) {
    await applyOps([{ op: "excel.setCells", sheetId: sh.id, edits }]);
  }
}

async function pasteClipboardIntoSelection() {
  const sh = activeSheetMeta.value;
  if (!sh || readOnly.value || typeof navigator === "undefined" || !navigator.clipboard?.readText) return;
  try {
    const raw = await navigator.clipboard.readText();
    if (!raw) return;
    await applyPastedTextToSelection(raw);
  } catch {
    host.notify("无法读取剪贴板内容", "warning");
  }
}

async function toggleSelectionStyle(prop: "bold" | "italic") {
  const sh = activeSheetMeta.value;
  if (!sh || readOnly.value) return;
  const curStyle = activeCellDetail.value ? stylesMap.get(activeCellDetail.value.styleId) : undefined;
  const nextVal = prop === "bold" ? !curStyle?.bold : !curStyle?.italic;
  await applyOps([
    {
      op: "excel.setStyle",
      sheetId: sh.id,
      ranges: [selectionLabel.value],
      stylePatch: prop === "bold" ? { bold: nextVal } : { italic: nextVal },
    },
  ]);
}

async function onNumFmtChange(event: Event) {
  const select = event.target as HTMLSelectElement;
  const code = select.value;
  select.value = "";
  const sh = activeSheetMeta.value;
  if (!sh || !code || readOnly.value) return;
  await applyOps([
    {
      op: "excel.setStyle",
      sheetId: sh.id,
      ranges: [selectionLabel.value],
      stylePatch: { numFmtCode: code },
    },
  ]);
}

async function mergeSelection(merge: boolean) {
  const sh = activeSheetMeta.value;
  if (!sh || readOnly.value) return;
  await applyOps([
    {
      op: merge ? "excel.merge" : "excel.unmerge",
      sheetId: sh.id,
      range: selectionLabel.value,
    },
  ]);
}

async function toggleFreezeAtActive() {
  const sh = activeSheetMeta.value;
  if (!sh || readOnly.value) return;
  const hasFreeze = sh.freezeRows > 0 || sh.freezeCols > 0;
  // 若活动格在 A1(0,0) 点击冻结，默认冻结首行（表头）
  const nextRows = hasFreeze ? 0 : (selection.anchorRow === 0 && selection.anchorCol === 0 ? 1 : selection.anchorRow);
  const nextCols = hasFreeze ? 0 : selection.anchorCol;
  await applyOps([
    {
      op: "excel.sheetManage",
      action: "freeze",
      sheetId: sh.id,
      freezeRows: nextRows,
      freezeCols: nextCols,
    },
  ]);
}

async function editAxis(op: "insertRows" | "deleteRows" | "insertCols" | "deleteCols") {
  const sh = activeSheetMeta.value;
  if (!sh || readOnly.value) return;
  const isRow = op === "insertRows" || op === "deleteRows";
  await applyOps([
    {
      op: `excel.${op}`,
      sheetId: sh.id,
      index: isRow ? selection.anchorRow : selection.anchorCol,
      count: 1,
    },
  ]);
}

async function sortActiveColumn(descending: boolean) {
  const sh = activeSheetMeta.value;
  if (!sh || readOnly.value) return;
  await applyOps([
    {
      op: "excel.sortFilter",
      sheetId: sh.id,
      sortSpecs: [{ colOffset: selection.anchorCol, descending }],
    },
  ]);
}

async function switchSheet(index: number) {
  if (index === activeSheetIndex.value) return;
  if (inlineEditor.visible) await commitInlineEdit(false);
  activeSheetIndex.value = index;
  scrollRow.value = 0;
  scrollCol.value = 0;
  wheelAccY = 0;
  wheelAccX = 0;
  rowHeightsMap.clear();
  colWidthsMap.clear();
  clearMergeAnchorCache();
  selection.anchorRow = 0;
  selection.anchorCol = 0;
  selection.focusRow = 0;
  selection.focusCol = 0;
  await Promise.all([fetchViewport(), fetchActiveCellDetail()]);
}

async function addNewSheet() {
  if (readOnly.value) return;
  await applyOps([{ op: "excel.sheetManage", action: "add" }]);
  if (meta.value) {
    await switchSheet(meta.value.sheets.length - 1);
  }
}

function startRenameSheet(sh: ExcelSheetMeta) {
  if (readOnly.value || meta.value?.isCsv) return;
  renamingSheetId.value = sh.id;
  renamingSheetName.value = sh.name;
  void nextTick(() => {
    const el = Array.isArray(renameSheetInputRef.value)
      ? renameSheetInputRef.value[0]
      : renameSheetInputRef.value;
    el?.focus();
    el?.select();
  });
}

function cancelRenameSheet() {
  renamingSheetId.value = null;
  renamingSheetName.value = "";
}

async function commitRenameSheet(sh: ExcelSheetMeta) {
  if (renamingSheetId.value !== sh.id) return;
  const next = renamingSheetName.value.trim();
  renamingSheetId.value = null;
  renamingSheetName.value = "";
  if (!next || next === sh.name) return;
  await applyOps([{ op: "excel.sheetManage", action: "rename", sheetId: sh.id, name: next }]);
}

async function toggleCsvRawMode() {
  if (!sessionId.value) return;
  if (!csvRawMode.value) {
    const res = (await host.transport.readRange<{ text?: string }>({
      sessionId: sessionId.value,
      range: { kind: "excelRawText" },
    })) as { text?: string };
    csvRawText.value = res.text ?? "";
    csvRawMode.value = true;
  } else {
    csvRawMode.value = false;
    await nextTick();
    await fetchViewport();
  }
}

async function commitCsvRawText() {
  if (!sessionId.value || readOnly.value) return;
  await applyOps([{ op: "excel.setRawCsvText", text: csvRawText.value }]);
  csvRawMode.value = false;
  await nextTick();
  await fetchViewport();
}

async function exportWorkbook(fmt: "xlsx" | "csv" | "pdf") {
  if (!sessionId.value) return;
  try {
    const res = await host.transport.exportDoc({ sessionId: sessionId.value, format: fmt });
    if (res.blob) {
      const url = URL.createObjectURL(res.blob);
      const a = document.createElement("a");
      a.href = url;
      const base = displayTitle.value.replace(/\.[^.]+$/, "") || "spreadsheet";
      a.download = `${base}.${fmt}`;
      document.body.append(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
      host.notify(`已导出 ${base}.${fmt}`, "info");
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : `导出 .${fmt} 失败`, "danger");
  }
}

async function openExternal() {
  if (props.source.kind !== "workspaceFile") return;
  try {
    await host.openExternally(props.source.path, props.source.directory);
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "无法调用系统默认应用打开", "danger");
  }
}

watch(
  () => props.source,
  () => {
    void openAndLoad();
  },
  { deep: true },
);

onMounted(() => {
  if (isLinux) document.addEventListener("beforepaste", onBeforePaste);
  void openAndLoad();
});

onBeforeUnmount(() => {
  if (isLinux) document.removeEventListener("beforepaste", onBeforePaste);
  openSeq += 1;
  detailSeq += 1;
  activeAbort?.abort();
  viewportAbort?.abort();
  detachInlineIme?.();
  detachFormulaIme?.();
  resizeObserver?.disconnect();
  renderer?.destroy();
  void closeCurrentSession();
});
</script>

<style scoped lang="scss">
.excelToolbar {
  display: flex;
  align-items: center;
  gap: 3px;
  flex-wrap: wrap;
  .toolBtn {
    height: 26px;
    padding: 0 6px;
    border-radius: 6px;
    border: 1px solid var(--uiBorderDefault);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 12px;
    white-space: nowrap;
    cursor: pointer;
    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
    }
    &:disabled {
      opacity: 0.45;
      cursor: not-allowed;
    }
    &.primary {
      background: var(--uiBrandFill);
      color: var(--uiTextOnBrand);
      border-color: transparent;
    }
  }
  .toolSelect {
    height: 26px;
    max-width: 90px;
    padding: 0 4px;
    border-radius: 6px;
    border: 1px solid var(--uiBorderDefault);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 12px;
  }
  .toolSep {
    width: 1px;
    height: 16px;
    background: var(--uiBorderSubtle);
    margin: 0 2px;
  }
}

.excelWorkspace {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  width: 100%;
  background: var(--uiBgCanvas);
  .excelBanner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 12px;
    font-size: 12px;
    border-bottom: 1px solid var(--uiBorderSubtle);
    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }
    &.info {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }
  }
  .bannerActions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }
  .bannerBtn {
    height: 24px;
    padding: 0 10px;
    border-radius: 6px;
    border: 1px solid var(--uiBorderDefault);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 12px;
    cursor: pointer;
  }
  .formulaBar {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--uiBorderSubtle);
    background: var(--uiBgSurface);
    .nameBox {
      min-width: 68px;
      padding: 2px 8px;
      border-radius: 5px;
      border: 1px solid var(--uiBorderDefault);
      background: var(--uiBgCanvas);
      font-size: 12px;
      font-family: var(--uiFontMono);
      text-align: center;
      color: var(--uiTextPrimary);
    }
    .fxBadge {
      font-style: italic;
      font-weight: 600;
      font-size: 12px;
      color: var(--uiTextSecondary);
      padding: 0 4px;
    }
    .formulaInput {
      flex: 1;
      height: 26px;
      padding: 0 8px;
      border: 1px solid var(--uiBorderDefault);
      border-radius: 5px;
      background: var(--uiBgCanvas);
      color: var(--uiTextPrimary);
      font-size: 12px;
      font-family: var(--uiFontMono);
    }
    .cellStatusChip {
      font-size: 11px;
      padding: 2px 7px;
      border-radius: 999px;
      white-space: nowrap;
      &.warning {
        background: var(--uiWarningTint);
        color: var(--uiWarningText);
      }
      &.subtle {
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
      }
    }
  }
  .excelState {
    margin: auto;
    font-size: 13px;
    color: var(--uiTextSecondary);
    text-align: center;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }
  .csvRawWrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding: 10px;
    gap: 8px;
    .csvRawArea {
      flex: 1;
      width: 100%;
      resize: none;
      border: 1px solid var(--uiBorderDefault);
      border-radius: 8px;
      padding: 10px;
      background: var(--uiBgSurface);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: 12px;
      line-height: 1.5;
    }
    .csvRawActions {
      display: flex;
      justify-content: flex-end;
    }
  }
  .gridStage {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    outline: none;
    user-select: none;
    .gridCanvas {
      width: calc(100% - 12px);
      height: calc(100% - 12px);
      display: block;
    }
    .floatingCellInput {
      position: absolute;
      z-index: 5;
      border: 2px solid var(--uiBrand);
      background: var(--uiBgSurface);
      color: var(--uiTextPrimary);
      padding: 0 5px;
      font-size: 13px;
      outline: none;
      box-sizing: border-box;
    }
    .vScrollTrack {
      position: absolute;
      top: 26px;
      right: 0;
      bottom: 12px;
      width: 12px;
      background: var(--uiBgSurface);
      border-left: 1px solid var(--uiBorderSubtle);
      cursor: pointer;
      .vScrollThumb {
        position: absolute;
        left: 2px;
        right: 2px;
        border-radius: 999px;
        background: var(--uiBorderControl);
      }
    }
    .hScrollTrack {
      position: absolute;
      left: 48px;
      right: 12px;
      bottom: 0;
      height: 12px;
      background: var(--uiBgSurface);
      border-top: 1px solid var(--uiBorderSubtle);
      cursor: pointer;
      .hScrollThumb {
        position: absolute;
        top: 2px;
        bottom: 2px;
        border-radius: 999px;
        background: var(--uiBorderControl);
      }
    }
  }
  .excelFooter {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 10px;
    border-top: 1px solid var(--uiBorderSubtle);
    background: var(--uiBgSurface);
    .sheetTabs {
      display: flex;
      align-items: center;
      gap: 4px;
      overflow-x: auto;
      .sheetTab {
        height: 24px;
        padding: 0 10px;
        border-radius: 5px;
        border: 1px solid transparent;
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: 12px;
        cursor: pointer;
        white-space: nowrap;
        &.active {
          background: var(--uiBgElevated);
          border-color: var(--uiBorderDefault);
          color: var(--uiTextPrimary);
          font-weight: 600;
        }
      }
      .sheetRenameInput {
        height: 24px;
        width: 112px;
        padding: 0 6px;
        border-radius: 5px;
        border: 1px solid var(--uiBrand);
        background: var(--uiBgCanvas);
        color: var(--uiTextPrimary);
        font-size: 12px;
        outline: none;
      }
      .sheetAddBtn {
        width: 24px;
        height: 24px;
        border-radius: 5px;
        border: 1px solid var(--uiBorderDefault);
        background: var(--uiBgCanvas);
        color: var(--uiTextPrimary);
        cursor: pointer;
      }
    }
    .statusStats {
      display: flex;
      align-items: center;
      gap: 12px;
      font-size: 12px;
      color: var(--uiTextSecondary);
      white-space: nowrap;
      .dimHint {
        opacity: 0.8;
      }
    }
  }
}
</style>
