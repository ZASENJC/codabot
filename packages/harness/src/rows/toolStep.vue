<template>
  <div class="toolStep" :data-state="state">
    <component
      :is="imageGenCard"
      v-if="activeImageGen && imageGenCard"
      class="stepImageGen"
      :status="imageGenLabel"
      :aspectRatio="imageGenRatio" />
    <template v-else>
      <button type="button" class="stepRow" data-quote-skip="1" :aria-expanded="open" @click="emit('toggle')">
        <span v-if="state === 'running'" class="rowPulse" role="img" aria-label="执行中" />
        <component :is="icon" v-else class="rowIcon" :class="{ error: state === 'failed' }" :size="14" aria-hidden="true" />
        <span class="rowName">{{ label }}</span>
        <span v-if="target" class="rowTarget" :title="target">{{ target }}</span>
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

      <div v-if="open" class="stepBody" :class="{ railed: !inTimeline }">
        <!-- 终端：命令 + 输出，底板 --uiTerminalBg（§11.11 终端输出块） -->
        <div v-if="terminal" class="terminalBlock">
          <div v-if="command" class="terminalCommand"><span class="terminalPrompt" data-quote-skip="1" aria-hidden="true">$</span>{{ command }}</div>
          <pre class="terminalOutput" tabindex="0" aria-label="终端输出">{{ tool.output || (state === 'running' ? '正在执行…' : '(无输出)') }}</pre>
        </div>

        <!-- 文件改动：按行对比，只留改动附近的上下文（§11.11 代码 Diff 块） -->
        <div v-for="(view, index) in diffs" :key="index" class="diffBlock">
          <div class="diffHead" data-quote-skip="1">
            <icon-file-diff class="diffHeadIcon" :size="14" aria-hidden="true" />
            <button
              v-if="agentScope?.openFile"
              type="button"
              class="diffPath diffPathBtn"
              v-bind="buildToolFileDataset(view.path, directory)"
              :title="`${view.path}（点击在右侧查看变更）`"
              @click="openDiffPath(view.path)">
              {{ shortPath(view.path, directory) }}
            </button>
            <span
              v-else
              class="diffPath"
              v-bind="buildToolFileDataset(view.path, directory)"
              :title="view.path">
              {{ shortPath(view.path, directory) }}
            </span>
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

        <!-- 提问（agy 的 ask_question）：问题与选项，回答在输出里 -->
        <ol v-if="questions.length" class="questionList">
          <li v-for="(item, index) in questions" :key="index" class="questionItem">
            <span class="questionText">{{ item.question }}<span v-if="item.multi" class="questionHint">可多选</span></span>
            <span v-for="(option, optionIndex) in item.options" :key="optionIndex" class="questionOption">{{ option }}</span>
          </li>
        </ol>

        <!-- 其余工具：参数与输出 -->
        <template v-if="!terminal">
          <div v-if="!diffs.length && !questions.length && hasArgs(tool.args)" class="dataBlock">
            <span class="dataLabel" data-quote-skip="1">参数</span>
            <pre class="dataPre" tabindex="0" aria-label="工具参数">{{ formatJson(tool.args) }}</pre>
          </div>
          <div v-if="tool.output" class="dataBlock">
            <span class="dataLabel" data-quote-skip="1">{{ questions.length ? "回答" : "输出" }}</span>
            <pre class="dataPre" :class="{ error: state === 'failed' }" tabindex="0" aria-label="工具输出">{{ tool.output }}</pre>
          </div>
        </template>
        <div v-if="!terminal && !diffs.length && !hasArgs(tool.args) && !tool.output" class="dataEmpty" data-quote-skip="1">
          {{ state === 'running' ? '正在执行…' : '没有可显示的参数或输出' }}
        </div>

        <!-- 子代理自己的会话记录（远程 CC 内核提供） -->
        <component :is="subagentSlot.view" v-if="subagentSlot && agentId" :agentId="agentId" />
      </div>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, inject } from "vue";
import { IconChevronRight, IconFileDiff } from "@tabler/icons-vue";
import type { AcpToolCall } from "@coda/contracts/harnessAcp";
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
  questionItems,
  shortPath,
  terminalCommand,
  toolIcon,
  toolLabel,
  toolState,
  toolTarget,
} from "./toolMeta";
import { subagentSlotKey } from "./subagentSlot";
import { buildToolFileDataset } from "./fileLinkTarget";

// 一次工具调用：一行摘要（图标、名称、目标、增删行数、状态），点开后显示终端输出、文件改动或参数与输出。
// 单独出现时展开内容挂在竖轨上；在执行时间线里时间线本身已有竖轨，不再重复。
const props = defineProps<{
  tool: AcpToolCall;
  open: boolean;
  directory?: string;
  inTimeline?: boolean;
}>();
const emit = defineEmits<{ toggle: [] }>();
const { agentScopeKey, components: { imageGenCard } } = useHost();
const agentScope = inject(agentScopeKey, undefined);

function openDiffPath(rawPath: string) {
  const dataset = buildToolFileDataset(rawPath, props.directory);
  const directory = dataset["data-file-dir"];
  const path = dataset["data-file-path"];
  const absolutePath = dataset["data-file-abs"];
  if (directory && path && absolutePath) {
    void agentScope?.openFile?.({ directory, path, absolutePath });
  }
}

const state = computed(() => toolState(props.tool.status));
const activeImageGen = computed(() => isActiveImageGenTool(props.tool));
const imageGenRatio = computed(() => imageGenAspectRatio(props.tool));
const imageGenLabel = computed(() => imageGenStatus(props.tool));
const icon = computed(() => toolIcon(props.tool));
const label = computed(() => toolLabel(props.tool));
const target = computed(() => toolTarget(props.tool, props.directory));
const terminal = computed(() => isTerminalTool(props.tool) && !props.tool.diffs?.length);
const command = computed(() => terminalCommand(props.tool) || (props.tool.title !== props.tool.name ? props.tool.title : ""));
const diffs = computed(() => (props.tool.diffs ?? []).map(diffView));
const totals = computed(() => diffTotals([props.tool]));
const questions = computed(() => questionItems(props.tool));
const subagentSlot = inject(subagentSlotKey, null);
const agentId = computed(() => subagentSlot?.agentOf(props.tool.toolCallId));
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
      flex: 1;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      text-overflow: ellipsis;
      white-space: nowrap;

      &.diffPathBtn {
        padding: 0;
        border: none;
        background: transparent;
        text-align: left;
        cursor: pointer;
        text-decoration: underline;
        text-decoration-color: transparent;
        text-underline-offset: 3px;
        transition: text-decoration-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          text-decoration-color: currentColor;
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          border-radius: var(--uiRadiusSm);
        }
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
</style>
