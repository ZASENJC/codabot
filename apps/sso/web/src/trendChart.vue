<template>
  <figure class="trendChart">
    <figcaption class="chartHeader">
      <span class="chartTitle">{{ title }}</span>
      <ul v-if="series.length > 1" class="chartLegend">
        <li v-for="item in series" :key="item.key">
          <span class="legendSwatch" :style="{ background: item.color }" aria-hidden="true" />
          <span>{{ item.label }}</span>
          <strong>{{ formatValue(item.values[legendIndex]) }}</strong>
        </li>
      </ul>
      <strong v-else-if="series[0]" class="singleValue">{{ formatValue(series[0].values[legendIndex]) }}</strong>
    </figcaption>

    <div ref="plotRef" class="chartPlot">
      <svg
        :viewBox="`0 0 ${width} ${height}`"
        :width="width"
        :height="height"
        role="img"
        tabindex="0"
        :aria-label="ariaLabel"
        @keydown="handleKey"
        @blur="activeIndex = null"
      >
        <g class="gridLayer">
          <g v-for="tick in ticks" :key="tick">
            <line :x1="padLeft" :x2="width - padRight" :y1="yOf(tick)" :y2="yOf(tick)" />
            <text :x="padLeft - 8" :y="yOf(tick)" text-anchor="end" dominant-baseline="middle">{{ formatTick(tick) }}</text>
          </g>
          <text
            v-for="index in xTickIndexes"
            :key="`x${index}`"
            :x="xOf(index)"
            :y="height - 8"
            :text-anchor="index === 0 ? 'start' : index === labels.length - 1 ? 'end' : 'middle'"
          >{{ shortDate(labels[index]) }}</text>
        </g>
        <!-- 倒序绘制，数值重合时第一条序列在最上层。 -->
        <path
          v-for="item in drawOrder"
          :key="item.key"
          class="seriesLine"
          :d="pathOf(item.values)"
          :style="{ stroke: item.color }"
        />
        <g v-if="activeIndex !== null">
          <line class="crosshair" :x1="xOf(activeIndex)" :x2="xOf(activeIndex)" :y1="padTop" :y2="height - padBottom" />
          <template v-for="item in series" :key="`m${item.key}`">
            <circle
              v-if="item.values[activeIndex] !== null && item.values[activeIndex] !== undefined"
              class="marker"
              :cx="xOf(activeIndex)"
              :cy="yOf(item.values[activeIndex] as number)"
              r="4"
              :style="{ fill: item.color }"
            />
          </template>
        </g>
        <rect
          class="hitArea"
          :x="padLeft"
          :y="padTop"
          :width="Math.max(0, width - padLeft - padRight)"
          :height="Math.max(0, height - padTop - padBottom)"
          @pointermove="handlePointer"
          @pointerleave="activeIndex = null"
        />
      </svg>
      <div
        v-if="activeIndex !== null"
        class="chartTooltip"
        :style="{ left: `${tooltipLeft}px` }"
        aria-hidden="true"
      >
        <span class="tooltipDate">{{ labels[activeIndex] }}</span>
        <span v-for="item in series" :key="`t${item.key}`" class="tooltipRow">
          <span class="legendSwatch" :style="{ background: item.color }" />
          <strong>{{ formatValue(item.values[activeIndex]) }}</strong>
          <span>{{ item.label }}</span>
        </span>
      </div>
    </div>

    <details class="chartTable">
      <summary>查看数据</summary>
      <div class="tableScroll">
        <table>
          <thead>
            <tr>
              <th scope="col">日期</th>
              <th v-for="item in series" :key="`h${item.key}`" scope="col">{{ item.label }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(label, index) in labels" :key="label">
              <th scope="row">{{ label }}</th>
              <td v-for="item in series" :key="`c${item.key}`">{{ formatValue(item.values[index]) }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </details>
  </figure>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";

export type TrendSeries = { key: string; label: string; color: string; values: (number | null)[] };

const props = withDefaults(defineProps<{
  title: string;
  labels: string[];
  series: TrendSeries[];
  unit?: "count" | "percent" | "minutes";
}>(), { unit: "count" });

const height = 220;
const padLeft = 44;
const padRight = 12;
const padTop = 12;
const padBottom = 28;
const plotRef = ref<HTMLElement>();
const width = ref(640);
const activeIndex = ref<number | null>(null);
let observer: ResizeObserver | undefined;

onMounted(() => {
  observer = new ResizeObserver(([entry]) => {
    if (entry) width.value = Math.max(280, Math.floor(entry.contentRect.width));
  });
  if (plotRef.value) observer.observe(plotRef.value);
});
onBeforeUnmount(() => observer?.disconnect());

// 纵轴从 0 起，按 1/2/5×10ⁿ 取整到 4 格；百分比固定到 100%。
const scale = computed(() => {
  if (props.unit === "percent") return { max: 100, step: 25 };
  const peak = Math.max(0, ...props.series.flatMap(item => item.values.filter((value): value is number => value !== null)));
  const raw = Math.max(peak, props.unit === "count" ? 4 : 1) / 4;
  const magnitude = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map(factor => factor * magnitude).find(candidate => candidate >= raw) ?? 10 * magnitude;
  const integerStep = props.unit === "count" ? Math.max(1, Math.ceil(step)) : step;
  return { max: integerStep * Math.ceil(Math.max(peak, integerStep) / integerStep), step: integerStep };
});
const ticks = computed(() => {
  const result: number[] = [];
  for (let tick = 0; tick <= scale.value.max + 1e-9; tick += scale.value.step) result.push(Number(tick.toFixed(6)));
  return result;
});
const xStep = computed(() => (props.labels.length > 1 ? (width.value - padLeft - padRight) / (props.labels.length - 1) : 0));
const xTickIndexes = computed(() => {
  const last = props.labels.length - 1;
  if (last < 0) return [];
  return last === 0 ? [0] : [...new Set([0, Math.round(last / 2), last])];
});
const drawOrder = computed(() => [...props.series].reverse());
const legendIndex = computed(() => activeIndex.value ?? props.labels.length - 1);
const tooltipLeft = computed(() => {
  const x = activeIndex.value === null ? 0 : xOf(activeIndex.value);
  return Math.min(Math.max(x + 12, 0), Math.max(0, width.value - 180));
});
const ariaLabel = computed(() => {
  const last = props.labels.length - 1;
  const latest = props.series.map(item => `${item.label} ${formatValue(item.values[last])}`).join("，");
  return `${props.title}，${props.labels[0] ?? ""} 至 ${props.labels[last] ?? ""}，最新一天：${latest}。可用左右方向键逐日查看。`;
});

function xOf(index: number) {
  return props.labels.length > 1 ? padLeft + index * xStep.value : (padLeft + width.value - padRight) / 2;
}

function yOf(value: number) {
  return padTop + (1 - value / scale.value.max) * (height - padTop - padBottom);
}

function pathOf(values: (number | null)[]) {
  let path = "";
  let drawing = false;
  values.forEach((value, index) => {
    if (value === null) {
      drawing = false;
      return;
    }
    path += `${drawing ? "L" : "M"}${xOf(index).toFixed(1)},${yOf(value).toFixed(1)}`;
    drawing = true;
  });
  return path;
}

function formatValue(value: number | null | undefined) {
  if (value === null || value === undefined) return "—";
  if (props.unit === "percent") return `${value.toFixed(1)}%`;
  if (props.unit === "minutes") return `${value.toFixed(1)} 分钟`;
  return value.toLocaleString("zh-CN");
}

function formatTick(value: number) {
  if (props.unit === "percent") return `${value}%`;
  return value >= 10_000 ? `${(value / 10_000).toFixed(value % 10_000 ? 1 : 0)}万` : String(Number(value.toFixed(2)));
}

function shortDate(value: string | undefined) {
  return value ? value.slice(5) : "";
}

function handlePointer(event: PointerEvent) {
  const svg = (event.currentTarget as SVGElement).ownerSVGElement;
  if (!svg || !props.labels.length) return;
  const rect = svg.getBoundingClientRect();
  const x = ((event.clientX - rect.left) / rect.width) * width.value;
  activeIndex.value = props.labels.length > 1
    ? Math.min(props.labels.length - 1, Math.max(0, Math.round((x - padLeft) / xStep.value)))
    : 0;
}

function handleKey(event: KeyboardEvent) {
  const last = props.labels.length - 1;
  if (last < 0) return;
  const current = activeIndex.value ?? last;
  const next = event.key === "ArrowLeft" ? current - 1
    : event.key === "ArrowRight" ? current + 1
    : event.key === "Home" ? 0
    : event.key === "End" ? last
    : undefined;
  if (event.key === "Escape") {
    activeIndex.value = null;
    return;
  }
  if (next === undefined) return;
  event.preventDefault();
  activeIndex.value = Math.min(last, Math.max(0, next));
}
</script>

<style lang="scss" scoped>
.trendChart {
  margin: 0;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  .chartHeader {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--uiSpace8) var(--uiSpace16);

    .chartTitle {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 600;
    }

    .singleValue {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      font-variant-numeric: tabular-nums;
    }
  }

  .chartLegend {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace4) var(--uiSpace16);
    margin: 0;
    padding: 0;
    list-style: none;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);

    li {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);

      strong {
        color: var(--uiTextPrimary);
        font-variant-numeric: tabular-nums;
      }
    }
  }

  .legendSwatch {
    flex-shrink: 0;
    width: 12px;
    height: 3px;
    border-radius: var(--uiRadiusFull);
  }

  .chartPlot {
    position: relative;
    min-width: 0;

    svg {
      display: block;
      width: 100%;
      height: auto;
      overflow: visible;
      border-radius: var(--uiRadiusSm);

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTint);
      }
    }

    .gridLayer {
      line {
        stroke: var(--uiBorderSubtle);
        stroke-width: 1;
      }

      text {
        fill: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        font-variant-numeric: tabular-nums;
      }
    }

    .seriesLine {
      fill: none;
      stroke-width: 2;
      stroke-linecap: round;
      stroke-linejoin: round;
    }

    .crosshair {
      stroke: var(--uiBorderDefault);
      stroke-width: 1;
    }

    .marker {
      stroke: var(--uiBgSurface);
      stroke-width: 2;
    }

    .hitArea {
      fill: transparent;
      cursor: crosshair;
    }
  }

  .chartTooltip {
    position: absolute;
    top: 0;
    z-index: 2;
    min-width: 140px;
    max-width: 180px;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    pointer-events: none;

    .tooltipDate {
      color: var(--uiTextTertiary);
    }

    .tooltipRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);

      strong {
        color: var(--uiTextPrimary);
        font-variant-numeric: tabular-nums;
      }
    }
  }

  .chartTable {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);

    summary {
      width: fit-content;
      cursor: pointer;
      border-radius: var(--uiRadiusSm);
    }

    .tableScroll {
      max-height: 240px;
      margin-top: var(--uiSpace8);
      overflow: auto;
    }

    table {
      width: 100%;
      border-collapse: collapse;
      font-variant-numeric: tabular-nums;
    }

    th,
    td {
      padding: var(--uiSpace4) var(--uiSpace8);
      border-bottom: 1px solid var(--uiBorderSubtle);
      text-align: right;
      white-space: nowrap;
    }

    th[scope="row"],
    thead th:first-child {
      text-align: left;
      font-weight: 400;
    }
  }
}
</style>
