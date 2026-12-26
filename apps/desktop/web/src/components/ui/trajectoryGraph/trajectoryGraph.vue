<template>
  <section class="trajectory">
    <button
      v-if="showHead"
      type="button"
      class="flowHead"
      data-quote-skip="1"
      :aria-expanded="opened"
      :aria-label="headLabel"
      :title="headLabel"
      @click="toggleOpened">
      <span v-if="headEntry" class="headEntry" :class="{ failed: unresolved, live: headEntry.status === 'running' }">
        <component :is="unresolved ? IconAlertCircle : headEntry.icon" class="headIcon" :size="15" aria-hidden="true" />
        <span v-if="headEntry.verb" class="headVerb">{{ headEntry.verb }}</span>
        <span class="headName" :class="{ mono: headEntry.mono }">{{ headEntry.name }}</span>
        <span v-if="headEntry.diff" class="stepDiff tabularNums">
          <span v-if="headEntry.diff.added" class="added">+{{ headEntry.diff.added }}</span>
          <span v-if="headEntry.diff.removed" class="removed">−{{ headEntry.diff.removed }}</span>
        </span>
      </span>
      <template v-else>
        <span v-for="item in tally" :key="item.key" class="tallyItem tabularNums" :class="{ live: isRunning && item.live }">
          <component :is="item.icon" class="headIcon" :size="15" aria-hidden="true" />
          <span>{{ item.count }}</span>
          <span v-if="item.diff" class="stepDiff">
            <span v-if="item.diff.added" class="added">+{{ item.diff.added }}</span>
            <span v-if="item.diff.removed" class="removed">−{{ item.diff.removed }}</span>
          </span>
        </span>
        <icon-alert-circle v-if="unresolved" class="headAlert" :size="15" aria-hidden="true" />
      </template>
      <span v-if="totalTime" class="headTime tabularNums">{{ totalTime }}</span>
      <icon-chevron-right class="headChevron" :class="{ open: opened }" :size="14" aria-hidden="true" />
    </button>

    <template v-for="segment in segments" :key="segment.key">
      <div v-if="segment.kind === 'agents'" class="agentGroup" :class="{ single: segment.refs.length === 1 }">
        <!-- 详情紧跟在自己的小块后面：网格按空位回填，它落在这一排的正下方 -->
        <template v-for="item in segment.refs" :key="item.step.key">
          <button
            type="button"
            class="agentCard"
            :class="{ open: openKeys.has(item.step.key), single: !agentNote(item.step.agent!) }"
            :data-status="item.step.agent!.status"
            data-quote-skip="1"
            :title="agentHint(item.step.agent!)"
            :aria-label="agentHint(item.step.agent!)"
            :aria-expanded="openKeys.has(item.step.key)"
            @click="toggleAgent(segment.refs, item.step.key)">
            <span class="agentMark" aria-hidden="true">
              <span v-if="item.step.agent!.status === 'running'" class="agentPulse" />
              <component :is="agentIcons[item.step.agent!.status]" v-else :size="13" />
            </span>
            <span class="agentName">{{ item.step.agent!.name }}</span>
            <span v-if="item.step.agent!.elapsed" class="agentTime tabularNums">{{ item.step.agent!.elapsed }}</span>
            <span v-if="agentNote(item.step.agent!)" class="agentNote" :class="{ shimmer: item.step.agent!.status === 'running' }">{{ agentNote(item.step.agent!) }}</span>
          </button>
          <div v-if="openKeys.has(item.step.key)" class="agentDetail">
            <slot name="stepDetail" :step="item.step" :index="item.index" />
          </div>
        </template>
      </div>

      <transition v-else name="stepFold" @afterEnter="emit('layoutChange')" @afterLeave="emit('layoutChange')">
        <div v-if="shownRows(segment.rows).length" class="stepFold">
          <ol :ref="setListRef" class="stepList">
            <li
              v-for="row in shownRows(segment.rows)"
              :key="row.key"
              class="stepRow"
              :class="{ entering: freshKeys.has(row.key) }"
              :data-status="row.status">
              <component :is="row.status === 'error' ? IconAlertCircle : row.icon" class="stepIcon" :size="15" aria-hidden="true" />
              <div class="stepEntries">
                <button
                  v-for="entry in row.entries"
                  :key="entry.key"
                  type="button"
                  class="stepEntry"
                  :class="{ open: isEntryOpen(entry), thinking: row.lane === 'thinking' }"
                  :data-status="entry.status"
                  :data-step-path="entry.path || undefined"
                  data-quote-skip="1"
                  :disabled="!entry.expandable"
                  :title="entry.hint"
                  :aria-label="entry.hint"
                  :aria-expanded="entry.expandable ? isEntryOpen(entry) : undefined"
                  @click="toggleEntry(entry)">
                  <icon-alert-circle v-if="entry.status === 'error' && row.entries.length > 1" class="entryAlert" :size="13" aria-hidden="true" />
                  <span v-if="entry.verb" class="entryVerb" :class="{ parent: row.entries.length > 1 }">{{ entry.verb }}</span>
                  <span class="entryName" :class="{ mono: entry.mono, shimmer: entry.status === 'running' }">{{ entry.name }}</span>
                  <span v-if="entry.folder" class="entryFolder">{{ entry.folder }}</span>
                  <span v-if="entry.diff" class="stepDiff tabularNums">
                    <span v-if="entry.diff.added" class="added">+{{ entry.diff.added }}</span>
                    <span v-if="entry.diff.removed" class="removed">−{{ entry.diff.removed }}</span>
                  </span>
                  <span v-if="entry.status === 'pending'" class="entryNote">等待确认</span>
                  <span v-else-if="entry.status === 'interrupted'" class="entryNote">已中断</span>
                  <span v-if="entry.duration" class="entryNote tabularNums">{{ entry.duration }}</span>
                  <icon-chevron-right v-if="entry.expandable && row.entries.length === 1" class="entryChevron" :size="13" aria-hidden="true" />
                </button>
              </div>
              <div v-for="item in openRefs(row)" :key="`detail:${item.step.key}`" class="stepDetail" :class="{ thinking: row.lane === 'thinking' }">
                <slot name="stepDetail" :step="item.step" :index="item.index" />
              </div>
            </li>
          </ol>
        </div>
      </transition>
    </template>
  </section>
</template>

<script setup lang="ts">
// 执行过程：结束后收成一行图标与数量，点开是单列步骤；运行中只露出最近几行，更早的计入上方数量；子代理始终在原位显示成小块。
import { computed, nextTick, reactive, ref, watch, type Component, type ComponentPublicInstance } from "vue";
import { IconAlertCircle, IconCheck, IconChevronRight, IconClock, IconPlayerStop } from "@tabler/icons-vue";
import { reducedMotion } from "@/lib/reducedMotion";
import { buildSegments, buildTally, tailRowCount, totalDuration, type StepEntry, type StepRef, type StepRow } from "./layout";
import type { TrajectoryAgent, TrajectoryStep, TrajectorySummary } from "./types";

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

const agentIcons: Partial<Record<TrajectoryAgent["status"], Component>> = {
  waiting: IconClock,
  done: IconCheck,
  error: IconAlertCircle,
  stopped: IconPlayerStop,
};
const agentWords: Record<TrajectoryAgent["status"], string> = { running: "运行中", waiting: "等待中", done: "已完成", error: "失败", stopped: "已停止" };

const isRunning = computed(() => props.summary.status === "running");
const openKeys = reactive(new Set<string>(props.initialExpandedStepKeys ?? []));
const opened = ref(openKeys.size > 0);

const segments = computed(() => buildSegments(props.steps));
const rows = computed(() => segments.value.flatMap(segment => (segment.kind === "rows" ? segment.rows : [])));
const tally = computed(() => buildTally(props.steps));

// 只有一行时它本身就是概括，一直显示；其余情况收起后只留折叠行，运行中再露出末尾几行。
const foldedCount = computed(() => {
  if (opened.value || rows.value.length <= 1) return 0;
  return isRunning.value ? Math.max(0, rows.value.length - tailRowCount) : rows.value.length;
});
const visibleRows = computed(() => new Set(rows.value.slice(foldedCount.value)));
const showHead = computed(() => rows.value.length > 1 && (opened.value || foldedCount.value > 0));

function shownRows(list: readonly StepRow[]): StepRow[] {
  return list.filter(row => visibleRows.value.has(row));
}

/** 折叠行只概括一项时直接写出它；全是思考时写最后一段的摘录。 */
const headEntry = computed<StepEntry | null>(() => {
  const toolRows = rows.value.filter(row => row.lane !== "thinking");
  if (!toolRows.length) return rows.value.at(-1)?.entries[0] ?? null;
  return toolRows.length === 1 && toolRows[0]!.entries.length === 1 ? toolRows[0]!.entries[0]! : null;
});

/** 停在失败的一步才算失败；中途失败后又接着做的，只在展开的那一步上标出。 */
const unresolved = computed(() => !isRunning.value && rows.value.findLast(row => row.lane !== "thinking")?.status === "error");

const totalTime = computed(() => (isRunning.value ? "" : totalDuration(props.steps)));

const headLabel = computed(() => [
  isRunning.value ? props.summary.headline : "",
  headEntry.value ? headEntry.value.hint : tally.value.map(item => `${item.label} ${item.count}`).join(" · "),
  unresolved.value && !headEntry.value ? "最后一步失败" : "",
  totalTime.value,
].filter(Boolean).join(" · "));

function notifyLayout() {
  void nextTick(() => emit("layoutChange"));
}

function setKeys(keys: readonly string[], open: boolean) {
  for (const key of keys) {
    if (openKeys.has(key) === open) continue;
    if (open) openKeys.add(key);
    else openKeys.delete(key);
    emit("stepToggle", { key, open });
  }
}

const entryKeys = (entry: StepEntry) => entry.refs.filter(item => item.step.expandable !== false).map(item => item.step.key);
const isEntryOpen = (entry: StepEntry) => entry.refs.some(item => openKeys.has(item.step.key));
const openRefs = (row: StepRow): StepRef[] => row.entries.flatMap(entry => entry.refs).filter(item => openKeys.has(item.step.key));

function toggleOpened() {
  opened.value = !opened.value;
  if (!opened.value) setKeys(rows.value.flatMap(row => row.entries.flatMap(entryKeys)), false);
  // 折叠行写的就是这一项：点开直接看它的详情。
  else if (headEntry.value && !isRunning.value) setKeys(entryKeys(headEntry.value), true);
  notifyLayout();
}

function toggleEntry(entry: StepEntry) {
  const open = !isEntryOpen(entry);
  setKeys(entryKeys(entry), open);
  // 正在看的一步不随后面的新步骤收走；只有一行时详情都关上就恢复原样。
  if (open) opened.value = true;
  else if (rows.value.length <= 1) opened.value = rows.value.some(row => openRefs(row).length > 0);
  notifyLayout();
}

function toggleAgent(group: readonly StepRef[], key: string) {
  const open = !openKeys.has(key);
  setKeys(group.map(item => item.step.key), false);
  if (open) setKeys([key], true);
  notifyLayout();
}

function agentNote(agent: TrajectoryAgent): string {
  if (agent.status === "running" || agent.status === "waiting") return agent.activity || agent.type || "";
  return agent.result || agent.type || "";
}

function agentHint(agent: TrajectoryAgent): string {
  return [agent.name, agent.type, agentWords[agent.status], agent.steps ? `${agent.steps} 步` : "", agent.elapsed, agent.activity].filter(Boolean).join(" · ");
}

watch(isRunning, running => {
  if (running) return;
  freshKeys.clear();
  if (!rows.value.some(row => openRefs(row).length)) opened.value = false;
  notifyLayout();
});

// 运行中新出现的行淡入；有旧行收进折叠行时，其余各行从原位平移上来，总高不变。
const knownKeys = new Set(rows.value.map(row => row.key));
const freshKeys = reactive(new Set<string>());
let lastList: HTMLElement | null = null;
function setListRef(el: Element | ComponentPublicInstance | null) {
  if (el instanceof HTMLElement) lastList = el;
}

watch(rows, list => {
  for (const { key } of list) {
    if (knownKeys.has(key)) continue;
    knownKeys.add(key);
    if (isRunning.value) freshKeys.add(key);
  }
});

watch(foldedCount, (count, previous) => {
  if (!isRunning.value || !previous || count <= previous || reducedMotion()) return;
  void nextTick(() => {
    if (!lastList?.isConnected) return;
    lastList.animate([{ transform: `translateY(${(count - previous) * 28}px)` }, { transform: "none" }], { duration: 240, easing: "cubic-bezier(0.16, 1, 0.3, 1)" });
  });
});

watch(() => props.steps.map(step => `${step.key}:${step.status}`).join("|"), notifyLayout);
</script>

<style scoped lang="scss">
@mixin livePulse {
  color: var(--uiBrand);
  animation: livePulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
}

.trajectory {
  display: flex;
  flex-direction: column;
  min-width: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.flowHead {
  display: flex;
  align-items: center;
  align-self: flex-start;
  gap: var(--uiSpace12);
  max-width: 100%;
  min-height: 28px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  user-select: none;
  transition: color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover,
  &:focus-visible {
    color: var(--uiTextPrimary);

    .headChevron { opacity: 1; }
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .headEntry,
  .tallyItem {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
  }

  .tallyItem { flex-shrink: 0; }

  .headIcon {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }

  .live .headIcon { @include livePulse; }

  .headAlert,
  .failed .headIcon {
    flex-shrink: 0;
    color: var(--uiDangerIcon);
  }

  .headVerb {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }

  .headName {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;

    &.mono {
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
    }
  }

  .headTime {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .headChevron {
    flex-shrink: 0;
    margin-left: calc(-1 * var(--uiSpace6));
    color: var(--uiTextTertiary);
    opacity: 0.6;
    transition: transform var(--uiDurationFast) var(--uiEaseStandard), opacity var(--uiDurationFast) var(--uiEaseStandard);

    &.open { transform: rotate(90deg); }
  }
}

.stepDiff {
  display: inline-flex;
  flex-shrink: 0;
  gap: var(--uiSpace4);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  font-weight: 500;

  .added { color: var(--uiDiffAddText); }
  .removed { color: var(--uiDiffDelText); }
}

.stepFold {
  display: grid;
  grid-template-rows: 1fr;
}

.stepList {
  min-width: 0;
  min-height: 0;
  margin: 0;
  padding: 0;
  list-style: none;
}

.stepRow {
  position: relative;
  display: grid;
  grid-template-columns: 15px minmax(0, 1fr);
  column-gap: var(--uiSpace10);

  &.entering { animation: stepEnter 220ms var(--uiEaseOutExpo) backwards; }

  // 点开的详情挂在图标下方的细线右侧。
  &:has(> .stepDetail)::before {
    content: "";
    position: absolute;
    top: 26px;
    bottom: var(--uiSpace8);
    left: 7px;
    width: 1px;
    background: var(--uiBorderDefault);
  }

  .stepIcon {
    height: 28px;
    color: var(--uiTextTertiary);
  }

  &[data-status="running"] .stepIcon {
    @include livePulse;
  }

  &[data-status="error"] .stepIcon { color: var(--uiDangerIcon); }

  .stepEntries {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    column-gap: var(--uiSpace12);
    min-width: 0;
  }

  .stepDetail {
    grid-column: 2;
    min-width: 0;
    padding: var(--uiSpace2) 0 var(--uiSpace12);

    &.thinking { color: var(--uiTextSecondary); }
  }
}

.stepEntry {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  max-width: calc(100% + var(--uiSpace6));
  height: 24px;
  margin: 2px 0 2px calc(-1 * var(--uiSpace6));
  padding: 0 var(--uiSpace6);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  user-select: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled),
  &.open {
    background: var(--uiFillSubtle);

    .entryChevron { opacity: 1; }
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);

    .entryChevron { opacity: 1; }
  }

  &:disabled { cursor: default; }

  &.thinking { color: var(--uiTextTertiary); }

  &.open .entryChevron { transform: rotate(90deg); }

  .entryAlert {
    flex-shrink: 0;
    color: var(--uiDangerIcon);
  }

  .entryVerb {
    flex-shrink: 0;
    color: var(--uiTextTertiary);

    &.parent {
      margin-right: calc(-1 * var(--uiSpace6));
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
    }
  }

  .entryName {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;

    &.mono {
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
    }
  }

  // 放不下时先缩目录，文件名留到最后。
  .entryFolder {
    flex-shrink: 1000;
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .entryNote {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .entryChevron {
    flex-shrink: 0;
    margin-left: calc(-1 * var(--uiSpace2));
    color: var(--uiTextTertiary);
    opacity: 0;
    transition: transform var(--uiDurationFast) var(--uiEaseStandard), opacity var(--uiDurationFast) var(--uiEaseStandard);
  }
}

.agentGroup {
  display: grid;
  grid-auto-flow: row dense;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 232px), 1fr));
  gap: var(--uiSpace6);
  min-width: 0;
  margin: var(--uiSpace6) 0;

  &.single .agentCard { max-width: 420px; }
}

.agentCard {
  display: grid;
  grid-template-columns: 24px minmax(0, 1fr) auto;
  align-items: center;
  column-gap: var(--uiSpace10);
  min-width: 0;
  min-height: 48px;
  padding: var(--uiSpace6) var(--uiSpace12) var(--uiSpace6) var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  user-select: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover,
  &.open { background: var(--uiFillDefault); }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .agentMark {
    display: grid;
    grid-row: 1 / span 2;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
  }

  &[data-status="running"] .agentMark { background: var(--uiBrandContainer); }

  &[data-status="error"] .agentMark {
    background: var(--uiDangerTint);
    color: var(--uiDangerIcon);
  }

  .agentPulse {
    width: 7px;
    height: 7px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
    animation: agentPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
  }

  .agentName {
    min-width: 0;
    overflow: hidden;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  // 没有第二行时名称与图标居中对齐。
  &.single > :not(.agentMark) { grid-row: 1 / span 2; }

  .agentTime {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .agentNote {
    grid-row: 2;
    grid-column: 2 / -1;
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.agentDetail {
  grid-column: 1 / -1;
  min-width: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillSubtle);
}

.shimmer {
  background: linear-gradient(
    90deg,
    var(--uiTextSecondary) 0%,
    var(--uiTextSecondary) 36%,
    var(--uiTextPrimary) 50%,
    var(--uiTextSecondary) 64%,
    var(--uiTextSecondary) 100%
  );
  background-size: 220% 100%;
  background-clip: text;
  -webkit-background-clip: text;
  -webkit-text-fill-color: transparent;
  animation: stepShimmer var(--uiDurationShimmer) linear infinite;
}

.tabularNums { font-variant-numeric: tabular-nums; }

.stepFold-enter-active,
.stepFold-leave-active {
  transition: grid-template-rows 240ms var(--uiEaseOutExpo), opacity 180ms var(--uiEaseStandard);

  .stepList { overflow: hidden; }
}

.stepFold-enter-from,
.stepFold-leave-to {
  grid-template-rows: 0fr;
  opacity: 0;
}

@keyframes stepEnter {
  from { opacity: 0; }
}

@keyframes stepShimmer {
  0% { background-position: 100% 0; }
  100% { background-position: -100% 0; }
}

@keyframes livePulse {
  50% { opacity: 0.55; }
}

@keyframes agentPulse {
  0%, 100% { transform: scale(1); opacity: 0.92; }
  50% { transform: scale(1.16); opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .stepRow.entering,
  .stepRow[data-status="running"] .stepIcon,
  .flowHead .live .headIcon,
  .agentCard .agentPulse,
  .shimmer { animation: none; }

  .shimmer {
    background: none;
    -webkit-text-fill-color: currentColor;
  }

  .stepFold-enter-active,
  .stepFold-leave-active { transition: none; }
}
</style>
