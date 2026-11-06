<template>
  <div class="permissionCard" role="group" :aria-label="tool.question?.title" @keydown.stop @keyup.stop>
    <div class="permissionHeader">
      <icon-shield-check class="permissionIcon" :size="16" aria-hidden="true" />
      <span class="permissionText">{{ tool.question?.question }}</span>
    </div>
    <details v-if="details" class="permissionDetails">
      <summary>查看要执行的内容</summary>
      <pre tabindex="0" aria-label="要执行的内容">{{ details }}</pre>
    </details>
    <div v-if="waiting" class="permissionActions">
      <el-button
        v-for="choice in choices"
        :key="choice"
        :type="choice === permissionChoices.allow ? 'primary' : undefined"
        size="small"
        :loading="submitting === choice"
        :disabled="!!submitting"
        @click="answer(choice)">
        {{ choice }}
      </el-button>
    </div>
    <span v-else class="permissionState" role="status">{{ stateText }}</span>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { ElMessage } from "element-plus";
import { IconShieldCheck } from "@tabler/icons-vue";
import { permissionChoices } from "@coda/bot";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { useAgentScope } from "@/components/agent/scope";
import { botRequest, errorMessage } from "./botState";

// 自动审查拦下的重要操作：主人在对话里允许或拒绝，回答经提问通道交回服务端，由服务端决定是否执行。
const { tool } = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();
const scope = useAgentScope();
type Choice = (typeof permissionChoices)[keyof typeof permissionChoices];
// “本轮都允许”：这次回复里同一工具的同类操作不再弹卡。
const choices = Object.values(permissionChoices);
const submitting = ref<Choice>();
const decided = ref<Choice>();
const waiting = computed(() => tool.status === "running" && !decided.value);
const details = computed(() => {
  const args = tool.question?.toolArgs ?? tool.args;
  if (args === undefined) return "";
  try { return JSON.stringify(typeof args === "string" ? JSON.parse(args) : args, null, 2); }
  catch { return String(args); }
});
const stateText = computed(() => {
  if (tool.status === "interrupted") return "已停止";
  if (decided.value === permissionChoices.deny || (tool.status === "error" && !decided.value)) return "未授权";
  const granted = decided.value === permissionChoices.allowTurn ? "本轮都允许" : "已允许";
  return { running: `${granted}，正在执行…`, error: `${granted}，执行失败`, success: granted }[tool.status];
});

async function answer(choice: Choice) {
  const callId = tool.question?.callId;
  if (!callId || submitting.value || !waiting.value) return;
  submitting.value = choice;
  try {
    await botRequest("post", "/api/agent/answer", { directory: scope.directory(), callId, answer: choice });
    decided.value = choice;
    // 授权后工具可能还要执行一阵，此时不再算等主人答卡，主人可以追加消息。
    if (tool.question?.callId === callId) tool.question.answered = true;
  } catch (error) {
    ElMessage.error(errorMessage(error, "提交授权失败，请重试"));
  } finally {
    submitting.value = undefined;
  }
}
</script>

<style scoped lang="scss">
.permissionCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin-bottom: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .permissionHeader {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .permissionIcon {
      flex-shrink: 0;
      margin-top: 2px;
      color: var(--uiTextSecondary);
    }

    .permissionText { overflow-wrap: anywhere; }
  }

  .permissionDetails {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);

    summary {
      width: fit-content;
      padding: 2px var(--uiSpace6);
      margin-inline: calc(var(--uiSpace6) * -1);
      cursor: pointer;
      border-radius: var(--uiRadiusSm);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillDefault); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    }

    pre {
      max-height: 200px;
      margin: var(--uiSpace4) 0 0;
      padding: var(--uiSpace8);
      overflow: auto;
      overscroll-behavior: contain;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }
  }

  .permissionActions {
    display: flex;
    gap: var(--uiSpace8);
  }

  .permissionState {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }
}
</style>
