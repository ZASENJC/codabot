<template>
  <div ref="rootRef" class="ccSubagent">
    <div v-if="!state || (state.loading && !state.entries.length)" class="ccSubagentNote">
      <component :is="spinnerIcon" :size="13" />
      <span>正在读取…</span>
    </div>
    <div v-else-if="state.error" class="ccSubagentNote error">
      <span>{{ state.error }}</span>
      <button type="button" class="ccSubagentRetry" aria-label="重新读取" title="重新读取" :disabled="state.loading" @click="store.loadSubagent(agentId, true)">
        <icon-refresh :size="14" aria-hidden="true" />
      </button>
    </div>
    <p v-else-if="!messages.length" class="ccSubagentNote">还没有记录</p>
    <template v-else>
      <p v-if="state.truncated" class="ccSubagentNote">较早的步骤未显示</p>
      <messageRows
        :messages="messages"
        :busy="Boolean(running)"
        :directory="directory"
        remoteFiles
        :capabilities="{ userCopy: true, assistantCopy: true }" />
    </template>
  </div>
</template>

<script setup lang="ts">
// 子代理（CC `Task`/`Agent` 或 `agy` `invoke_subagent`）自己的会话记录（设计 harnessTermViewDesign TV5）：
// 展开子代理或打开任务详情时按需读取，与主会话同一套行组件显示；运行中轻量轮询，停在末尾时跟着最新一步滚动。
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { IconRefresh } from "@tabler/icons-vue";
import { useHost } from "../host";
import messageRows from "../rows/messageRows.vue";
import { buildCcMessages, type CcConversationView } from "./ccMessages";
import type { CcStore } from "./ccSession";

const props = defineProps<{
  agentId: string;
  store: CcStore;
  directory?: string;
  running?: boolean;
  /** 指令另有一栏：开头那条委派指令不再重复。 */
  hidePrompt?: boolean;
}>();
const { components: { spinnerIcon } } = useHost();

const state = computed(() => props.store.subagentOf(props.agentId));
const view = computed<CcConversationView>(previous => buildCcMessages(state.value?.entries ?? [], previous));
const messages = computed(() => {
  const list = view.value.messages;
  return props.hidePrompt && !state.value?.truncated && list[0]?.role === "user" ? list.slice(1) : list;
});

const rootRef = ref<HTMLElement>();
watch(messages, () => {
  const el = rootRef.value;
  if (!el || !props.running || el.scrollHeight - el.scrollTop - el.clientHeight > 32) return;
  void nextTick(() => { el.scrollTop = el.scrollHeight; });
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
  --rowGap: var(--uiSpace12);

  display: flex;
  flex-direction: column;
  gap: var(--rowGap);
  min-width: 0;
}

.ccSubagentNote {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);

  &.error { color: var(--uiDangerText); }
}

.ccSubagentRetry {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillDefault); }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}
</style>
