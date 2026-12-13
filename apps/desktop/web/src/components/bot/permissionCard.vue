<template>
  <div class="permissionCard" role="group" :aria-label="tool.question?.title" @keydown="stopPropagationUnlessAppShortcut" @keyup.stop>
    <div class="permissionHeader">
      <icon-shield-check class="permissionIcon" :size="16" aria-hidden="true" />
      <span class="permissionText">
        <strong v-if="tool.name === 'localKernel' && tool.question?.title">{{ tool.question.title }}</strong>
        {{ tool.question?.question }}
      </span>
    </div>
    <details v-if="details" class="permissionDetails">
      <summary>查看要执行的内容</summary>
      <pre tabindex="0" aria-label="要执行的内容">{{ details }}</pre>
    </details>
    <div v-if="waiting" class="permissionActions">
      <actionButton
        v-for="choice in tool.question?.options"
        :key="choice"
        :variant="choice === permissionChoices.allow ? 'ink' : 'secondary'"
        :loading="submitting === choice"
        :disabled="!!submitting"
        @click="answer(choice)">
        {{ choice }}
      </actionButton>
    </div>
    <span v-else class="permissionState" role="status">{{ stateText }}</span>
  </div>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { computed, ref } from "vue";
import { IconShieldCheck } from "@tabler/icons-vue";
import { permissionChoices } from "@coda/bot";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { useAgentScope } from "@/components/agent/scope";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import { stopPropagationUnlessAppShortcut } from "@/lib/appShortcuts";
import { botRequest, errorMessage } from "./botState";

// 自动审查拦下的重要操作：主人在对话里允许或拒绝，回答经提问通道交回服务端，由服务端决定是否执行。
// settleOnNotFound：只有群聊传入。卡片已被超时、取消或同伴打断结算时，作答返回 404 就直接收起；其他页面照常报错。
const { tool, settleOnNotFound = false } = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string; settleOnNotFound?: boolean }>();
defineEmits<{ copy: [content: string] }>();
const scope = useAgentScope();
const submitting = ref<string>();
const waiting = computed(() => tool.status === "running" && !tool.question?.answered);
const details = computed(() => {
  const args = tool.question?.toolArgs ?? tool.args;
  if (args === undefined) return "";
  try { return JSON.stringify(typeof args === "string" ? JSON.parse(args) : args, null, 2); }
  catch { return String(args); }
});
const stateText = computed(() => {
  const answer = tool.question?.permissionAnswer;
  if (answer === null || tool.status === "interrupted") return "已停止";
  if (answer === permissionChoices.deny) return "已拒绝";
  if (!answer) return "授权等待已结束";
  const granted = answer === permissionChoices.allowTurn ? "本轮都允许" : answer === "允许一次" ? "已允许一次" : "已允许";
  return { running: `${granted}，正在执行…`, error: `${granted}，执行失败`, success: granted }[tool.status];
});

async function answer(choice: string) {
  const callId = tool.question?.callId;
  if (!callId || submitting.value || !waiting.value) return;
  submitting.value = choice;
  try {
    await botRequest("post", clientApi.agentAnswer.path, { directory: scope.directory(), callId, answer: choice });
    // 授权后工具可能还要执行一阵，此时不再算等主人答卡，主人可以追加消息。
    if (tool.question?.callId === callId) Object.assign(tool.question, { answered: true, permissionAnswer: choice });
  } catch (error) {
    // 群聊竞态提交（卡片已超时、被取消或已被同伴打断）返回 404 时静默吸收并关闭卡片（botGroupChatDesign §3.1）。
    const status = (error as { response?: { status?: number } })?.response?.status;
    if (settleOnNotFound && status === 404) {
      if (tool.question?.callId === callId) Object.assign(tool.question, { answered: true, permissionAnswer: null });
    } else {
      toast.error(errorMessage(error, "提交授权失败，请重试"));
    }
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

    .permissionText {
      overflow-wrap: anywhere;
      white-space: pre-line;
      strong { display: block; margin-bottom: var(--uiSpace6); font-size: var(--uiFontControl); font-weight: 550; }
    }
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
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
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
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .permissionState {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }
}
</style>
