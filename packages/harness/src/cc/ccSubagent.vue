<template>
  <div class="ccSubagent">
    <div class="ccSubagentHead">
      <span>子代理的会话记录</span>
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
    <messageRows v-else :messages="messages" :busy="false" :directory="directory" />
  </div>
</template>

<script setup lang="ts">
// 子代理（`Task` / `Agent` 工具）自己的会话记录（设计 harnessTermViewDesign TV5）：展开工具行时才读，读主会话记录旁边的
// `subagents/agent-<id>.jsonl`，与主会话同一套行组件显示。
import { computed, watch } from "vue";
import { useHost } from "../host";
import messageRows from "../rows/messageRows.vue";
import { buildCcMessages } from "./ccMessages";
import type { CcStore } from "./ccSession";

const props = defineProps<{ agentId: string; store: CcStore; directory?: string }>();
const { components: { spinnerIcon } } = useHost();

const state = computed(() => props.store.subagentOf(props.agentId));
const messages = computed(() => buildCcMessages(state.value?.entries ?? []).messages);

watch(() => props.agentId, id => {
  if (id) void props.store.loadSubagent(id);
}, { immediate: true });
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
