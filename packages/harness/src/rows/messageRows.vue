<template>
  <article
    v-for="msg in messages"
    :key="msg.id"
    class="convMsg"
    :class="msg.role"
    :data-quote-role="msg.note ? undefined : msg.role"
    :data-quote-message-id="msg.note ? undefined : msg.id"
    :data-quote-skip="msg.note ? '1' : undefined">
    <!-- 分界、提示、打断（CC 会话记录） -->
    <div v-if="msg.note" class="convNote" :class="[msg.note.kind, msg.note.level]" role="note">
      <span class="convNoteText">{{ msg.note.text }}</span>
    </div>
    <template v-else-if="msg.role === 'user'">
      <div class="convUserBubble" :class="{ command: msg.command }">
        <div v-if="msg.attachments?.length" class="convAttachTags" data-quote-skip="1">
          <span v-for="(att, idx) in msg.attachments" :key="idx" class="convAttachChip">
            <icon-paperclip :size="12" aria-hidden="true" />
            <span>{{ att.path || att.name }}</span>
          </span>
        </div>
        <template v-if="msg.text && userQuoteParts(msg)">
          <div class="convUserQuotes" aria-label="引用回复">
            <div
              v-for="(quoteItem, qIndex) in userQuoteParts(msg)!.quotes"
              :key="qIndex"
              class="convUserQuoteCard">
              <div class="convUserQuoteSource">
                <span v-if="userQuoteParts(msg)!.quotes.length > 1" class="convUserQuoteIndex tabularNums">#{{ qIndex + 1 }}</span>
                <div class="convUserQuoteBody">
                  <p
                    class="convUserQuoteText"
                    :class="{ expanded: expandedQuotes.has(`${msg.id}:${qIndex}`) }">
                    {{ quoteItem.text }}
                  </p>
                  <button
                    v-if="isLongQuoteText(quoteItem.text)"
                    type="button"
                    class="convUserQuoteToggle"
                    data-quote-skip="1"
                    :aria-expanded="expandedQuotes.has(`${msg.id}:${qIndex}`)"
                    @click="toggleQuote(`${msg.id}:${qIndex}`)">
                    {{ expandedQuotes.has(`${msg.id}:${qIndex}`) ? "收起" : "展开" }}
                  </button>
                </div>
              </div>
              <div v-if="quoteItem.reply" class="convUserQuoteReply">
                <icon-corner-down-right :size="13" class="convUserQuoteReplyIcon" aria-hidden="true" />
                <span class="convUserQuoteReplyText">{{ quoteItem.reply }}</span>
              </div>
            </div>
          </div>
          <p v-if="userQuoteParts(msg)!.body" class="convUserText">{{ userQuoteParts(msg)!.body }}</p>
        </template>
        <p v-else-if="msg.text" class="convUserText">{{ msg.text }}</p>
        <span v-if="msg.images" class="convUserMeta" data-quote-skip="1">{{ msg.images }} 张图片</span>
        <span v-if="msg.queued" class="convUserMeta" data-quote-skip="1">工作中发送，已排队送达</span>
      </div>
      <div v-if="hasUserActions(msg)" class="convMsgActions" data-quote-skip="1">
        <time v-if="msgTime(msg)" class="convMsgTime tabularNums" :datetime="msgTime(msg)!.iso" :title="msgTime(msg)!.full">{{ msgTime(msg)!.short }}</time>
        <actionButton
          v-if="capabilities?.userCopy && copyText(msg)"
          iconOnly
          aria-label="复制消息"
          title="复制"
          @click="copyMessage(msg)">
          <icon-copy :size="14" aria-hidden="true" />
        </actionButton>
        <actionButton
          v-if="capabilities?.userRewrite"
          iconOnly
          :disabled="actionsDisabled"
          aria-label="改写消息"
          title="改写"
          @click="emit('rewrite', msg)">
          <icon-pencil :size="14" aria-hidden="true" />
        </actionButton>
        <actionButton
          v-if="capabilities?.userRewind"
          iconOnly
          :loading="rewindingId === msg.id"
          :disabled="actionsDisabled"
          aria-label="回退到此消息前"
          title="回退"
          @click="emit('rewind', msg)">
          <icon-arrow-back-up :size="14" aria-hidden="true" />
        </actionButton>
      </div>
    </template>
    <template v-else>
      <div class="convAssistantBody">
        <template v-for="block in assistantBlocks(msg)" :key="block.key">
          <!-- 思考与执行过程：宿主提供多轨轨迹图时按内容样式分流串联（运行中自动展开限高窗、结束后自动折叠），旧宿主回退单轨列表 -->
          <component
            :is="trajectoryGraph"
            v-if="block.kind === 'process' && trajectoryGraph"
            :steps="block.trajectorySteps"
            :summary="block.trajectorySummary">
            <template #stepDetail="{ index }">
              <template v-if="block.items[index]">
                <div
                  v-if="block.items[index]!.kind === 'thinking'"
                  class="convProcessSingleThinking"
                  :class="{ plain: !messageMarkdown }">
                  <component
                    :is="messageMarkdown"
                    v-if="messageMarkdown"
                    :content="block.items[index]!.text"
                    :streaming="block.items[index]!.live"
                    :directory="directory"
                    :remoteImages="false" />
                  <template v-else>{{ block.items[index]!.text }}</template>
                </div>
                <toolStep
                  v-else
                  :tool="block.items[index]!.tool"
                  :directory="directory"
                  inTimeline
                  bodyOnly
                  open
                  @openFile="emit('openFile', $event)"
                  @openImage="openImagePreview($event.src, $event.title)" />
              </template>
            </template>
          </component>
          <div v-else-if="block.kind === 'process'" class="convProcess">
            <button type="button" class="convRow" data-quote-skip="1" :aria-expanded="isBlockOpen(block.key)" @click="toggleBlock(block.key)">
              <span v-if="block.summary.status === 'running'" class="rowPulse" aria-hidden="true" />
              <icon-alert-circle v-else-if="block.summary.status === 'failed'" class="rowIcon error" :size="14" aria-hidden="true" />
              <icon-atom v-else-if="block.summary.toolCount === 0" class="rowIcon" :size="14" aria-hidden="true" />
              <icon-circle-check v-else class="rowIcon" :size="14" aria-hidden="true" />
              <span class="processTickerViewport">
                <transition name="processStatusRoll">
                  <span :key="block.summary.tickerKey" class="processTickerLine">
                    <span class="rowTitle" :class="{ shimmer: block.summary.status === 'running' }">
                      {{ block.summary.headline }}
                    </span>
                    <span
                      v-if="!isBlockOpen(block.key) && block.summary.detail"
                      class="rowTarget"
                      :class="{ proseSnippet: !block.summary.detailMono }"
                      :title="block.summary.detail">
                      {{ block.summary.detail }}
                    </span>
                  </span>
                </transition>
              </span>
              <span class="rowMeta">
                <span v-if="block.summary.stepCountLabel" class="rowDuration">{{ block.summary.stepCountLabel }}</span>
                <span v-if="block.summary.diff" class="rowDiff">
                  <span v-if="block.summary.diff.added" class="added">+{{ block.summary.diff.added }}</span>
                  <span v-if="block.summary.diff.removed" class="removed">-{{ block.summary.diff.removed }}</span>
                </span>
                <span v-if="block.summary.duration" class="rowDuration">{{ block.summary.duration }}</span>
                <icon-chevron-right class="rowChevron" :class="{ open: isBlockOpen(block.key) }" :size="14" aria-hidden="true" />
              </span>
            </button>
            <div v-if="isBlockOpen(block.key)" class="convProcessSteps">
              <template v-if="block.items.length === 1">
                <div
                  v-if="block.items[0]!.kind === 'thinking'"
                  class="convProcessSingleThinking"
                  :class="{ plain: !messageMarkdown }">
                  <component
                    :is="messageMarkdown"
                    v-if="messageMarkdown"
                    :content="block.items[0]!.text"
                    :streaming="block.items[0]!.live"
                    :directory="directory"
                    :remote-images="false" />
                  <template v-else>{{ block.items[0]!.text }}</template>
                </div>
                <toolStep
                  v-else
                  :tool="block.items[0]!.tool"
                  :directory="directory"
                  inTimeline
                  :open="!isSingleToolClosed(block.items[0]!.key)"
                  @toggle="toggleSingleTool(block.items[0]!.key)"
                  @openFile="emit('openFile', $event)"
                  @openImage="openImagePreview($event.src, $event.title)" />
              </template>
              <template v-else>
                <template v-for="step in block.items" :key="step.key">
                  <div v-if="step.kind === 'thinking'" class="convThinking">
                    <button type="button" class="convRow" data-quote-skip="1" :aria-expanded="isBlockOpen(step.key)" @click="toggleBlock(step.key)">
                      <span v-if="step.live" class="rowPulse" aria-hidden="true" />
                      <icon-atom v-else class="rowIcon" :size="14" aria-hidden="true" />
                      <span class="rowTitle" :class="{ shimmer: step.live }">{{ step.live ? "正在思考" : "思考" }}</span>
                      <span v-if="!isBlockOpen(step.key) && step.snippet" class="rowTarget proseSnippet" :title="step.snippet">{{ step.snippet }}</span>
                      <span class="rowMeta">
                        <span v-if="step.duration" class="rowDuration">{{ step.duration }}</span>
                        <icon-chevron-right class="rowChevron" :class="{ open: isBlockOpen(step.key) }" :size="14" aria-hidden="true" />
                      </span>
                    </button>
                    <div v-if="isBlockOpen(step.key)" class="convThinkingText" :class="{ plain: !messageMarkdown }">
                      <component :is="messageMarkdown" v-if="messageMarkdown" :content="step.text" :streaming="step.live" :directory="directory" :remote-images="false" />
                      <template v-else>{{ step.text }}</template>
                    </div>
                  </div>
                  <toolStep
                    v-else
                    :tool="step.tool"
                    :directory="directory"
                    inTimeline
                    :open="isBlockOpen(step.key)"
                    @toggle="toggleBlock(step.key)"
                    @openFile="emit('openFile', $event)"
                    @openImage="openImagePreview($event.src, $event.title)" />
                </template>
              </template>
            </div>
          </div>

          <!-- 正文与内置内核同一个 Markdown 渲染（表格、有序列表、代码高亮、工作区文件链接）；
               外部内核会读不可信的远端内容，远程图片只显示为链接，不自动下载进工程（防经图片网址外传数据） -->
          <div v-else-if="block.kind === 'text'" class="convProse" :class="{ plain: !messageMarkdown }">
            <component :is="messageMarkdown" v-if="messageMarkdown" :content="block.text" :streaming="block.live" :directory="directory" :remote-images="false" />
            <template v-else>{{ block.text }}</template>
          </div>

          <!-- 助手直接返回的富媒体（图片 / 音频）与资源链接 -->
          <div v-else-if="block.kind === 'media'" class="convMediaBlock">
            <button
              v-if="block.media.kind === 'image'"
              type="button"
              class="convMediaImageBtn"
              title="点击查看大图"
              @click="openImagePreview(`data:${block.media.mimeType};base64,${block.media.data}`, 'Antigravity 输出图片')">
              <img class="convMediaImage" :src="`data:${block.media.mimeType};base64,${block.media.data}`" alt="助手输出图片" />
            </button>
            <audio v-else-if="block.media.kind === 'audio'" class="convMediaAudio" controls :src="`data:${block.media.mimeType};base64,${block.media.data}`" />
          </div>

          <div v-else-if="block.kind === 'resourceLink'" class="convResourceRow" data-quote-skip="1">
            <button
              type="button"
              class="convResourceChip"
              :title="block.link.description || block.link.uri"
              @click="openResourceLink(block.link)">
              <icon-external-link :size="13" aria-hidden="true" />
              <span>{{ block.link.title || block.link.name }}</span>
            </button>
          </div>

          <!-- 会话内嵌受控浏览器画面卡（原位嵌入消息流，固定横屏大小） -->
          <component
            :is="browserPreview"
            v-else-if="block.kind === 'browser' && browserPreview && browserToolsOf(msg).length"
            class="convBrowserPreview"
            data-quote-skip="1"
            :tools="browserToolsOf(msg)"
            :fallbackSessionId="browserFallbackSessionId(msg)"
            :directory="directory"
            :active="browserPreviewActive"
            :live="msg.id === liveBrowserMessageId" />

          <!-- 独立可见的工具卡（如生图占位动效） -->
          <toolStep
            v-else-if="block.kind === 'tool'"
            :tool="block.tool"
            :directory="directory"
            :open="isBlockOpen(block.key)"
            @toggle="toggleBlock(block.key)"
            @openFile="emit('openFile', $event)"
            @openImage="openImagePreview($event.src, $event.title)" />
        </template>
      </div>
      <div v-if="hasAssistantActions(msg)" class="convMsgActions" data-quote-skip="1">
        <time v-if="msgTime(msg)" class="convMsgTime tabularNums" :datetime="msgTime(msg)!.iso" :title="msgTime(msg)!.full">{{ msgTime(msg)!.short }}</time>
        <actionButton
          v-if="capabilities?.assistantCopy && copyText(msg)"
          iconOnly
          aria-label="复制消息"
          title="复制"
          @click="copyMessage(msg)">
          <icon-copy :size="14" aria-hidden="true" />
        </actionButton>
        <actionButton
          v-if="canForkAssistant(msg)"
          iconOnly
          :loading="forkingId === msg.id"
          :disabled="actionsDisabled"
          aria-label="从此回复创建对话分支"
          title="对话分支"
          @click="emit('fork', msg)">
          <icon-git-fork :size="14" aria-hidden="true" />
        </actionButton>
        <actionButton
          v-if="capabilities?.assistantDelete"
          iconOnly
          :loading="deletingId === msg.id"
          :disabled="actionsDisabled"
          aria-label="删除回复"
          title="删除"
          @click="emit('delete', msg)">
          <icon-trash :size="14" aria-hidden="true" />
        </actionButton>
      </div>
    </template>
  </article>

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
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import { IconAlertCircle, IconArrowBackUp, IconAtom, IconChevronRight, IconCircleCheck, IconCopy, IconCornerDownRight, IconExternalLink, IconGitFork, IconPaperclip, IconPencil, IconTrash } from "@tabler/icons-vue";
import type { AcpResourceLink } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import toolStep from "./toolStep.vue";
import { classifyToolStatus } from "./harnessProgress";
import { buildAcpBlocks, formatHarnessMessageTime, isCodaBrowserToolCall, toolState, unwrapBrowserToolArgs, type AcpBlock, type RowMessage } from "./toolMeta";
import { isLongQuoteText, splitLeadingQuotes } from "./quoteReply";

export type MessageRowCapabilities = {
  userCopy?: boolean;
  userRewrite?: boolean;
  userRewind?: boolean;
  assistantCopy?: boolean;
  assistantFork?: false | "latest" | "any";
  assistantDelete?: boolean;
};

const props = defineProps<{
  messages: RowMessage[];
  /** 会话运行中：最后一条消息末尾的思考与正文按进行中显示。 */
  busy: boolean;
  directory?: string;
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

const { appMode, pane, remote, toast, components: { actionButton, messageMarkdown, imageEditor, browserPreview, trajectoryGraph } } = useHost();
// 分屏时 Harness 在非活动分区里仍在屏上，浏览器小窗照常刷新。
const browserPreviewActive = computed(() => pane?.isVisible() ?? appMode.value === "harness");
// 思考、工具与过程块的展开状态（按块的 key）；默认全部折叠，点击后再展开。
const openBlocks = reactive<Record<string, boolean>>({});
const closedSingleTools = reactive<Record<string, boolean>>({});
const expandedQuotes = reactive(new Set<string>());
const previewImage = ref<{ open: boolean; src: string; title: string } | null>(null);

function openImagePreview(src: string, title: string) {
  if (imageEditor) previewImage.value = { open: true, src, title };
}

function openResourceLink(link: AcpResourceLink) {
  if (link.uri.startsWith("file://")) {
    emit("openFile", decodeURIComponent(link.uri.slice("file://".length)));
    return;
  }
  if (/^https?:\/\//i.test(link.uri)) {
    void remote.openExternal(link.uri);
  }
}

type BrowserPreviewTool = { id: string; name: string; status: string; args?: Record<string, unknown>; result?: string };

function extractBrowserSessionHint(raw: unknown, depth = 0): { id?: string; closed?: boolean } {
  if (depth > 4 || raw === null || raw === undefined) return {};
  if (typeof raw === "string") {
    const trimmed = raw.trim();
    if (!trimmed || !trimmed.includes("browserSessionId")) return {};
    const firstLine = trimmed.split("\n", 1)[0]!;
    const candidates = firstLine === trimmed ? [trimmed] : [firstLine, trimmed];
    for (const candidate of candidates) {
      try {
        const hit = extractBrowserSessionHint(JSON.parse(candidate), depth + 1);
        if (hit.id) return hit;
      } catch { /* 尝试下一候选 */ }
    }
    const idMatch = /"browserSessionId"\s*:\s*"([^"]+)"/.exec(trimmed);
    if (idMatch?.[1]?.trim()) {
      const closed = /"status"\s*:\s*"closed"/.test(trimmed);
      return { id: idMatch[1].trim(), closed };
    }
    return {};
  }
  if (Array.isArray(raw)) {
    for (const item of raw) {
      const hit = extractBrowserSessionHint(item, depth + 1);
      if (hit.id) return hit;
    }
    return {};
  }
  if (typeof raw === "object") {
    const rec = raw as Record<string, unknown>;
    if (typeof rec.browserSessionId === "string" && rec.browserSessionId.trim()) {
      return { id: rec.browserSessionId.trim(), closed: rec.status === "closed" };
    }
    for (const key of ["details", "structuredContent", "structured_content", "result", "content", "text", "output"]) {
      if (rec[key] !== undefined) {
        const hit = extractBrowserSessionHint(rec[key], depth + 1);
        if (hit.id) return hit;
      }
    }
  }
  return {};
}

function readBrowserSessionHint(tool: BrowserPreviewTool): { id?: string; closed?: boolean } {
  const fromResult = extractBrowserSessionHint(tool.result);
  if (fromResult.id) return fromResult;
  const argId = tool.args?.browserSessionId;
  if (typeof argId === "string" && argId.trim()) {
    return { id: argId.trim(), closed: tool.args?.action === "close" && tool.status === "done" };
  }
  return {};
}

function toBrowserPreviewTools(msg: RowMessage): BrowserPreviewTool[] {
  if (!props.showBrowserPreview) return [];
  const result: BrowserPreviewTool[] = [];
  for (const part of msg.parts ?? []) {
    if (part.type !== "tool" || !isCodaBrowserToolCall(part.tool)) continue;
    const tool = part.tool;
    const st = toolState(tool.status);
    result.push({
      id: tool.toolCallId,
      name: "browser",
      status: st === "running" || st === "pending" ? "running" : st === "failed" ? "error" : "done",
      args: unwrapBrowserToolArgs(tool),
      result: tool.output,
    });
  }
  return result;
}

const browserPreviews = computed(() => {
  const toolsByMsg = new Map<string, BrowserPreviewTool[]>();
  const toolIdsByMsg = new Map<string, Set<string>>();
  const fallbackByMsg = new Map<string, string>();
  const syntheticBrowserMsgIds = new Set<string>();
  let lastSessionId: string | undefined;
  let latestMsgId: string | undefined;
  let lastAssistantMsgId: string | undefined;
  let lastSubagentAssistantMsgId: string | undefined;
  for (const msg of props.messages) {
    if (msg.role !== "assistant" || msg.note) continue;
    lastAssistantMsgId = msg.id;
    if (msg.parts?.some(part => part.type === "tool" && /(?:^|__)(?:invoke_subagent|subAgent|Agent|Task)$/i.test(part.tool.name))) {
      lastSubagentAssistantMsgId = msg.id;
    }
    const tools = toBrowserPreviewTools(msg);
    if (!tools.length) continue;
    if (lastSessionId) fallbackByMsg.set(msg.id, lastSessionId);
    for (const tool of tools) {
      const hint = readBrowserSessionHint(tool);
      if (hint.closed) lastSessionId = undefined;
      else if (hint.id) lastSessionId = hint.id;
    }
    toolsByMsg.set(msg.id, tools);
    toolIdsByMsg.set(msg.id, new Set(tools.map(t => t.id)));
    latestMsgId = msg.id;
  }
  const delegatedId = props.showBrowserPreview ? props.activeBrowserSessionId?.trim() : "";
  if (delegatedId && lastSessionId !== delegatedId) {
    const targetMsgId = lastSubagentAssistantMsgId || lastAssistantMsgId;
    if (targetMsgId && !toolsByMsg.has(targetMsgId)) {
      const synthTool: BrowserPreviewTool = {
        id: `delegated-browser:${delegatedId}`,
        name: "browser",
        status: props.busy ? "running" : "done",
        result: JSON.stringify({ browserSessionId: delegatedId, status: "running" }),
      };
      toolsByMsg.set(targetMsgId, [synthTool]);
      syntheticBrowserMsgIds.add(targetMsgId);
      latestMsgId = targetMsgId;
    }
  }
  return { toolsByMsg, toolIdsByMsg, fallbackByMsg, syntheticBrowserMsgIds, latestMsgId };
});

const liveBrowserMessageId = computed(() => browserPreviews.value.latestMsgId);

function browserToolsOf(msg: RowMessage) {
  return browserPreviews.value.toolsByMsg.get(msg.id) ?? [];
}

function browserFallbackSessionId(msg: RowMessage) {
  return browserPreviews.value.fallbackByMsg.get(msg.id);
}

function userQuoteParts(msg: RowMessage) {
  if (msg.role !== "user" || msg.command || !msg.text) return null;
  return splitLeadingQuotes(msg.text, Boolean(msg.attachments?.length || msg.images));
}

function toggleQuote(key: string) {
  if (expandedQuotes.has(key)) expandedQuotes.delete(key);
  else expandedQuotes.add(key);
}

function isStreamingMsg(msg: RowMessage): boolean {
  return props.busy && props.messages.at(-1)?.id === msg.id;
}

const latestNonNoteId = computed(() => {
  for (let i = props.messages.length - 1; i >= 0; i -= 1) {
    if (!props.messages[i]!.note) return props.messages[i]!.id;
  }
  return undefined;
});

function copyText(msg: RowMessage): string {
  if (msg.role === "user") return msg.text ?? "";
  if (msg.parts?.length) {
    const texts = msg.parts
      .filter((part): part is Extract<typeof part, { type: "text" }> => part.type === "text" && Boolean(part.text))
      .map(part => part.text);
    if (texts.length) return texts.join("\n\n");
  }
  return msg.text ?? "";
}

async function copyMessage(msg: RowMessage) {
  const text = copyText(msg);
  if (!text) return;
  try {
    if (remote.writeClipboard) await remote.writeClipboard(text);
    else await navigator.clipboard.writeText(text);
    toast.success("已复制");
  } catch {
    toast.error("复制失败，请重试");
  }
}

function canForkAssistant(msg: RowMessage): boolean {
  const mode = props.capabilities?.assistantFork;
  if (!mode) return false;
  if (mode === "any") return true;
  return msg.id === latestNonNoteId.value;
}

const nowTick = ref(Date.now());
let timeTimer: ReturnType<typeof setInterval> | undefined;
onMounted(() => {
  timeTimer = setInterval(() => {
    nowTick.value = Date.now();
  }, 30_000);
});
onBeforeUnmount(() => {
  if (timeTimer !== undefined) {
    clearInterval(timeTimer);
    timeTimer = undefined;
  }
});

function msgTime(msg: RowMessage) {
  return formatHarnessMessageTime(msg.createdAt, nowTick.value);
}

function hasUserActions(msg: RowMessage): boolean {
  const caps = props.capabilities;
  return Boolean(msgTime(msg) || (caps && ((caps.userCopy && copyText(msg)) || caps.userRewrite || caps.userRewind)));
}

function hasAssistantActions(msg: RowMessage): boolean {
  if (isStreamingMsg(msg)) return false;
  const caps = props.capabilities;
  return Boolean(msgTime(msg) || (caps && ((caps.assistantCopy && copyText(msg)) || canForkAssistant(msg) || caps.assistantDelete)));
}

function formatRunningTool(tool: Parameters<typeof classifyToolStatus>[0]): string {
  return classifyToolStatus(tool).text;
}

type CachedAssistantBlocks = {
  fingerprint: string;
  live: boolean;
  directory?: string;
  browserKey: string;
  blocks: AcpBlock[];
};

const assistantBlockCache = new WeakMap<RowMessage, CachedAssistantBlocks>();

function toolArgsFingerprint(args: unknown): string {
  if (!args) return "";
  if (typeof args === "string") return `s:${args.length}:${args.slice(0, 24)}`;
  if (typeof args !== "object" || Array.isArray(args)) return "";
  let out = "";
  for (const [key, value] of Object.entries(args)) {
    if (typeof value === "string") {
      out += `${key}:${value.length}:${value.slice(0, 24)},`;
    } else if (typeof value === "number" || typeof value === "boolean") {
      out += `${key}:${String(value)},`;
    } else if (Array.isArray(value)) {
      out += `${key}:[${value.length}],`;
    } else if (value && typeof value === "object") {
      out += `${key}:{${Object.keys(value).length}},`;
    }
  }
  return out;
}

function messageContentFingerprint(msg: RowMessage): string {
  const parts = msg.parts;
  if (!parts?.length) return `t:${msg.text?.length ?? 0}`;
  let out = `p:${parts.length}:`;
  for (let i = 0; i < parts.length; i += 1) {
    const part = parts[i]!;
    if (part.type === "text") {
      out += `x${part.text.length}:${part.text.slice(-16)}:${part.live ?? ""};`;
    } else if (part.type === "thinking") {
      out += `k${part.text.length}:${part.text.slice(-16)}:${part.startedAt ?? 0}:${part.endedAt ?? 0}:${part.live ?? ""};`;
    } else if (part.type === "tool") {
      const t = part.tool;
      out += `u${t.toolCallId}:${t.name}:${t.title}:${t.status}:${t.lane ?? ""}:${t.startedAt ?? 0}:${t.endedAt ?? 0}:${toolArgsFingerprint(t.args)}:${t.output?.length ?? 0}:${t.diffs?.length ?? 0}:${t.locations?.length ?? 0}:${t.locationDetails?.length ?? 0}:${t.media?.length ?? 0}:${t.resourceLinks?.length ?? 0}:${part.live ?? ""};`;
    } else if (part.type === "media") {
      out += `m${part.media.kind}:${part.media.data.length};`;
    } else {
      out += `r${part.link.uri};`;
    }
  }
  return out;
}

// 这条消息仍在生成（会话运行中或后台仍在执行时的最后一条），它末尾的过程块保持实时滚动状态。
// 按消息内容指纹缓存解析结果，避免流式增量或 30s 时间刷新触发全部历史消息重算。
function assistantBlocks(msg: RowMessage): AcpBlock[] {
  const live = isStreamingMsg(msg);
  const hiddenBrowserTools = browserPreview ? browserPreviews.value.toolIdsByMsg.get(msg.id) : undefined;
  const syntheticBrowser = Boolean(browserPreview && browserPreviews.value.syntheticBrowserMsgIds.has(msg.id));
  const browserKey = `${hiddenBrowserTools ? hiddenBrowserTools.size : 0}:${syntheticBrowser ? 1 : 0}`;
  const fingerprint = messageContentFingerprint(msg);
  const cached = assistantBlockCache.get(msg);
  if (
    cached
    && cached.fingerprint === fingerprint
    && cached.live === live
    && cached.directory === props.directory
    && cached.browserKey === browserKey
  ) {
    return cached.blocks;
  }
  const blocks = buildAcpBlocks(msg, live, props.directory, hiddenBrowserTools, formatRunningTool);
  if (syntheticBrowser && !blocks.some(block => block.kind === "browser")) {
    blocks.push({ kind: "browser", key: `${msg.id}:browser` });
  }
  assistantBlockCache.set(msg, {
    fingerprint,
    live,
    directory: props.directory,
    browserKey,
    blocks,
  });
  return blocks;
}

function isBlockOpen(key: string): boolean {
  return Boolean(openBlocks[key]);
}

function toggleBlock(key: string) {
  openBlocks[key] = !openBlocks[key];
}

function isSingleToolClosed(key: string): boolean {
  return Boolean(closedSingleTools[key]);
}

function toggleSingleTool(key: string) {
  closedSingleTools[key] = !closedSingleTools[key];
}
</script>

<style lang="scss" scoped>
@use "./rowStyle" as *;

.convMsg {
  content-visibility: auto;
  contain-intrinsic-size: auto 72px;
}

.convMsg.user {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  margin-bottom: var(--uiSpace4);
}

.convMsgActions {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  margin-top: var(--uiSpace6);
}

.convMsg.user .convMsgActions {
  justify-content: flex-end;
}

.convMsgTime {
  padding-inline: var(--uiSpace4);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
  line-height: 1;
  white-space: nowrap;
  user-select: none;
}

// 主人消息与内置内核同形：右对齐、fillDefault 底板、无描边。
.convUserBubble {
  max-width: 85%;
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiChatBubbleUser, var(--uiFillDefault));
  color: var(--uiTextPrimary);
}

.convUserText {
  margin: 0;
  white-space: pre-wrap;
  word-break: break-word;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.convUserQuotes {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  margin-bottom: var(--uiSpace6);

  &:last-child {
    margin-bottom: 0;
  }
}

.convUserQuoteCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
}

.convUserQuoteSource {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace6);
  min-width: 0;
  padding-left: var(--uiSpace8);
  border-left: 2px solid var(--uiBorderControl);
}

.convUserQuoteIndex {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  min-width: 20px;
  height: 18px;
  padding: 0 var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandTint);
  color: var(--uiBrandText);
  font-size: var(--uiFontCaption);
  font-weight: 600;
}

.convUserQuoteBody {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace2);
  min-width: 0;
}

.convUserQuoteText {
  display: -webkit-box;
  margin: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 3;

  &.expanded {
    display: block;
    -webkit-line-clamp: unset;
  }
}

.convUserQuoteToggle {
  padding: 0 var(--uiSpace4);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  font: inherit;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  cursor: pointer;
  user-select: none;

  &:hover {
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.convUserQuoteReply {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace6);
  padding-top: var(--uiSpace4);
  border-top: 1px solid var(--uiBorderSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.convUserQuoteReplyIcon {
  flex-shrink: 0;
  margin-top: 3px;
  color: var(--uiBrandText);
}

.convUserQuoteReplyText {
  flex: 1;
  min-width: 0;
  white-space: pre-wrap;
  word-break: break-word;
}

.convAttachTags {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 6px;
}

.convAttachChip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 8px;
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgSurface);
  border: 1px solid var(--uiBorderDefault);
  font-size: 11px;
  color: var(--uiTextSecondary);
}

.convAssistantBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;
}

.convRow {
  @include row;
}

.convThinking,
.convProcess {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
}

.processTickerViewport {
  position: relative;
  flex: 1;
  min-width: 0;
  height: var(--uiLineBodySm);
  overflow: hidden;
}

.processTickerLine {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

.processStatusRoll-enter-active,
.processStatusRoll-leave-active {
  transition:
    transform var(--uiDurationBase) var(--uiEaseOutExpo),
    opacity var(--uiDurationFast) var(--uiEaseStandard);
}

.processStatusRoll-enter-from {
  opacity: 0;
  transform: translateY(100%);
}

.processStatusRoll-leave-to {
  opacity: 0;
  transform: translateY(-100%);
}

@media (prefers-reduced-motion: reduce) {
  .processStatusRoll-enter-active,
  .processStatusRoll-leave-active {
    transition: none;
  }
}

.convThinkingText {
  @include rail;
  min-width: 0;
  padding: var(--uiSpace2) 0 var(--uiSpace4) var(--uiSpace12);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  &.plain { white-space: pre-wrap; }
}

.convProcessSteps {
  @include rail;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  padding-left: var(--uiSpace6);
}

.convProcessSingleThinking {
  min-width: 0;
  padding: var(--uiSpace2) 0 var(--uiSpace4) var(--uiSpace6);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  &.plain { white-space: pre-wrap; }
}

// 字号与行高同内置内核 Harness 视图的正文（messageList 的 .messageMarkdown）。
.convProse {
  min-width: 0;
  max-width: 100%;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  &.plain { white-space: pre-wrap; }
}

// CC 会话记录的分界（压缩、清空换文件）、提示与打断：一行小字，分界两侧带细线。
.convNote {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);

  &.divider {
    &::before,
    &::after {
      content: "";
      flex: 1;
      height: 1px;
      background: var(--uiBorderDefault);
    }
  }

  &.notice,
  &.interrupted {
    padding: 0 var(--uiSpace8);
  }

  &.warning { color: var(--uiTextSecondary); }
  &.error { color: var(--uiDangerText, var(--uiTextSecondary)); }
}

.convNoteText {
  min-width: 0;
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}

.convUserBubble.command .convUserText {
  font-family: var(--uiFontMono);
}

.convUserMeta {
  display: block;
  margin-top: var(--uiSpace4);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.convMediaBlock {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
  align-items: flex-start;
}

.convMediaImageBtn {
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusMd);
  overflow: hidden;
  background: var(--uiFillSubtle);
  cursor: pointer;

  &:focus-visible {
    outline: none;
    box-shadow: 0 0 0 2px var(--uiBrand);
  }
}

.convMediaImage {
  display: block;
  max-width: min(100%, 420px);
  max-height: 280px;
  object-fit: contain;
}

.convMediaAudio {
  max-width: 100%;
  height: 36px;
}

.convResourceRow {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.convResourceChip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  max-width: 100%;
  height: 26px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  > span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.convBrowserPreview {
  margin: var(--uiSpace4) 0;
}
</style>
