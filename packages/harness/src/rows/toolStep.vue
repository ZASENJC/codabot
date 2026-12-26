<template>
  <div class="toolStep" :data-state="state">
    <component
      :is="imageGenCard"
      v-if="activeImageGen && imageGenCard"
      class="stepImageGen"
      :status="imageGenLabel"
      :aspectRatio="imageGenRatio" />
    <template v-else>
      <button v-if="!bodyOnly" type="button" class="stepRow" data-quote-skip="1" :data-step-path="target.path" :aria-expanded="open" @click="emit('toggle')">
        <span v-if="state === 'running'" class="rowPulse" role="img" aria-label="执行中" />
        <component :is="icon" v-else class="rowIcon" :class="{ error: state === 'failed' }" :size="14" aria-hidden="true" />
        <span class="rowName">{{ label }}</span>
        <span v-if="target.text" class="rowTarget" :title="target.text">{{ target.text }}</span>
        <span class="rowMeta">
          <span v-if="totals" class="rowDiff" :aria-label="`新增 ${totals.added} 行，删除 ${totals.removed} 行`">
            <span v-if="totals.added || !totals.removed" class="added">+{{ totals.added }}</span>
            <span v-if="totals.removed" class="removed">-{{ totals.removed }}</span>
          </span>
          <span v-if="state === 'pending'" class="rowState">等待确认</span>
          <span v-else-if="state === 'failed'" class="rowState error">失败</span>
          <icon-chevron-right class="rowChevron" :class="{ open }" :size="14" aria-hidden="true" />
        </span>
      </button>

      <div v-if="open || bodyOnly" class="stepBody" :class="{ railed: !inTimeline && !bodyOnly, bare: bodyOnly }">
        <!-- 涉及文件位置（点击由 `conversationLinks` 打开，下面的改动标题与资源链接同此） -->
        <div v-if="locations.length" class="locationChips" data-quote-skip="1">
          <button
            v-for="(loc, idx) in locations"
            :key="`${loc.path}:${loc.line ?? ''}:${idx}`"
            type="button"
            class="locationChip"
            :data-link-path="loc.path"
            :data-link-line="loc.line"
            :title="loc.line ? `${loc.path}:${loc.line}` : loc.path">
            <icon-file-text :size="12" aria-hidden="true" />
            <span>{{ shortPath(loc.path, directory) }}<template v-if="loc.line">:{{ loc.line }}</template></span>
          </button>
        </div>

        <!-- 终端：命令 + 输出，底板 --uiTerminalBg（§11.11 终端输出块） -->
        <div v-if="terminal" class="terminalBlock">
          <div v-if="command" class="terminalCommand"><span class="terminalPrompt" data-quote-skip="1" aria-hidden="true">$</span>{{ command }}</div>
          <button v-if="hiddenChars" type="button" class="outputMore" data-quote-skip="1" @click="showAll = true">显示前面 {{ hiddenChars.toLocaleString() }} 个字符</button>
          <pre class="terminalOutput" tabindex="0" @vue:mounted="showTail" aria-label="终端输出">{{ shownOutput || (running ? '正在执行…' : '(无输出)') }}</pre>
        </div>
        <div v-if="canLoadFull" class="outputFull" data-quote-skip="1">
          <button type="button" class="outputMore" :disabled="loadingFull" @click="loadFull">{{ loadingFull ? "正在读取…" : "显示完整输出" }}</button>
        </div>

        <!-- 文件改动：按行对比，只留改动附近的上下文（§11.11 代码 Diff 块） -->
        <div v-for="(view, index) in diffs" :key="index" class="diffBlock">
          <div class="diffHead" data-quote-skip="1">
            <icon-file-diff class="diffHeadIcon" :size="14" aria-hidden="true" />
            <button type="button" class="diffPath" :data-link-path="view.path" :title="view.path">{{ shortPath(view.path, directory) }}</button>
            <span class="rowDiff">
              <span v-if="view.added || !view.removed" class="added">+{{ view.added }}</span>
              <span v-if="view.removed" class="removed">-{{ view.removed }}</span>
            </span>
          </div>
          <div class="diffBody" tabindex="0" :aria-label="`${shortPath(view.path, directory)} 代码变更`">
            <template v-for="(row, rowIndex) in view.rows" :key="rowIndex">
              <div v-if="row.kind === 'gap'" class="diffGap" data-quote-skip="1">··· {{ row.hidden }} 行未改动</div>
              <div v-else class="diffLine" :class="row.kind">
                <span class="diffPrefix" aria-hidden="true">{{ row.kind === 'add' ? '+' : row.kind === 'del' ? '-' : ' ' }}</span>
                <span class="diffCode">{{ row.text || '​' }}</span>
              </div>
            </template>
          </div>
        </div>

        <!-- 任务清单更新（agy update_steps / TodoWrite） -->
        <ul v-if="planSteps.length" class="stepPlanList">
          <li v-for="(step, idx) in planSteps" :key="idx" class="stepPlanItem" :data-status="step.status">
            <icon-circle-check-filled v-if="step.status === 'done' || step.status === 'completed'" class="stepPlanIcon done" :size="14" aria-hidden="true" />
            <icon-circle-dot v-else-if="step.status === 'in_progress'" class="stepPlanIcon active" :size="14" aria-hidden="true" />
            <icon-alert-circle v-else-if="step.status === 'failed'" class="stepPlanIcon failed" :size="14" aria-hidden="true" />
            <icon-circle-minus v-else-if="step.status === 'skipped'" class="stepPlanIcon skipped" :size="14" aria-hidden="true" />
            <icon-circle v-else class="stepPlanIcon pending" :size="14" aria-hidden="true" />
            <span class="stepPlanText">{{ step.title }}</span>
          </li>
        </ul>

        <!-- 子代理：结果、过程（自己的会话记录）与指令 -->
        <taskPanel
          v-if="subagentInfo"
          kind="subagent"
          :running="subagentRunning"
          :result="subagentResult"
          :prompt="subagentInfo.prompt"
          :agentId="agentId"
          :meta="subagentMeta"
          :directory="directory"
          :remoteFiles="Boolean(subagentSlot)"
          :truncated="subagentTask?.truncated"
          :loadFull="subagentSlot?.loadResult ? () => subagentSlot!.loadResult!(tool.toolCallId) : undefined" />

        <!-- 提问（agy 的 ask_question）：问题与选项，回答在输出里 -->
        <ol v-if="questions.length" class="questionList">
          <li v-for="(item, index) in questions" :key="index" class="questionItem">
            <span class="questionText">{{ item.question }}<span v-if="item.multi" class="questionHint">可多选</span></span>
            <span v-for="(option, optionIndex) in item.options" :key="optionIndex" class="questionOption">{{ option }}</span>
          </li>
        </ol>

        <!-- 工具附带的媒体（图片 / 音频）与资源链接 -->
        <div v-if="tool.media?.length" class="mediaList">
          <template v-for="(item, idx) in tool.media" :key="idx">
            <button
              v-if="item.kind === 'image'"
              type="button"
              class="mediaImageBtn"
              title="点击查看大图"
              @click="emit('openImage', { src: `data:${item.mimeType};base64,${item.data}`, title: label })">
              <img class="mediaImage" :src="`data:${item.mimeType};base64,${item.data}`" :alt="`${label}输出图片`" />
            </button>
            <audio v-else-if="item.kind === 'audio'" class="mediaAudio" controls :src="`data:${item.mimeType};base64,${item.data}`" />
          </template>
        </div>

        <div v-if="tool.resourceLinks?.length" class="resourceLinks" data-quote-skip="1">
          <button
            v-for="(link, idx) in tool.resourceLinks"
            :key="`${link.uri}:${idx}`"
            type="button"
            class="resourceChip"
            :data-link-href="link.uri"
            :title="link.description || link.uri">
            <icon-external-link :size="12" aria-hidden="true" />
            <span>{{ link.title || link.name }}</span>
          </button>
        </div>

        <div v-if="tool.terminalIds?.length" class="terminalRefs" data-quote-skip="1">
          <span v-for="tid in tool.terminalIds" :key="tid" class="terminalRefChip">终端 · {{ tid }}</span>
        </div>

        <!-- 其余工具：参数与输出 -->
        <template v-if="!terminal && !subagentInfo">
          <div v-if="!diffs.length && !questions.length && !planSteps.length && hasArgs(tool.args)" class="dataBlock">
            <span class="dataLabel" data-quote-skip="1">参数</span>
            <pre class="dataPre" tabindex="0" aria-label="工具参数">{{ formatJson(tool.args) }}</pre>
          </div>
          <!-- 改动已经显示在上面，成功时的回执不再重复 -->
          <div v-if="tool.output && !planSteps.length && (!diffs.length || state === 'failed')" class="dataBlock">
            <span class="dataLabel" data-quote-skip="1">{{ questions.length ? "回答" : "输出" }}</span>
            <button v-if="hiddenChars" type="button" class="outputMore" data-quote-skip="1" @click="showAll = true">显示前面 {{ hiddenChars.toLocaleString() }} 个字符</button>
            <pre class="dataPre" :class="{ error: state === 'failed' }" tabindex="0" aria-label="工具输出" @vue:mounted="showTail">{{ shownOutput }}</pre>
          </div>
        </template>
        <div v-if="!terminal && !diffs.length && !planSteps.length && !subagentInfo && !tool.media?.length && !tool.resourceLinks?.length && !hasArgs(tool.args) && !tool.output" class="dataEmpty" data-quote-skip="1">
          {{ running ? '正在执行…' : '没有可显示的参数或输出' }}
        </div>
      </div>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, inject, ref, type VNode } from "vue";
import {
  IconAlertCircle,
  IconChevronRight,
  IconCircle,
  IconCircleCheckFilled,
  IconCircleDot,
  IconCircleMinus,
  IconExternalLink,
  IconFileDiff,
  IconFileText,
} from "@tabler/icons-vue";
import type { AcpLocation, AcpToolCall } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import {
  diffTotals,
  diffView,
  formatJson,
  hasArgs,
  imageGenAspectRatio,
  imageGenStatus,
  isActiveImageGenTool,
  isTerminalTool,
  planEntriesFromTool,
  questionItems,
  shortPath,
  subagentInfoFromTool,
  subagentOutput,
  taskResult,
  terminalCommand,
  toolIcon,
  toolLabel,
  toolState,
  toolTargetInfo,
  type AcpTrajectoryStep,
} from "./toolMeta";
import { toolOutputSlotKey } from "./toolOutputSlot";
import { subagentSlotKey } from "./subagentSlot";
import taskPanel from "./taskPanel.vue";

// 一次工具调用：一行摘要（图标、名称、目标、增删行数、状态），点开后显示终端输出、文件改动或参数与输出。
// 单独出现时展开内容挂在竖轨上；在执行时间线里时间线本身已有竖轨，不再重复。
const props = defineProps<{
  tool: AcpToolCall;
  open: boolean;
  directory?: string;
  inTimeline?: boolean;
  /** 仅渲染展开详情体（嵌在步骤列表里时行头已由列表渲染）。 */
  bodyOnly?: boolean;
  /** 步骤列表里已算好的这一步：停在半路的状态、`codex` 由后续调用带回的子代理结果，这次调用自身都没有。 */
  step?: AcpTrajectoryStep;
}>();
const emit = defineEmits<{
  toggle: [];
  openImage: [payload: { src: string; title: string }];
}>();
const { components: { imageGenCard } } = useHost();

const state = computed(() => toolState(props.tool.status));
const running = computed(() => (props.step?.status ?? state.value) === "running");
const activeImageGen = computed(() => isActiveImageGenTool(props.tool));
const imageGenRatio = computed(() => imageGenAspectRatio(props.tool));
const imageGenLabel = computed(() => imageGenStatus(props.tool));
const icon = computed(() => toolIcon(props.tool));
const label = computed(() => toolLabel(props.tool));
const target = computed(() => toolTargetInfo(props.tool, props.directory));
const terminal = computed(() => isTerminalTool(props.tool) && !props.tool.diffs?.length);
const command = computed(() => terminalCommand(props.tool) || (props.tool.title !== props.tool.name ? props.tool.title : ""));
const diffs = computed(() => (props.tool.diffs ?? []).map(diffView));
const totals = computed(() => diffTotals([props.tool]));
const questions = computed(() => questionItems(props.tool));
const planSteps = computed(() => planEntriesFromTool(props.tool));
const subagentInfo = computed(() => subagentInfoFromTool(props.tool));
const locations = computed<AcpLocation[]>(() => {
  if (props.tool.locationDetails?.length) return props.tool.locationDetails;
  return (props.tool.locations ?? []).map(path => ({ path }));
});
// 超长输出先只显示末尾一到两段，点按钮再显示全部：整段塞进页面会拖慢展开与流式刷新。
// 起点按段前移，输出还在增长时正在看的文字不会每次都跟着挪。
const outputChunkChars = 20_000;
const outputSlot = inject(toolOutputSlotKey, null);
const fullOutput = ref("");
const loadingFull = ref(false);
const outputText = computed(() => fullOutput.value || (props.tool.output ?? ""));
const canLoadFull = computed(() => !fullOutput.value && Boolean(outputSlot?.truncated(props.tool.toolCallId)));
async function loadFull() {
  if (!outputSlot || loadingFull.value) return;
  loadingFull.value = true;
  try {
    fullOutput.value = await outputSlot.load(props.tool.toolCallId);
  } finally {
    loadingFull.value = false;
  }
}
const showAll = ref(false);
const hiddenChars = computed(() => {
  const output = outputText.value;
  const cut = showAll.value ? 0 : (Math.floor(output.length / outputChunkChars) - 1) * outputChunkChars;
  if (cut <= 0) return 0;
  // 尽量从整行开始；附近没有换行就照字数切。
  const line = output.indexOf("\n", cut);
  return line >= 0 && line - cut < 1000 ? line + 1 : cut;
});
const shownOutput = computed(() => outputText.value.slice(hiddenChars.value));
function showTail({ el }: VNode) {
  if (hiddenChars.value) (el as HTMLElement).scrollTop = (el as HTMLElement).scrollHeight;
}
const subagentSlot = inject(subagentSlotKey, null);
const agentId = computed(() => subagentSlot?.agentOf(props.tool.toolCallId));
const subagentTask = computed(() => subagentSlot?.taskOf(props.tool.toolCallId));
const subagentRunning = computed(() => {
  const status = props.step?.agent?.status ?? subagentTask.value?.status ?? state.value;
  return status === "running" || status === "waiting";
});
const subagentResult = computed(() => {
  if (props.step?.agent) return props.step.agent.output;
  return subagentTask.value ? taskResult(subagentTask.value) : subagentOutput(props.tool);
});
const subagentMeta = computed(() => {
  const meta = subagentSlot?.metaOf(props.tool.toolCallId);
  if (meta?.length) return meta;
  const info = subagentInfo.value;
  return [info?.typeName, info?.model, info?.workspace].filter((item): item is string => Boolean(item));
});
</script>

<style lang="scss" scoped>
@use "./rowStyle" as *;

.toolStep {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
}

.stepImageGen {
  margin: var(--uiSpace4) 0;
}

.stepRow {
  @include row;
}

.stepBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: 0 0 var(--uiSpace6) var(--uiSpace8);

  &.railed {
    @include rail;
    padding: var(--uiSpace2) 0 var(--uiSpace6) var(--uiSpace12);
  }

  &.bare {
    padding: 0;
  }
}

.terminalBlock {
  min-width: 0;
  overflow: hidden;
  border-radius: var(--uiRadiusMd);
  background: var(--uiTerminalBg);

  .terminalCommand {
    padding: var(--uiSpace10) var(--uiSpace12) 0;
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;

    .terminalPrompt {
      margin-right: var(--uiSpace8);
      color: var(--uiTextTertiary);
      user-select: none;
    }
  }

  .terminalOutput {
    margin: 0;
    max-height: 280px;
    padding: var(--uiSpace8) var(--uiSpace12) var(--uiSpace10);
    overflow: auto;
    overscroll-behavior: contain;
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    font-variant-numeric: tabular-nums slashed-zero;
    white-space: pre-wrap;
    overflow-wrap: anywhere;

    &:focus-visible {
      outline: none;
      background: var(--uiFillSubtle);
    }
  }
}

.outputMore {
  align-self: flex-start;
  padding: 0 var(--uiSpace4);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  font: inherit;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  font-variant-numeric: tabular-nums;
  cursor: pointer;

  &:hover { color: var(--uiTextPrimary); }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }

  .terminalBlock & {
    margin: var(--uiSpace8) var(--uiSpace8) 0;
  }
}

.diffBlock {
  min-width: 0;
  overflow: hidden;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .diffHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-height: 32px;
    padding: var(--uiSpace4) var(--uiSpace12);
    background: var(--uiFillSubtle);

    .diffHeadIcon {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
    }

    .diffPath {
      min-width: 0;
      margin-right: auto;
      padding: 0;
      overflow: hidden;
      border: 0;
      border-radius: var(--uiRadiusXs);
      background: transparent;
      color: var(--uiTextPrimary);
      cursor: pointer;
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      text-overflow: ellipsis;
      white-space: nowrap;

      &:hover {
        text-decoration: underline 1px color-mix(in srgb, currentColor 35%, transparent);
        text-underline-offset: 3px;
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
      }
    }

    .rowDiff {
      display: inline-flex;
      flex-shrink: 0;
      gap: var(--uiSpace4);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      font-weight: 600;
      font-variant-numeric: tabular-nums;

      .added { color: var(--uiDiffAddText); }
      .removed { color: var(--uiDiffDelText); }
    }
  }

  .diffBody {
    max-height: 320px;
    overflow: auto;
    overscroll-behavior: contain;
    padding: var(--uiSpace6) 0;
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    font-variant-numeric: tabular-nums slashed-zero;

    &:focus-visible {
      outline: none;
      background: var(--uiFillSubtle);
    }
  }

  .diffLine {
    display: flex;
    gap: var(--uiSpace8);
    min-width: max-content;
    padding: 1px var(--uiSpace12);
    color: var(--uiTextSecondary);
    white-space: pre;

    &.add {
      background: var(--uiDiffAddTint);
      color: var(--uiDiffAddText);
    }

    &.del {
      background: var(--uiDiffDelTint);
      color: var(--uiDiffDelText);
    }

    .diffPrefix {
      flex-shrink: 0;
      width: 1ch;
      opacity: 0.72;
      user-select: none;
    }
  }

  .diffGap {
    padding: var(--uiSpace2) var(--uiSpace12);
    color: var(--uiTextTertiary);
    font-family: var(--uiFontSans);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    user-select: none;
  }
}

.dataBlock {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;

  .dataLabel {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    user-select: none;
  }

  .dataPre {
    margin: 0;
    max-height: 240px;
    padding: var(--uiSpace10) var(--uiSpace12);
    overflow: auto;
    overscroll-behavior: contain;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    white-space: pre-wrap;
    overflow-wrap: anywhere;

    &.error {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFillDefault);
    }
  }
}

.questionList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin: 0;
  padding-left: var(--uiSpace16);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  .questionItem {
    padding-left: var(--uiSpace2);
    overflow-wrap: anywhere;

    &::marker {
      color: var(--uiTextTertiary);
      font-variant-numeric: tabular-nums;
    }
  }

  .questionText {
    display: block;
    font-weight: 500;
  }

  .questionHint {
    margin-left: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    font-weight: 400;
  }

  .questionOption {
    display: block;
    color: var(--uiTextSecondary);

    &::before {
      content: "· ";
      color: var(--uiTextTertiary);
    }
  }
}

.dataEmpty {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.locationChips,
.resourceLinks,
.terminalRefs {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4);
}

.locationChip,
.resourceChip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  max-width: 100%;
  height: 24px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  > span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.terminalRefChip {
  display: inline-flex;
  align-items: center;
  height: 22px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
}

.stepPlanList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  margin: 0;
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  list-style: none;

  .stepPlanItem {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace6);
    font-size: var(--uiFontLabel);
    line-height: 1.45;

    .stepPlanIcon {
      flex-shrink: 0;
      margin-top: 2px;

      &.done { color: var(--uiSuccessIcon); }
      &.active { color: var(--uiBrand); }
      &.pending { color: var(--uiTextTertiary); }
      &.skipped { color: var(--uiTextDisabled); }
      &.failed { color: var(--uiDangerIcon); }
    }

    .stepPlanText {
      flex: 1;
      min-width: 0;
      color: var(--uiTextSecondary);
      overflow-wrap: anywhere;
    }

    &[data-status="in_progress"] .stepPlanText {
      color: var(--uiTextPrimary);
      font-weight: 500;
    }

    &[data-status="skipped"] .stepPlanText {
      color: var(--uiTextTertiary);
      text-decoration: line-through;
    }

    &[data-status="failed"] .stepPlanText {
      color: var(--uiDangerText);
    }
  }
}

.mediaList {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
  align-items: flex-start;

  .mediaImageBtn {
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusSm);
    overflow: hidden;
    background: var(--uiFillSubtle);
    cursor: pointer;

    &:focus-visible {
      outline: none;
      box-shadow: 0 0 0 2px var(--uiBrand);
    }
  }

  .mediaImage {
    display: block;
    max-width: min(100%, 360px);
    max-height: 240px;
    object-fit: contain;
  }

  .mediaAudio {
    max-width: 100%;
    height: 36px;
  }
}
</style>
