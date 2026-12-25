<template>
  <permissionCard v-if="tool.question?.permission" :key="tool.question.callId" :tool="tool" />
  <component v-if="renderer && !suppressRendererForImageGen" :is="renderer" :key="resultTool.question?.callId ?? tool.id" :tool="resultTool" :todoPlan="todoPlan" :messageStreaming="messageStreaming" :directory="directory" :toolSessionId="toolSessionId" @copy="emit('copy', $event)" />
  <imageGenCard v-if="activeImageGen" class="toolImageGen" :status="imageGenStatus" :aspectRatio="imageGenAspectRatio" />
  <span v-if="rendererError" class="rendererError" role="alert">工具界面加载失败，请停止后重试：{{ rendererError }}</span>
  <template v-if="scope.kind !== 'bot' && !botLineTools.has(tool.name) && !activeImageGen">
    <div v-if="harnessDiff" class="harnessDiffCard" :class="{ inTimeline }" :data-status="tool.status">
      <div class="diffHeader" data-quote-skip="1">
        <div v-if="inTimeline" class="diffHeaderStatic">
          <span class="diffPath" :title="harnessDiff.path">{{ harnessDiff.path }}</span>
        </div>
        <button
          v-else
          type="button"
          class="diffHeaderToggle"
          :aria-expanded="!diffCollapsed"
          @click="diffCollapsed = !diffCollapsed">
          <component :is="diffCollapsed ? IconChevronRight : IconChevronDown" class="expandIcon" :size="14" aria-hidden="true" />
          <icon-file-diff class="headerIcon" :size="14" aria-hidden="true" />
          <span class="diffPath" :title="harnessDiff.path">{{ harnessDiff.path }}</span>
        </button>
        <div class="diffMeta">
          <span v-if="!inTimeline" class="diffCounts" :aria-label="`新增 ${harnessDiff.added} 行，删除 ${harnessDiff.removed} 行`">
            <span v-if="harnessDiff.added > 0 || harnessDiff.removed === 0" class="diffAdded">+{{ harnessDiff.added }}</span>
            <span v-if="harnessDiff.removed > 0" class="diffRemoved">-{{ harnessDiff.removed }}</span>
          </span>
          <span v-if="formattedDuration && !inTimeline" class="toolDuration">{{ formattedDuration }}</span>
          <span v-if="!inTimeline && tool.status !== 'success'" class="cardStatus" :data-status="tool.status">{{ toolStatusLabels[tool.status] }}</span>
          <actionButton iconOnly compactTouch aria-label="复制代码变更" title="复制代码变更" @click="emit('copy', harnessDiff.copyText)">
            <icon-copy :size="14" aria-hidden="true" />
          </actionButton>
        </div>
      </div>
      <div v-if="inTimeline || !diffCollapsed" class="diffBody" tabindex="0" :aria-label="`${harnessDiff.path} 代码变更`">
        <div v-for="(line, lineIndex) in harnessDiff.lines" :key="lineIndex" class="diffLine" :class="line.kind">
          <span class="diffPrefix" aria-hidden="true">{{ line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ' ' }}</span>
          <span class="diffCode"><template v-for="(seg, segIndex) in line.segments" :key="segIndex"><mark v-if="seg.strong" :class="line.kind === 'add' ? 'diffMarkAdd' : 'diffMarkDel'">{{ seg.text }}</mark><template v-else>{{ seg.text }}</template></template><template v-if="!line.segments.length || (line.segments.length === 1 && line.segments[0]!.text === '')">&#8203;</template></span>
        </div>
        <div v-if="harnessDiff.truncated" class="diffTruncated" data-quote-skip="1">仅展示前 {{ harnessDiff.lines.length }} 行变更</div>
      </div>
      <div v-if="(inTimeline || !diffCollapsed) && tool.status === 'error' && result" class="cardErrorFooter" role="alert">{{ result.content }}</div>
    </div>
    <div v-else-if="harnessTerminal" class="harnessTerminalCard" :class="{ inTimeline }" :data-status="tool.status">
      <div class="terminalHeader" data-quote-skip="1">
        <div v-if="inTimeline" class="terminalHeaderStatic">
          <span class="terminalPrompt" aria-hidden="true">$</span>
          <span class="terminalCommand" :title="harnessTerminal.command">{{ harnessTerminal.command || tool.name }}</span>
        </div>
        <button
          v-else
          type="button"
          class="terminalHeaderToggle"
          :aria-expanded="!terminalCollapsed"
          @click="terminalCollapsed = !terminalCollapsed">
          <component :is="terminalCollapsed ? IconChevronRight : IconChevronDown" class="expandIcon" :size="14" aria-hidden="true" />
          <icon-terminal-2 class="headerIcon" :size="14" aria-hidden="true" />
          <span class="terminalCommand" :title="harnessTerminal.command">{{ harnessTerminal.command || tool.name }}</span>
        </button>
        <div class="terminalMeta">
          <span v-if="harnessTerminal.background && tool.status === 'success'" class="terminalExitCode success">后台运行</span>
          <span
            v-else-if="harnessTerminal.exitCode !== undefined"
            class="terminalExitCode"
            :class="harnessTerminal.exitCode === 0 ? 'success' : 'error'">
            exit {{ harnessTerminal.exitCode }}
          </span>
          <span v-else-if="!inTimeline && tool.status === 'running'" class="cardStatus" data-status="running">{{ toolStatusLabels.running }}</span>
          <span v-if="formattedDuration && !inTimeline" class="toolDuration">{{ formattedDuration }}</span>
          <actionButton
            v-if="harnessTerminal.output || harnessTerminal.command"
            iconOnly
            compactTouch
            aria-label="复制终端输出"
            title="复制终端输出"
            @click="emit('copy', harnessTerminal.output || harnessTerminal.command)">
            <icon-copy :size="14" aria-hidden="true" />
          </actionButton>
        </div>
      </div>
      <pre v-if="inTimeline || !terminalCollapsed" class="terminalOutput" tabindex="0" aria-label="终端输出">{{ harnessTerminal.output || (tool.status === 'running' ? '正在执行…' : '(无输出)') }}</pre>
    </div>
    <div v-else-if="inTimeline" class="messageReasoning toolCall inTimeline">
      <div class="toolDetails">
        <template v-for="(data, index) in [args, result]" :key="index">
          <template v-if="data">
            <span class="toolLabel" data-quote-skip="1">
              {{ index === 0 ? "参数" : "结果" }}
              <actionButton v-if="!data.markdown" iconOnly compactTouch :aria-label="index === 0 ? '复制工具参数' : '复制工具结果'" :title="index === 0 ? '复制工具参数' : '复制工具结果'" @click="emit('copy', data.content)">
                <icon-copy :size="14" aria-hidden="true" />
              </actionButton>
            </span>
            <messageMarkdown v-if="data.markdown" class="toolData" :class="{ toolError: index === 1 && tool.status === 'error' }" :content="data.markdown" :directory="directory" :codeOptions="toolCodeOptions" />
            <pre v-else class="toolData toolPlain" :class="{ toolError: index === 1 && tool.status === 'error' }" tabindex="0" :aria-label="index === 0 ? '工具参数' : '工具结果'">{{ data.content }}</pre>
          </template>
        </template>
      </div>
    </div>
    <div v-else class="messageReasoning toolCall" :data-status="tool.status">
      <button
        type="button"
        class="reasoningToggle"
        data-quote-skip="1"
        :aria-expanded="!collapsed"
        @click="collapsed = !collapsed">
        <icon-chevron-right class="expandIcon" :class="{ open: !collapsed }" :size="14" aria-hidden="true" />
        <span class="toolHeader" :data-status="tool.status">
          <!-- Harness 里与执行时间线的步骤同一种行：运行中换成光点，成功不再写「已完成」，只有失败与中断才标出来。 -->
          <span v-if="isHarnessSurface && tool.status === 'running'" class="stepPulse" role="img" :aria-label="toolStatusLabels.running" />
          <icon-tool v-else class="toolIcon" :size="14" aria-hidden="true" />
          <span class="toolName">{{ renderer ? "操作工具" : tool.name || "工具调用" }}</span>
          <span v-if="isHarnessSurface && stepTarget" class="toolTarget" :title="stepTarget">{{ stepTarget }}</span>
          <span v-if="!isHarnessSurface || tool.status === 'error' || tool.status === 'interrupted'" class="toolState">{{ tool.name === 'subAgent' && tool.status === 'success' ? '调用已返回' : toolStatusLabels[tool.status] }}</span>
          <span v-if="formattedDuration" class="toolDuration">{{ formattedDuration }}</span>
        </span>
      </button>
      <div v-if="!collapsed" class="toolDetails">
        <template v-for="(data, index) in [args, result]" :key="index">
          <template v-if="data">
            <span class="toolLabel" data-quote-skip="1">
              {{ index === 0 ? "参数" : "结果" }}
              <actionButton v-if="!data.markdown" iconOnly compactTouch :aria-label="index === 0 ? '复制工具参数' : '复制工具结果'" :title="index === 0 ? '复制工具参数' : '复制工具结果'" @click="emit('copy', data.content)">
                <icon-copy :size="14" aria-hidden="true" />
              </actionButton>
            </span>
            <messageMarkdown v-if="data.markdown" class="toolData" :class="{ toolError: index === 1 && tool.status === 'error' }" :content="data.markdown" :directory="directory" :codeOptions="toolCodeOptions" />
            <pre v-else class="toolData toolPlain" :class="{ toolError: index === 1 && tool.status === 'error' }" tabindex="0" :aria-label="index === 0 ? '工具参数' : '工具结果'">{{ data.content }}</pre>
          </template>
        </template>
      </div>
    </div>
  </template>
  <!-- 结果里的音视频与资源引用不随折叠隐藏：沿用对话里的工作区链接，音视频可播放，其他文件显示为链接。 -->
  <messageMarkdown v-if="mediaMarkdown" class="toolMedia" :content="mediaMarkdown" :directory="directory" />
</template>

<script setup lang="ts">
import { computed, onErrorCaptured, ref, shallowRef, watch, type Component } from "vue";
import { IconChevronDown, IconChevronRight, IconCopy, IconFileDiff, IconTerminal2, IconTool } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { toolMediaMarkdown } from "@coda/contracts/agent/toolCalls";
import { botTools, harnessTools, hostTools, readToolTodoPlan, scienceTools, workspaceTools, type TodoPlanPayload } from "@coda/bot";
import { isMobile } from "@/lib/platform";
import messageMarkdown from "@/components/messageMarkdown.vue";
import actionButton from "@/components/ui/actionButton.vue";
import imageGenCard from "@/components/ui/imageGenCard.vue";
import { extractImageAspectRatio, formatImageGenStatus, isActiveImageGenTool } from "@/components/ui/imageGenMeta";
import harnessTaskCard from "@/components/bot/harnessTaskCard.vue";
import scienceTaskCard from "@/components/bot/scienceTaskCard.vue";
import botToolLine from "@/components/bot/botToolLine.vue";
import permissionCard from "@/components/bot/permissionCard.vue";
import modelChoiceCard from "@/components/bot/modelChoiceCard.vue";
import botChoiceCard from "@/components/bot/botChoiceCard.vue";
import botTodoCard from "@/components/bot/botTodoCard.vue";
import { isKnownBuiltinToolName, loadBuiltinToolComponent } from "@/components/builtinTools/registry";
import { useAgentScope } from "./scope";
import { extractDiffData, extractTerminalData, formatDurationMs, formatToolStepTarget } from "./harnessToolMeta";
import amapMapsCard from "@/components/builtinTools/amapMaps/amapMapsCard.vue";
import { isAmapMapsToolName } from "@/components/builtinTools/amapMaps/amapMapsMeta";

// bot 之间的协作与原生宿主/科研/协作空间工具只显示一行状态，群聊里成员的回复显示为成员消息。
const botLineTools = new Set<string>(Object.values(botTools));
const workspaceCardTools = new Set<string>([
  workspaceTools.cfPreflight,
  workspaceTools.cfDeploy,
  workspaceTools.openInWorkspace,
]);
const hostLineTools = new Set<string>([
  ...Object.values(hostTools),
  ...Object.values(scienceTools).filter(name => name !== scienceTools.openInScience),
  ...Object.values(workspaceTools).filter(name => !workspaceCardTools.has(name)),
]);

const { tool, todoPlan, messageStreaming, directory, toolSessionId, durationMs, inTimeline } = defineProps<{
  tool: AgentToolCall;
  todoPlan?: TodoPlanPayload;
  messageStreaming?: boolean;
  directory?: string;
  toolSessionId?: string;
  durationMs?: number;
  inTimeline?: boolean;
}>();
const emit = defineEmits<{ copy: [content: string] }>();
// bot 的对话里工具有自己的界面（任务卡、提问表单）就用它，其余都显示为一行状态，不用通用的工具行。
const scope = useAgentScope();
const renderer = shallowRef<Component>();
const rendererError = ref("");
const hasValidTodoPlan = computed(() =>
  tool.name === botTools.plan && Boolean(todoPlan ?? readToolTodoPlan(tool)),
);
const waitingPermission = computed(() => Boolean(tool.question?.permission && !tool.question.answered && tool.status === "running"));
const activeImageGen = computed(() => isActiveImageGenTool(tool));
const suppressRendererForImageGen = computed(() => activeImageGen.value && !tool.question?.modelChoice);
const imageGenAspectRatio = computed(() => extractImageAspectRatio(tool.question?.toolArgs ?? tool.args));
const imageGenStatus = computed(() => formatImageGenStatus(tool));
const resultTool = computed(() => tool.question?.permission ? { ...tool, question: undefined } : tool);
const isAmapMapsTool = computed(() => isAmapMapsToolName(tool.name, tool.result));
watch(() => [tool.name, tool.status, Boolean(tool.result), isAmapMapsTool.value, waitingPermission.value, tool.question?.callId, Boolean(tool.question?.botChoice && tool.question.answered && !tool.question.skipped), hasValidTodoPlan.value] as const, async ([name], _previous, onCleanup) => {
  let active = true;
  onCleanup(() => { active = false; });
  renderer.value = undefined;
  rendererError.value = "";
  if (name === "subAgent" || waitingPermission.value) return;
  if (name === "codaNotice") { renderer.value = botToolLine; return; }
  if (isAmapMapsTool.value) { renderer.value = amapMapsCard; return; }
  // 权限连接器待批卡（IM 与例行任务里被拒的操作），在 Coda 主会话里直接批准。
  if (name === "codaGrantRequest") {
    const component = await loadBuiltinToolComponent(name).catch(() => undefined);
    if (active) renderer.value = component ?? botToolLine;
    return;
  }
  // Coda 生成媒体前先显示模型选择卡，由主人选用哪个模型。
  if (tool.question?.modelChoice) { renderer.value = modelChoiceCard; return; }
  // messageBot 名称未匹配或重名时显示目标 Coda 选择卡；主人选定发送后切回协作状态行或成员消息，取消则留在卡片展示状态文字。
  if (tool.question?.botChoice && (!tool.question.answered || tool.question.skipped)) { renderer.value = botChoiceCard; return; }
  // 超长/难任务的 TODO 规划卡片（桌面与移动端均内嵌展示）。
  if (scope.kind === "bot" && hasValidTodoPlan.value) { renderer.value = botTodoCard; return; }
  const hasPluginQuestion = Boolean(resultTool.value.question && !resultTool.value.question.botChoice);
  if (isMobile) {
    if (!hasPluginQuestion) { renderer.value = botToolLine; return; }
    try {
      const component = await loadBuiltinToolComponent("askUser");
      if (active) {
        renderer.value = component ?? botToolLine;
        if (!component && tool.status === "running" && resultTool.value.question?.callId) rendererError.value = "该工具未提供可用的交互组件";
      }
    } catch (error) {
      if (active) rendererError.value = error instanceof Error ? error.message : String(error);
    }
    return;
  }
  if (name === harnessTools.open) { renderer.value = harnessTaskCard; return; }
  if (name === scienceTools.openInScience) { renderer.value = scienceTaskCard; return; }
  if (botLineTools.has(name) || (scope.kind === "bot" && hostLineTools.has(name))) { renderer.value = botToolLine; return; }
  if (scope.kind === "bot" && !hasPluginQuestion) renderer.value = botToolLine;
  try {
    let component = await loadBuiltinToolComponent(name);
    if (!component) {
      if (isKnownBuiltinToolName(name)) {
        if (hasPluginQuestion) component = await loadBuiltinToolComponent("askUser");
      } else {
        const { loadToolComponent } = await import("@coda/tools-scaffold/client");
        component = await loadToolComponent(name);
      }
    }
    if (active) {
      renderer.value = component ?? (scope.kind === "bot" ? botToolLine : undefined);
      if (!component && tool.status === "running" && resultTool.value.question?.callId) rendererError.value = "该工具未提供可用的交互组件";
    }
  } catch (error) {
    if (active) rendererError.value = error instanceof Error ? error.message : String(error);
  }
}, { immediate: true });
onErrorCaptured(error => {
  if (!renderer.value) return;
  renderer.value = undefined;
  rendererError.value = error.message;
  return false;
});
const collapsed = defineModel<boolean>("collapsed", { default: true });
const innerDiffCollapsed = ref(false);
const innerTerminalCollapsed = ref(false);
// 单独出现的 Diff / 终端卡复用 collapsed（默认折叠）；时间线步骤点开后直接展示内容，不再二次折叠。
const diffCollapsed = computed({
  get: () => (inTimeline ? innerDiffCollapsed.value : collapsed.value),
  set: value => {
    if (inTimeline) innerDiffCollapsed.value = value;
    else collapsed.value = value;
  },
});
const terminalCollapsed = computed({
  get: () => (inTimeline ? innerTerminalCollapsed.value : collapsed.value),
  set: value => {
    if (inTimeline) innerTerminalCollapsed.value = value;
    else collapsed.value = value;
  },
});
const toolStatusLabels = { running: "调用中…", success: "已完成", error: "调用失败", interrupted: "已中断" };
const toolCodeOptions = { maxHeight: 240, lineNumbers: false };
const isHarnessSurface = computed(() => scope.surface === "harness");
const harnessDiff = computed(() => (isHarnessSurface.value && !renderer.value ? extractDiffData(tool) : undefined));
const harnessTerminal = computed(() => (isHarnessSurface.value && !renderer.value && !harnessDiff.value ? extractTerminalData(tool) : undefined));
const formattedDuration = computed(() => formatDurationMs(durationMs));
const stepTarget = computed(() => (isHarnessSurface.value && !renderer.value ? formatToolStepTarget(tool) : ""));
const args = computed(() => formatToolData(tool.args));
const result = computed(() => formatToolData(tool.result));
const mediaMarkdown = computed(() => tool.media ? toolMediaMarkdown(tool.media) : "");

function formatToolData(value: unknown) {
  if (value === undefined) return;
  try {
    const content = JSON.stringify(typeof value === "string" ? JSON.parse(value) : value, null, 2) ?? "";
    // ACT: 超过 16K 字符只渲染完整文本，限制高亮与 token DOM 开销；更大数据量可改为虚拟行。
    return { content, markdown: content.length <= 16_384 ? `~~~json\n${content}\n~~~` : undefined };
  } catch {
    return { content: String(value), markdown: undefined };
  }
}
</script>

<style scoped lang="scss">
.rendererError {
  color: var(--uiDangerText);
  font-size: var(--uiFontBody);
  line-height: var(--uiLineBody);
}

.toolMedia {
  min-width: 0;
  margin-top: var(--uiSpace4);
}

.toolImageGen {
  margin: var(--uiSpace6) 0;
}

.harnessDiffCard {
  display: flex;
  flex-direction: column;
  min-width: 0;
  overflow: hidden;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  box-shadow: none;

  &.inTimeline .diffHeader {
    min-height: 30px;
    padding: var(--uiSpace2) var(--uiSpace6) var(--uiSpace2) var(--uiSpace10);
  }

  .diffHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    min-height: 36px;
    padding: var(--uiSpace4) var(--uiSpace8);
    background: var(--uiFillSubtle);

    .diffHeaderStatic {
      display: flex;
      flex: 1;
      align-items: center;
      min-width: 0;
      padding: var(--uiSpace2) 0;

      .diffPath {
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextSecondary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineMono);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .diffHeaderToggle {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      padding: var(--uiSpace4);
      border: none;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);
      }

      .expandIcon,
      .headerIcon {
        flex-shrink: 0;
        color: var(--uiTextSecondary);
      }

      .diffPath {
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextPrimary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: var(--uiLineMono);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .diffMeta {
      display: flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace8);

      .diffCounts {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 600;
        font-variant-numeric: tabular-nums;

        .diffAdded { color: var(--uiDiffAddText); }
        .diffRemoved { color: var(--uiDiffDelText); }
      }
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

    .diffLine {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace8);
      min-width: max-content;
      padding: 1px var(--uiSpace12);
      white-space: pre;

      &.context { color: var(--uiTextSecondary); }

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

      .diffCode {
        flex: 1;
        min-width: 0;
      }

      .diffMarkAdd,
      .diffMarkDel {
        padding: 0 2px;
        border-radius: var(--uiSpace2);
        color: inherit;
      }

      .diffMarkAdd { background: var(--uiDiffAddStrong); }
      .diffMarkDel { background: var(--uiDiffDelStrong); }
    }

    .diffTruncated {
      padding: var(--uiSpace6) var(--uiSpace12);
      color: var(--uiTextTertiary);
      font-family: var(--uiFontSans);
      font-size: var(--uiFontCaption);
    }
  }

  .cardErrorFooter {
    padding: var(--uiSpace8) var(--uiSpace12);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
}

.harnessTerminalCard {
  display: flex;
  flex-direction: column;
  min-width: 0;
  overflow: hidden;
  border-radius: var(--uiRadiusMd);
  background: var(--uiTerminalBg);
  box-shadow: none;

  &.inTimeline .terminalHeader {
    min-height: 30px;
    padding: var(--uiSpace2) var(--uiSpace6) var(--uiSpace2) var(--uiSpace10);
  }

  .terminalHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    min-height: 36px;
    padding: var(--uiSpace4) var(--uiSpace8);
    background: var(--uiFillSubtle);

    .terminalHeaderStatic {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      padding: var(--uiSpace2) 0;

      .terminalPrompt {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineMono);
      }

      .terminalCommand {
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextSecondary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineMono);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .terminalHeaderToggle {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      padding: var(--uiSpace4);
      border: none;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);
      }

      .expandIcon,
      .headerIcon {
        flex-shrink: 0;
        color: var(--uiTextSecondary);
      }

      .terminalCommand {
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextPrimary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: var(--uiLineMono);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .terminalMeta {
      display: flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace8);

      .terminalExitCode {
        display: inline-flex;
        align-items: center;
        height: 20px;
        padding: 0 var(--uiSpace8);
        border-radius: var(--uiRadiusFull);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 600;
        font-variant-numeric: tabular-nums;

        &.success {
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
        }

        &.error {
          background: var(--uiDangerTint);
          color: var(--uiDangerText);
        }
      }
    }
  }

  .terminalOutput {
    margin: 0;
    max-height: 280px;
    padding: var(--uiSpace10) var(--uiSpace12);
    overflow: auto;
    overscroll-behavior: contain;
    color: var(--uiTextPrimary);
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

.toolDuration {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  font-variant-numeric: tabular-nums;
}

.cardStatus {
  flex-shrink: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);

  &[data-status="error"],
  &[data-status="interrupted"] {
    color: var(--uiDangerText);
  }
}

.toolCall {
  min-width: 0;

  &.inTimeline .toolDetails {
    padding: var(--uiSpace4) 0 0;
  }

  .reasoningToggle {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    width: 100%;
    min-height: 28px;
    padding: var(--uiSpace4) var(--uiSpace8);
    border: none;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    text-align: left;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover,
    &:focus-visible {
      outline: none;
      background: var(--uiFillDefault);
    }

    .expandIcon {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
    }
  }

  .toolHeader {
    display: flex;
    flex: 1;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    color: var(--uiTextSecondary);

    .toolName {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .toolState {
      flex-shrink: 0;
      font-size: var(--uiFontLabel);
    }

    .toolTarget {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextTertiary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .toolDuration {
      margin-left: auto;
    }

    &[data-status="error"] .toolState { color: var(--uiDangerText); }
  }

  .toolDetails {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    min-width: 0;
    padding: var(--uiSpace6) 0 var(--uiSpace4) var(--uiSpace20);
    font-size: var(--uiFontLabel);

    .toolLabel {
      display: flex;
      align-items: center;
      justify-content: space-between;
      color: var(--uiTextSecondary);
    }

    .toolData {
      margin: 0 0 var(--uiSpace6);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontMonoSize);
      line-height: var(--uiLineMono);

      :deep([data-stream-markdown="code-block"]) {
        margin: 0;
        border-radius: var(--uiRadiusSm);
      }

      :deep([data-stream-markdown="code-block-content"]) {
        overscroll-behavior: contain;
        pre {
          white-space: pre;
          overflow-wrap: normal;
        }
      }

      &.toolError :deep([data-stream-markdown="code-block"]) { background: var(--uiDangerTint); }

      &.toolPlain {
        min-width: 0;
        max-width: 100%;
        max-height: 240px;
        padding: var(--uiSpace12);
        overflow: auto;
        overscroll-behavior: contain;
        white-space: pre;
        overflow-wrap: normal;
        font-family: var(--uiFontMono);
        color: var(--uiTextPrimary);
        background: var(--uiFillSubtle);
        border: none;
        border-radius: var(--uiRadiusSm);

        &:focus-visible {
          outline: none;
          background: var(--uiFillDefault);
        }

        &.toolError {
          background: var(--uiDangerTint);
          color: var(--uiDangerText);
        }
      }
    }
  }
}
</style>
