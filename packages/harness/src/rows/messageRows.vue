<template>
  <article
    v-for="msg in messages"
    :key="msg.id"
    class="convMsg"
    :class="msg.role">
    <!-- 分界、提示、打断（CC 会话记录） -->
    <div v-if="msg.note" class="convNote" :class="[msg.note.kind, msg.note.level]" role="note">
      <span class="convNoteText">{{ msg.note.text }}</span>
    </div>
    <template v-else-if="msg.role === 'user'">
      <div class="convUserBubble" :class="{ command: msg.command }">
        <div v-if="msg.attachments?.length" class="convAttachTags">
          <span v-for="(att, idx) in msg.attachments" :key="idx" class="convAttachChip">
            <icon-paperclip :size="12" aria-hidden="true" />
            <span>{{ att.path || att.name }}</span>
          </span>
        </div>
        <p v-if="msg.text" class="convUserText">{{ msg.text }}</p>
        <span v-if="msg.images" class="convUserMeta">{{ msg.images }} 张图片</span>
        <span v-if="msg.queued" class="convUserMeta">工作中发送，已排队送达</span>
      </div>
    </template>
    <template v-else>
      <div class="convAssistantBody">
        <template v-for="block in assistantBlocks(msg)" :key="block.key">
          <!-- 思考：一行摘要，点开看全文（与内置内核 Harness 视图一致） -->
          <div v-if="block.kind === 'thinking'" class="convThinking">
            <button type="button" class="convRow" :aria-expanded="isBlockOpen(block.key, false)" @click="toggleBlock(block.key, false)">
              <span v-if="block.live" class="rowPulse" aria-hidden="true" />
              <icon-atom v-else class="rowIcon" :size="14" aria-hidden="true" />
              <span class="rowTitle" :class="{ shimmer: block.live }">{{ block.live ? "正在思考" : "思考" }}</span>
              <span class="rowMeta">
                <span v-if="block.duration" class="rowDuration">{{ block.duration }}</span>
                <icon-chevron-right class="rowChevron" :class="{ open: isBlockOpen(block.key, false) }" :size="14" aria-hidden="true" />
              </span>
            </button>
            <div v-if="isBlockOpen(block.key, false)" class="convThinkingText" :class="{ plain: !messageMarkdown }">
              <component :is="messageMarkdown" v-if="messageMarkdown" :content="block.text" :streaming="block.live" :directory="directory" :remote-images="false" />
              <template v-else>{{ block.text }}</template>
            </div>
          </div>

          <!-- 正文与内置内核同一个 Markdown 渲染（表格、有序列表、代码高亮、工作区文件链接）；
               外部内核会读不可信的远端内容，远程图片只显示为链接，不自动下载进工程（防经图片网址外传数据） -->
          <div v-else-if="block.kind === 'text'" class="convProse" :class="{ plain: !messageMarkdown }">
            <component :is="messageMarkdown" v-if="messageMarkdown" :content="block.text" :streaming="block.live" :directory="directory" :remote-images="false" />
            <template v-else>{{ block.text }}</template>
          </div>

          <!-- 单个工具调用 -->
          <toolStep
            v-else-if="block.kind === 'tool'"
            :tool="block.tool"
            :directory="directory"
            :open="isBlockOpen(block.key, defaultToolOpen(block.tool))"
            @toggle="toggleBlock(block.key, defaultToolOpen(block.tool))" />

          <!-- 连续的工具调用收成执行时间线（§11.11） -->
          <div v-else class="convTimeline">
            <button type="button" class="convRow" :aria-expanded="isBlockOpen(block.key, false)" @click="toggleBlock(block.key, false)">
              <span v-if="block.state === 'running'" class="rowPulse" aria-hidden="true" />
              <icon-alert-circle v-else-if="block.state === 'failed'" class="rowIcon error" :size="14" aria-hidden="true" />
              <icon-circle-check v-else class="rowIcon" :size="14" aria-hidden="true" />
              <span class="rowTitle" :class="{ shimmer: block.state === 'running' }">
                {{ block.state === 'running' ? `正在执行 ${block.tools.length} 个步骤…` : `执行了 ${block.tools.length} 个步骤` }}
              </span>
              <span v-if="!isBlockOpen(block.key, false) && block.latest" class="rowTarget" :title="block.latest">{{ block.latest }}</span>
              <span class="rowMeta">
                <span v-if="block.diff" class="rowDiff">
                  <span v-if="block.diff.added" class="added">+{{ block.diff.added }}</span>
                  <span v-if="block.diff.removed" class="removed">-{{ block.diff.removed }}</span>
                </span>
                <icon-chevron-right class="rowChevron" :class="{ open: isBlockOpen(block.key, false) }" :size="14" aria-hidden="true" />
              </span>
            </button>
            <div v-if="isBlockOpen(block.key, false)" class="convTimelineSteps">
              <toolStep
                v-for="tool in block.tools"
                :key="tool.toolCallId"
                :tool="tool"
                :directory="directory"
                inTimeline
                :open="isBlockOpen(tool.toolCallId, false)"
                @toggle="toggleBlock(tool.toolCallId, false)" />
            </div>
          </div>
        </template>
      </div>
    </template>
  </article>
</template>

<script setup lang="ts">
// 会话消息列表（设计 harnessTermViewDesign §6.4）：用户气泡、正文、思考、工具与执行时间线同一种行，`agy` 与 CC 内核共用；
// CC 会话记录另有分界、提示与打断（`note`）、排队送达（`queued`）、图片数（`images`）与斜杠命令（`command`）。
import { reactive } from "vue";
import { IconAlertCircle, IconAtom, IconChevronRight, IconCircleCheck, IconPaperclip } from "@tabler/icons-vue";
import type { AcpToolCall } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import toolStep from "./toolStep.vue";
import { buildAcpBlocks, isBackgroundTool, isTerminalTool, type RowMessage } from "./toolMeta";

const props = defineProps<{
  messages: RowMessage[];
  /** 会话运行中：最后一条消息末尾的思考与正文按进行中显示。 */
  busy: boolean;
  directory?: string;
}>();

const { components: { messageMarkdown } } = useHost();
// 思考、工具与执行时间线的展开状态（按块的 key）；没点过的用各自的默认值。
const openBlocks = reactive<Record<string, boolean>>({});

// 这条消息仍在生成（会话运行中或后台仍在执行时的最后一条），它末尾的思考显示为「正在思考」。
function assistantBlocks(msg: RowMessage) {
  const live = props.busy && props.messages.at(-1)?.id === msg.id;
  return buildAcpBlocks(msg, live, props.directory);
}

function isBlockOpen(key: string, fallback: boolean): boolean {
  return openBlocks[key] ?? fallback;
}

function toggleBlock(key: string, fallback: boolean) {
  openBlocks[key] = !isBlockOpen(key, fallback);
}

// 单独出现的改文件与普通命令默认展开（与内置内核的 Diff、终端块一致），后台任务与其余工具默认收起。
function defaultToolOpen(tool: AcpToolCall): boolean {
  if (isBackgroundTool(tool)) return false;
  return Boolean(tool.diffs?.length) || isTerminalTool(tool);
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
  justify-content: flex-end;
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
.convTimeline {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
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

.convTimelineSteps {
  @include rail;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  padding-left: var(--uiSpace6);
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
</style>
