<template>
  <docShell
    :title="displayTitle"
    :dirty="false"
    :readOnly="true"
    :showUndoRedo="false"
    :showSave="false"
    :showOpenExternal="source.kind === 'workspaceFile'"
    :defaultLeftOpen="false"
    :defaultRightOpen="false"
    @openExternal="openExternal"
  >
    <template #toolbarCenter>
      <div class="excelViewerBar">
        <input
          v-model="searchQuery"
          type="search"
          class="searchInput"
          placeholder="搜索表格内容…"
          aria-label="搜索表格内容"
          @keydown.enter="runSearch"
        />
        <button type="button" class="toolBtn" @click="runSearch">搜索</button>
        <span v-if="searchHits.length" class="hitCount">
          {{ activeHitIdx + 1 }} / {{ searchHits.length }}
        </span>
        <button v-if="searchHits.length > 1" type="button" class="toolBtn" @click="jumpSearchHit(-1)">上一个</button>
        <button v-if="searchHits.length > 1" type="button" class="toolBtn" @click="jumpSearchHit(1)">下一个</button>
        <button type="button" class="toolBtn" @click="exportXlsx">导出 .xlsx</button>
      </div>
    </template>

    <div class="viewerBody">
      <div v-if="activeCellDetail" class="readOnlyFormulaBar">
        <span class="cellRefChip">{{ activeCellDetail.cellRef }}</span>
        <span class="cellFormulaText">{{ activeCellDetail.formula || activeCellDetail.display || "（空）" }}</span>
        <span v-if="activeCellDetail.uncalculated" class="warnChip">未重算（保留缓存值）</span>
        <span v-else-if="activeCellDetail.possiblyStale" class="subtleChip">可能过期</span>
      </div>

      <div v-if="loadError" class="viewerState" role="alert">{{ loadError }}</div>
      <div v-else-if="loading" class="viewerState">正在加载电子表格预览…</div>
      <div
        v-else
        ref="canvasWrapRef"
        class="gridStage"
        @wheel.prevent="onWheel"
        @pointerdown="onPointerDown"
      >
        <canvas ref="canvasRef" class="gridCanvas" />
      </div>

      <footer class="viewerFooter">
        <div class="sheetTabs" role="tablist">
          <button
            v-for="(sh, idx) in meta?.sheets ?? []"
            :key="sh.id"
            type="button"
            role="tab"
            class="sheetTab"
            :class="{ active: idx === activeSheetIndex }"
            :aria-selected="idx === activeSheetIndex"
            @click="switchSheet(idx)"
          >
            {{ sh.name }}
          </button>
        </div>
        <span v-if="activeSheetMeta" class="dimHint">
          {{ activeSheetMeta.rowCount }} 行 × {{ activeSheetMeta.colCount }} 列
        </span>
      </footer>
    </div>
  </docShell>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { docShell } from "../../core/index";
import { GridCanvasRenderer, defaultColWidth, defaultRowHeight, type GridSelection } from "../../excel/gridCanvas";
import { cellKey, decodeExvpFrame } from "../../excel/wireDecoder";
import { useDocHost } from "../../host";
import type {
  DocSource,
  ExcelCellDetail,
  ExcelDecodedCell,
  ExcelMetaResult,
  ExcelSearchHit,
  ExcelSheetMeta,
  ExcelStyleDto,
  ExcelViewportFrame,
} from "../../types";

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
  }>(),
  { title: "" },
);

const emit = defineEmits<{
  cellChange: [cell: ExcelCellDetail | null, sheetName: string];
  ready: [];
}>();
const host = useDocHost();
const canvasRef = ref<HTMLCanvasElement | null>(null);
const canvasWrapRef = ref<HTMLElement | null>(null);

const sessionId = ref("");
const loading = ref(false);
const loadError = ref("");
const meta = ref<ExcelMetaResult | null>(null);
const activeSheetIndex = ref(0);
const scrollRow = ref(0);
const scrollCol = ref(0);
const selection = reactive<GridSelection>({
  anchorRow: 0,
  anchorCol: 0,
  focusRow: 0,
  focusCol: 0,
});
const activeCellDetail = ref<ExcelCellDetail | null>(null);
const searchQuery = ref("");
const searchHits = ref<ExcelSearchHit[]>([]);
const activeHitIdx = ref(0);

const stylesMap = new Map<number, ExcelStyleDto>();
const rowHeightsMap = new Map<number, number>();
const colWidthsMap = new Map<number, number>();
const mergeAnchorsMap = new Map<string, ExcelDecodedCell>();
const resolvedMergeAnchors = new Set<string>();
const viewportFrame = ref<ExcelViewportFrame | null>(null);
const frozenTopFrame = ref<ExcelViewportFrame | null>(null);
const frozenLeftFrame = ref<ExcelViewportFrame | null>(null);
const frozenCornerFrame = ref<ExcelViewportFrame | null>(null);

let renderer: GridCanvasRenderer | null = null;
let resizeObserver: ResizeObserver | null = null;
let openAbort: AbortController | null = null;
let vpAbort: AbortController | null = null;
let seqCounter = 0;

const activeSheetMeta = computed<ExcelSheetMeta | null>(() => {
  const list = meta.value?.sheets ?? [];
  return list[activeSheetIndex.value] ?? list[0] ?? null;
});

const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split(/[\\/]/).at(-1) || "电子表格预览";
  }
  return "电子表格预览";
});

function isDarkTheme(): boolean {
  if (typeof document === "undefined") return false;
  return (
    document.documentElement.classList.contains("dark") ||
    document.documentElement.getAttribute("data-theme") === "dark"
  );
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
    readOnly: true,
    dark: isDarkTheme(),
    fillPreviewRange: null,
  });
}

watch(canvasRef, el => {
  if (!el) return;
  renderer?.destroy();
  renderer = new GridCanvasRenderer(el);
  resizeObserver?.disconnect();
  resizeObserver = new ResizeObserver(() => {
    void fetchViewport();
  });
  if (canvasWrapRef.value) resizeObserver.observe(canvasWrapRef.value);
  schedulePaint();
});

async function fetchRect(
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
      range: { kind: "excelViewport", sheetId, rowStart, rowEnd, colStart, colEnd },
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
  if (!sessionId.value || !sh) return;
  vpAbort?.abort();
  const ctrl = new AbortController();
  vpAbort = ctrl;

  const h = canvasWrapRef.value?.clientHeight ?? 520;
  const w = canvasWrapRef.value?.clientWidth ?? 800;
  const visRows = Math.min(160, Math.ceil(h / 20) + 10);
  const visCols = Math.min(60, Math.ceil(w / 64) + 6);
  const r0 = Math.max(sh.freezeRows, scrollRow.value);
  const c0 = Math.max(sh.freezeCols, scrollCol.value);

  try {
    const [mainF, topF, leftF, cornerF] = await Promise.all([
      fetchRect(sh.id, r0, r0 + visRows, c0, c0 + visCols, ctrl.signal),
      sh.freezeRows > 0 ? fetchRect(sh.id, 0, sh.freezeRows - 1, c0, c0 + visCols, ctrl.signal) : Promise.resolve(null),
      sh.freezeCols > 0 ? fetchRect(sh.id, r0, r0 + visRows, 0, sh.freezeCols - 1, ctrl.signal) : Promise.resolve(null),
      sh.freezeRows > 0 && sh.freezeCols > 0
        ? fetchRect(sh.id, 0, sh.freezeRows - 1, 0, sh.freezeCols - 1, ctrl.signal)
        : Promise.resolve(null),
    ]);
    if (ctrl.signal.aborted) return;
    viewportFrame.value = mainF;
    frozenTopFrame.value = topF;
    frozenLeftFrame.value = leftF;
    frozenCornerFrame.value = cornerF;
    schedulePaint();
    void hydrateOffscreenMergeAnchors(sh.id, [mainF, topF, leftF, cornerF], ctrl.signal);
  } catch {
    // 忽略取消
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
      const inLoaded =
        viewportFrame.value?.cells.get(mKey)
        ?? frozenTopFrame.value?.cells.get(mKey)
        ?? frozenLeftFrame.value?.cells.get(mKey)
        ?? frozenCornerFrame.value?.cells.get(mKey)
        ?? mergeAnchorsMap.get(mKey);
      if (inLoaded) {
        mergeAnchorsMap.set(mKey, inLoaded);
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
        const anchorFrame = await fetchRect(sheetId, item.r, item.r, item.c, item.c, signal);
        if (signal.aborted || activeSheetMeta.value?.id !== sheetId) return;
        const cell = anchorFrame?.cells.get(item.key);
        if (cell) {
          mergeAnchorsMap.set(item.key, cell);
        }
        resolvedMergeAnchors.add(item.key);
      } catch {
        // 忽略取消
      }
    }),
  );
  if (!signal.aborted && activeSheetMeta.value?.id === sheetId) {
    schedulePaint();
  }
}

let detailAbort: AbortController | undefined;

function clearDetail() {
  detailAbort?.abort();
  activeCellDetail.value = null;
  emit("cellChange", null, "");
}

async function fetchDetail() {
  clearDetail();
  const sh = activeSheetMeta.value;
  if (!sessionId.value || !sh) return;
  const ctrl = new AbortController();
  detailAbort = ctrl;
  try {
    const cell = await host.transport.readRange<ExcelCellDetail>({
      sessionId: sessionId.value,
      range: { kind: "excelCellDetail", sheetId: sh.id, row: selection.anchorRow, col: selection.anchorCol },
    }, ctrl.signal);
    if (ctrl.signal.aborted || cell instanceof ArrayBuffer || cell.sheetId !== sh.id ||
        cell.row !== selection.anchorRow || cell.col !== selection.anchorCol) return;
    activeCellDetail.value = cell;
    emit("cellChange", cell, sh.name);
  } catch {
    // 详情不可用时保留网格，避免沿用上一格的公式或引用。
  }
}

async function closeSession() {
  const sid = sessionId.value;
  sessionId.value = "";
  if (sid) {
    try {
      await host.transport.close(sid, { preview: true, force: true });
    } catch {
      // 忽略
    }
  }
}

async function openAndLoad() {
  const seq = ++seqCounter;
  openAbort?.abort();
  const ctrl = new AbortController();
  openAbort = ctrl;

  clearDetail();
  await closeSession();
  if (seq !== seqCounter) return;
  loading.value = true;
  loadError.value = "";
  rowHeightsMap.clear();
  colWidthsMap.clear();
  clearMergeAnchorCache();

  try {
    const opened = await host.transport.open(props.source, { signal: ctrl.signal, preview: true });
    if (seq !== seqCounter) {
      void host.transport.close(opened.sessionId, { preview: true, force: true }).catch(() => {});
      return;
    }
    sessionId.value = opened.sessionId;
    const [metaRes, stylesRes] = await Promise.all([
      host.transport.readRange<ExcelMetaResult>(
        { sessionId: opened.sessionId, range: { kind: "excelMeta" } },
        ctrl.signal,
      ),
      host.transport.readRange<{ styles?: ExcelStyleDto[] }>(
        {
          sessionId: opened.sessionId,
          range: { kind: "excelStyles" },
        },
        ctrl.signal,
      ),
    ]);
    if (seq !== seqCounter) return;
    meta.value = metaRes as ExcelMetaResult;
    stylesMap.clear();
    for (const st of ((stylesRes as { styles?: ExcelStyleDto[] }).styles ?? [])) {
      stylesMap.set(st.id, st);
    }
    activeSheetIndex.value = meta.value?.activeSheet ?? 0;
    selection.anchorRow = selection.focusRow = 0;
    selection.anchorCol = selection.focusCol = 0;
    scrollRow.value = 0;
    scrollCol.value = 0;
    await nextTick();
    await Promise.all([fetchViewport(), fetchDetail()]);
    if (seq === seqCounter) emit("ready");
  } catch (err) {
    if (ctrl.signal.aborted) return;
    loadError.value = err instanceof Error ? err.message : "预览电子表格失败";
  } finally {
    if (seq === seqCounter) loading.value = false;
  }
}

function onWheel(event: WheelEvent) {
  const sh = activeSheetMeta.value;
  const nextR = Math.max(sh?.freezeRows ?? 0, Math.min(1_048_500, scrollRow.value + Math.round(event.deltaY / 28)));
  const nextC = Math.max(sh?.freezeCols ?? 0, Math.min(16_350, scrollCol.value + Math.round(event.deltaX / 64)));
  if (nextR !== scrollRow.value || nextC !== scrollCol.value) {
    scrollRow.value = nextR;
    scrollCol.value = nextC;
    void fetchViewport();
  }
}

function onPointerDown(event: PointerEvent) {
  if (!renderer || !canvasRef.value) return;
  const rect = canvasRef.value.getBoundingClientRect();
  const hit = renderer.hitTest(event.clientX - rect.left, event.clientY - rect.top);
  if (hit && hit.area === "cell") {
    selection.anchorRow = hit.row;
    selection.anchorCol = hit.col;
    selection.focusRow = hit.row;
    selection.focusCol = hit.col;
    schedulePaint();
    void fetchDetail();
  }
}

async function switchSheet(index: number) {
  activeSheetIndex.value = index;
  scrollRow.value = 0;
  scrollCol.value = 0;
  rowHeightsMap.clear();
  colWidthsMap.clear();
  clearMergeAnchorCache();
  selection.anchorRow = 0;
  selection.anchorCol = 0;
  selection.focusRow = 0;
  selection.focusCol = 0;
  await Promise.all([fetchViewport(), fetchDetail()]);
}

async function runSearch() {
  if (!sessionId.value || !searchQuery.value.trim()) {
    searchHits.value = [];
    return;
  }
  try {
    const res = await host.transport.search({
      sessionId: sessionId.value,
      query: searchQuery.value.trim(),
      maxHits: 200,
    });
    const rawHits = (res as { hits?: ExcelSearchHit[] }).hits ?? [];
    searchHits.value = rawHits;
    activeHitIdx.value = 0;
    if (rawHits.length > 0) {
      await jumpToHit(rawHits[0]!);
    }
  } catch {
    // 忽略搜索错误
  }
}

async function jumpSearchHit(step: number) {
  if (!searchHits.value.length) return;
  activeHitIdx.value = (activeHitIdx.value + step + searchHits.value.length) % searchHits.value.length;
  await jumpToHit(searchHits.value[activeHitIdx.value]!);
}

type CellLocation = Pick<ExcelSearchHit, "sheetId" | "row" | "col">;
async function jumpToHit(hit: CellLocation) {
  const idx = meta.value?.sheets.findIndex(s => s.id === hit.sheetId) ?? -1;
  if (idx < 0) return;
  if (idx !== activeSheetIndex.value) {
    activeSheetIndex.value = idx;
    rowHeightsMap.clear();
    colWidthsMap.clear();
    clearMergeAnchorCache();
  }
  scrollRow.value = Math.max(0, hit.row - 5);
  scrollCol.value = Math.max(0, hit.col - 2);
  selection.anchorRow = hit.row;
  selection.anchorCol = hit.col;
  selection.focusRow = hit.row;
  selection.focusCol = hit.col;
  await Promise.all([fetchViewport(), fetchDetail()]);
}

defineExpose({
  async locateCell(cell: CellLocation) {
    if (!meta.value?.sheets.some(sheet => sheet.id === cell.sheetId)) return false;
    await jumpToHit(cell);
    const detail = activeCellDetail.value;
    return detail?.sheetId === cell.sheetId && detail.row === cell.row && detail.col === cell.col;
  },
});

async function exportXlsx() {
  if (!sessionId.value) return;
  try {
    const res = await host.transport.exportDoc({ sessionId: sessionId.value, format: "xlsx" });
    if (res.blob) {
      const url = URL.createObjectURL(res.blob);
      const a = document.createElement("a");
      a.href = url;
      const base = displayTitle.value.replace(/\.[^.]+$/, "") || "spreadsheet";
      a.download = `${base}.xlsx`;
      document.body.append(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "导出 .xlsx 失败", "danger");
  }
}

async function openExternal() {
  if (props.source.kind !== "workspaceFile") return;
  await host.openExternally(props.source.path, props.source.directory);
}

watch(
  () => props.source,
  () => {
    void openAndLoad();
  },
  { deep: true },
);

onMounted(() => {
  void openAndLoad();
});

onBeforeUnmount(() => {
  seqCounter += 1;
  detailAbort?.abort();
  openAbort?.abort();
  vpAbort?.abort();
  resizeObserver?.disconnect();
  renderer?.destroy();
  void closeSession();
});
</script>

<style scoped lang="scss">
.excelViewerBar {
  display: flex;
  align-items: center;
  gap: 6px;
  .searchInput {
    height: 26px;
    width: 170px;
    padding: 0 8px;
    border-radius: 6px;
    border: 1px solid var(--uiBorderDefault);
    background: var(--uiBgCanvas);
    color: var(--uiTextPrimary);
    font-size: 12px;
  }
  .toolBtn {
    height: 26px;
    padding: 0 8px;
    border-radius: 6px;
    border: 1px solid var(--uiBorderDefault);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 12px;
    cursor: pointer;
    &:hover {
      background: var(--uiFillDefault);
    }
  }
  .hitCount {
    font-size: 12px;
    color: var(--uiTextSecondary);
  }
}

.viewerBody {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  width: 100%;
  background: var(--uiBgCanvas);
  .readOnlyFormulaBar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 10px;
    border-bottom: 1px solid var(--uiBorderSubtle);
    background: var(--uiBgSurface);
    font-size: 12px;
    .cellRefChip {
      padding: 1px 6px;
      border-radius: 4px;
      border: 1px solid var(--uiBorderDefault);
      font-family: var(--uiFontMono);
      color: var(--uiTextPrimary);
    }
    .cellFormulaText {
      flex: 1;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-family: var(--uiFontMono);
      color: var(--uiTextSecondary);
    }
    .warnChip {
      font-size: 11px;
      padding: 1px 6px;
      border-radius: 999px;
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }
    .subtleChip {
      font-size: 11px;
      padding: 1px 6px;
      border-radius: 999px;
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
    }
  }
  .viewerState {
    margin: auto;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }
  .gridStage {
    flex: 1;
    min-height: 0;
    overflow: hidden;
    .gridCanvas {
      width: 100%;
      height: 100%;
      display: block;
    }
  }
  .viewerFooter {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 10px;
    border-top: 1px solid var(--uiBorderSubtle);
    background: var(--uiBgSurface);
    .sheetTabs {
      display: flex;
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
        &.active {
          background: var(--uiBgElevated);
          border-color: var(--uiBorderDefault);
          color: var(--uiTextPrimary);
          font-weight: 600;
        }
      }
    }
    .dimHint {
      font-size: 12px;
      color: var(--uiTextSecondary);
    }
  }
}
</style>
