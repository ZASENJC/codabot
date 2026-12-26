<template>
  <messageRow
    v-for="(msg, index) in messages"
    :key="msg.id"
    :msg="msg"
    :state="rowState"
    :streaming="busy && msg.id === lastId"
    :turn="turns[index]"
    :agentStates="agentStatesOf"
    :directory="directory"
    :remoteFiles="remoteFiles"
    :capabilities="capabilities"
    :canFork="canFork(msg)"
    :actionsDisabled="actionsDisabled"
    :rewinding="rewindingId === msg.id"
    :forking="forkingId === msg.id"
    :deleting="deletingId === msg.id"
    :showBrowserPreview="showBrowserPreview"
    :browserActive="browserActive"
    :browserLive="msg.id === browserLinks.latestId"
    :browserFallbackId="browserLinks.fallbackIds.get(msg.id)"
    :delegatedBrowser="msg.id === browserLinks.delegatedTo ? browserLinks.delegated : undefined"
    @openFile="emit('openFile', $event)"
    @openImage="openImagePreview"
    @rewrite="emit('rewrite', $event)"
    @rewind="emit('rewind', $event)"
    @fork="emit('fork', $event)"
    @delete="emit('delete', $event)" />

  <component
    :is="imageEditor"
    v-if="imageEditor && previewImage"
    v-model:open="previewImage.open"
    :src="previewImage.src"
    :title="previewImage.title"
    :directory="directory"
    @close="previewImage = null" />
</template>

<script setup lang="ts">
// 会话消息列表（设计 harnessTermViewDesign §6.4）：用户气泡、正文、思考、工具与执行时间线同一种行，`agy` 与 CC 内核共用；
// CC 会话记录另有分界、提示与打断（`note`）、排队送达（`queued`）、图片数（`images`）与斜杠命令（`command`）。
// 每条消息由 `messageRow` 各自渲染，这里只算跨消息的信息（最后一条、可分支的一条、各回合与 `codex` 子代理的状态、浏览器画面归属）并保管展开状态。
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import { useHost } from "../host";
import { browserToolsOf, readBrowserSessionHint, type BrowserPreviewTool } from "./browserTools";
import messageRow, { type MessageRowCapabilities, type MessageRowState } from "./messageRow.vue";
import { codexAgentStates, turnPhases, type RowMessage, type TurnMarks } from "./toolMeta";

export type { MessageRowCapabilities } from "./messageRow.vue";

const props = defineProps<{
  messages: RowMessage[];
  /** 会话运行中：最后一条消息末尾的思考与正文按进行中显示。 */
  busy: boolean;
  /** 回合中追加的输入与被停止的回合（本机外部内核才有）。 */
  turnMarks?: TurnMarks;
  directory?: string;
  /** 远端主机上的会话：`directory` 与正文里的路径都在远端，不当成本机文件打开，也不解析成本机图片。 */
  remoteFiles?: boolean;
  /** 仅本机桌面 ACP 会话启用 Coda 受控浏览器内嵌画面卡。 */
  showBrowserPreview?: boolean;
  /** 后端上报的当前活跃受控浏览器会话 ID（覆盖子代理委派执行 `coda-browser` 时父消息流的内嵌画面联动）。 */
  activeBrowserSessionId?: string;
  /** 按所属内核真实支持的操作控制气泡下方的按钮显隐。 */
  capabilities?: MessageRowCapabilities;
  /** 回合进行中、加载中或操作进行中时禁用写操作按钮（复制始终可用）。 */
  actionsDisabled?: boolean;
  rewindingId?: string;
  forkingId?: string;
  deletingId?: string;
}>();

const emit = defineEmits<{
  openFile: [path: string];
  rewrite: [msg: RowMessage];
  rewind: [msg: RowMessage];
  fork: [msg: RowMessage];
  delete: [msg: RowMessage];
}>();

const { appMode, pane, components: { imageEditor, browserPreview } } = useHost();
// 分屏时 Harness 在非活动分区里仍在屏上，浏览器小窗照常刷新。
const browserActive = computed(() => pane?.isVisible() ?? appMode.value === "harness");
// 思考、工具与过程块的展开状态按块的 key 存放；默认全部折叠，点击后再展开。
const rowState = reactive<MessageRowState>({ now: Date.now(), openBlocks: {}, closedTools: {}, openQuotes: {} });
const previewImage = ref<{ open: boolean; src: string; title: string } | null>(null);

function openImagePreview(payload: { src: string; title: string }) {
  if (imageEditor) previewImage.value = { open: true, ...payload };
}

const lastId = computed(() => props.messages.at(-1)?.id);
const turns = computed(() => turnPhases(props.messages, props.busy, props.turnMarks));
const agentStates = computed(() => codexAgentStates(props.messages, turns.value));
const agentStatesOf = () => agentStates.value;

const latestNonNoteId = computed(() => {
  for (let i = props.messages.length - 1; i >= 0; i -= 1) {
    if (!props.messages[i]!.note) return props.messages[i]!.id;
  }
  return undefined;
});

function canFork(msg: RowMessage): boolean {
  const mode = props.capabilities?.assistantFork;
  return mode === "any" || (mode === "latest" && msg.id === latestNonNoteId.value);
}

/** 浏览器画面跨消息的归属：各条沿用的上一个会话、最新一张，以及子代理委派时联动画面挂到哪条。 */
const browserLinks = computed(() => {
  const fallbackIds = new Map<string, string>();
  const links: { fallbackIds: Map<string, string>; latestId?: string; delegatedTo?: string; delegated?: BrowserPreviewTool[] } = { fallbackIds };
  if (!props.showBrowserPreview || !browserPreview) return links;
  const withTools = new Set<string>();
  let lastSessionId: string | undefined;
  let lastAssistantId: string | undefined;
  let lastSubagentId: string | undefined;
  for (const msg of props.messages) {
    if (msg.role !== "assistant" || msg.note) continue;
    lastAssistantId = msg.id;
    if (msg.parts?.some(part => part.type === "tool" && /(?:^|__)(?:invoke_subagent|subAgent|Agent|Task)$/i.test(part.tool.name))) {
      lastSubagentId = msg.id;
    }
    const tools = browserToolsOf(msg);
    if (!tools.length) continue;
    if (lastSessionId) fallbackIds.set(msg.id, lastSessionId);
    for (const tool of tools) {
      const hint = readBrowserSessionHint(tool);
      if (hint.closed) lastSessionId = undefined;
      else if (hint.id) lastSessionId = hint.id;
    }
    withTools.add(msg.id);
    links.latestId = msg.id;
  }
  const delegatedId = props.activeBrowserSessionId?.trim();
  if (delegatedId && lastSessionId !== delegatedId) {
    const target = lastSubagentId || lastAssistantId;
    if (target && !withTools.has(target)) {
      links.delegatedTo = target;
      links.latestId = target;
      links.delegated = [{
        id: `delegated-browser:${delegatedId}`,
        name: "browser",
        status: props.busy ? "running" : "done",
        result: JSON.stringify({ browserSessionId: delegatedId, status: "running" }),
      }];
    }
  }
  return links;
});

let timeTimer: ReturnType<typeof setInterval> | undefined;
onMounted(() => {
  timeTimer = setInterval(() => {
    rowState.now = Date.now();
  }, 30_000);
});
onBeforeUnmount(() => clearInterval(timeTimer));
</script>
