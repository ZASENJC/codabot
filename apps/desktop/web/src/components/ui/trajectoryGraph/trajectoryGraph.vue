<template>
  <section
    class="trajectoryCard"
    :class="{ open: isOpen, running: isRunning, error: summary.status === 'error' }"
    :data-status="summary.status">
    <div class="trajectoryHeaderRow">
      <button
        type="button"
        class="trajectoryHeader"
        data-quote-skip="1"
        :aria-expanded="isOpen"
        @click="toggleOpen">
        <span class="headerLeading">
          <!-- 小型轨道分支图标：运行中亮起品牌色脉冲，失败换警示，完成后静态收敛 -->
          <icon-alert-circle v-if="summary.status === 'error'" class="headerStatusIcon error" :size="15" aria-hidden="true" />
          <svg
            v-else
            class="headerGraphIcon"
            :class="{ live: isRunning }"
            width="16"
            height="16"
            viewBox="0 0 16 16"
            fill="none"
            aria-hidden="true">
            <path
              d="M3.5 11.5C3.5 8.2 8 8.2 8 4.8C8 8.2 12.5 8.2 12.5 11.5"
              stroke="currentColor"
              stroke-width="1.35"
              stroke-linecap="round" />
            <circle cx="8" cy="4.2" r="2" class="glyphNode main" />
            <circle cx="3.5" cy="11.8" r="1.7" class="glyphNode left" />
            <circle cx="12.5" cy="11.8" r="1.7" class="glyphNode right" />
          </svg>

          <span class="headerTickerViewport">
            <transition name="trajectoryRoll">
              <span :key="summary.tickerKey" class="headerTickerLine">
                <span class="headerHeadline" :class="{ shimmer: isRunning }">{{ summary.headline }}</span>
                <span
                  v-if="!isOpen && summary.detail"
                  class="headerDetail"
                  :class="{ prose: !summary.detailMono }"
                  :title="summary.detail">
                  {{ summary.detail }}
                </span>
              </span>
            </transition>
          </span>
        </span>

        <span class="headerStats">
          <!-- 折叠态微型轨迹指纹：一眼区分纯调研、改代码、跑测试与失败节点 -->
          <span
            v-if="!isOpen && fingerprintDots.length"
            class="headerFingerprint"
            aria-hidden="true">
            <span
              v-for="dot in fingerprintDots"
              :key="dot.key"
              class="fingerprintDot"
              :class="{ error: dot.error, thinking: dot.thinking }"
              :style="{ '--dotColor': dot.color }" />
          </span>
          <span v-if="summary.stepCountLabel" class="headerMeta tabularNums">{{ summary.stepCountLabel }}</span>
          <span v-if="summary.diff && (summary.diff.added > 0 || summary.diff.removed > 0)" class="headerDiff tabularNums">
            <span v-if="summary.diff.added > 0" class="added">+{{ summary.diff.added }}</span>
            <span v-if="summary.diff.removed > 0" class="removed">-{{ summary.diff.removed }}</span>
          </span>
          <span v-if="summary.duration" class="headerMeta tabularNums">{{ summary.duration }}</span>
          <icon-chevron-right class="headerChevron" :class="{ open: isOpen }" :size="14" aria-hidden="true" />
        </span>
      </button>

      <button
        v-if="isOpen && expandedStepKeys.size >= 2"
        type="button"
        class="collapseAllBtn"
        data-quote-skip="1"
        title="收起全部步骤详情"
        @click="collapseAllSteps">
        收起详情
      </button>
    </div>

    <transition
      name="trajectoryAccordion"
      @before-enter="onAccordionStart"
      @after-enter="onAccordionAfterEnter"
      @enter-cancelled="onAccordionCancel"
      @before-leave="onAccordionStart"
      @after-leave="onAccordionAfterLeave"
      @leave-cancelled="onAccordionCancel">
      <div v-if="isOpen" class="trajectoryAccordion">
        <div class="trajectoryAccordionInner">
          <div class="trajectoryBody">
            <div ref="contentRef" class="trajectoryContent">
            <!-- 多轨分流 SVG 流线层：统一圆弧重合汇流、线性渐变交接色、负空间断线遮罩与因果路径高亮 -->
            <svg
              class="trajectorySvg"
              :width="layout.railWidth"
              :height="Math.max(layout.totalHeight, 34)"
              :viewBox="`0 0 ${layout.railWidth} ${Math.max(layout.totalHeight, 34)}`"
              aria-hidden="true">
              <defs>
                <mask
                  :id="nodeCutoutMaskId"
                  maskUnits="userSpaceOnUse"
                  x="-16"
                  y="-16"
                  :width="layout.railWidth + 32"
                  :height="Math.max(layout.totalHeight, 34) + 32">
                  <rect
                    x="-16"
                    y="-16"
                    :width="layout.railWidth + 32"
                    :height="Math.max(layout.totalHeight, 34) + 32"
                    fill="white" />
                  <circle
                    v-for="node in layout.nodes"
                    :key="`cut:${node.key}`"
                    :cx="node.x"
                    :cy="node.y"
                    :r="nodeCutoutRadius"
                    fill="black" />
                </mask>

                <linearGradient
                  v-for="grad in edgeGradients"
                  :key="grad.id"
                  :id="grad.id"
                  gradientUnits="userSpaceOnUse"
                  :x1="grad.x1"
                  :y1="grad.y1"
                  :x2="grad.x2"
                  :y2="grad.y2">
                  <stop offset="0%" :stop-color="grad.fromColor" />
                  <stop :offset="grad.midOffset" :stop-color="grad.midColor" />
                  <stop offset="100%" :stop-color="grad.toColor" />
                </linearGradient>
              </defs>

              <g :mask="`url(#${nodeCutoutMaskId})`">
                <path
                  v-for="item in renderedEdges"
                  :key="item.edge.id"
                  class="railEdge"
                  :class="{
                    active: item.edge.active,
                    failed: item.edge.failed,
                    traced: item.traced,
                    dimmed: item.dimmed,
                    growing: item.growing,
                  }"
                  :d="item.edge.d"
                  :stroke="item.stroke"
                  :pathLength="item.growing ? 100 : undefined" />

                <path
                  v-for="edge in activeEdges"
                  :key="`pulse:${edge.id}`"
                  class="railPulse"
                  :d="edge.d"
                  :stroke="edge.toColor"
                  pathLength="100" />
              </g>

              <!-- 仅在极少数交错并行行（本节点右侧有其他轨垂直穿过）时，绘制细弱水平牵引线将图标与文字视觉连接 -->
              <line
                v-for="node in leaderNodes"
                :key="`leader:${node.key}`"
                class="railLeader"
                :x1="node.x + nodeCutoutRadius"
                :y1="node.y"
                :x2="node.textLeft - 4"
                :y2="node.y"
                :stroke="node.color" />
            </svg>

            <!-- 步骤列表：裸图标直接悬于流线节点坐标，动词退后、目标提亮，悬停联动追踪因果支路 -->
            <div class="trajectoryRows">
              <div
                v-for="(step, idx) in steps"
                :key="step.key"
                :ref="el => setStepRowRef(idx, el)"
                class="trajectoryRowWrap"
                :class="{ entering: enteringStepKeys.has(step.key) }"
                :data-lane="step.lane"
                :data-status="step.status">
                <button
                  type="button"
                  class="trajectoryRowBtn"
                  :class="{
                    expanded: isStepExpanded(step.key),
                    failed: step.status === 'error',
                    running: step.status === 'running',
                    staticRow: step.expandable === false,
                    lineageFocus: hasActiveTrace && tracedLineage.nodeIndices.has(idx),
                    lineageDimmed: hasActiveTrace && !tracedLineage.nodeIndices.has(idx),
                  }"
                  :style="rowBtnStyle(idx)"
                  data-quote-skip="1"
                  :disabled="step.expandable === false"
                  :aria-expanded="step.expandable === false ? undefined : isStepExpanded(step.key)"
                  @mouseenter="onRowHover(idx)"
                  @mouseleave="onRowLeave(idx)"
                  @focus="onRowHover(idx)"
                  @blur="onRowLeave(idx)"
                  @click="toggleStep(step)">
                  <span
                    class="trajectoryNodeIcon"
                    :class="{
                      thinking: nodeAt(idx)?.shape === 'ring',
                      active: nodeAt(idx)?.active,
                      failed: nodeAt(idx)?.failed,
                    }"
                    :style="{ '--nodeColor': nodeAt(idx)?.color }"
                    aria-hidden="true">
                    <component :is="stepIcon(step)" class="nodeGlyph" :size="14" />
                  </span>
                  <span
                    class="stepRowBody"
                    :style="rowBodyStyle(idx)">
                    <span class="stepVerb" :class="{ shimmer: step.status === 'running', solo: !step.target }">{{ stepViews[idx]?.verb }}</span>
                    <span
                      v-if="step.target"
                      class="stepTarget"
                      :class="{
                        mono: step.targetMono !== false,
                        prose: step.targetMono === false,
                      }"
                      :title="step.target">
                      <template v-if="stepViews[idx]?.pathSplit">
                        <span class="targetPathPrefix">{{ stepViews[idx]!.pathSplit!.prefix }}</span><span class="targetPathLeaf">{{ stepViews[idx]!.pathSplit!.leaf }}</span>
                      </template>
                      <template v-else>{{ step.target }}</template>
                    </span>
                    <span class="stepMeta">
                      <span v-if="step.diff && (step.diff.added > 0 || step.diff.removed > 0)" class="stepDiff tabularNums">
                        <span v-if="step.diff.added > 0" class="added">+{{ step.diff.added }}</span>
                        <span v-if="step.diff.removed > 0" class="removed">-{{ step.diff.removed }}</span>
                      </span>
                      <span v-if="step.duration" class="stepDurationWrap">
                        <span class="stepDuration tabularNums">{{ step.duration }}</span>
                        <span
                          v-if="durationRatio(idx) > 0"
                          class="stepDurationBar"
                          aria-hidden="true">
                          <span
                            class="stepDurationFill"
                            :style="{
                              width: `${Math.round(durationRatio(idx) * 100)}%`,
                              background: nodeAt(idx)?.color,
                            }" />
                        </span>
                      </span>
                      <span v-if="step.status === 'pending'" class="stepState">等待确认</span>
                      <span v-else-if="step.status === 'error'" class="stepState error">失败</span>
                      <span v-else-if="step.status === 'interrupted'" class="stepState">已中断</span>
                      <icon-chevron-right
                        v-if="step.expandable !== false"
                        class="stepChevron"
                        :class="{ open: isStepExpanded(step.key) }"
                        :size="13"
                        aria-hidden="true" />
                    </span>
                  </span>
                </button>

              <div
                v-if="step.expandable !== false && isStepExpanded(step.key)"
                class="trajectoryStepDetail"
                :class="{ thinkingDetail: step.kind === 'thinking' }"
                :style="{ paddingLeft: `${nodeAt(idx)?.detailLeft ?? 24}px` }">
                <slot name="stepDetail" :step="step" :index="idx" />
              </div>
            </div>
          </div>
            </div>
          </div>
        </div>
      </div>
    </transition>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, useId, watch, type Component, type ComponentPublicInstance } from "vue";
import {
  IconAlertCircle,
  IconAtom,
  IconChevronRight,
  IconFileDiff,
  IconFileText,
  IconSearch,
  IconTerminal2,
  IconUsersGroup,
} from "@tabler/icons-vue";
import {
  buildFingerprintDots,
  computeTrajectoryLayout,
  nodeCutoutRadius,
  nodeIconHalf,
  parseStepDurationMs,
  traceCausalLineage,
} from "./layout";
import type { TrajectoryStep, TrajectorySummary } from "./types";

const props = defineProps<{
  steps: readonly TrajectoryStep[];
  summary: TrajectorySummary;
  /** 外部初始控制某一步骤展开（可选）。 */
  initialExpandedStepKeys?: readonly string[];
}>();

const emit = defineEmits<{
  layoutChange: [];
  stepToggle: [payload: { key: string; open: boolean }];
}>();

const isRunning = computed(() => props.summary.status === "running");

// 运行中默认自动展开限高视口，结束后自动折叠（除非用户手动打开了某步详情或主动点击切换）。
const userOverride = ref<"expanded" | "collapsed" | null>(null);
const expandedStepKeys = reactive(new Set<string>(props.initialExpandedStepKeys ?? []));
const hasExpandedStep = computed(() => expandedStepKeys.size > 0);
const isOpen = computed(() => (userOverride.value !== null ? userOverride.value === "expanded" : isRunning.value));

const fingerprintDots = computed(() => buildFingerprintDots(props.steps, 10));

function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

watch(isRunning, (nowRunning, prevRunning) => {
  if (nowRunning && !prevRunning) {
    userOverride.value = null;
    void nextTick(() => {
      scheduleMeasure();
      emit("layoutChange");
    });
  } else if (!nowRunning && prevRunning) {
    if (!hasExpandedStep.value) {
      userOverride.value = null;
    }
    void nextTick(() => {
      emit("layoutChange");
    });
  }
});

const isAccordionTransitioning = ref(false);

function onAccordionStart() {
  isAccordionTransitioning.value = true;
}

function onAccordionAfterEnter() {
  isAccordionTransitioning.value = false;
  if (hasExpandedStep.value) scheduleMeasure();
  emit("layoutChange");
}

function onAccordionAfterLeave() {
  isAccordionTransitioning.value = false;
  if (measuredCenters.value.length) measuredCenters.value = [];
  if (measuredHeight.value) measuredHeight.value = 0;
  emit("layoutChange");
}

function onAccordionCancel() {
  isAccordionTransitioning.value = false;
}

watch(isOpen, open => {
  if (!open) {
    hoveredStepIndex.value = null;
  }
  // 减弱动效时无 CSS 过渡，立即通知外层重测；正常模式留给 after-enter / after-leave 收尾，避免动画首帧抢测引发卡顿。
  if (prefersReducedMotion()) {
    if (!open) {
      if (measuredCenters.value.length) measuredCenters.value = [];
      if (measuredHeight.value) measuredHeight.value = 0;
    }
    void nextTick(() => {
      if (open && hasExpandedStep.value) scheduleMeasure();
      emit("layoutChange");
    });
  }
});

function toggleOpen() {
  const nextOpen = !isOpen.value;
  userOverride.value = nextOpen ? "expanded" : "collapsed";
  // 已完成的单步过程块：点开卡片直接展开该步详情，避免二次点击。
  if (nextOpen && !isRunning.value && props.steps.length === 1) {
    const only = props.steps[0]!;
    if (only.expandable !== false) expandedStepKeys.add(only.key);
  }
}

function collapseAllSteps() {
  if (!expandedStepKeys.size) return;
  const keys = Array.from(expandedStepKeys);
  expandedStepKeys.clear();
  for (const key of keys) emit("stepToggle", { key, open: false });
  void nextTick(() => {
    scheduleMeasure();
    emit("layoutChange");
  });
}

function isStepExpanded(key: string): boolean {
  return expandedStepKeys.has(key);
}

function toggleStep(step: TrajectoryStep) {
  if (step.expandable === false) return;
  const nextOpen = !expandedStepKeys.has(step.key);
  if (nextOpen) {
    expandedStepKeys.add(step.key);
    // 用户在运行中主动点开详情，保留展开态避免结束时被收走。
    if (userOverride.value === null) userOverride.value = "expanded";
  } else {
    expandedStepKeys.delete(step.key);
  }
  emit("stepToggle", { key: step.key, open: nextOpen });
  void nextTick(() => {
    scheduleMeasure();
    emit("layoutChange");
  });
}

function stepIcon(step: TrajectoryStep): Component {
  if (step.kind === "thinking") return IconAtom;
  switch (step.lane) {
    case "explore": return IconFileText;
    case "search": return IconSearch;
    case "edit": return IconFileDiff;
    case "execute": return IconTerminal2;
    case "delegate": return IconUsersGroup;
    default: return IconAtom;
  }
}

const compactVerbTable: Record<string, string> = {
  正在思考: "思考中",
  思考: "思考",
  读取了文件: "读取",
  正在读取文件: "读取",
  读取文件: "读取",
  读取文稿: "读取",
  查看目录: "查看",
  列出目录: "列出",
  搜索了代码: "搜索",
  正在搜索代码: "搜索",
  搜索代码: "搜索",
  查找了文件: "查找",
  正在查找文件: "查找",
  查找文件: "查找",
  修改了文件: "修改",
  正在修改文件: "修改",
  修改文件: "修改",
  编辑了文件: "修改",
  正在编辑文件: "修改",
  编辑文件: "修改",
  写入了文件: "写入",
  正在写入文件: "写入",
  写入文件: "写入",
  运行了命令: "运行",
  正在运行命令: "运行",
  运行命令: "运行",
  调用了子代理: "子代理",
  正在调用子代理: "子代理",
  调用子代理: "子代理",
  检索学术信源: "学术检索",
  检索工作区: "工作区",
  "检索 Zotero": "Zotero",
  提交修改建议: "修改建议",
  运行绘图脚本: "绘图脚本",
  沉淀知识卡: "知识沉淀",
};

function compactVerb(step: TrajectoryStep): string {
  const raw = step.label.trim();
  if (!raw) return "";
  const mapped = compactVerbTable[raw];
  if (mapped) return mapped;
  if (step.target) {
    const cleaned = raw.replace(/^正在/, "").replace(/了$/, "");
    if (cleaned) return cleaned;
  }
  return raw;
}

function targetPathSplit(step: TrajectoryStep): { prefix: string; leaf: string } | null {
  if (step.targetMono === false || !step.target) return null;
  const text = step.target;
  if (text.includes(" ") || /^https?:\/\//i.test(text)) return null;
  const slashIdx = text.lastIndexOf("/");
  if (slashIdx <= 0 || slashIdx >= text.length - 1) return null;
  return {
    prefix: text.slice(0, slashIdx + 1),
    leaf: text.slice(slashIdx + 1),
  };
}

const stepViews = computed(() =>
  props.steps.map(step => ({
    verb: compactVerb(step),
    pathSplit: targetPathSplit(step),
  })),
);

const contentRef = ref<HTMLDivElement | null>(null);
const stepRowEls = new Map<number, HTMLElement>();
const measuredCenters = ref<number[]>([]);
const measuredHeight = ref(0);

function setStepRowRef(index: number, el: Element | ComponentPublicInstance | null) {
  if (el instanceof HTMLElement) {
    stepRowEls.set(index, el);
  } else {
    stepRowEls.delete(index);
  }
}

let measureRaf: number | null = null;
function measureNow() {
  measureRaf = null;
  if (!isOpen.value || !contentRef.value) return;
  const centers: number[] = [];
  for (let i = 0; i < props.steps.length; i++) {
    const rowEl = stepRowEls.get(i);
    if (!rowEl) {
      centers.push(i * 34 + 17);
      continue;
    }
    const btn = rowEl.firstElementChild as HTMLElement | null;
    const headHeight = btn ? btn.offsetHeight : 34;
    centers.push(rowEl.offsetTop + Math.round(headHeight / 2));
  }
  const nextHeight = contentRef.value.offsetHeight;
  const curNodes = layout.value.nodes;
  let changed = Math.abs(nextHeight - layout.value.totalHeight) >= 1
    || centers.length !== curNodes.length;
  if (!changed) {
    for (let i = 0; i < centers.length; i++) {
      if (Math.abs(centers[i]! - curNodes[i]!.y) >= 0.5) {
        changed = true;
        break;
      }
    }
  }
  if (changed) {
    measuredCenters.value = centers;
    measuredHeight.value = nextHeight;
  }
}

function scheduleMeasure() {
  if (measureRaf !== null) return;
  measureRaf = requestAnimationFrame(measureNow);
}

const layout = computed(() =>
  computeTrajectoryLayout(props.steps, measuredCenters.value, measuredHeight.value),
);
const activeEdges = computed(() => layout.value.edges.filter(edge => edge.active));
const leaderNodes = computed(() => layout.value.nodes.filter(node => node.hasLeader));

// 悬停/单步展开因果路径追踪
const hoveredStepIndex = ref<number | null>(null);
function onRowHover(index: number) {
  hoveredStepIndex.value = index;
}
function onRowLeave(index: number) {
  if (hoveredStepIndex.value === index) hoveredStepIndex.value = null;
}

const singleExpandedIndex = computed<number | null>(() => {
  if (expandedStepKeys.size !== 1) return null;
  const [onlyKey] = expandedStepKeys;
  const idx = props.steps.findIndex(s => s.key === onlyKey);
  return idx >= 0 ? idx : null;
});

const activeTraceIndex = computed<number | null>(() => hoveredStepIndex.value ?? singleExpandedIndex.value);
const hasActiveTrace = computed(() => activeTraceIndex.value !== null && props.steps.length >= 2);
const tracedLineage = computed(() =>
  activeTraceIndex.value !== null
    ? traceCausalLineage(layout.value, activeTraceIndex.value)
    : { nodeIndices: new Set<number>(), edgeIds: new Set<string>() },
);

// 运行中新入步骤生长动效（历史回放初始步骤不播放入场动画）
const knownStepKeys = new Set<string>(props.steps.map(step => step.key));
const enteringStepKeys = reactive(new Set<string>());
const enteringTimers = new Map<string, number>();

// SVG 遮罩与每条汇流/分流线性渐变唯一 ID
const svgUid = useId();
const nodeCutoutMaskId = `trajCutout-${svgUid}`;

type EdgeGradientDef = {
  id: string;
  edgeId: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  fromColor: string;
  midColor: string;
  midOffset: string;
  toColor: string;
};

const edgeGradients = computed<EdgeGradientDef[]>(() => {
  const defs: EdgeGradientDef[] = [];
  layout.value.edges.forEach((edge, idx) => {
    if (edge.fromColor === edge.toColor) return;
    if (Math.hypot(edge.x2 - edge.x1, edge.y2 - edge.y1) < 2) return;
    const fromNode = layout.value.nodes[edge.fromIndex];
    const toNode = layout.value.nodes[edge.toIndex];
    const isFromThinking = fromNode?.lane === "thinking";
    const isToThinking = toNode?.lane === "thinking";
    defs.push({
      id: `trajGrad-${svgUid}-${idx}`,
      edgeId: edge.id,
      x1: edge.x1,
      y1: edge.y1,
      x2: edge.x2,
      y2: edge.y2,
      fromColor: edge.fromColor,
      midColor: isFromThinking && !isToThinking ? edge.toColor : edge.fromColor,
      midOffset: isFromThinking && !isToThinking ? "34%" : isToThinking ? "70%" : "60%",
      toColor: edge.toColor,
    });
  });
  return defs;
});

const gradientIdByEdge = computed(() => {
  const map = new Map<string, string>();
  for (const grad of edgeGradients.value) map.set(grad.edgeId, grad.id);
  return map;
});

const renderedEdges = computed(() => {
  const tracing = hasActiveTrace.value;
  const tracedIds = tracedLineage.value.edgeIds;
  const items = layout.value.edges.map((edge, order) => {
    const traced = tracing && tracedIds.has(edge.id);
    const dimmed = tracing && !traced && !edge.active;
    const targetStep = props.steps[edge.toIndex];
    const growing = !!targetStep && enteringStepKeys.has(targetStep.key);
    const gradId = gradientIdByEdge.value.get(edge.id);
    const stroke = gradId ? `url(#${gradId})` : edge.color;
    const priority = traced ? 3 : edge.active ? 2 : edge.failed ? 1 : 0;
    return { edge, order, traced, dimmed, growing, stroke, priority };
  });
  // 让高亮因果支路、活跃路径与失败路径始终绘制在暗淡支路之上
  return items.sort((a, b) => a.priority - b.priority || a.order - b.order);
});

// 单步耗时占比与瓶颈分析
const stepDurationsMs = computed(() => props.steps.map(parseStepDurationMs));
const maxDurationMs = computed(() => stepDurationsMs.value.reduce((acc, ms) => Math.max(acc, ms), 0));

function durationRatio(index: number): number {
  if (props.steps.length < 2 || maxDurationMs.value < 200) return 0;
  const ms = stepDurationsMs.value[index] ?? 0;
  if (ms <= 0) return 0;
  return Math.max(0.12, Math.min(1, ms / maxDurationMs.value));
}

const iconLeftPad = 3;
function nodeAt(index: number) {
  return layout.value.nodes[index];
}

function rowBtnStyle(index: number) {
  const node = nodeAt(index);
  const offset = Math.max(0, (node?.x ?? 10) - nodeIconHalf - iconLeftPad);
  return {
    marginLeft: `${offset}px`,
    width: `calc(100% - ${offset}px)`,
  };
}

function rowBodyStyle(index: number) {
  const node = nodeAt(index);
  if (!node) return undefined;
  const gap = Math.max(7, node.textLeft - (node.x + nodeIconHalf));
  return { marginLeft: `${gap}px` };
}

let contentResizeObserver: ResizeObserver | undefined;
onMounted(() => {
  contentResizeObserver = new ResizeObserver(() => {
    if (!isAccordionTransitioning.value) scheduleMeasure();
  });
  watch(contentRef, (el, prev) => {
    if (prev) contentResizeObserver?.unobserve(prev);
    if (el) {
      contentResizeObserver?.observe(el);
    }
  }, { immediate: true });
});

watch(
  () => props.steps.map(s => `${s.key}:${s.status}:${s.lane}`).join("|"),
  () => {
    for (const idx of stepRowEls.keys()) {
      if (idx >= props.steps.length) stepRowEls.delete(idx);
    }
    if (isRunning.value && !prefersReducedMotion()) {
      for (const step of props.steps) {
        if (!knownStepKeys.has(step.key)) {
          knownStepKeys.add(step.key);
          enteringStepKeys.add(step.key);
          const timer = window.setTimeout(() => {
            enteringStepKeys.delete(step.key);
            enteringTimers.delete(step.key);
          }, 300);
          enteringTimers.set(step.key, timer);
        }
      }
    } else {
      for (const step of props.steps) knownStepKeys.add(step.key);
    }
    void nextTick(() => {
      scheduleMeasure();
      emit("layoutChange");
    });
  },
);

onBeforeUnmount(() => {
  if (measureRaf !== null) cancelAnimationFrame(measureRaf);
  for (const timer of enteringTimers.values()) window.clearTimeout(timer);
  enteringTimers.clear();
  contentResizeObserver?.disconnect();
});
</script>

<style scoped lang="scss">
.trajectoryCard {
  display: flex;
  flex-direction: column;
  min-width: 0;
  background: transparent;
}

.trajectoryHeaderRow {
  display: flex;
  align-items: center;
  min-width: 0;
}

.trajectoryHeader {
  display: flex;
  flex: 1;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  width: 100%;
  min-width: 0;
  min-height: 30px;
  padding: var(--uiSpace4) var(--uiSpace4) var(--uiSpace4) 2px;
  border: none;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: left;
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.collapseAllBtn {
  flex-shrink: 0;
  margin-left: var(--uiSpace6);
  padding: var(--uiSpace2) var(--uiSpace8);
  border: none;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.headerLeading {
  display: flex;
  flex: 1;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

.headerStatusIcon {
  flex-shrink: 0;

  &.error { color: var(--uiDangerIcon); }
}

.headerGraphIcon {
  flex-shrink: 0;
  color: var(--uiTextTertiary);

  .glyphNode {
    fill: var(--uiBgSurface);
    stroke: currentColor;
    stroke-width: 1.35;
  }

  &.live {
    color: var(--uiBrand);

    .glyphNode.main {
      fill: var(--uiBrand);
    }

    .glyphNode.left {
      stroke: var(--uiNode0Mid);
    }

    .glyphNode.right {
      stroke: var(--uiNode6Mid);
    }
  }
}

.headerTickerViewport {
  position: relative;
  display: flex;
  flex: 1;
  align-items: center;
  min-width: 0;
  height: 20px;
  overflow: hidden;
}

.headerTickerLine {
  display: flex;
  align-items: baseline;
  gap: var(--uiSpace8);
  width: 100%;
  min-width: 0;
}

.headerHeadline {
  flex-shrink: 0;
  font-weight: 500;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;

  &.shimmer {
    background: linear-gradient(
      90deg,
      var(--uiTextSecondary) 0%,
      var(--uiTextSecondary) 36%,
      var(--uiTextPrimary) 50%,
      var(--uiTextSecondary) 64%,
      var(--uiTextSecondary) 100%
    );
    background-size: 220% 100%;
    -webkit-background-clip: text;
    background-clip: text;
    -webkit-text-fill-color: transparent;
    animation: trajectoryShimmer var(--uiDurationShimmer) linear infinite;
  }
}

.headerDetail {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextTertiary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  text-overflow: ellipsis;
  white-space: nowrap;

  &.prose {
    font-family: var(--uiFontSans);
  }
}

.headerStats {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace8);
  white-space: nowrap;
}

.headerFingerprint {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 2px 5px;
  border-radius: var(--uiRadiusFull);
  background: color-mix(in srgb, var(--uiTextPrimary) 4%, transparent);
  animation: trajectoryFingerprintIn 200ms var(--uiEaseOutExpo) backwards;
}

.fingerprintDot {
  width: 4.5px;
  height: 4.5px;
  border-radius: var(--uiRadiusFull);
  background: var(--dotColor, var(--uiTextTertiary));
  opacity: 0.85;

  &.thinking {
    width: 4px;
    height: 4px;
    background: transparent;
    border: 1px solid var(--uiTextTertiary);
    opacity: 0.65;
  }

  &.error {
    width: 5.5px;
    height: 5.5px;
    opacity: 1;
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--uiDangerIcon) 26%, transparent);
  }
}

.headerMeta {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.headerDiff,
.stepDiff {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  font-weight: 600;

  .added { color: var(--uiDiffAddText); }
  .removed { color: var(--uiDiffDelText); }
}

.headerChevron {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
  transition: transform var(--uiDurationFast) var(--uiEaseStandard);

  &.open { transform: rotate(90deg); }
}

.stepChevron {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
  opacity: 0;
  transform: translateX(-2px);
  transition:
    opacity var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationFast) var(--uiEaseStandard);

  &.open {
    opacity: 0.85;
    transform: rotate(90deg);
  }
}

.trajectoryAccordion {
  display: grid;
  grid-template-rows: 1fr;
  overflow: hidden;
}

.trajectoryAccordionInner {
  min-height: 0;
  overflow: hidden;
}

.trajectoryAccordion-enter-active {
  transition:
    grid-template-rows 240ms var(--uiEaseOutExpo),
    opacity 180ms var(--uiEaseStandard);

  .trajectoryAccordionInner {
    will-change: transform, opacity;
    transform: translateZ(0);
    transition: transform 240ms var(--uiEaseOutExpo);
  }
}

.trajectoryAccordion-leave-active {
  transition:
    grid-template-rows 220ms cubic-bezier(0.32, 0.72, 0, 1),
    opacity 160ms var(--uiEaseStandard);

  .trajectoryAccordionInner {
    will-change: transform, opacity;
    transform: translateZ(0);
    transition: transform 220ms cubic-bezier(0.32, 0.72, 0, 1);
  }
}

.trajectoryAccordion-enter-from,
.trajectoryAccordion-leave-to {
  grid-template-rows: 0fr;
  opacity: 0;

  .trajectoryAccordionInner {
    transform: translateY(-6px) translateZ(0);
  }
}

.trajectoryAccordion-enter-to,
.trajectoryAccordion-leave-from {
  grid-template-rows: 1fr;
  opacity: 1;

  .trajectoryAccordionInner {
    transform: translateY(0) translateZ(0);
  }
}

.trajectoryBody {
  position: relative;
  display: flex;
  flex-direction: column;
  min-width: 0;
  padding: var(--uiSpace2) 0 var(--uiSpace6);
}

.trajectoryContent {
  position: relative;
  min-width: 0;
}

.trajectorySvg {
  position: absolute;
  top: 0;
  left: 0;
  z-index: 1;
  pointer-events: none;
  overflow: visible;
}

.railEdge {
  fill: none;
  stroke-width: 1.5;
  stroke-linecap: butt;
  stroke-linejoin: miter;
  stroke-miterlimit: 2;
  opacity: 0.5;
  transition:
    opacity var(--uiDurationFast) var(--uiEaseStandard),
    stroke-width var(--uiDurationFast) var(--uiEaseStandard);

  &.active,
  &.failed {
    opacity: 0.96;
    stroke-width: 1.65;
  }

  &.traced {
    opacity: 1;
    stroke-width: 1.85;
  }

  &.dimmed {
    opacity: 0.16;
  }

  &.growing {
    stroke-dasharray: 100;
    stroke-dashoffset: 0;
    animation: trajectoryEdgeGrow 240ms var(--uiEaseOutExpo) backwards;
  }
}

.railLeader {
  stroke-width: 1;
  stroke-dasharray: 2 2;
  opacity: 0.34;
}

.railPulse {
  fill: none;
  stroke-width: 2.2;
  stroke-linecap: butt;
  stroke-linejoin: miter;
  stroke-miterlimit: 2;
  stroke-dasharray: 24 76;
  stroke-dashoffset: 100;
  opacity: 0.95;
  filter: drop-shadow(0 0 3px var(--uiGlowCore));
  animation: trajectoryPulseFlow 1.55s linear infinite;
}

.trajectoryRows {
  position: relative;
  z-index: 2;
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.trajectoryRowWrap {
  display: flex;
  flex-direction: column;
  min-width: 0;

  &.entering {
    animation: trajectoryRowEnter 220ms var(--uiEaseOutExpo) backwards;
  }
}

.trajectoryRowBtn {
  display: flex;
  align-items: center;
  min-width: 0;
  min-height: 34px;
  padding: var(--uiSpace4) var(--uiSpace8) var(--uiSpace4) 3px;
  border: none;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: left;
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard),
    opacity var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled),
  &:focus-visible:not(:disabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);

    .trajectoryNodeIcon {
      opacity: 1;
      transform: scale(1.08);
    }

    .stepChevron {
      opacity: 0.72;
      transform: translateX(0);

      &.open {
        opacity: 0.92;
        transform: rotate(90deg);
      }
    }
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  &.lineageFocus {
    .trajectoryNodeIcon {
      opacity: 1;
    }
  }

  &.lineageDimmed {
    .trajectoryNodeIcon {
      opacity: 0.5;
    }

    .stepRowBody {
      opacity: 0.68;
    }
  }

  &.staticRow {
    cursor: default;
  }

  &.failed {
    color: var(--uiDangerText);

    .stepVerb {
      color: var(--uiDangerText);
      opacity: 0.86;
    }

    .stepTarget,
    .targetPathLeaf,
    .targetPathPrefix {
      color: var(--uiDangerText);
    }
  }
}

.trajectoryNodeIcon {
  position: relative;
  z-index: 2;
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 14px;
  height: 14px;
  color: var(--nodeColor, var(--uiTextSecondary));
  opacity: 0.88;
  transition:
    transform var(--uiDurationFast) var(--uiEaseStandard),
    opacity var(--uiDurationFast) var(--uiEaseStandard);

  &.thinking {
    color: var(--uiTextSecondary);
    opacity: 0.78;

    &.active {
      color: var(--uiBrand);
      opacity: 1;
    }
  }

  &.failed {
    color: var(--uiDangerIcon);
    opacity: 1;
  }

  &.active {
    opacity: 1;
    filter: drop-shadow(0 0 4px color-mix(in srgb, var(--nodeColor, var(--uiBrand)) 60%, transparent));
    animation: trajectoryIconBreath 1.8s var(--uiEaseInOut) infinite;
  }
}

.nodeGlyph {
  display: block;
  flex-shrink: 0;
}

.stepRowBody {
  display: flex;
  flex: 1;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
  transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
}

.stepVerb {
  flex-shrink: 0;
  max-width: 36%;
  overflow: hidden;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  font-weight: 400;
  text-overflow: ellipsis;
  white-space: nowrap;

  &.solo {
    max-width: 68%;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
  }

  &.shimmer {
    font-weight: 500;
    background: linear-gradient(
      90deg,
      var(--uiTextSecondary) 0%,
      var(--uiTextSecondary) 36%,
      var(--uiTextPrimary) 50%,
      var(--uiTextSecondary) 64%,
      var(--uiTextSecondary) 100%
    );
    background-size: 220% 100%;
    -webkit-background-clip: text;
    background-clip: text;
    -webkit-text-fill-color: transparent;
    animation: trajectoryShimmer var(--uiDurationShimmer) linear infinite;
  }
}

.stepTarget {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  text-overflow: ellipsis;
  white-space: nowrap;

  &.mono {
    font-family: var(--uiFontMono);
  }

  &.prose {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }
}

.targetPathPrefix {
  color: var(--uiTextTertiary);
}

.targetPathLeaf {
  color: var(--uiTextPrimary);
  font-weight: 500;
}

.stepMeta {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace6);
  margin-left: auto;
  white-space: nowrap;
}

.stepDurationWrap {
  display: inline-flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 2px;
}

.stepDurationBar {
  width: 28px;
  height: 2px;
  overflow: hidden;
  border-radius: var(--uiRadiusFull);
  background: color-mix(in srgb, var(--uiTextPrimary) 8%, transparent);
}

.stepDurationFill {
  display: block;
  height: 100%;
  border-radius: inherit;
  opacity: 0.45;
}

.stepDuration,
.stepState {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: 1;

  &.error {
    color: var(--uiDangerText);
    font-weight: 500;
  }
}

.trajectoryStepDetail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace6) var(--uiSpace6) var(--uiSpace16) 0;

  &.thinkingDetail {
    padding-top: var(--uiSpace2);
    padding-bottom: var(--uiSpace12);
    color: var(--uiTextSecondary);
  }
}

.tabularNums {
  font-variant-numeric: tabular-nums;
}

.trajectoryRoll-enter-active,
.trajectoryRoll-leave-active {
  transition: transform 200ms var(--uiEaseOutExpo), opacity 160ms var(--uiEaseStandard);
}

.trajectoryRoll-leave-active {
  position: absolute;
  inset: 0;
}

.trajectoryRoll-enter-from {
  opacity: 0;
  transform: translateY(8px);
}

.trajectoryRoll-leave-to {
  opacity: 0;
  transform: translateY(-8px);
}

@keyframes trajectoryFingerprintIn {
  from {
    opacity: 0;
    transform: scale(0.92);
  }
  to {
    opacity: 1;
    transform: scale(1);
  }
}

@keyframes trajectoryPulseFlow {
  0% { stroke-dashoffset: 100; }
  100% { stroke-dashoffset: -100; }
}

@keyframes trajectoryIconBreath {
  0%, 100% { opacity: 0.78; transform: scale(0.96); }
  50% { opacity: 1; transform: scale(1.06); }
}

@keyframes trajectoryEdgeGrow {
  from { stroke-dashoffset: 100; }
  to { stroke-dashoffset: 0; }
}

@keyframes trajectoryRowEnter {
  from {
    opacity: 0;
    transform: translateY(-4px);
  }
  to {
    opacity: 1;
    transform: translateY(0);
  }
}

@keyframes trajectoryShimmer {
  0% { background-position: 100% 0; }
  100% { background-position: -100% 0; }
}

@media (prefers-reduced-motion: reduce) {
  .headerFingerprint,
  .railPulse,
  .railEdge.growing,
  .trajectoryRowWrap.entering,
  .trajectoryNodeIcon.active,
  .headerHeadline.shimmer,
  .stepVerb.shimmer {
    animation: none;
  }

  .headerHeadline.shimmer,
  .stepVerb.shimmer {
    background: none;
    -webkit-text-fill-color: currentColor;
  }

  .railPulse {
    stroke-dasharray: none;
    opacity: 0.55;
  }

  .trajectoryAccordion-enter-active,
  .trajectoryAccordion-leave-active,
  .trajectoryAccordion-enter-active .trajectoryAccordionInner,
  .trajectoryAccordion-leave-active .trajectoryAccordionInner,
  .trajectoryRoll-enter-active,
  .trajectoryRoll-leave-active {
    transition: none;
  }
}
</style>
