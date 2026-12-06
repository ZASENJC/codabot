<template>
  <section
    v-if="!hidden"
    class="tokenUsageActivity"
    :class="{ waveActive: animatingWave, isLoading: loading && !loaded }"
    aria-label="Token 使用活跃度"
    :aria-busy="loading">
    <header class="activityHeader">
      <div class="activityTitle" :title="exactTotalTitle">
        <template v-if="loaded">
          近一年共使用 <span class="titleCount">{{ formattedTotalTokens }}</span> Token
        </template>
        <template v-else>近一年 Token 使用活跃度</template>
      </div>
      <span class="activityMeta">
        <template v-if="loaded && activeDays > 0">活跃 {{ activeDays }} 天</template>
        <template v-else-if="loaded">近 53 周</template>
      </span>
    </header>

    <div ref="scrollRef" class="gridViewport" @scroll.passive="clearTooltip">
      <div
        ref="gridRef"
        class="calendarGrid"
        role="grid"
        aria-label="近一年每日 Token 消耗热力图"
        :style="{ '--weekCols': String(weekCount) }"
        @pointerleave="onGridPointerLeave">
        <span
          v-for="label in monthLabels"
          :key="label.key"
          class="monthLabel"
          :style="{ gridColumn: String(label.col + 2) }"
          aria-hidden="true">
          {{ label.text }}
        </span>

        <span
          v-for="row in weekdayLabels"
          :key="row.row"
          class="weekdayLabel"
          :style="{ gridRow: String(row.row + 2) }"
          aria-hidden="true">
          {{ row.text }}
        </span>

        <button
          v-for="(cell, index) in cells"
          :key="cell.date"
          type="button"
          class="dayCell"
          :class="{
            isFuture: cell.future,
            isSelected: hoveredIndex === index,
          }"
          :data-level="revealed ? cell.level : 0"
          :style="{
            gridColumn: String(cell.col + 2),
            gridRow: String(cell.row + 2),
            '--col': String(cell.col),
            '--row': String(cell.row),
          }"
          :tabindex="cell.future ? -1 : index === focusedIndex ? 0 : -1"
          :disabled="cell.future"
          :aria-hidden="cell.future ? 'true' : undefined"
          :aria-label="cell.future ? undefined : cellAriaLabel(cell)"
          @pointerenter="onCellPointerEnter(index, $event)"
          @focus="onCellFocus(index, $event)"
          @blur="onCellBlur(index)"
          @click="onCellClick(index, $event)"
          @keydown="onCellKeydown(index, $event)" />
      </div>
    </div>

    <footer class="activityFooter">
      <span v-if="error" class="footerNote isError" role="status">
        <span>{{ error }}</span>
        <button type="button" class="retryBtn" @click="load(true)">重试</button>
      </span>
      <span v-else class="footerNote">统计本机每日文本模型 Token 消耗</span>

      <div class="activityLegend" aria-label="用量强度图例：从少到多">
        <span class="legendText">少</span>
        <span
          v-for="level in legendLevels"
          :key="level"
          class="legendCell"
          :data-level="level"
          aria-hidden="true" />
        <span class="legendText">多</span>
      </div>
    </footer>

    <Teleport to="body">
      <Transition name="activityTipFade">
        <div
          v-if="tooltipCell && tooltipPosition"
          ref="tooltipRef"
          class="activityTooltip"
          role="tooltip"
          :style="tooltipStyle">
          <div class="tooltipPrimary">
            <template v-if="tooltipCell.tokens > 0">
              {{ formatExactTokens(tooltipCell.tokens) }} Token
            </template>
            <template v-else>无 Token 消耗</template>
          </div>
          <div class="tooltipMeta">
            <span>{{ formatDateWithWeekday(tooltipCell.date) }}</span>
            <template v-if="tooltipCell.requests > 0">
              <span>·</span>
              <span>{{ Math.round(tooltipCell.requests) }} 次请求</span>
            </template>
          </div>
          <div v-if="tooltipBreakdown" class="tooltipBreakdown">{{ tooltipBreakdown }}</div>
        </div>
      </Transition>
    </Teleport>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import type { UsageActivity, UsageActivityDay } from "@coda/contracts/desktop";
import { isWeb } from "@/lib/host";
import { reducedMotion } from "@/lib/reducedMotion";

type ActivityCell = {
  date: string;
  col: number;
  row: number;
  future: boolean;
  tokens: number;
  requests: number;
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  level: 0 | 1 | 2 | 3 | 4;
};

type MonthLabel = {
  key: string;
  col: number;
  text: string;
};

const props = withDefaults(
  defineProps<{
    visible?: boolean;
    refreshKey?: number;
  }>(),
  {
    visible: true,
    refreshKey: 0,
  },
);
const emit = defineEmits<{ unavailable: [value: boolean] }>();

const legendLevels = [0, 1, 2, 3, 4] as const;
const weekdayNames = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"] as const;
const weekdayLabels = [
  { row: 1, text: "周一" },
  { row: 3, text: "周三" },
  { row: 5, text: "周五" },
] as const;
const defaultWeeks = 53;
const minReferenceTokens = 50_000;
const requestHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

const scrollRef = ref<HTMLElement | null>(null);
const gridRef = ref<HTMLElement | null>(null);
const tooltipRef = ref<HTMLElement | null>(null);

const activity = shallowRef<UsageActivity | null>(null);
const loaded = ref(false);
const loading = ref(false);
const hidden = ref(isWeb);
const error = ref("");
const revealed = ref(false);
const animatingWave = ref(false);

const hoveredIndex = ref<number | null>(null);
const focusedIndex = ref(0);
const tooltipAnchor = ref<DOMRect | null>(null);
const tooltipPosition = ref<{ top: number; left: number; placement: "top" | "bottom" } | null>(null);

let disposed = false;
let requestSeq = 0;
let waveTimer: ReturnType<typeof setTimeout> | undefined;
let waveRaf = 0;
let lastLoadedAt = 0;

function pad2(value: number) {
  return String(value).padStart(2, "0");
}

function dateKey(date: Date) {
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`;
}

function parseLocalDate(key: string) {
  const [year, month, day] = key.split("-").map(Number);
  return new Date(year!, (month ?? 1) - 1, day ?? 1);
}

function addDays(base: Date, offset: number) {
  return new Date(base.getFullYear(), base.getMonth(), base.getDate() + offset);
}

function fallbackRange() {
  const today = new Date();
  const start = addDays(today, -(52 * 7 + today.getDay()));
  return { startDate: dateKey(start), endDate: dateKey(today) };
}

function trimmed(value: number, digits: number) {
  return Number(value.toFixed(digits)).toString();
}

function formatCompactTokens(value: number) {
  const rounded = Math.round(value);
  if (rounded < 1_000) return String(rounded);
  if (rounded < 1_000_000) return `${trimmed(rounded / 1_000, 1)}K`;
  if (rounded < 1_000_000_000) return `${trimmed(rounded / 1_000_000, 2)}M`;
  return `${trimmed(rounded / 1_000_000_000, 2)}B`;
}

function formatHeadlineTokens(value: number) {
  const rounded = Math.round(value);
  if (rounded < 1_000_000) return rounded.toLocaleString("en-US");
  return formatCompactTokens(rounded);
}

function formatExactTokens(value: number) {
  return Math.round(value).toLocaleString("en-US");
}

function formatDateWithWeekday(key: string) {
  const date = parseLocalDate(key);
  return `${key} ${weekdayNames[date.getDay()] ?? ""}`;
}

function computeReferenceMax(days: UsageActivityDay[]) {
  const positive = days
    .map(item => item.tokens)
    .filter(tokens => Number.isFinite(tokens) && tokens > 0)
    .sort((a, b) => a - b);
  if (!positive.length) return minReferenceTokens;
  const ceiling = positive.length >= 10
    ? positive[Math.min(positive.length - 1, Math.floor((positive.length - 1) * 0.95))]!
    : positive[positive.length - 1]!;
  return Math.max(ceiling, minReferenceTokens);
}

function computeLevel(tokens: number, refMax: number): 0 | 1 | 2 | 3 | 4 {
  if (tokens <= 0) return 0;
  const score = Math.sqrt(Math.min(1, tokens / Math.max(refMax, 1)));
  if (score <= 0.28) return 1;
  if (score <= 0.54) return 2;
  if (score <= 0.78) return 3;
  return 4;
}

const calendarModel = computed(() => {
  const data = activity.value;
  const fallback = fallbackRange();
  const startDate = parseLocalDate(data?.startDate ?? fallback.startDate);
  const endDate = parseLocalDate(data?.endDate ?? fallback.endDate);
  // 网格列首始终对齐周日（行 0 = 周日 … 行 6 = 周六），确保周一/周三/周五纵轴稳定。
  const gridStart = addDays(startDate, -startDate.getDay());
  const daySpan = Math.max(0, Math.round((endDate.getTime() - gridStart.getTime()) / 86_400_000));
  const weeks = Math.max(defaultWeeks, Math.floor(daySpan / 7) + 1);

  const byDate = new Map<string, UsageActivityDay>();
  if (data) {
    for (const entry of data.days) byDate.set(entry.date, entry);
  }
  const refMax = data ? computeReferenceMax(data.days) : minReferenceTokens;
  const endKey = dateKey(endDate);

  const cellList: ActivityCell[] = [];
  const rawMonths: MonthLabel[] = [];
  let lastMonth = -1;
  let latestValidIndex = 0;

  for (let col = 0; col < weeks; col++) {
    const colStart = addDays(gridStart, col * 7);
    const month = colStart.getMonth();
    if (month !== lastMonth) {
      rawMonths.push({
        key: `${colStart.getFullYear()}-${month}`,
        col,
        text: `${month + 1}月`,
      });
      lastMonth = month;
    }

    for (let row = 0; row < 7; row++) {
      const current = addDays(gridStart, col * 7 + row);
      const key = dateKey(current);
      const future = key > endKey;
      const record = future ? undefined : byDate.get(key);
      const tokens = record?.tokens ?? 0;
      const cellIndex = cellList.length;
      if (!future) latestValidIndex = cellIndex;
      cellList.push({
        date: key,
        col,
        row,
        future,
        tokens,
        requests: record?.requests ?? 0,
        input: record?.input ?? 0,
        output: record?.output ?? 0,
        cacheRead: record?.cacheRead ?? 0,
        cacheWrite: record?.cacheWrite ?? 0,
        level: future ? 0 : computeLevel(tokens, refMax),
      });
    }
  }

  // 相邻月份间隔不足 3 列时省略首段残月，并隐藏贴近右边界容易截断或与首月重复的末月标签。
  const filteredMonths = rawMonths.filter((item, idx) => {
    const next = rawMonths[idx + 1];
    if (next && next.col - item.col < 3) return false;
    if (item.col >= weeks - 2) return false;
    return true;
  });

  return {
    weeks,
    cells: cellList,
    months: filteredMonths,
    latestValidIndex,
  };
});

const weekCount = computed(() => calendarModel.value.weeks);
const cells = computed(() => calendarModel.value.cells);
const monthLabels = computed(() => calendarModel.value.months);
const totalTokens = computed(() => activity.value?.totalTokens ?? 0);
const activeDays = computed(() => activity.value?.activeDays ?? 0);
const formattedTotalTokens = computed(() => formatHeadlineTokens(totalTokens.value));
const exactTotalTitle = computed(() =>
  loaded.value ? `近一年累计使用 ${formatExactTokens(totalTokens.value)} Token` : undefined,
);

const tooltipCell = computed(() => {
  const idx = hoveredIndex.value;
  if (idx === null) return null;
  const item = cells.value[idx];
  return item && !item.future ? item : null;
});

const tooltipBreakdown = computed(() => {
  const cell = tooltipCell.value;
  if (!cell || cell.tokens <= 0) return "";
  const parts: string[] = [];
  if (cell.input > 0) parts.push(`入 ${formatCompactTokens(cell.input)}`);
  if (cell.output > 0) parts.push(`出 ${formatCompactTokens(cell.output)}`);
  const cacheTotal = cell.cacheRead + cell.cacheWrite;
  if (cacheTotal > 0) parts.push(`缓存 ${formatCompactTokens(cacheTotal)}`);
  return parts.join(" · ");
});

const tooltipStyle = computed(() => {
  const pos = tooltipPosition.value;
  if (!pos) return undefined;
  return {
    top: `${pos.top}px`,
    left: `${pos.left}px`,
    transform: pos.placement === "top" ? "translate(-50%, -100%)" : "translate(-50%, 0)",
  };
});

function cellAriaLabel(cell: ActivityCell) {
  const dateText = formatDateWithWeekday(cell.date);
  if (cell.tokens <= 0) return `${dateText}，无 Token 消耗`;
  const req = cell.requests > 0 ? `，${Math.round(cell.requests)} 次请求` : "";
  return `${dateText}，${formatExactTokens(cell.tokens)} Token${req}`;
}

function updateTooltipPosition() {
  const anchor = tooltipAnchor.value;
  if (!anchor) {
    tooltipPosition.value = null;
    return;
  }
  const margin = 12;
  const tipWidth = tooltipRef.value?.offsetWidth ?? 180;
  const tipHeight = tooltipRef.value?.offsetHeight ?? 52;
  const centerX = anchor.left + anchor.width / 2;
  const clampedX = Math.max(margin + tipWidth / 2, Math.min(window.innerWidth - margin - tipWidth / 2, centerX));
  const showBelow = anchor.top - tipHeight - 10 < margin;
  tooltipPosition.value = {
    left: clampedX,
    top: showBelow ? anchor.bottom + 8 : anchor.top - 8,
    placement: showBelow ? "bottom" : "top",
  };
}

function showTooltipFor(index: number, element: HTMLElement | null) {
  const cell = cells.value[index];
  if (!cell || cell.future || !element) return;
  hoveredIndex.value = index;
  tooltipAnchor.value = element.getBoundingClientRect();
  updateTooltipPosition();
  void nextTick(updateTooltipPosition);
}

function clearTooltip() {
  hoveredIndex.value = null;
  tooltipAnchor.value = null;
  tooltipPosition.value = null;
}

function onCellPointerEnter(index: number, event: PointerEvent) {
  if (event.pointerType === "touch") return;
  showTooltipFor(index, event.currentTarget as HTMLElement | null);
}

function onCellFocus(index: number, event: FocusEvent) {
  focusedIndex.value = index;
  showTooltipFor(index, event.currentTarget as HTMLElement | null);
}

function onCellBlur(index: number) {
  if (hoveredIndex.value === index) clearTooltip();
}

function onCellClick(index: number, event: MouseEvent) {
  focusedIndex.value = index;
  if (hoveredIndex.value === index) {
    clearTooltip();
    return;
  }
  showTooltipFor(index, event.currentTarget as HTMLElement | null);
}

function onGridPointerLeave() {
  const activeEl = document.activeElement;
  if (activeEl && gridRef.value?.contains(activeEl)) return;
  clearTooltip();
}

function focusCellByIndex(nextIndex: number) {
  const clamped = Math.max(0, Math.min(calendarModel.value.latestValidIndex, nextIndex));
  if (cells.value[clamped]?.future) return;
  focusedIndex.value = clamped;
  void nextTick(() => {
    const buttons = gridRef.value?.querySelectorAll<HTMLButtonElement>(".dayCell");
    const target = buttons?.[clamped];
    if (target) {
      target.focus({ preventScroll: false });
      showTooltipFor(clamped, target);
    }
  });
}

function onCellKeydown(index: number, event: KeyboardEvent) {
  if (event.key === "Escape") {
    clearTooltip();
    return;
  }
  let target: number | null = null;
  if (event.key === "ArrowRight") target = index + 7;
  else if (event.key === "ArrowLeft") target = index - 7;
  else if (event.key === "ArrowDown") target = index + 1;
  else if (event.key === "ArrowUp") target = index - 1;
  else if (event.key === "Home") target = 0;
  else if (event.key === "End") target = calendarModel.value.latestValidIndex;
  if (target === null) return;
  event.preventDefault();
  focusCellByIndex(target);
}

function clearWaveTimers() {
  if (waveTimer !== undefined) {
    clearTimeout(waveTimer);
    waveTimer = undefined;
  }
  if (waveRaf) {
    cancelAnimationFrame(waveRaf);
    waveRaf = 0;
  }
}

function triggerWaveReveal() {
  clearWaveTimers();
  if (reducedMotion()) {
    animatingWave.value = false;
    revealed.value = true;
    return;
  }
  revealed.value = false;
  animatingWave.value = true;
  waveRaf = requestAnimationFrame(() => {
    waveRaf = requestAnimationFrame(() => {
      waveRaf = 0;
      if (disposed) return;
      revealed.value = true;
      waveTimer = setTimeout(() => {
        waveTimer = undefined;
        animatingWave.value = false;
      }, 780);
    });
  });
}

function scrollToLatest() {
  const el = scrollRef.value;
  if (!el || el.scrollWidth <= el.clientWidth + 1) return;
  el.scrollLeft = el.scrollWidth;
}

async function load(force = false) {
  if (isWeb || disposed) return;
  if (!force && loaded.value && Date.now() - lastLoadedAt < 15_000) return;
  const seq = ++requestSeq;
  const firstLoad = !loaded.value;
  loading.value = true;
  error.value = "";
  try {
    const response = await fetch("/api/usage/activity", {
      method: "GET",
      cache: "no-store",
      headers: requestHeaders,
      signal: AbortSignal.timeout(15_000),
    });
    if (disposed || seq !== requestSeq) return;
    if (response.status === 403) {
      // 共享/接力远端设备无权读取电脑全局用量，静默隐藏而非打断账号面板。
      hidden.value = true;
      emit("unavailable", true);
      return;
    }
    const payload = (await response.json().catch(() => null)) as {
      code?: number;
      data?: UsageActivity;
      message?: string;
    } | null;
    if (!response.ok || !payload || payload.code !== 200 || !payload.data) {
      throw new Error(payload?.message || "读取 Token 用量失败");
    }
    hidden.value = false;
    emit("unavailable", false);
    activity.value = payload.data;
    loaded.value = true;
    lastLoadedAt = Date.now();
    focusedIndex.value = calendarModel.value.latestValidIndex;
    await nextTick();
    scrollToLatest();
    if (firstLoad) triggerWaveReveal();
    else revealed.value = true;
  } catch (cause) {
    if (disposed || seq !== requestSeq) return;
    error.value = cause instanceof Error ? cause.message : "读取 Token 用量失败";
  } finally {
    if (!disposed && seq === requestSeq) loading.value = false;
  }
}

function onDocumentPointerDown(event: PointerEvent) {
  if (hoveredIndex.value === null) return;
  const target = event.target as Node | null;
  if (target && (gridRef.value?.contains(target) || tooltipRef.value?.contains(target))) return;
  clearTooltip();
}

watch(
  () => props.visible,
  visible => {
    if (!visible) {
      clearTooltip();
      return;
    }
    void load();
  },
);

watch(
  () => props.refreshKey,
  (next, prev) => {
    if (next !== prev && props.visible) void load(true);
  },
);

onMounted(() => {
  focusedIndex.value = calendarModel.value.latestValidIndex;
  document.addEventListener("pointerdown", onDocumentPointerDown, true);
  window.addEventListener("scroll", clearTooltip, true);
  window.addEventListener("resize", clearTooltip);
  if (props.visible) void load(true);
});

onBeforeUnmount(() => {
  disposed = true;
  clearWaveTimers();
  clearTooltip();
  document.removeEventListener("pointerdown", onDocumentPointerDown, true);
  window.removeEventListener("scroll", clearTooltip, true);
  window.removeEventListener("resize", clearTooltip);
});
</script>

<style lang="scss" scoped>
// Ember 活跃度热力图：深色煤火底面使 Token 消耗越高、亮度越炽热，深浅主题一致呈现 Ember 渐亮色阶。
.tokenUsageActivity {
  --emberCardBg: #151413;
  --emberCardRim: inset 0 0 0 1px rgba(255, 252, 240, 0.08), inset 0 0.5px 0 rgba(255, 252, 240, 0.11);
  --emberTextPrimary: #F1EFE8;
  --emberTextMonth: #CECDC3;
  --emberTextMuted: #8C8A83;
  --emberLevel0: #22201E;
  --emberLevel0Rim: inset 0 0 0 0.75px rgba(255, 252, 240, 0.05);
  --emberLevel1: #431A15;
  --emberLevel1Rim: inset 0 0 0 0.75px rgba(255, 165, 130, 0.09);
  --emberLevel2: #7E291D;
  --emberLevel2Rim: inset 0 0 0 0.75px rgba(255, 165, 130, 0.14);
  --emberLevel3: #C44F2D;
  --emberLevel3Rim: inset 0 0 0 0.75px rgba(255, 200, 160, 0.2);
  --emberLevel4: #F7AD7D;
  --emberLevel4Rim: inset 0 0 0 0.75px rgba(255, 242, 226, 0.44);
  --emberLevel4Glow: 0 0 6px rgba(247, 173, 125, 0.3);
  --cellGap: 2px;
  --cellRadius: 2.5px;

  position: relative;
  isolation: isolate;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  width: 100%;
  min-width: 0;
  padding: var(--uiSpace16) var(--uiSpace16) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--emberCardBg);
  box-shadow: var(--emberCardRim), var(--uiShadowNode);
  -webkit-user-select: none;
  user-select: none;

  .activityHeader {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--uiSpace12);
    min-width: 0;

    .activityTitle {
      color: var(--emberTextPrimary);
      font-size: var(--uiFontTitleSm);
      font-weight: 600;
      line-height: var(--uiLineTitleSm);
      letter-spacing: -0.01em;
      font-variant-numeric: tabular-nums;
      min-width: 0;
      overflow-wrap: anywhere;

      .titleCount {
        color: #FFF8F1;
      }
    }

    .activityMeta {
      flex-shrink: 0;
      color: var(--emberTextMuted);
      font-size: var(--uiFontLabel);
      font-weight: 400;
      line-height: var(--uiLineLabel);
      font-variant-numeric: tabular-nums;
    }
  }

  .gridViewport {
    width: calc(100% + 8px);
    min-width: 0;
    margin: -4px;
    padding: 4px;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }
  }

  .calendarGrid {
    --weekCols: 53;
    display: grid;
    grid-template-columns: 24px repeat(var(--weekCols), minmax(0, 1fr));
    grid-template-rows: auto repeat(7, auto);
    gap: var(--cellGap);
    align-items: center;
    width: 100%;
    min-width: 520px;

    .monthLabel {
      grid-row: 1;
      justify-self: start;
      min-width: 0;
      padding-bottom: var(--uiSpace4);
      color: var(--emberTextMonth);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      line-height: 1.2;
      white-space: nowrap;
      overflow: visible;
      pointer-events: none;
    }

    .weekdayLabel {
      grid-column: 1;
      display: flex;
      align-items: center;
      height: 0;
      padding-right: var(--uiSpace4);
      color: var(--emberTextMuted);
      font-size: var(--uiFontCaption);
      font-weight: 400;
      line-height: 1;
      white-space: nowrap;
      overflow: visible;
      pointer-events: none;
    }

    .dayCell {
      position: relative;
      z-index: 0;
      display: block;
      width: 100%;
      aspect-ratio: 1;
      padding: 0;
      border: 0;
      border-radius: var(--cellRadius);
      background: var(--emberLevel0);
      box-shadow: var(--emberLevel0Rim);
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseOutExpo),
        box-shadow var(--uiDurationFast) var(--uiEaseOutExpo),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &[data-level="1"] {
        background: var(--emberLevel1);
        box-shadow: var(--emberLevel1Rim);
      }

      &[data-level="2"] {
        background: var(--emberLevel2);
        box-shadow: var(--emberLevel2Rim);
      }

      &[data-level="3"] {
        background: var(--emberLevel3);
        box-shadow: var(--emberLevel3Rim);
      }

      &[data-level="4"] {
        background: var(--emberLevel4);
        box-shadow: var(--emberLevel4Rim), var(--emberLevel4Glow);
      }

      &.isFuture {
        visibility: hidden;
        pointer-events: none;
        cursor: default;
      }

      &:not(.isFuture):hover,
      &:not(.isFuture):focus-visible,
      &.isSelected {
        z-index: 2;
        outline: 0;
        transform: scale(1.24);
        box-shadow: 0 0 0 1.5px rgba(247, 173, 125, 0.78), 0 0 8px rgba(247, 173, 125, 0.35);
      }
    }
  }

  &.waveActive .calendarGrid .dayCell:not(.isFuture) {
    transition-duration: 280ms, 280ms, var(--uiDurationInstant);
    transition-delay:
      calc(var(--col, 0) * 8ms + var(--row, 0) * 14ms),
      calc(var(--col, 0) * 8ms + var(--row, 0) * 14ms),
      0ms;
  }

  .activityFooter {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace8) var(--uiSpace12);
    padding-top: var(--uiSpace2);

    .footerNote {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace8);
      color: var(--emberTextMuted);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      &.isError {
        color: #F89A8A;
      }

      .retryBtn {
        padding: 0 var(--uiSpace4);
        border: 0;
        border-radius: var(--uiRadiusSm);
        background: transparent;
        color: #F7AD7D;
        font: inherit;
        font-weight: 500;
        cursor: pointer;

        &:hover {
          text-decoration: underline;
        }

        &:focus-visible {
          outline: 0;
          background: rgba(247, 173, 125, 0.16);
        }
      }
    }

    .activityLegend {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      margin-left: auto;

      .legendText {
        padding: 0 2px;
        color: var(--emberTextMuted);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }

      .legendCell {
        display: block;
        width: 10px;
        height: 10px;
        border-radius: 2.5px;
        background: var(--emberLevel0);
        box-shadow: var(--emberLevel0Rim);

        &[data-level="1"] {
          background: var(--emberLevel1);
          box-shadow: var(--emberLevel1Rim);
        }

        &[data-level="2"] {
          background: var(--emberLevel2);
          box-shadow: var(--emberLevel2Rim);
        }

        &[data-level="3"] {
          background: var(--emberLevel3);
          box-shadow: var(--emberLevel3Rim);
        }

        &[data-level="4"] {
          background: var(--emberLevel4);
          box-shadow: var(--emberLevel4Rim), var(--emberLevel4Glow);
        }
      }
    }
  }

  @media (max-width: 640px) {
    --cellGap: 3px;
    --cellRadius: 3px;
    padding: var(--uiSpace16) var(--uiSpace12) var(--uiSpace12);

    .calendarGrid {
      min-width: 660px;
    }
  }
}

:global(html.dark) .tokenUsageActivity {
  --emberCardBg: #141312;
  --emberCardRim: inset 0 0 0 1px rgba(255, 252, 240, 0.065), inset 0 0.5px 0 rgba(255, 252, 240, 0.09);
}

.activityTooltip {
  position: fixed;
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-width: min(260px, calc(100vw - 24px));
  padding: var(--uiSpace6) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: #201E1D;
  box-shadow: inset 0 0 0 1px rgba(255, 252, 240, 0.1), var(--uiShadowMenu);
  color: #F1EFE8;
  font-family: var(--uiFontSans);
  pointer-events: none;
  white-space: nowrap;
  -webkit-user-select: none;
  user-select: none;

  .tooltipPrimary {
    font-size: var(--uiFontLabel);
    font-weight: 600;
    line-height: var(--uiLineLabel);
    font-variant-numeric: tabular-nums;
  }

  .tooltipMeta {
    display: flex;
    align-items: center;
    gap: var(--uiSpace4);
    color: #9F9D96;
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-variant-numeric: tabular-nums;
  }

  .tooltipBreakdown {
    color: #D9A17E;
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-variant-numeric: tabular-nums;
  }
}

.activityTipFade-enter-active {
  transition: opacity var(--uiDurationFast) var(--uiEaseOutExpo);
}

.activityTipFade-leave-active {
  transition: opacity var(--uiDurationInstant) var(--uiEaseExit);
}

.activityTipFade-enter-from,
.activityTipFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .tokenUsageActivity {
    .calendarGrid .dayCell {
      transition: none;

      &:not(.isFuture):hover,
      &:not(.isFuture):focus-visible,
      &.isSelected {
        transform: none;
      }
    }
  }

  .activityTipFade-enter-active,
  .activityTipFade-leave-active {
    transition: none;
  }
}
</style>
