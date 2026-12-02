<template>
  <permissionCard v-if="tool.question?.permission" :key="tool.question.callId" :tool="tool" />
  <component v-if="renderer" :is="renderer" :key="resultTool.question?.callId ?? tool.id" :tool="resultTool" :todoPlan="todoPlan" :messageStreaming="messageStreaming" :directory="directory" :toolSessionId="toolSessionId" @copy="emit('copy', $event)" />
  <span v-if="rendererError" class="rendererError" role="alert">工具界面加载失败，请停止后重试：{{ rendererError }}</span>
  <div v-if="scope.kind !== 'bot' && !botLineTools.has(tool.name)" class="messageReasoning toolCall">
    <button
      type="button"
      class="reasoningToggle"
      :aria-expanded="!collapsed"
      @click="collapsed = !collapsed">
      <component :is="collapsed ? IconChevronRight : IconChevronDown" class="expandIcon" :size="14" aria-hidden="true" />
      <span class="toolHeader" :data-status="tool.status">
        <icon-tool :size="14" />
        <span class="toolName">{{ renderer ? "操作工具" : tool.name || "工具调用" }}</span>
        <span class="toolState">{{ tool.name === 'subAgent' && tool.status === 'success' ? '调用已返回' : toolStatusLabels[tool.status] }}</span>
      </span>
    </button>
    <div v-if="!collapsed" class="toolDetails">
      <template v-for="(data, index) in [args, result]" :key="index">
        <template v-if="data">
          <span class="toolLabel">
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
  <!-- 结果里的音视频与资源引用不随折叠隐藏：沿用对话里的工作区链接，音视频可播放，其他文件显示为链接。 -->
  <messageMarkdown v-if="mediaMarkdown" class="toolMedia" :content="mediaMarkdown" :directory="directory" />
</template>

<script setup lang="ts">
import { computed, onErrorCaptured, ref, shallowRef, watch, type Component } from "vue";
import { IconChevronDown, IconChevronRight, IconCopy, IconTool } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { toolMediaMarkdown } from "@coda/contracts/agent/toolCalls";
import { botTools, harnessTools, hostTools, readToolTodoPlan, scienceTools, workspaceTools, type TodoPlanPayload } from "@coda/bot";
import { isMobile } from "@/lib/platform";
import messageMarkdown from "@/components/messageMarkdown.vue";
import actionButton from "@/components/ui/actionButton.vue";
import harnessTaskCard from "@/components/bot/harnessTaskCard.vue";
import scienceTaskCard from "@/components/bot/scienceTaskCard.vue";
import botToolLine from "@/components/bot/botToolLine.vue";
import permissionCard from "@/components/bot/permissionCard.vue";
import modelChoiceCard from "@/components/bot/modelChoiceCard.vue";
import botChoiceCard from "@/components/bot/botChoiceCard.vue";
import botTodoCard from "@/components/bot/botTodoCard.vue";
import { isKnownBuiltinToolName, loadBuiltinToolComponent } from "@/components/builtinTools/registry";
import { useAgentScope } from "./scope";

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

const { tool, todoPlan, messageStreaming, directory, toolSessionId } = defineProps<{ tool: AgentToolCall; todoPlan?: TodoPlanPayload; messageStreaming?: boolean; directory?: string; toolSessionId?: string }>();
const emit = defineEmits<{ copy: [content: string] }>();
// bot 的对话里工具有自己的界面（任务卡、提问表单）就用它，其余都显示为一行状态，不用通用的工具行。
const scope = useAgentScope();
const renderer = shallowRef<Component>();
const rendererError = ref("");
const hasValidTodoPlan = computed(() =>
  tool.name === botTools.plan && Boolean(todoPlan ?? readToolTodoPlan(tool)),
);
const waitingPermission = computed(() => Boolean(tool.question?.permission && !tool.question.answered && tool.status === "running"));
const resultTool = computed(() => tool.question?.permission ? { ...tool, question: undefined } : tool);
watch(() => [tool.name, waitingPermission.value, tool.question?.callId, Boolean(tool.question?.botChoice && tool.question.answered && !tool.question.skipped), hasValidTodoPlan.value] as const, async ([name], _previous, onCleanup) => {
  let active = true;
  onCleanup(() => { active = false; });
  renderer.value = undefined;
  rendererError.value = "";
  if (name === "subAgent" || waitingPermission.value) return;
  if (name === "codaNotice") { renderer.value = botToolLine; return; }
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
const toolStatusLabels = { running: "调用中…", success: "已完成", error: "调用失败", interrupted: "已中断" };
const toolCodeOptions = { maxHeight: 240, lineNumbers: false };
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
  margin-top: 4px;
}

.toolCall {
  min-width: 0;

  .reasoningToggle {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    min-height: 28px;
    padding: 4px 8px;
    border: none;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    text-align: left;
    cursor: pointer;
    transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);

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
    align-items: center;
    gap: 6px;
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

    &[data-status="error"] .toolState { color: var(--uiDangerText); }
  }

  .toolDetails {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    padding: 6px 0 4px 20px;
    font-size: var(--uiFontLabel);

    .toolLabel {
      display: flex;
      align-items: center;
      justify-content: space-between;
      color: var(--uiTextSecondary);
    }

    .toolData {
      margin: 0 0 6px;
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      line-height: 1.5;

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
        padding: 12px;
        overflow: auto;
        overscroll-behavior: contain;
        white-space: pre;
        overflow-wrap: normal;
        font-family: var(--uiFontMono);
        color: var(--uiTextPrimary);
        background: var(--uiFillSubtle);
        border: none;
        border-radius: var(--uiRadiusSm);

        &.toolError {
          background: var(--uiDangerTint);
          color: var(--uiDangerText);
        }
      }
    }
  }
}
</style>
