<template>
  <div class="groupRoomChat">
    <div ref="scroller" class="roomMessages">
      <div class="roomStreamInner">
        <div v-if="!messages.length && !streamingMembers.length" class="roomEmpty">
          <botAvatar :members="bot.members" :size="56" />
          <h3>{{ bot.name }}</h3>
          <p>直接发消息让各位成员按职责并行响应，或输入 <code>@</code> 指定成员；右键成员头像可快速 <code>@</code>。</p>
        </div>

        <article
          v-for="item in messages"
          :key="item.id"
          :data-msg-id="item.entryId ?? item.id"
          :data-speaker-file="item.memberSpeaker?.file"
          class="roomMsg"
          :class="[
            item.role === 'user' ? 'isOwner' : 'isMember',
            item.groupMessage?.kind,
            { highlighted: highlightedId === (item.entryId ?? item.id) },
          ]">
          <!-- 主人 / 例行任务消息 -->
          <template v-if="item.role === 'user'">
            <div class="ownerBubbleWrap">
              <div v-if="item.relay?.kind === 'timer'" class="relayTag">例行任务 · {{ item.relay.name }}</div>
              <div class="ownerBubble">
                <div v-if="item.attachments?.length" class="ownerAttachments">
                  <span v-for="(att, idx) in item.attachments" :key="`${att.path || att.name}:${idx}`" class="attachmentTag">
                    <icon-paperclip :size="12" />{{ att.name }}
                  </span>
                </div>
                <div v-if="item.content" class="ownerText">{{ item.content }}</div>
              </div>
              <div class="msgActions">
                <button v-if="item.entryId" type="button" class="msgActionBtn" title="删除消息" @click="onDelete(item)">
                  <icon-trash :size="13" />
                </button>
              </div>
            </div>
          </template>

          <!-- 成员打断通知 -->
          <template v-else-if="item.groupMessage?.kind === 'memberInterrupt'">
            <div class="interruptNotice">
              <icon-bolt :size="14" />
              <span><strong>{{ item.memberSpeaker?.name }}</strong> {{ item.content }}</span>
            </div>
          </template>

          <!-- 成员消息（memberAck / memberMidReply / memberReply / memberError / memberAborted） -->
          <template v-else>
            <button
              v-if="item.memberSpeaker"
              type="button"
              class="memberAvatarBtn"
              :data-member-file="item.memberSpeaker.file"
              :title="`点击与 ${item.memberSpeaker.name} 单聊，右键 @ 或查看详情`">
              <botAvatar :file="item.memberSpeaker.file" :size="32" />
            </button>
            <div class="memberBody">
              <div class="memberHeader">
                <span class="memberName">{{ item.memberSpeaker?.name ?? "成员" }}</span>
                <span v-if="item.groupMessage?.interrupted" class="kindBadge warn">已中断</span>
                <span v-else-if="isLiveAck(item)" class="kindBadge">处理中</span>
                <span v-else-if="item.groupMessage?.kind === 'memberMidReply'" class="kindBadge mid">中途回复</span>
                <span
                  v-if="item.groupMessage?.modelFallback"
                  class="fallbackBadge"
                  :title="item.groupMessage.modelFallback.reason">
                  已临时使用在线模型
                </span>
              </div>

              <!-- G-6 强制引用条 + 点击定位 -->
              <button
                v-if="item.groupMessage?.replyTo"
                type="button"
                class="replyQuoteBar"
                :class="{ deleted: item.groupMessage.replyTo.deleted }"
                :disabled="item.groupMessage.replyTo.deleted"
                @click="jumpToMessage(item.groupMessage.replyTo.id)">
                <icon-corner-down-right :size="12" />
                <span class="quoteSpeaker">{{ item.groupMessage.replyTo.speakerName }} #{{ item.groupMessage.replyTo.seq }}</span>
                <span class="quotePreview">{{ item.groupMessage.replyTo.deleted ? "原消息已删除" : item.groupMessage.replyTo.preview }}</span>
              </button>

              <!-- 工具动作行 -->
              <div v-if="toolPartsOf(item).length" class="memberTools">
                <botToolLine
                  v-for="tool in toolPartsOf(item)"
                  :key="tool.id"
                  :tool="tool"
                  :directory="scope.directory()"
                  :workspace="memberWorkspace(item.memberSpeaker?.file)"
                  :storeId="memberStoreId(item.memberSpeaker?.file, item.memberSpeaker?.storeId)" />
              </div>

              <!-- 气泡正文 / 错误 / 中止 -->
              <div class="memberBubble" :class="{ isError: Boolean(item.error), isAborted: Boolean(item.cancelled) }">
                <messageMarkdown
                  v-if="item.content"
                  :content="item.content"
                  :directory="scope.directory()"
                  :workspace="memberWorkspace(item.memberSpeaker?.file)"
                  :storeId="memberStoreId(item.memberSpeaker?.file, item.memberSpeaker?.storeId)" />
              </div>

              <div class="msgActions">
                <button v-if="item.entryId" type="button" class="msgActionBtn" title="删除消息" @click="onDelete(item)">
                  <icon-trash :size="13" />
                </button>
              </div>
            </div>
          </template>
        </article>

        <!-- 并发流式中的成员气泡（G-7：任务前应答零延迟上屏 + stepDraft 折叠进度） -->
        <article
          v-for="m in streamingMembers"
          :key="`live:${m.memberFile}:${m.runId}`"
          :data-speaker-file="m.memberFile"
          class="roomMsg isMember isStreaming">
          <button
            type="button"
            class="memberAvatarBtn"
            :data-member-file="m.memberFile">
            <botAvatar :file="m.memberFile" :animate="true" mood="think" :size="32" />
          </button>
          <div class="memberBody">
            <div class="memberHeader">
              <span class="memberName">{{ m.name }}</span>
              <span class="kindBadge streaming">{{ livePhaseLabel(m.phase) }}</span>
              <span
                v-if="m.modelFallback"
                class="fallbackBadge"
                :title="m.modelFallback.reason">
                已临时使用在线模型
              </span>
            </div>
            <button
              v-if="m.replyTo"
              type="button"
              class="replyQuoteBar"
              @click="jumpToMessage(m.replyTo.id)">
              <icon-corner-down-right :size="12" />
              <span class="quoteSpeaker">{{ m.replyTo.speakerName }} #{{ m.replyTo.seq }}</span>
              <span class="quotePreview">{{ m.replyTo.preview }}</span>
            </button>
            <div v-if="m.streamText" class="memberBubble streamingBubble">
              <messageMarkdown
                :content="m.streamText"
                :streaming="m.phase === 'streaming'"
                :directory="scope.directory()"
                :workspace="memberWorkspace(m.memberFile)"
                :storeId="memberStoreId(m.memberFile, m.storeId || undefined)" />
            </div>
            <div v-if="m.tools.length" class="memberTools">
              <botToolLine
                v-for="tool in m.tools"
                :key="tool.id"
                :tool="tool"
                :directory="scope.directory()"
                :workspace="memberWorkspace(m.memberFile)"
                :storeId="memberStoreId(m.memberFile, m.storeId || undefined)" />
            </div>
            <details v-if="m.stepDraftText" class="stepDraftDrawer">
              <summary>阶段进展草稿…</summary>
              <div class="stepDraftBody">{{ m.stepDraftText }}</div>
            </details>
          </div>
        </article>

        <!-- D12 并发提问卡（180s 短超时）与安全授权卡 -->
        <div v-if="pendingCards.length" class="pendingCardsStack">
          <div v-for="card in pendingCards" :key="card.callId" class="pendingCardShell">
            <div class="cardMetaHeader">
              <botAvatar :file="card.memberFile" :size="20" />
              <strong>{{ card.memberName }}</strong>
              <span v-if="card.replyTo" class="cardReplyRef">回复 #{{ card.replyTo.seq }}</span>
              <span v-if="card.timeoutSeconds && !card.settledReason" class="cardCountdown">
                剩余 {{ remainingSeconds(card) }}s
              </span>
              <span v-if="card.settledReason === 'timedOut'" class="cardSettledTag">已超时自动跳过</span>
              <span v-else-if="card.settledReason === 'interrupted'" class="cardSettledTag">
                已被 {{ card.interruptedBy ?? "同伴" }} 打断
              </span>
            </div>
            <div v-if="!isSameOriginCard(card.origin)" class="crossOriginHint">
              该卡片来自另一端发起的群聊会话，请在发起端操作（当前只读）。
            </div>
            <template v-else>
              <permissionCard
                v-if="card.question.permission"
                :tool="cardAsTool(card)"
                settleOnNotFound />
              <questionCard
                v-else
                :tool="cardAsTool(card)"
                :directory="scope.directory()"
                settleOnNotFound />
            </template>
          </div>
        </div>

        <!-- D3 级联护栏中断横幅 + 手动继续 -->
        <div v-if="cascadeNotice" class="cascadeBanner" role="status">
          <div class="cascadeTitle">
            <icon-alert-triangle :size="15" />
            <span>
              {{ cascadeNotice.reason === "depthLimit"
                ? `自动协作已达深度上限（${cascadeNotice.limit} 层），已暂停继续自动触发`
                : `本轮自动回复已达总数上限（${cascadeNotice.limit} 条），已暂停继续自动触发` }}
            </span>
          </div>
          <div v-if="cascadeNotice.droppedMembers.length" class="cascadeContinue">
            <span>如需继续，请点击手动 @ 成员：</span>
            <button
              v-for="name in cascadeNotice.droppedMembers"
              :key="name"
              type="button"
              class="continueChip"
              @click="appendText(`@${name} `)">
              @{{ name }}
            </button>
          </div>
        </div>

        <div v-if="allSkippedNotice" class="allSkippedBanner" role="status">
          {{ allSkippedNotice }}
        </div>

        <div v-if="streamError" class="streamErrorBanner" role="alert">
          <icon-alert-triangle :size="15" />
          <span>{{ streamError }}</span>
        </div>
      </div>
    </div>

    <!-- 实时成员状态条 + 独立队列计数 + 单成员 / 全群停止 -->
    <div v-if="activeOrQueuedMembers.length" class="memberStatusBar">
      <div class="statusChips">
        <div v-for="m in activeOrQueuedMembers" :key="m.memberFile" class="statusChip">
          <botAvatar :file="m.memberFile" :size="18" />
          <span class="chipName">{{ m.name }}</span>
          <span class="chipPhase">{{ livePhaseLabel(m.phase) }}</span>
          <span v-if="m.queueLen > 0" class="chipQueue">排队 {{ m.queueLen }}</span>
          <button type="button" class="chipStopBtn" title="停止该成员" @click="onStop(m.memberFile)">
            <icon-player-stop :size="12" />
          </button>
        </div>
      </div>
      <button type="button" class="stopAllBtn" @click="onStop()">停止全部</button>
    </div>

    <!-- D5 永不锁死输入框 + 附件选择/粘贴/拖拽 + 统一 @ 成员浮层（无群模型选择器、无 directTo） -->
    <div
      ref="composerRef"
      class="roomComposer"
      :class="{ dragOver }"
      @dragover.prevent="dragOver = true"
      @dragleave="dragOver = false"
      @drop.prevent="onDropFiles">
      <groupMentionMenu
        ref="mentionMenuRef"
        :members="mentionMembers"
        :active="mentionQuery !== null && mentionMembers.length > 0"
        :disabled="false"
        :query="mentionQuery ?? ''"
        :editor="textareaRef"
        @select="onPickMention"
        @dismiss="mentionQuery = null" />
      <div v-if="draftAttachments.length" class="draftAttachments">
        <span v-for="(att, idx) in draftAttachments" :key="`${att.name}:${idx}`" class="draftAttachmentChip">
          <icon-paperclip :size="12" />
          <span class="chipLabel">{{ att.name }}</span>
          <button type="button" class="chipRemoveBtn" aria-label="移除附件" @click="removeAttachment(idx)">
            <icon-x :size="12" />
          </button>
        </span>
      </div>
      <div class="composerBox">
        <input
          ref="fileInputRef"
          type="file"
          multiple
          class="hiddenFileInput"
          @change="onFilePicked" />
        <button
          type="button"
          class="attachBtn"
          :disabled="uploading"
          title="添加图片或文件附件"
          aria-label="添加附件"
          @click="fileInputRef?.click()">
          <icon-paperclip :size="17" />
        </button>
        <textarea
          ref="textareaRef"
          v-model="draft"
          class="composerInput"
          rows="1"
          placeholder="发消息到群聊，输入 @ 指定成员（支持粘贴/拖入图片与文件，Enter 发送）"
          @input="onInput"
          @keydown="onKeydown"
          @paste="onPasteFiles" />
        <button
          type="button"
          class="sendBtn"
          :disabled="uploading || (!draft.trim() && !draftAttachments.length)"
          aria-label="发送"
          @click="onSend">
          <icon-arrow-up :size="18" stroke="2.2" />
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, ref, toRaw, watch } from "vue";
import {
  IconAlertTriangle,
  IconArrowUp,
  IconBolt,
  IconCornerDownRight,
  IconPaperclip,
  IconPlayerStop,
  IconTrash,
  IconX,
} from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { documentFormats, getReadableFileExtension, getReadableFileMimeType } from "@coda/contracts/documentFormats";
import type { AgentAttachment, AgentConversation, AgentMessage } from "@/components/agent/types";
import { checkDraftAttachment } from "@/components/agent/textAttachments";
import { useAgentScope, type GroupMentionMember } from "@/components/agent/scope";
import { onFileDrop, type ShellFileDropEvent } from "@/lib/fileDrop";
import { isLinux, isLinuxWindow } from "@/lib/platform";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import messageMarkdown from "@/components/messageMarkdown.vue";
import { toast } from "@/components/ui/toast";
import botAvatar from "./botAvatar.vue";
import botToolLine from "./botToolLine.vue";
import groupMentionMenu from "./groupMentionMenu.vue";
import permissionCard from "./permissionCard.vue";
import { errorMessage, findBot, type BotSummary } from "./botState";
import {
  useGroupRoom,
  type GroupMemberPhase,
  type GroupPendingCard,
} from "./groupRoomStream";

const questionCard = defineAsyncComponent(() => import("@/components/builtinTools/askUser/questionCard.vue"));

const props = defineProps<{ bot: BotSummary; active: boolean; initialSession?: AgentConversation | null }>();
const scope = useAgentScope();

const room = useGroupRoom(() => props.bot.file, () => scope.directory() ?? "");
const {
  messages,
  members,
  roster,
  pendingCards,
  cascadeNotice,
  allSkippedNotice,
  streamError,
  isSameOriginCard,
} = room;

const scroller = ref<HTMLElement>();
const composerRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();
const fileInputRef = ref<HTMLInputElement>();
const mentionMenuRef = ref<InstanceType<typeof groupMentionMenu>>();
const draft = ref("");
const draftAttachments = ref<AgentAttachment[]>([]);
const uploading = ref(false);
const dragOver = ref(false);
const mentionQuery = ref<string | null>(null);
const highlightedId = ref<string | null>(null);
const searchTarget = ref("");
const nowTick = ref(Date.now());
let countdownTimer: ReturnType<typeof setInterval> | undefined;
let stopShellFileDrop: (() => void) | undefined;
let shellDropPaths: string[] = [];
let unmounted = false;
const shellMediaMimeTypes: Record<string, string> = {
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp", gif: "image/gif",
  avif: "image/avif", apng: "image/apng", bmp: "image/bmp", svg: "image/svg+xml", ico: "image/x-icon",
  mp4: "video/mp4", m4v: "video/mp4", webm: "video/webm", mov: "video/quicktime", mkv: "video/x-matroska",
  avi: "video/x-msvideo", flv: "video/x-flv", ts: "video/mp2t", mts: "video/mp2t", m2ts: "video/mp2t",
  wmv: "video/x-ms-wmv", mpg: "video/mpeg", mpeg: "video/mpeg", "3gp": "video/3gpp", ogv: "video/ogg",
  mp3: "audio/mpeg", wav: "audio/wav", ogg: "audio/ogg", opus: "audio/ogg", flac: "audio/flac",
  m4a: "audio/mp4", aac: "audio/aac",
};
// 对齐后端 importLocal.rs 实际允许的文本后缀白名单（图片、音视频、24 种文档及以下文本后缀）。
const shellImportableTextExts = new Set([
  "txt", "md", "markdown", "csv", "log", "json", "xml", "html", "css", "js", "ndjson",
]);

watch(
  () => props.initialSession?.messages,
  legacy => {
    if (legacy?.length) room.mergeLegacyMessages(legacy);
  },
  { immediate: true },
);

const mentionMembers = computed<GroupMentionMember[]>(() => {
  if (roster.value.length) return roster.value;
  return (props.bot.members ?? []).flatMap(file => {
    const item = findBot(file);
    return item ? [{ file: item.file, name: item.name, storeId: item.storeId }] : [];
  });
});

function isLiveAck(item: AgentMessage): boolean {
  if (item.groupMessage?.kind !== "memberAck" || item.groupMessage.interrupted) return false;
  const runId = item.groupMessage.runId;
  const memberFile = item.memberSpeaker?.file;
  if (!runId || !memberFile) return false;
  return members.value.some(m => m.memberFile === memberFile && m.runId === runId && m.phase !== "idle");
}

function toolPartsOf(item: AgentMessage): AgentToolCall[] {
  if (!item.parts?.length) return [];
  return item.parts.flatMap(part => (part.type === "tool" ? [part.tool] : []));
}

function memberWorkspace(memberFile?: string): string | undefined {
  return memberFile ? findBot(memberFile)?.workspace : undefined;
}

function memberStoreId(memberFile?: string, fallbackStoreId?: string): string | undefined {
  if (memberFile) {
    const member = findBot(memberFile);
    if (member?.storeId) return member.storeId;
    const rosterItem = roster.value.find(item => item.file === memberFile);
    if (rosterItem?.storeId) return rosterItem.storeId;
  }
  return fallbackStoreId;
}

const streamingMembers = computed(() =>
  members.value.filter(m =>
    m.phase === "streaming"
    || m.phase === "runningTool"
    || Boolean(m.streamText)
    || Boolean(m.stepDraftText)
    || m.tools.length > 0,
  ),
);

const activeOrQueuedMembers = computed(() =>
  members.value.filter(m => m.phase !== "idle" || m.queueLen > 0),
);

function livePhaseLabel(phase: GroupMemberPhase): string {
  switch (phase) {
    case "thinking": return "思考中…";
    case "streaming": return "回复中…";
    case "runningTool": return "执行工具中…";
    case "waitingAskUser": return "等你回答…";
    case "waitingPermission": return "等你授权…";
    case "queued": return "排队中";
    default: return "";
  }
}

function remainingSeconds(card: GroupPendingCard): number {
  if (typeof card.deadlineMs === "number") {
    return Math.max(0, Math.ceil((card.deadlineMs - nowTick.value) / 1000));
  }
  const total = card.timeoutSeconds ?? 180;
  const elapsed = Math.floor((nowTick.value - card.receivedAt) / 1000);
  return Math.max(0, total - elapsed);
}

// 每张卡片只生成一次 tool 对象：倒计时每秒重渲染时传给卡片的仍是同一个对象，提问卡已选的选项与表单不会被重置。
// 状态用 getter 跟随卡片是否已答；重连同步沿用同一张卡的原对象，只有后端重发同一 callId 的新卡时才换新。
const cardTools = new WeakMap<GroupPendingCard, AgentToolCall>();
function cardAsTool(card: GroupPendingCard): AgentToolCall {
  const key = toRaw(card);
  let tool = cardTools.get(key);
  if (!tool) {
    const permTool = (card.question as unknown as Record<string, unknown>).tool;
    tool = {
      id: card.toolCallId || card.callId,
      name: card.question.permission ? String(permTool ?? "tool") : "askUser",
      get status() {
        return card.question.answered ? "success" : "running";
      },
      question: card.question,
    };
    cardTools.set(key, tool);
  }
  return tool;
}

function scrollToBottom() {
  void nextTick(() => {
    const el = scroller.value;
    if (el && !searchTarget.value) el.scrollTop = el.scrollHeight;
  });
}

watch(() => messages.value.length, scrollToBottom);
watch(() => streamingMembers.value.map(m => m.streamText.length).join(","), () => {
  const el = scroller.value;
  if (el && !searchTarget.value && el.scrollHeight - el.scrollTop - el.clientHeight < 140) {
    el.scrollTop = el.scrollHeight;
  }
});

function jumpToMessage(targetId: string) {
  const container = scroller.value;
  if (!container) return;
  const node = container.querySelector<HTMLElement>(`[data-msg-id="${CSS.escape(targetId)}"]`);
  if (!node) {
    toast.info("未在当前已加载消息中找到该原消息");
    return;
  }
  node.scrollIntoView({ behavior: "smooth", block: "center" });
  highlightedId.value = targetId;
  setTimeout(() => {
    if (highlightedId.value === targetId) highlightedId.value = null;
  }, 1800);
}

function updateMentionQuery() {
  const el = textareaRef.value;
  if (!el) return;
  const cursor = el.selectionStart ?? draft.value.length;
  const before = draft.value.slice(0, cursor);
  const match = before.match(/[@＠]([^\s@＠]*)$/);
  mentionQuery.value = match ? match[1]! : null;
}

function onInput() {
  updateMentionQuery();
  const el = textareaRef.value;
  if (el) {
    el.style.height = "auto";
    el.style.height = `${Math.min(140, el.scrollHeight)}px`;
  }
}

function onPickMention(_member: GroupMentionMember, insertText: string) {
  const el = textareaRef.value;
  if (!el) {
    draft.value += insertText;
    mentionQuery.value = null;
    return;
  }
  const cursor = el.selectionStart ?? draft.value.length;
  const before = draft.value.slice(0, cursor);
  const after = draft.value.slice(cursor);
  const replaced = before.replace(/[@＠][^\s@＠]*$/, insertText);
  draft.value = replaced + after;
  mentionQuery.value = null;
  void nextTick(() => {
    el.focus();
    el.setSelectionRange(replaced.length, replaced.length);
  });
}

function appendText(text: string) {
  draft.value = draft.value ? `${draft.value.trimEnd()} ${text}` : text;
  void nextTick(() => textareaRef.value?.focus());
}

function insertMention(member: { file: string; name: string; storeId?: string }) {
  const duplicates = mentionMembers.value.filter(m => m.name === member.name).length > 1;
  const storeId = member.storeId ?? mentionMembers.value.find(m => m.file === member.file)?.storeId ?? "";
  const token = duplicates && storeId ? `@${member.name}(${storeId}) ` : `@${member.name} `;
  appendText(token);
}

function onKeydown(event: KeyboardEvent) {
  if (mentionQuery.value !== null && mentionMenuRef.value?.handleKeydown(event)) {
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing && (!isLinux || event.keyCode !== 229)) {
    event.preventDefault();
    void onSend();
  }
}

function addFiles(files: FileList | File[]) {
  for (const file of Array.from(files)) {
    const checked = checkDraftAttachment(file);
    if ("error" in checked) {
      toast.warning(checked.error);
      continue;
    }
    if (draftAttachments.value.length >= 20) {
      toast.warning("每条消息最多添加 20 个附件");
      break;
    }
    draftAttachments.value.push({
      name: file.name || `attachment-${Date.now()}`,
      path: "",
      mimeType: checked.mimeType,
      file,
    });
  }
}

function onFilePicked(event: Event) {
  const input = event.target as HTMLInputElement;
  if (input.files?.length) addFiles(input.files);
  input.value = "";
}

function onPasteFiles(event: ClipboardEvent) {
  const items = event.clipboardData?.files;
  if (items?.length) {
    event.preventDefault();
    addFiles(items);
  }
}

function onDropFiles(event: DragEvent) {
  dragOver.value = false;
  if (event.dataTransfer?.files?.length) addFiles(event.dataTransfer.files);
}

function hitComposer(event: ShellFileDropEvent): boolean {
  const container = composerRef.value;
  if (!container || !props.active || uploading.value) return false;
  const ratio = window.devicePixelRatio || 1;
  const hit = document.elementFromPoint(event.x / ratio, event.y / ratio);
  return Boolean(hit && container.contains(hit));
}

async function importShellDroppedFiles(paths: string[], directory: string) {
  const files = useWorkspaceFiles(directory);
  for (const source of paths) {
    if (unmounted || uploading.value) break;
    if (draftAttachments.value.length >= 20) {
      toast.warning("每条消息最多添加 20 个附件");
      break;
    }
    const name = source.split(/[\\/]/).filter(Boolean).pop() ?? source;
    const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
    if (!ext) {
      toast.warning(`${name}：暂不支持拖入文件夹或没有扩展名的文件`);
      continue;
    }
    const mimeType = getReadableFileMimeType(name) ?? shellMediaMimeTypes[ext];
    if (!mimeType) {
      toast.warning("只支持图片、视频、音频和受支持的文本或文档文件");
      continue;
    }
    const importableByShell = Object.hasOwn(shellMediaMimeTypes, ext)
      || Object.hasOwn(documentFormats, ext)
      || shellImportableTextExts.has(ext);
    if (!importableByShell) {
      toast.warning(`${name}：桌面拖入暂不支持此文件后缀，请点击附件按钮选择`);
      continue;
    }
    const tempDir = `codaDropTmp-${crypto.randomUUID()}`;
    let created = false;
    try {
      await files.mkdir(tempDir);
      created = true;
      const copied = await files.importLocal(source, `${tempDir}/${crypto.randomUUID()}.${ext}`);
      if (!copied.size || copied.size > 100 * 1024 * 1024) {
        toast.warning("附件不能为空且不能超过 100 MB");
        continue;
      }
      if (mimeType === "text/plain" && copied.size > 400000) {
        toast.warning("文本附件不能超过 400000 字节");
        continue;
      }
      const bytes = await files.read(copied.path);
      if (unmounted) break;
      addFiles([new File([bytes], name, { type: mimeType })]);
    } catch (error) {
      if (!unmounted) toast.warning(errorMessage(error, `读取 ${name} 失败`));
    } finally {
      if (created) await files.remove(tempDir, true).catch(() => {});
    }
  }
}

function handleShellFileDrop(event: ShellFileDropEvent) {
  if (event.phase === "enter") shellDropPaths = event.paths;
  if (event.phase === "leave") {
    shellDropPaths = [];
    dragOver.value = false;
    return;
  }
  const inside = hitComposer(event);
  if (event.phase === "enter" || event.phase === "over") {
    dragOver.value = inside;
    return;
  }
  const paths = event.paths.length ? event.paths : shellDropPaths;
  shellDropPaths = [];
  dragOver.value = false;
  if (!inside || !paths.length) return;
  const dir = scope.directory();
  if (!dir) {
    toast.warning("当前工作区未就绪，暂无法添加本地附件");
    return;
  }
  void importShellDroppedFiles(paths, dir);
}

function removeAttachment(index: number) {
  draftAttachments.value.splice(index, 1);
}

async function uploadPendingAttachments(items: AgentAttachment[], directory: string) {
  if (!items.some(item => item.file)) return;
  const files = useWorkspaceFiles(directory);
  await files.mkdir("assets/chat", true);
  for (const attachment of items) {
    if (!attachment.file) continue;
    attachment.mimeType = getReadableFileMimeType(attachment.name, attachment.mimeType) ?? attachment.mimeType;
    const readableExtension = getReadableFileExtension(attachment.name, attachment.mimeType);
    const extension = readableExtension ? `.${readableExtension}` : attachment.name.match(/\.[a-zA-Z0-9]{1,10}$/)?.[0].toLowerCase() ?? "";
    const path = `assets/chat/${crypto.randomUUID()}${extension}`;
    await files.write(path, attachment.file, true);
    attachment.path = path;
    attachment.file = undefined;
  }
}

async function onSend() {
  const text = draft.value.trim();
  const pendingAttachments = draftAttachments.value.map(a => ({ ...a }));
  if (!text && !pendingAttachments.length) return;
  const dir = scope.directory();
  if (pendingAttachments.length && !dir) {
    toast.warning("当前工作区未就绪，暂无法上传附件");
    return;
  }
  draft.value = "";
  draftAttachments.value = [];
  mentionQuery.value = null;
  if (textareaRef.value) textareaRef.value.style.height = "auto";
  scrollToBottom();
  uploading.value = pendingAttachments.length > 0;
  try {
    if (pendingAttachments.length && dir) {
      await uploadPendingAttachments(pendingAttachments, dir);
    }
    await room.sendMessage(text, pendingAttachments);
  } catch (error) {
    draft.value = text;
    if (pendingAttachments.length) draftAttachments.value = pendingAttachments;
    toast.error(errorMessage(error, "发送群消息失败"));
  } finally {
    uploading.value = false;
  }
}

async function onStop(memberFile?: string) {
  try {
    await room.stop(memberFile);
  } catch (error) {
    toast.error(errorMessage(error, "停止失败"));
  }
}

async function onDelete(item: AgentMessage) {
  try {
    await room.deleteMessage(item);
  } catch (error) {
    toast.error(errorMessage(error, "删除消息失败"));
  }
}

function canEvict() {
  return activeOrQueuedMembers.value.length === 0
    && pendingCards.value.length === 0
    && !draft.value.trim()
    && draftAttachments.value.length === 0;
}

onMounted(() => {
  void room.connect();
  countdownTimer = setInterval(() => { nowTick.value = Date.now(); }, 1000);
  if (isLinuxWindow) {
    stopShellFileDrop = onFileDrop(handleShellFileDrop);
  }
});

onBeforeUnmount(() => {
  unmounted = true;
  stopShellFileDrop?.();
  stopShellFileDrop = undefined;
  room.disconnect();
  if (countdownTimer) clearInterval(countdownTimer);
});

defineExpose({
  insertMention,
  canEvict,
  currentMessages: () => messages.value,
  locateResult: (id: string) => {
    searchTarget.value = id;
    if (id) jumpToMessage(id);
    else highlightedId.value = null;
  },
});
</script>

<style scoped lang="scss">
.groupRoomChat {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  width: 100%;

  .roomMessages {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace20) var(--uiSpace16);

    .roomStreamInner {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace16);
      max-width: 780px;
      margin: 0 auto;
    }

    .roomEmpty {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: var(--uiSpace12);
      padding: var(--uiSpace40) var(--uiSpace16);
      color: var(--uiTextSecondary);
      text-align: center;

      h3 {
        margin: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontTitleSm);
      }

      p {
        margin: 0;
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
      }
    }

    .roomMsg {
      display: flex;
      gap: var(--uiSpace10);
      transition: background-color 0.25s ease;
      border-radius: var(--uiRadiusMd);

      &.highlighted {
        background: var(--uiBrandTint);
      }

      &.isOwner {
        justify-content: flex-end;

        .ownerBubbleWrap {
          display: flex;
          flex-direction: column;
          align-items: flex-end;
          max-width: 80%;
          gap: 4px;

          .relayTag {
            font-size: var(--uiFontLabel);
            color: var(--uiTextTertiary);
          }

          .ownerBubble {
            padding: var(--uiSpace8) var(--uiSpace12);
            border-radius: var(--uiRadiusMd);
            background: var(--uiChatBubbleUser, var(--uiFillDefault));
            color: var(--uiTextPrimary);
            font-size: var(--uiFontBody);
            line-height: var(--uiLineBody);
            white-space: pre-wrap;
            overflow-wrap: anywhere;

            .ownerAttachments {
              display: flex;
              flex-wrap: wrap;
              gap: 6px;
              margin-bottom: 6px;

              .attachmentTag {
                display: inline-flex;
                align-items: center;
                gap: 4px;
                padding: 2px 8px;
                border-radius: var(--uiRadiusFull);
                background: var(--uiBgSurface);
                color: var(--uiTextSecondary);
                font-size: var(--uiFontLabel);
              }
            }
          }
        }
      }

      &.isMember {
        align-items: flex-start;

        .memberAvatarBtn {
          flex-shrink: 0;
          padding: 0;
          border: 0;
          background: transparent;
          cursor: pointer;
          border-radius: var(--uiRadiusFull);
        }

        .memberBody {
          display: flex;
          flex-direction: column;
          gap: 6px;
          min-width: 0;
          max-width: calc(100% - 44px);

          .memberHeader {
            display: flex;
            align-items: center;
            flex-wrap: wrap;
            gap: 6px;

            .memberName {
              font-size: var(--uiFontBodySm);
              font-weight: 600;
              color: var(--uiTextPrimary);
            }

            .kindBadge {
              font-size: var(--uiFontCaption);
              line-height: var(--uiLineCaption);
              padding: 1px 6px;
              border-radius: var(--uiRadiusFull);
              background: var(--uiFillSubtle);
              color: var(--uiTextSecondary);

              &.mid {
                background: var(--uiBrandTint);
                color: var(--uiBrandText);
              }

              &.warn {
                background: var(--uiWarningTint);
                color: var(--uiWarningText);
              }
            }

            .fallbackBadge {
              font-size: var(--uiFontCaption);
              line-height: var(--uiLineCaption);
              padding: 1px 6px;
              border-radius: var(--uiRadiusFull);
              background: var(--uiFillSubtle);
              color: var(--uiTextTertiary);
              cursor: help;
            }
          }

          .replyQuoteBar {
            display: inline-flex;
            align-items: center;
            gap: 6px;
            max-width: 100%;
            padding: 3px 8px;
            border: 0;
            border-radius: var(--uiRadiusSm);
            background: var(--uiFillSubtle);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontLabel);
            cursor: pointer;
            text-align: left;

            &:hover:not(:disabled) {
              background: var(--uiFillDefault);
            }

            &.deleted {
              opacity: 0.65;
              cursor: default;
            }

            .quoteSpeaker {
              flex-shrink: 0;
              font-weight: 500;
              color: var(--uiTextPrimary);
            }

            .quotePreview {
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
            }
          }

          .memberTools {
            display: flex;
            flex-direction: column;
            gap: 4px;
          }

          .memberBubble {
            padding: var(--uiSpace8) var(--uiSpace12);
            border-radius: var(--uiRadiusMd);
            background: var(--uiChatBubbleAssistant, var(--uiFillSubtle));
            color: var(--uiTextPrimary);
            font-size: var(--uiFontBody);
            line-height: var(--uiLineBody);

            &.isError {
              background: var(--uiDangerTint);
              color: var(--uiDangerText);
            }

            &.isAborted {
              opacity: 0.78;
            }
          }

          .stepDraftDrawer {
            font-size: var(--uiFontLabel);
            color: var(--uiTextSecondary);
            background: var(--uiFillSubtle);
            border-radius: var(--uiRadiusSm);
            padding: 6px 10px;

            summary {
              cursor: pointer;
              user-select: none;
            }

            .stepDraftBody {
              margin-top: 6px;
              white-space: pre-wrap;
            }
          }
        }
      }

      .interruptNotice {
        display: inline-flex;
        align-items: center;
        gap: 6px;
        margin: 0 auto;
        padding: 4px 12px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }

      .msgActions {
        display: flex;
        gap: 4px;
        opacity: 0;
        transition: opacity 0.15s ease;

        .msgActionBtn {
          border: 0;
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;
          padding: 2px 4px;
          border-radius: var(--uiRadiusFull);

          &:hover {
            color: var(--uiDangerText);
            background: var(--uiFillSubtle);
          }
        }
      }

      &:hover .msgActions {
        opacity: 1;
      }
    }

    .pendingCardsStack {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace10);

      .pendingCardShell {
        display: flex;
        flex-direction: column;
        gap: 8px;
        padding: var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);

        .cardMetaHeader {
          display: flex;
          align-items: center;
          gap: 8px;
          font-size: var(--uiFontBodySm);

          .cardReplyRef {
            color: var(--uiTextTertiary);
            font-size: var(--uiFontLabel);
          }

          .cardCountdown {
            margin-left: auto;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontLabel);
            font-variant-numeric: tabular-nums;
          }

          .cardSettledTag {
            margin-left: auto;
            color: var(--uiWarningText);
            font-size: var(--uiFontLabel);
          }
        }

        .crossOriginHint {
          font-size: var(--uiFontBodySm);
          color: var(--uiTextSecondary);
          padding: 6px 8px;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillSubtle);
        }
      }
    }

    .cascadeBanner {
      display: flex;
      flex-direction: column;
      gap: 8px;
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      font-size: var(--uiFontBodySm);

      .cascadeTitle {
        display: flex;
        align-items: center;
        gap: 6px;
        color: var(--uiWarningText);
        font-weight: 500;
      }

      .cascadeContinue {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: 6px;
        color: var(--uiTextSecondary);

        .continueChip {
          border: 0;
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          border-radius: var(--uiRadiusFull);
          padding: 2px 10px;
          font-size: var(--uiFontLabel);
          cursor: pointer;

          &:hover {
            background: var(--uiFillStrong);
          }
        }
      }
    }

    .allSkippedBanner {
      text-align: center;
      font-size: var(--uiFontLabel);
      color: var(--uiTextTertiary);
      padding: 4px 0;
    }

    .streamErrorBanner {
      display: flex;
      align-items: center;
      gap: 6px;
      padding: var(--uiSpace10) var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
      font-size: var(--uiFontBodySm);
    }
  }

  .memberStatusBar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    max-width: 780px;
    width: calc(100% - 32px);
    margin: 0 auto 6px;
    padding: 6px 10px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .statusChips {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: 6px;

      .statusChip {
        display: inline-flex;
        align-items: center;
        gap: 5px;
        padding: 2px 8px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBgSurface);
        font-size: var(--uiFontLabel);

        .chipName {
          font-weight: 500;
          color: var(--uiTextPrimary);
        }

        .chipPhase {
          color: var(--uiTextSecondary);
        }

        .chipQueue {
          padding: 0 5px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }

        .chipStopBtn {
          border: 0;
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;
          padding: 0 2px;
          display: inline-flex;

          &:hover {
            color: var(--uiDangerText);
          }
        }
      }
    }

    .stopAllBtn {
      flex-shrink: 0;
      border: 0;
      background: var(--uiBgSurface);
      color: var(--uiTextPrimary);
      border-radius: var(--uiRadiusFull);
      padding: 3px 10px;
      font-size: var(--uiFontLabel);
      cursor: pointer;

      &:hover {
        background: var(--uiDangerTint);
        color: var(--uiDangerText);
      }
    }
  }

  .roomComposer {
    position: relative;
    max-width: 780px;
    width: calc(100% - 32px);
    margin: 0 auto var(--uiSpace12);

    &.dragOver .composerBox {
      background: var(--uiBrandTint);
    }

    .draftAttachments {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace6);
      margin-bottom: var(--uiSpace6);

      .draftAttachmentChip {
        display: inline-flex;
        align-items: center;
        gap: 4px;
        max-width: 220px;
        padding: 3px 8px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);

        .chipLabel {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .chipRemoveBtn {
          border: 0;
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;
          padding: 0;
          display: inline-flex;

          &:hover {
            color: var(--uiDangerText);
          }
        }
      }
    }

    .composerBox {
      display: flex;
      align-items: flex-end;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .hiddenFileInput {
        display: none;
      }

      .attachBtn {
        flex-shrink: 0;
        width: 32px;
        height: 32px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        display: inline-flex;
        align-items: center;
        justify-content: center;
        background: transparent;
        color: var(--uiTextSecondary);
        cursor: pointer;

        &:hover:not(:disabled) {
          background: var(--uiFillSubtle);
          color: var(--uiTextPrimary);
        }

        &:disabled {
          opacity: 0.4;
          cursor: default;
        }
      }

      .composerInput {
        flex: 1;
        min-height: 24px;
        max-height: 140px;
        resize: none;
        border: 0;
        outline: 0;
        background: transparent;
        color: var(--uiTextPrimary);
        font: inherit;
        font-size: var(--uiFontBody);
        line-height: var(--uiLineBody);
      }

      .sendBtn {
        flex-shrink: 0;
        width: 32px;
        height: 32px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        display: inline-flex;
        align-items: center;
        justify-content: center;
        background: var(--uiInkFill);
        color: var(--uiTextOnInk);
        cursor: pointer;

        &:disabled {
          opacity: 0.35;
          cursor: default;
        }
      }
    }
  }
}
</style>
