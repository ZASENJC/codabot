<template>
  <taskDock ref="dockRef" :tasks="items" :extra="extra" :expanded="composerExpanded" @openTerminal="emit('openTerminal')">
    <template #actions>
      <actionButton v-if="!ended" iconOnly size="small" aria-label="去终端" title="去终端" @click="openInTerminal">
        <icon-terminal-2 :size="16" aria-hidden="true" />
      </actionButton>
    </template>
    <template #detail="{ task }">
      <taskPanel :key="task.key" v-bind="panelProps(task.key)" :directory="directory" remoteFiles />
    </template>
  </taskDock>
</template>

<script setup lang="ts">
// 远程 TUI 会话输入框上方的子代理与后台任务：数据来自会话记录与终端屏幕，外观与详情弹窗在共用的 `taskDock` / `taskPanel`。
import { computed, ref, watch } from "vue";
import { IconTerminal2, IconUsersGroup } from "@tabler/icons-vue";
import { useHost } from "../host";
import { formatSeconds, localElapsed, taskResult } from "../rows/toolMeta";
import taskDock, { type DockTask } from "../rows/taskDock.vue";
import taskPanel from "../rows/taskPanel.vue";
import type { CcTaskItem } from "./ccMessages";

const props = defineProps<{
  tasks: readonly CcTaskItem[];
  /** 终端页脚探测到的运行中后台任务 / 子代理片段（如 `1 shell`、`2 subagent(s)`）。 */
  liveBackground: readonly string[];
  ended: boolean;
  sessionId: string;
  directory?: string;
  composerExpanded?: boolean;
  metaOf: (item: CcTaskItem) => string[];
  loadFull: (at: CcTaskItem["fullEntry"]) => Promise<string>;
}>();
const emit = defineEmits<{ openTerminal: [] }>();
const { components: { actionButton } } = useHost();

const dockRef = ref<InstanceType<typeof taskDock>>();
const statusOf = { running: "running", waiting: "waiting", completed: "done", failed: "error", stopped: "stopped" } as const;
const isActive = (item: CcTaskItem) => item.status === "running" || item.status === "waiting";

const items = computed<DockTask[]>(() => props.tasks.map(item => ({
  key: item.key,
  icon: item.kind === "subagent" ? IconUsersGroup : IconTerminal2,
  title: item.title,
  status: statusOf[item.status],
  note: (isActive(item) && item.activity) || item.subagentType,
  elapsed: item.usage?.durationMs ? formatSeconds(item.usage.durationMs) : localElapsed(item.elapsed),
})));

/** 页脚报告的运行中任务比已跟踪到的多（启动记录已翻出本页，也不在屏幕槽里）：显示页脚原文，点开去终端看。 */
const extra = computed(() => {
  if (props.ended) return "";
  const reported = props.liveBackground.reduce((sum, item) => sum + (Number.parseInt(item, 10) || 1), 0);
  return reported > props.tasks.filter(isActive).length ? props.liveBackground.join(" · ") : "";
});

function panelProps(key: string) {
  const item = props.tasks.find(entry => entry.key === key)!;
  return {
    kind: item.kind,
    running: isActive(item),
    result: taskResult(item),
    prompt: item.prompt,
    command: item.command,
    agentId: item.agentId,
    meta: props.metaOf(item),
    truncated: item.truncated,
    loadFull: props.ended ? undefined : () => props.loadFull(item.fullEntry),
  };
}

function openInTerminal() {
  dockRef.value?.close();
  emit("openTerminal");
}

watch(() => props.sessionId, () => dockRef.value?.close());
</script>
