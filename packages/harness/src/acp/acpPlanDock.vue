<template>
  <taskDock ref="dockRef" :plan="effectivePlan" :tasks="tasks" :expanded="expanded">
    <template #detail="{ task }">
      <taskPanel :key="task.key" v-bind="panels.get(task.key)!" :running="task.status === 'running'" :directory="directory" />
    </template>
  </taskDock>
</template>

<script setup lang="ts">
// 本机外部内核输入框上方的任务清单、子代理与后台任务：从会话消息里提取，外观与详情弹窗在共用的 `taskDock` / `taskPanel`。
import { computed, ref, watch, type Component } from "vue";
import { IconClock, IconGitBranch, IconTerminal2, IconUsersGroup } from "@tabler/icons-vue";
import type { AcpMessage, AcpPlanEntry, AcpToolCall } from "@coda/contracts/harnessAcp";
import taskDock, { type DockTask } from "../rows/taskDock.vue";
import taskPanel from "../rows/taskPanel.vue";
import { codexAgentStates, formatSeconds, planEntriesFromTool, subagentInfoFromTool, terminalCommand, toolState, trajectoryAgent, turnPhases, type TurnMarks, type TurnPhase } from "../rows/toolMeta";

const props = defineProps<{
  sessionId: string;
  plan: readonly AcpPlanEntry[];
  messages: readonly AcpMessage[];
  turnMarks: TurnMarks;
  /** 回合进行中（`busy` 另含回合结束后的后台运行）。 */
  running: boolean;
  busy: boolean;
  expanded?: boolean;
  directory?: string;
}>();

type TaskPanelContent = { kind: "subagent" | "background"; result?: string; prompt?: string; command?: string; meta?: string[] };
type TrackedTask = { task: DockTask; panel: TaskPanelContent };

const dockRef = ref<InstanceType<typeof taskDock>>();

const effectivePlan = computed<readonly AcpPlanEntry[]>(() => {
  if (props.plan.length > 0) return props.plan;
  // 兜底从消息流里的最新 `update_steps` / `TodoWrite` / `update_plan` 工具调用还原清单，避免快照或事件顺序差异导致遗漏。
  for (let m = props.messages.length - 1; m >= 0; m -= 1) {
    const msg = props.messages[m];
    if (!msg || msg.role !== "assistant") continue;
    const parts = msg.parts ?? [];
    for (let p = parts.length - 1; p >= 0; p -= 1) {
      const part = parts[p];
      if (part?.type !== "tool") continue;
      const entries = planEntriesFromTool(part.tool);
      if (entries.length > 0) return entries;
    }
  }
  return [];
});

function readArgString(args: unknown, keys: readonly string[]): string {
  if (!args || typeof args !== "object") return "";
  const rec = args as Record<string, unknown>;
  for (const key of keys) {
    const val = rec[key];
    if (typeof val === "string" && val.trim()) return val.trim();
  }
  return "";
}

function toolLeaf(name: string): string {
  const idx = name.lastIndexOf("__");
  return idx >= 0 ? name.slice(idx + 2) : name;
}

const dockStatus: Record<ReturnType<typeof toolState>, DockTask["status"]> = { running: "running", pending: "waiting", completed: "done", failed: "error" };

const turns = computed(() => turnPhases(props.messages, props.busy, props.turnMarks));
const agentStates = computed(() => codexAgentStates(props.messages, turns.value));

// `movedOn`：这次工具调用之后模型已接着说话，或回合已经结束；`turn` 是所在回合的状态。
function extractTrackedTask(tool: AcpToolCall, movedOn: boolean, turn: TurnPhase): TrackedTask | null {
  const leaf = toolLeaf(tool.name);
  const state = toolState(tool.status);
  const interrupted = turn === "stopped" && (state === "running" || state === "pending");
  const entry = (icon: Component, title: string, panel: TaskPanelContent, note?: string): TrackedTask => ({
    task: {
      key: tool.toolCallId,
      icon,
      title,
      note,
      status: interrupted ? "stopped" : dockStatus[state],
      elapsed: tool.startedAt && tool.endedAt && tool.endedAt > tool.startedAt ? formatSeconds(tool.endedAt - tool.startedAt) : undefined,
    },
    panel,
  });
  const agent = trajectoryAgent(tool, turn, () => agentStates.value);
  if (agent) {
    const info = subagentInfoFromTool(tool)!;
    return {
      task: { key: tool.toolCallId, icon: IconUsersGroup, title: agent.name, note: agent.type, status: agent.status, elapsed: agent.elapsed },
      panel: { kind: "subagent", prompt: info.prompt, result: agent.output, meta: [info.typeName, info.model, info.workspace].filter((item): item is string => Boolean(item)) },
    };
  }
  if (leaf === "run_workflow") {
    return entry(IconGitBranch, readArgString(tool.args, ["Description"]) || "工作流", { kind: "background", result: tool.output });
  }
  if (leaf === "schedule") {
    const cron = readArgString(tool.args, ["CronExpression"]);
    const secs = tool.args && typeof tool.args === "object" ? (tool.args as Record<string, unknown>).DurationSeconds : undefined;
    const title = cron || (typeof secs === "number" ? `${secs}s 定时器` : "定时任务");
    return entry(IconClock, title, { kind: "background", command: readArgString(tool.args, ["Prompt"]) || undefined, result: tool.output });
  }
  // 只收后台与守护命令，前台命令看消息流即可。`agy` 用 `IsDaemon` 参数标守护命令，转入后台时在输出里写明；
  // `codex` 的命令条目没有后台标记，`agy` 也可能只保持「执行中」：命令没结束而模型已往下走，就是已转入后台。
  if (leaf === "run_command" || tool.kind === "execute") {
    // 被停止的回合里没跑完的前台命令是中断了，不是转入后台。
    if (movedOn && !interrupted) movedOnIds.add(tool.toolCallId);
    const isDaemon = Boolean(tool.args) && typeof tool.args === "object" && (tool.args as Record<string, unknown>).IsDaemon === true;
    const isBackground = isDaemon
      || Boolean(tool.output?.includes("Tool is running as a background task"))
      || (state === "running" && movedOnIds.has(tool.toolCallId));
    if (!isBackground || state === "pending") return null;
    const command = terminalCommand(tool);
    return entry(IconTerminal2, readArgString(tool.args, ["toolSummary"]) || command || "后台命令", { kind: "background", command: command || undefined, result: tool.output }, isDaemon ? "常驻" : undefined);
  }
  return null;
}

// 已判定转入后台的命令：之后再发新消息、新回合还没出正文时仍算后台。
const movedOnIds = new Set<string>();
const tracked = computed<TrackedTask[]>(() => {
  const list: TrackedTask[] = [];
  let movedOn = !props.running;
  for (let m = props.messages.length - 1; m >= 0; m -= 1) {
    const msg = props.messages[m];
    if (msg?.role !== "assistant") continue;
    const parts = msg.parts ?? [];
    for (let p = parts.length - 1; p >= 0; p -= 1) {
      const part = parts[p];
      if (part?.type === "text") movedOn = true;
      if (part?.type !== "tool") continue;
      const item = extractTrackedTask(part.tool, movedOn, turns.value[m]);
      if (item) list.push(item);
    }
  }
  // 进行中的排前面，其余最近的在前。
  const active = list.filter(({ task }) => task.status === "running" || task.status === "waiting").reverse();
  return [...active, ...list.filter(({ task }) => task.status !== "running" && task.status !== "waiting")];
});
const tasks = computed(() => tracked.value.map(item => item.task));
const panels = computed(() => new Map(tracked.value.map(item => [item.task.key, item.panel])));

watch(() => props.sessionId, () => dockRef.value?.close());
</script>
