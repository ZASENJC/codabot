<template>
  <div class="ccSubagent">
    <div class="ccSubagentHead">
      <span>子代理的会话记录</span>
      <span v-if="metaSummary" class="ccSubagentHint tabularNums">{{ metaSummary }}</span>
      <span v-if="state?.truncated" class="ccSubagentHint">只显示最近的部分</span>
      <span class="ccSubagentSpacer" />
      <button type="button" class="ccSubagentBtn" :disabled="state?.loading" @click="store.loadSubagent(agentId, true)">刷新</button>
    </div>
    <div v-if="!state || (state.loading && !state.entries.length)" class="ccSubagentNote">
      <component :is="spinnerIcon" :size="13" />
      <span>正在读取…</span>
    </div>
    <p v-else-if="state.error" class="ccSubagentNote error">{{ state.error }}</p>
    <p v-else-if="!messages.length" class="ccSubagentNote">子代理还没有记录。</p>
    <messageRows
      v-else
      :messages="messages"
      :busy="Boolean(running)"
      :directory="directory"
      remoteFiles
      :capabilities="{ userCopy: true, assistantCopy: true }" />
  </div>
</template>

<script setup lang="ts">
// 子代理（CC `Task`/`Agent` 或 `agy` `invoke_subagent`）自己的会话记录（设计 harnessTermViewDesign TV5）：
// 展开工具行或打开任务详情时按需读取，与主会话同一套行组件显示；运行中时轻量轮询同步进度。
import { computed, onBeforeUnmount, watch } from "vue";
import { useHost } from "../host";
import messageRows from "../rows/messageRows.vue";
import { buildCcMessages, type CcConversationView } from "./ccMessages";
import { modelLabel, sessionAdapter, type CcStore } from "./ccSession";

const props = defineProps<{ agentId: string; store: CcStore; directory?: string; running?: boolean }>();
const { components: { spinnerIcon } } = useHost();

const state = computed(() => props.store.subagentOf(props.agentId));
const view = computed<CcConversationView>(previous => buildCcMessages(state.value?.entries ?? [], previous));
const messages = computed(() => view.value.messages);
const adapter = computed(() => sessionAdapter(props.store.activeSession.value));
const metaSummary = computed(() => {
  const current = state.value;
  if (!current) return "";
  const parts: string[] = [];
  if (current.meta?.model) {
    const name = modelLabel(current.meta.model, adapter.value);
    if (name) parts.push(name);
  }
  const toolCount = current.entries.filter(entry => entry.kind === "toolUse").length;
  if (toolCount) parts.push(`${toolCount} 步工具`);
  const tokens = current.meta?.contextTokens;
  if (tokens) parts.push(tokens >= 1000 ? `${(tokens / 1000).toFixed(tokens >= 100_000 ? 0 : 1)}k tokens` : `${tokens} tokens`);
  return parts.join(" · ");
});

let pollTimer: ReturnType<typeof setInterval> | undefined;
function stopPoll() {
  if (pollTimer) {
    clearInterval(pollTimer);
    pollTimer = undefined;
  }
}

watch(
  () => [props.agentId, Boolean(props.running)] as const,
  ([id, running]) => {
    stopPoll();
    if (!id) return;
    void props.store.loadSubagent(id, running);
    if (running) {
      pollTimer = setInterval(() => {
        void props.store.loadSubagent(id, true);
      }, 2500);
    }
  },
  { immediate: true },
);

onBeforeUnmount(stopPoll);
</script>

<style lang="scss" scoped>
.ccSubagent {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) 0 var(--uiSpace4) var(--uiSpace12);
  border-left: 2px solid var(--uiFillSubtle);
}

.ccSubagentHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.ccSubagentHint { color: var(--uiTextTertiary); }
.ccSubagentSpacer { flex: 1; }

.ccSubagentBtn {
  padding: 1px var(--uiSpace6);
  border: none;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiBrandText, var(--uiBrand));
  font: inherit;
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillSubtle); }
  &:disabled { color: var(--uiTextTertiary); cursor: default; }
}

.ccSubagentNote {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);

  &.error { color: var(--uiDangerText); }
}
</style>
