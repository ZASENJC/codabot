<template>
  <div class="openWorkspaceCard" :data-status="tool.status">
    <div class="cardHeader">
      <icon-layout-grid class="cardIcon" :size="16" aria-hidden="true" />
      <span class="cardTitle">{{ title }}</span>
      <span v-if="modeLabel" class="modeBadge">{{ modeLabel }}</span>
      <span class="cardState" role="status">{{ stateText }}</span>
    </div>
    <actionButton
      v-if="target && workbenchAvailable"
      class="cardOpen"
      variant="secondary"
      :loading="opening"
      :disabled="tool.status === 'running'"
      @click="open">
      <icon-external-link v-if="!opening" :size="14" aria-hidden="true" />
      <span>进入协作空间</span>
    </actionButton>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconExternalLink, IconLayoutGrid } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { workbenchAvailable } from "@/lib/appMode";
import actionButton from "@/components/ui/actionButton.vue";
import { openWorkspacePage } from "@/components/bot/openWorkspace";

const props = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();

const opening = ref(false);

const target = computed(() => {
  const read = (value: unknown) => (value && typeof value === "object" ? value : {}) as {
    workspaceId?: unknown;
    docId?: unknown;
    section?: unknown;
    name?: unknown;
    mode?: unknown;
  };
  let details = {} as ReturnType<typeof read>;
  try {
    details = read(JSON.parse(typeof props.tool.result === "string" ? props.tool.result : ""));
  } catch {
    /* 失败或尚未完成时回退到工具参数 */
  }
  const args = read(props.tool.args);
  const workspaceId = typeof details.workspaceId === "string" ? details.workspaceId : args.workspaceId;
  if (typeof workspaceId !== "string" || !workspaceId.trim()) return undefined;
  const docRaw = typeof details.docId === "string" ? details.docId : args.docId;
  const secRaw = typeof details.section === "string" ? details.section : args.section;
  const docId = typeof docRaw === "string" && docRaw.trim() ? docRaw.trim() : undefined;
  const section = typeof secRaw === "string" && secRaw.trim() ? secRaw.trim() : undefined;
  const name = typeof details.name === "string" && details.name.trim() ? details.name.trim() : undefined;
  const mode = details.mode === "online" || details.mode === "local" ? details.mode : undefined;
  return { workspaceId: workspaceId.trim(), docId, section, name, mode };
});

const title = computed(() =>
  target.value?.name ? `协作空间 · ${target.value.name}` : `打开协作空间${target.value?.workspaceId ? ` · ${target.value.workspaceId}` : ""}`,
);

const modeLabel = computed(() => {
  if (target.value?.mode === "online") return "在线";
  if (target.value?.mode === "local") return "本地";
  return "";
});

const stateText = computed(() => ({
  running: "正在打开…",
  success: "已就绪",
  error: "未打开",
  interrupted: "已中断",
})[props.tool.status]);

async function open() {
  if (!target.value || opening.value) return;
  opening.value = true;
  try {
    await openWorkspacePage({
      workspaceId: target.value.workspaceId,
      docId: target.value.docId,
      section: target.value.section,
    });
  } finally {
    opening.value = false;
  }
}

watch(() => props.tool.status, (status, previous) => {
  if (previous === "running" && status === "success") void open();
});
</script>

<style scoped lang="scss">
.openWorkspaceCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin-bottom: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .cardHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .cardIcon {
      flex-shrink: 0;
      color: var(--uiBrand);
    }

    .cardTitle {
      overflow: hidden;
      color: var(--uiTextPrimary);
      font-weight: 600;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .modeBadge {
      flex-shrink: 0;
      padding: 1px var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }

    .cardState {
      flex-shrink: 0;
      margin-left: auto;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }
  }

  &[data-status="error"] .cardState {
    color: var(--uiDangerText);
  }

  .cardOpen {
    align-self: flex-start;
    gap: var(--uiSpace4);
  }
}
</style>
