<template>
  <div class="harnessTaskCard" :data-status="tool.status">
    <div class="taskHeader">
      <icon-briefcase class="taskIcon" :size="16" aria-hidden="true" />
      <span class="taskTitle">{{ title }}</span>
      <span class="taskState" role="status">{{ stateText }}</span>
    </div>
    <actionButton v-if="target && workbenchAvailable" class="taskOpen" variant="secondary" :loading="opening" :disabled="tool.status === 'running'" @click="open">
      <icon-external-link v-if="!opening" :size="14" aria-hidden="true" />
      <span>在 Work 中打开</span>
    </actionButton>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconBriefcase, IconExternalLink } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { workbenchAvailable } from "@/lib/appMode";
import actionButton from "@/components/ui/actionButton.vue";
import { openHarness } from "./openHarness";

// 主人明确要求在 Work 中打开工程时，bot 调用 openInHarness 后显示这张卡；本轮刚打开时直接跳转。
const { tool } = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();
const opening = ref(false);
// 成功时结果是 JSON（规范化后的目录与会话文件）；失败时结果是错误文字，退回参数。
const target = computed(() => {
  const read = (value: unknown) => (value && typeof value === "object" ? value : {}) as { directory?: unknown; sessionFile?: unknown };
  let details = {} as ReturnType<typeof read>;
  try { details = read(JSON.parse(typeof tool.result === "string" ? tool.result : "")); } catch { /* 用参数 */ }
  const args = read(tool.args);
  const directory = typeof details.directory === "string" ? details.directory : args.directory;
  const sessionFile = typeof details.sessionFile === "string" ? details.sessionFile : args.sessionFile;
  return typeof directory === "string" ? { directory, sessionFile: typeof sessionFile === "string" ? sessionFile : undefined } : undefined;
});
const title = computed(() => {
  const name = target.value?.directory.split(/[\\/]/).filter(Boolean).pop();
  return `打开 Work${name ? ` · ${name}` : ""}`;
});
const stateText = computed(() => ({ running: "正在打开…", success: "已就绪", error: "未打开", interrupted: "已中断" })[tool.status]);

async function open() {
  if (!target.value || opening.value) return;
  opening.value = true;
  try { await openHarness(target.value); }
  finally { opening.value = false; }
}

// 历史记录中的卡片只提供按钮。
watch(() => tool.status, (status, previous) => {
  if (previous === "running" && status === "success") void open();
});
</script>

<style scoped lang="scss">
.harnessTaskCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin-bottom: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .taskHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .taskIcon { flex-shrink: 0; color: var(--uiBrand); }

    .taskTitle {
      overflow: hidden;
      color: var(--uiTextPrimary);
      font-weight: 600;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .taskState {
      flex-shrink: 0;
      margin-left: auto;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }
  }

  &[data-status="error"] .taskState { color: var(--uiDangerText); }

  .taskOpen {
    align-self: flex-start;
    gap: var(--uiSpace4);
  }
}
</style>
