<template>
  <section class="centerStage">
    <!-- 顶栏：会话切换、新建会话、归档入口、固定参考计数（左右侧栏按钮固定在工作区最两侧） -->
    <header class="stageTopBar" :class="{ reserveLeft, reserveRight }">
      <div class="barLeft">
        <selectBox
          v-if="selectorSessions.length"
          :modelValue="activeSessionId"
          size="small"
          class="sessionSelect"
          placeholder="选择研讨会话"
          ariaLabel="选择当前论文研讨会话"
          :disabled="streaming || sessionActionBusy"
          @change="selectSession(String($event))">
          <selectOption
            v-for="sess in selectorSessions"
            :key="sess.sessionId"
            :label="sess.archived ? `${sess.title}（已归档）` : sess.title"
            :value="sess.sessionId" />
        </selectBox>

        <button
          v-if="activeSession && !isGuidePreview"
          type="button"
          class="barIconBtn"
          :disabled="streaming || sessionActionBusy"
          aria-label="重命名研讨标题"
          title="重命名研讨标题"
          @click="renameSession(activeSession)">
          <icon-pencil :size="15" aria-hidden="true" />
        </button>

        <actionButton variant="secondary" size="compact" compactTouch :disabled="streaming || sessionActionBusy" @click="createNewSession">
          <icon-message-plus :size="14" aria-hidden="true" />
          <span>新建研讨</span>
        </actionButton>

        <button
          v-if="activeSession && !isGuidePreview"
          type="button"
          class="barIconBtn"
          :disabled="streaming || sessionActionBusy"
          :aria-label="currentSessionArchived ? '取消归档研讨会话' : '归档研讨会话'"
          :title="currentSessionArchived ? '取消归档研讨会话' : '归档研讨会话'"
          @click="toggleSessionArchive(activeSession.sessionId, !currentSessionArchived)">
          <component :is="currentSessionArchived ? IconArchiveOff : IconArchive" :size="16" aria-hidden="true" />
        </button>

        <button
          v-if="activeSession && currentSessionArchived && !isGuidePreview"
          type="button"
          class="barIconBtn danger"
          :disabled="streaming || sessionActionBusy"
          aria-label="删除已归档研讨会话"
          title="删除已归档研讨会话"
          @click="deleteArchivedSession(activeSession)">
          <icon-trash :size="15" aria-hidden="true" />
        </button>

        <button
          v-if="archivedSessions.length && !isGuidePreview"
          type="button"
          class="archivedEntryBtn"
          :disabled="streaming || sessionActionBusy"
          :aria-label="`查看已归档研讨会话（${archivedSessions.length}）`"
          title="查看已归档研讨会话"
          @click="archivedModalOpen = true">
          <icon-archive :size="14" aria-hidden="true" />
          <span class="archivedEntryCount">{{ archivedSessions.length }}</span>
        </button>
      </div>

      <div class="barRight">
        <span
          class="pinnedCountPill"
          :class="{ active: pinnedRefs.length > 0 }"
          :title="`固定参考 ${pinnedRefs.length}`"
          :aria-label="`固定参考 ${pinnedRefs.length}`">
          <icon-pin :size="13" aria-hidden="true" />
          <span class="pinnedLabel">固定参考</span>
          <span class="tabularNums">{{ pinnedRefs.length }}</span>
        </span>

        <actionButton
          v-if="openInHarness && harnessAvailable && !isStandaloneApp"
          variant="secondary"
          size="compact"
          compactTouch
          :disabled="streaming"
          @click="openInHarness?.(directory)">
          <icon-terminal-2 :size="14" aria-hidden="true" />
          <span>在 Harness 中打开</span>
        </actionButton>
      </div>
    </header>

    <!-- 消息与圆桌研讨流（左侧垂直居中挂载刻度定位条） -->
    <div class="streamStage">
      <scienceChatLocator
        v-if="locatorItems.length"
        :items="locatorItems"
        :activeId="activeLocatorId"
        @select="scrollToLocatorItem" />

      <div
        ref="scrollViewportRef"
        class="streamViewport"
        :class="{ withLocator: locatorItems.length > 0 }"
        role="log"
        aria-label="论文研讨消息流"
        :aria-busy="loadingHistory"
        @scroll.passive="onStreamScroll">
        <div v-if="!messages.length && !loadingHistory" class="streamEmpty">
          <div class="emptyBadge" aria-hidden="true"><icon-messages :size="28" stroke="1.4" /></div>
          <h3 class="emptyHeading">在论文工作区中展开研讨</h3>
          <p class="emptyText">
            支持单模型深度精读、2–4 席位异构多模型圆桌（可调并行盲答/顺序接力、多轮共识迭代、匿名互评与主持收束）及中途 @席位 定向插话。
          </p>
        </div>

        <transition-group v-else name="sciMsg" tag="div" class="messagesColumn">
          <div
            v-for="msg in messages"
            :key="msg.id"
            class="messageItem"
            :class="[msg.role, { flashTarget: flashMessageId === msg.id }]"
            :data-message-id="msg.id"
            :data-locator-id="locatorIdSet.has(msg.id) ? msg.id : undefined">
          <!-- 用户消息 -->
          <div v-if="msg.role === 'user'" class="userBubble">
            <div v-if="msg.pinnedRefs?.length" class="msgPinnedTags">
              <span v-for="r in msg.pinnedRefs" :key="`${r.kind}:${r.id}`" class="msgPinnedTag">
                @{{ r.title }}
              </span>
            </div>
            <template v-if="resolvedQuotesFor(msg).length">
              <div v-if="stripQuotedPromptTail(msg.content, resolvedQuotesFor(msg).length)" class="userText">
                {{ stripQuotedPromptTail(msg.content, resolvedQuotesFor(msg).length) }}
              </div>
              <div class="userBoundQuotes" role="list" aria-label="提问附带引用与对应评论">
                <div
                  v-for="(q, qIdx) in resolvedQuotesFor(msg)"
                  :key="q.id || qIdx"
                  class="userBoundQuoteItem"
                  role="listitem">
                  <button
                    type="button"
                    class="userBoundQuoteSource"
                    :title="`点击定位来源：${quoteSourceLabel(q)}`"
                    @click="locateQuote(q)">
                    <span class="quoteCardHead">
                      <span v-if="resolvedQuotesFor(msg).length > 1" class="quoteNum tabularNums">#{{ qIdx + 1 }}</span>
                      <icon-quote v-else :size="12" class="quoteInlineIcon" aria-hidden="true" />
                      <span class="quoteSourceName">{{ quoteShortBadge(q) }}</span>
                      <icon-arrow-up-right :size="12" class="quoteJumpIcon" aria-hidden="true" />
                    </span>
                    <span class="quoteCardBody">{{ q.text }}</span>
                  </button>
                  <div v-if="q.comment" class="userBoundQuoteComment">
                    <icon-corner-down-right :size="13" class="commentArrow" aria-hidden="true" />
                    <span class="commentBody">{{ q.comment }}</span>
                  </div>
                </div>
              </div>
            </template>
            <template v-else-if="userQuoteParts.get(msg.id)">
              <div v-if="userQuoteParts.get(msg.id)!.text" class="userText">{{ userQuoteParts.get(msg.id)!.text }}</div>
              <blockquote class="userQuote">{{ userQuoteParts.get(msg.id)!.quote }}</blockquote>
            </template>
            <div v-else class="userText">{{ msg.content }}</div>
          </div>

          <!-- 单模型回复 -->
          <div v-else-if="msg.role === 'assistant'" class="assistantCard">
            <div class="assistantHead">
              <div class="modelIdentity">
                <modelIcon v-if="msg.modelId" :model="msg.modelId" :size="15" />
                <span class="modelLabel">{{ msg.modelLabel || (msg.modelId ? modelLabelFor(msg.modelId) : "学术助手") }}</span>
                <span v-if="msg.thinkingLevel" class="thinkingBadge">思考:{{ thinkingLevelLabels[msg.thinkingLevel] }}</span>
              </div>

              <div class="msgActions">
                <actionButton
                  v-if="msg.content && !msg.streaming"
                  variant="ghost"
                  size="compact"
                  compactTouch
                  title="引用该回复继续提问"
                  @click="quoteAssistantReply(msg)">
                  <icon-quote :size="13" aria-hidden="true" />
                  <span>引用</span>
                </actionButton>
                <actionButton
                  v-if="msg.content && !msg.streaming"
                  variant="ghost"
                  size="compact"
                  compactTouch
                  @click="copyContent(msg.content)">
                  <icon-copy :size="13" aria-hidden="true" />
                  <span>复制</span>
                </actionButton>
                <actionButton
                  v-if="msg.content && !msg.streaming"
                  variant="secondary"
                  size="compact"
                  compactTouch
                  @click="openSaveCardModal({
                    title: '研讨结论沉淀',
                    content: msg.content,
                    entryId: msg.entryId,
                    seats: msg.modelId ? [{ roleName: '单模型研讨', modelId: msg.modelId, thinkingLevel: msg.thinkingLevel }] : undefined,
                    paperSlugs: extractQuotedPaperSlugs(msg.quotes),
                  })">
                  <icon-bookmark-plus :size="13" aria-hidden="true" />
                  <span>沉淀至知识库</span>
                </actionButton>
              </div>
            </div>

            <div v-if="resolvedQuotesFor(msg).length" class="replyBoundQuotes" aria-label="该回复绑定的引用与评论">
              <span class="boundTitle">
                <icon-link :size="12" aria-hidden="true" />
                <span>回复绑定引用 ({{ resolvedQuotesFor(msg).length }})</span>
              </span>
              <div class="boundQuoteList">
                <button
                  v-for="(q, qIdx) in resolvedQuotesFor(msg)"
                  :key="q.id || qIdx"
                  type="button"
                  class="boundQuoteCard"
                  :title="formatQuoteTooltip(q)"
                  @click="locateQuote(q)">
                  <div class="boundCardTop">
                    <span v-if="resolvedQuotesFor(msg).length > 1" class="pillIdx tabularNums">#{{ qIdx + 1 }}</span>
                    <span class="pillSource">{{ quoteShortBadge(q) }}</span>
                    <span class="pillExcerpt">{{ plainSummary(q.text).slice(0, 48) }}</span>
                    <icon-arrow-up-right :size="11" class="pillArrow" aria-hidden="true" />
                  </div>
                  <div v-if="q.comment" class="boundCardComment">
                    <icon-corner-down-right :size="12" class="commentArrow" aria-hidden="true" />
                    <span class="commentText">{{ q.comment }}</span>
                  </div>
                </button>
              </div>
            </div>

            <!-- 单模型研讨有序展示块：连续思考与工具经多轨轨迹图分流串联；正文、授权卡与生图占位卡原位独立呈现 -->
            <template v-for="block in buildScienceVisibleBlocks(msg)" :key="block.key">
              <template v-if="block.kind === 'process'">
                <component
                  :is="trajectoryGraph"
                  v-if="trajectoryGraph"
                  class="scienceTrajectory"
                  :steps="block.trajectorySteps"
                  :summary="block.trajectorySummary">
                  <template #stepDetail="{ index }">
                    <template v-if="block.items[index]">
                      <div v-if="block.items[index]!.kind === 'thinking'" class="thinkingBody scienceStepThinking">
                        <messageMarkdown
                          :content="block.items[index]!.content"
                          :streaming="block.items[index]!.live"
                          :directory="directory" />
                      </div>
                      <div v-else class="toolDetailBox">
                        <pre v-if="block.items[index]!.tool.args !== undefined" class="toolPre">{{ formatToolPayload(block.items[index]!.tool.args) }}</pre>
                        <pre v-if="block.items[index]!.tool.result !== undefined" class="toolPre">{{ formatToolPayload(block.items[index]!.tool.result) }}</pre>
                      </div>
                    </template>
                  </template>
                </component>
                <div v-else class="toolCallsList">
                  <template v-for="step in block.items" :key="step.key">
                    <div v-if="step.kind === 'thinking'" class="thinkingBlock">
                      <button
                        type="button"
                        class="thinkingToggle"
                        :aria-expanded="!(msg.thinkingCollapsed ?? true)"
                        @click="msg.thinkingCollapsed = !(msg.thinkingCollapsed ?? true)">
                        <component :is="(msg.thinkingCollapsed ?? true) ? IconChevronRight : IconChevronDown" :size="13" aria-hidden="true" />
                        <icon-atom :size="13" aria-hidden="true" />
                        <span>思考链</span>
                      </button>
                      <div v-if="!(msg.thinkingCollapsed ?? true)" class="thinkingBody">
                        <messageMarkdown :content="step.content" :streaming="step.live" :directory="directory" />
                      </div>
                    </div>
                    <details v-else class="toolStatusRow" :data-status="step.tool.status">
                      <summary class="toolSummary">
                        <component :is="spinnerIcon" v-if="step.tool.status === 'running'" :size="13" class="spin" />
                        <icon-alert-circle v-else-if="step.tool.status === 'error'" :size="13" class="errIcon" aria-hidden="true" />
                        <icon-tool v-else :size="13" aria-hidden="true" />
                        <span class="toolName">{{ toolDisplayName(step.tool) }}</span>
                        <span class="toolState">{{ toolStateLabel(step.tool.status) }}</span>
                      </summary>
                      <div class="toolDetailBox">
                        <pre v-if="step.tool.args !== undefined" class="toolPre">{{ formatToolPayload(step.tool.args) }}</pre>
                        <pre v-if="step.tool.result !== undefined" class="toolPre">{{ formatToolPayload(step.tool.result) }}</pre>
                      </div>
                    </details>
                  </template>
                </div>
              </template>

              <component
                :is="imageGenCard"
                v-else-if="block.kind === 'imageGen' && imageGenCard"
                class="scienceImageGenCard"
                :status="scienceImageGenStatus(block.tool)"
                :aspectRatio="scienceImageGenAspectRatio(block.tool)" />

              <div
                v-else-if="block.kind === 'approval' && block.tool.approval"
                class="toolApprovalCard"
                role="group"
                :aria-label="block.tool.approval.request.header || block.tool.approval.request.title || '需要你授权'"
                @keydown.stop
                @keyup.stop>
                <div class="approvalHeader">
                  <icon-shield-check class="approvalShield" :size="15" aria-hidden="true" />
                  <div class="approvalBody">
                    <div v-if="block.tool.approval.request.header || block.tool.approval.request.title" class="approvalTitle">
                      {{ block.tool.approval.request.header || block.tool.approval.request.title }}
                    </div>
                    <div class="approvalQuestion">
                      {{ block.tool.approval.request.question || "该操作需要你的授权，是否允许执行？" }}
                    </div>
                  </div>
                </div>
                <div class="approvalActions">
                  <actionButton
                    v-for="choice in approvalOptions(block.tool.approval.request)"
                    :key="choice"
                    :variant="choice === '允许' ? 'ink' : 'secondary'"
                    size="compact"
                    compactTouch
                    :loading="block.tool.approval.submitting === choice"
                    :disabled="Boolean(block.tool.approval.submitting)"
                    @click="submitToolApproval(block.tool, choice)">
                    {{ choice }}
                  </actionButton>
                </div>
              </div>

              <div
                v-else-if="block.kind === 'text'"
                class="assistantBody"
                :data-quote-kind="msg.streaming ? undefined : 'reply'"
                :data-quote-message-id="msg.id"
                :data-quote-title="msg.modelLabel || (msg.modelId ? modelLabelFor(msg.modelId) : '学术助手')">
                <messageMarkdown :content="block.content" :streaming="block.streaming" :directory="directory" />
              </div>
            </template>

            <div
              v-if="msg.streaming && !msg.content && !msg.thinking && !msg.tools?.length && !msg.parts?.length"
              class="thinkingPulse"
              role="status"
              aria-label="正在生成回复">
              <component :is="thinkingOrb" />
              <span class="pulseLabel">正在推演回复…</span>
            </div>

            <div v-if="msg.error" class="errorBlock" role="alert">{{ msg.error }}</div>
            <div v-else-if="msg.cancelled" class="cancelledNote" role="status">已停止生成</div>
          </div>

          <!-- 异构圆桌回合 -->
          <roundtableTurnView
            v-else-if="msg.role === 'roundtable' && msg.roundtable"
            :directory="directory"
            :turn="msg.roundtable"
            :quotes="msg.quotes"
            @mentionSeat="onMentionSeat"
            @saveCard="payload => openSaveCardModal({ ...payload, paperSlugs: extractQuotedPaperSlugs(msg.quotes) })"
            @openQuote="locateQuote"
            @convertToSuggestions="payload => emit('convertRoundtableToSuggestions', payload)" />
        </div>
        </transition-group>
      </div>
    </div>

    <!-- 底部控制与输入区 -->
    <composerBox
      ref="composerRef"
      :streaming="streaming"
      :statusActive="streaming || loadingHistory"
      :pinnedCount="pinnedRefs.length"
      :lastRoundtableSeats="lastRoundtableSeats"
      :canFollowUpLastRound="Boolean(lastRoundtableRound)"
      @sendSingle="handleSendSingle"
      @sendRoundtable="handleSendRoundtable"
      @steer="handleSteer"
      @followUp="handleFollowUp"
      @stop="stopActiveStream">
      <template #status>
        <scienceChatProgress
          :messages="messages"
          :streaming="streaming"
          :loadingHistory="loadingHistory"
          :activeStreamKind="activeStreamKind"
          :singleStreamPhase="singleStreamPhase"
          @mentionSeat="roleName => composerRef?.fillSeatMention(roleName)" />
      </template>
    </composerBox>

    <!-- 已归档研讨会话弹窗 -->
    <modalDialog v-model="archivedModalOpen" class="workDialog" width="480px" alignCenter>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="warning"><icon-archive aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">已归档研讨会话</span>
        <span class="dialogSubtitle">共 {{ archivedSessions.length }} 条，点击可查阅、恢复或删除</span>
      </template>

      <div v-if="archivedSessions.length" class="archivedSessionList">
        <div
          v-for="sess in archivedSessions"
          :key="sess.sessionId"
          class="archivedSessionRow"
          :class="{ selected: sess.sessionId === activeSessionId }">
          <button
            type="button"
            class="archivedSessionMain"
            :title="sess.title"
            @click="openArchivedSession(sess.sessionId)">
            <icon-archive class="archivedRowIcon" :size="15" aria-hidden="true" />
            <span class="archivedRowMeta">
              <span class="archivedRowTitle">{{ sess.title }}</span>
              <span class="archivedRowSub">{{ sess.mode === "roundtable" ? "圆桌研讨" : "单模型研讨" }} · {{ sess.messageCount ?? 0 }} 条记录</span>
            </span>
          </button>
          <div class="archivedRowActions">
            <actionButton
              variant="secondary"
              size="compact"
              compactTouch
              :disabled="streaming || sessionActionBusy"
              @click="toggleSessionArchive(sess.sessionId, false)">
              <icon-archive-off :size="14" aria-hidden="true" />
              <span>恢复</span>
            </actionButton>
            <actionButton
              variant="danger"
              size="compact"
              iconOnly
              compactTouch
              :disabled="streaming || sessionActionBusy"
              :aria-label="`删除已归档研讨会话 ${sess.title}`"
              title="删除"
              @click="deleteArchivedSession(sess)">
              <icon-trash :size="14" aria-hidden="true" />
            </actionButton>
          </div>
        </div>
      </div>
      <p v-else class="archivedSessionEmpty">暂无已归档研讨会话。</p>
    </modalDialog>

    <!-- 沉淀至知识库标题确认弹窗 -->
    <modalDialog v-model="saveCardOpen" width="420px" alignCenter>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="brand"><icon-bookmark-plus aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">沉淀至知识库</span>
        <span class="dialogSubtitle">将自动写入 knowledge/&lt;slug&gt;.md 并附带模型、表决与引用文献溯源</span>
      </template>

      <div class="saveCardForm">
        <label class="fieldLabel" for="saveCardTitleInput">知识卡片标题</label>
        <textInput
          id="saveCardTitleInput"
          v-model="saveCardDraft.title"
          maxlength="100"
          placeholder="输入结论卡片标题"
          @keydown.enter.prevent="confirmSaveCard" />
      </div>

      <template #footer>
        <actionButton variant="ink" size="medium" compactTouch :loading="savingCard" :disabled="!saveCardDraft.title.trim()" @click="confirmSaveCard">
          确认入库
        </actionButton>
        <actionButton variant="secondary" size="medium" compactTouch :disabled="savingCard" @click="saveCardOpen = false">
          取消
        </actionButton>
      </template>
    </modalDialog>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconArchive,
  IconArchiveOff,
  IconArrowUpRight,
  IconAtom,
  IconBookmarkPlus,
  IconChevronDown,
  IconChevronRight,
  IconCopy,
  IconCornerDownRight,
  IconLink,
  IconMessagePlus,
  IconMessages,
  IconPencil,
  IconPin,
  IconQuote,
  IconShieldCheck,
  IconTerminal2,
  IconTool,
  IconTrash,
} from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import {
  answerScienceChatApproval,
  isAbortError,
  scienceApi,
  scienceErrorMessage,
  type PinnedReference,
  type RoundtableIterationTurn,
  type RoundtableModeratorConfig,
  type RoundtableOpeningMode,
  type RoundtableSeatConfig,
  type RoundtableSeatMeta,
  type RoundtableSeatState,
  type RoundtableTurnData,
  type ScienceChatApprovalRequest,
  type ScienceChatMessage,
  type ScienceMarkdownItem,
  type ScienceSessionSummary,
  type ScienceToolCall,
} from "../../api";
import { createModelLabeler } from "../../format";
import { useScienceHost } from "../../host";
import { thinkingLevelLabels } from "../../presets";
import {
  formatQuoteTooltip,
  hydrateQuotesFromContent,
  normalizeQuoteText,
  quoteActionPrompts,
  quoteMarkdown,
  quoteShortBadge,
  quoteSourceLabel,
  splitTrailingQuote,
  stripQuotedPromptTail,
  type ScienceQuote,
} from "../../quote";
import composerBox from "./composerBox.vue";
import roundtableTurnView from "./roundtableTurnView.vue";
import scienceChatLocator, { type ScienceLocatorItem } from "./scienceChatLocator.vue";
import scienceChatProgress, { type SingleStreamPhase } from "./scienceChatProgress.vue";
import { buildScienceVisibleBlocks } from "./scienceTrajectory";

const {
  availableModels,
  confirmDialog,
  harnessAvailable,
  isStandaloneApp,
  openInHarness,
  toast,
  writeClipboardText,
  components: { spinnerIcon, actionButton, messageMarkdown, modalDialog, selectBox, selectOption, textInput, thinkingOrb, imageGenCard, trajectoryGraph },
} = useScienceHost();

const props = defineProps<{
  directory: string;
  pinnedRefs: readonly PinnedReference[];
  reserveLeft?: boolean;
  reserveRight?: boolean;
}>();

const emit = defineEmits<{
  treeRefresh: [];
  cardSaved: [item: ScienceMarkdownItem];
  openQuote: [quote: ScienceQuote];
  manuscriptSuggestionsUpdated: [path: string];
  convertRoundtableToSuggestions: [payload: { synthesisContent: string; entryId?: string }];
}>();

const sessions = ref<ScienceSessionSummary[]>([]);
const isGuidePreview = computed(() => props.directory.startsWith("guidePreview://"));
const activeSessionId = ref("");
const activeSessions = computed(() => sessions.value.filter(sess => !sess.archived));
const archivedSessions = computed(() => sessions.value.filter(sess => sess.archived));
const activeSession = computed(() => sessions.value.find(sess => sess.sessionId === activeSessionId.value));
const currentSessionArchived = computed(() => Boolean(activeSession.value?.archived));
const selectorSessions = computed(() => (
  currentSessionArchived.value && activeSession.value
    ? [activeSession.value, ...activeSessions.value]
    : activeSessions.value
));
const archivedModalOpen = ref(false);
const sessionActionBusy = ref(false);
const archiveToasts = new Map<string, { close(): void }>();
const maxSessionTitleLength = 80;
const messages = ref<ScienceChatMessage[]>([]);
const loadingHistory = ref(false);
const streaming = ref(false);
const activeStreamKind = ref<"single" | "roundtable" | null>(null);
const singleStreamPhase = ref<SingleStreamPhase>("thinking");
const scrollViewportRef = ref<HTMLElement>();
const composerRef = ref<InstanceType<typeof composerBox>>();
const activeLocatorId = ref<string>();
const flashMessageId = ref<string>();

let streamController: AbortController | undefined;
let historyController: AbortController | undefined;
let locatorScrollRaf: number | null = null;
let flashTimer: ReturnType<typeof setTimeout> | undefined;
let activeRoundId = "";

function plainSummary(markdown?: string): string {
  if (!markdown) return "";
  return markdown
    .replace(/```[\s\S]*?```/g, " [代码] ")
    .replace(/[#>*_`~|\[\]]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function resolvedQuotesFor(msg: ScienceChatMessage): ScienceQuote[] {
  if (msg.role === "user") {
    return hydrateQuotesFromContent(msg.content, msg.quotes) ?? [];
  }
  return msg.quotes ?? [];
}

function summarizeUserMessage(msg: ScienceChatMessage): string {
  const quotes = resolvedQuotesFor(msg);
  if (quotes.length) {
    const overall = plainSummary(stripQuotedPromptTail(msg.content, quotes.length));
    if (overall) return overall;
    const commentLine = quotes
      .map((q, idx) => (q.comment ? `${quotes.length > 1 ? `#${idx + 1} ` : ""}${plainSummary(q.comment)}` : ""))
      .filter(Boolean)
      .join(" · ");
    if (commentLine) return commentLine;
    return `引用 ${quotes.length} 条片段`;
  }
  return plainSummary(msg.content) || "提问";
}

const locatorItems = computed<ScienceLocatorItem[]>(() => {
  const list: ScienceLocatorItem[] = [];
  for (let i = 0; i < messages.value.length; i++) {
    const msg = messages.value[i]!;
    if (msg.role === "user") {
      const next = messages.value[i + 1];
      let reply = "";
      if (next?.role === "assistant") {
        reply = plainSummary(next.content);
      } else if (next?.role === "roundtable" && next.roundtable) {
        const mod = plainSummary(next.roundtable.moderator.content);
        const seatFallback = next.roundtable.seats.map(s => plainSummary(s.content)).find(Boolean) ?? "";
        reply = `圆桌 · ${next.roundtable.seats.length} 席位${mod || seatFallback ? ` · ${mod || seatFallback}` : ""}`;
      }
      list.push({ id: msg.id, text: summarizeUserMessage(msg), reply });
    } else if (i === 0 || messages.value[i - 1]?.role !== "user") {
      const text = msg.role === "roundtable" && msg.roundtable
        ? `圆桌研讨 · ${msg.roundtable.seats.length} 席位`
        : (msg.modelLabel || "学术回复");
      const reply = msg.role === "roundtable" && msg.roundtable
        ? plainSummary(msg.roundtable.moderator.content || msg.roundtable.seats[0]?.content)
        : plainSummary(msg.content);
      list.push({ id: msg.id, text, reply });
    }
  }
  return list;
});

const locatorIdSet = computed(() => new Set(locatorItems.value.map(item => item.id)));

function updateActiveLocator() {
  locatorScrollRaf = null;
  const viewport = scrollViewportRef.value;
  if (!viewport || !locatorItems.value.length) {
    activeLocatorId.value = undefined;
    return;
  }
  const nodes = viewport.querySelectorAll<HTMLElement>("[data-locator-id]");
  if (!nodes.length) return;
  const topEdge = viewport.getBoundingClientRect().top + 48;
  let current = nodes[0]!.dataset.locatorId;
  for (const node of nodes) {
    if (node.getBoundingClientRect().top <= topEdge) {
      current = node.dataset.locatorId;
    } else {
      break;
    }
  }
  activeLocatorId.value = current;
}

function onStreamScroll() {
  if (locatorScrollRaf === null) {
    locatorScrollRaf = requestAnimationFrame(updateActiveLocator);
  }
}

function scrollToLocatorItem(id: string) {
  const viewport = scrollViewportRef.value;
  const target = viewport?.querySelector<HTMLElement>(`[data-locator-id="${CSS.escape(id)}"]`);
  if (!target) return;
  activeLocatorId.value = id;
  const reduce = typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  target.scrollIntoView({ behavior: reduce ? "auto" : "smooth", block: "start" });
}

watch(
  () => locatorItems.value.length,
  () => {
    void nextTick(() => {
      if (!activeLocatorId.value || !locatorIdSet.value.has(activeLocatorId.value)) {
        activeLocatorId.value = locatorItems.value.at(-1)?.id;
      }
      updateActiveLocator();
    });
  },
  { immediate: true },
);

const saveCardOpen = ref(false);
const savingCard = ref(false);
const saveCardDraft = reactive<{
  title: string;
  content: string;
  entryId?: string;
  seats?: RoundtableSeatMeta[];
  voteSummary?: string;
  paperSlugs?: string[];
  linkSession: boolean;
}>({ title: "", content: "", linkSession: true });

const userQuoteParts = computed(() => {
  const parts = new Map<string, NonNullable<ReturnType<typeof splitTrailingQuote>>>();
  for (const msg of messages.value) {
    if (msg.role !== "user") continue;
    const split = splitTrailingQuote(msg.content);
    if (split) parts.set(msg.id, split);
  }
  return parts;
});

const lastRoundtableRound = computed(() => {
  for (let i = messages.value.length - 1; i >= 0; i--) {
    const item = messages.value[i]!;
    if (item.role === "roundtable" && item.roundtable) return item.roundtable;
  }
  return undefined;
});

const lastRoundtableSeats = computed(() =>
  lastRoundtableRound.value?.seats.map(s => ({ seatId: s.seatId, roleName: s.roleName, modelId: s.modelId })),
);

watch(
  () => props.directory,
  dir => {
    stopActiveStream();
    dismissArchiveToast();
    archivedModalOpen.value = false;
    sessions.value = [];
    activeSessionId.value = "";
    messages.value = [];
    if (dir) void loadSessions();
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  dismissArchiveToast();
  if (locatorScrollRaf !== null) {
    cancelAnimationFrame(locatorScrollRaf);
    locatorScrollRaf = null;
  }
  if (flashTimer) clearTimeout(flashTimer);
  streamController?.abort();
  historyController?.abort();
});

function scrollToBottom() {
  void nextTick(() => {
    const el = scrollViewportRef.value;
    if (el) el.scrollTop = el.scrollHeight;
  });
}

const modelLabeler = computed(() => createModelLabeler(availableModels.value));

function modelLabelFor(modelId: string): string {
  return modelLabeler.value.labelOf(modelId);
}

async function loadSessions() {
  if (props.directory.startsWith("guidePreview://")) {
    sessions.value = [
      {
        sessionId: "preview-roundtable-1",
        title: "表 2 消融实验多模型圆桌推演",
        mode: "roundtable",
        updatedAt: Date.now() - 12 * 60_000,
        messageCount: 2,
      },
    ];
    activeSessionId.value = "preview-roundtable-1";
    messages.value = [
      {
        id: "preview-msg-user",
        role: "user",
        content: "请结合 `@cross-modal-2025` 与 `@retrieval-cal-2024`，发起三席位圆桌核验表 2 中的异步批处理统计显著性，并收敛成可引用结论。",
        createdAt: "2026-12-03T18:20:00Z",
      },
      {
        id: "preview-msg-assistant",
        role: "assistant",
        modelLabel: "圆桌主持人收敛",
        content:
          "### 共识收敛（匿名互评 3 / 3 通过）\n\n- **统计显著性核验**：三组消融在跨数据集方差检验下均满足 $p < 0.01$，样本量设定与基线严格对齐。\n- **可复现绘图指纹**：已关联图表 `fig-convergence (v3)`，脚本与源数据哈希校验一致。\n- 已生成结论卡 `[knowledge/roundtable-consensus.md]` 供右侧栏核对与归档。",
        createdAt: "2026-12-03T18:22:00Z",
      },
    ];
    return;
  }
  historyController?.abort();
  historyController = new AbortController();
  try {
    const list = await scienceApi.listSessions(props.directory, historyController.signal);
    sessions.value = list;
    const firstActive = list.find(item => !item.archived);
    if (firstActive) {
      activeSessionId.value = firstActive.sessionId;
      await loadSessionHistory(firstActive.sessionId);
    } else {
      activeSessionId.value = "";
      messages.value = [];
    }
  } catch (error) {
    if (isAbortError(error)) return;
    toast.error(scienceErrorMessage(error, "读取研讨会话列表失败"));
  }
}

async function loadSessionHistory(sessionId: string) {
  if (!sessionId) return;
  historyController?.abort();
  historyController = new AbortController();
  loadingHistory.value = true;
  try {
    const res = await scienceApi.getSessionHistory(props.directory, sessionId, historyController.signal);
    messages.value = res.messages;
    scrollToBottom();
  } catch (error) {
    if (isAbortError(error)) return;
    toast.error(scienceErrorMessage(error, "读取会话记录失败"));
  } finally {
    loadingHistory.value = false;
  }
}

async function selectSession(sessionId: string) {
  if (streaming.value || sessionActionBusy.value || !sessionId || sessionId === activeSessionId.value) return;
  clearPendingApprovals();
  activeSessionId.value = sessionId;
  await loadSessionHistory(sessionId);
}

function normalizeDraftTitle(raw: string): string {
  const outer = raw.replace(/^[\uFEFF\s]+|[\uFEFF\s]+$/g, "");
  return outer.replace(/[\r\n\t]+/g, " ").replace(/ {2,}/g, " ").trim();
}

function hasDisallowedControlChars(text: string): boolean {
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if ((code >= 0 && code <= 0x1F) || (code >= 0x7F && code <= 0x9F)) return true;
  }
  return false;
}

function dismissArchiveToast(sessionId?: string) {
  if (sessionId) {
    const handle = archiveToasts.get(sessionId);
    if (handle) {
      archiveToasts.delete(sessionId);
      handle.close();
    }
    return;
  }
  for (const handle of archiveToasts.values()) {
    handle.close();
  }
  archiveToasts.clear();
}

async function refreshSessionSummaries(capturedDirectory: string) {
  if (isGuidePreview.value || !capturedDirectory || props.directory !== capturedDirectory) return;
  try {
    const list = await scienceApi.listSessions(capturedDirectory);
    if (props.directory !== capturedDirectory || streaming.value) return;
    sessions.value = list;
  } catch {
    // 后台刷新会话元数据失败不影响当前对话展示。
  }
}

async function createNewSession() {
  if (isGuidePreview.value || streaming.value || sessionActionBusy.value) return;
  const capturedDirectory = props.directory;
  clearPendingApprovals();
  sessionActionBusy.value = true;
  try {
    const created = await scienceApi.createSession({ directory: capturedDirectory });
    if (props.directory !== capturedDirectory) return;
    sessions.value = [created, ...sessions.value];
    activeSessionId.value = created.sessionId;
    messages.value = [];
  } catch (error) {
    toast.error(scienceErrorMessage(error, "新建研讨会话失败"));
  } finally {
    sessionActionBusy.value = false;
  }
}

async function renameSession(target: ScienceSessionSummary) {
  if (isGuidePreview.value || streaming.value || sessionActionBusy.value || !target.sessionId) return;
  const capturedDirectory = props.directory;
  const result = await confirmDialog
    .prompt("请输入新的研讨标题", "重命名研讨标题", {
      inputValue: target.title,
      inputPlaceholder: "例如：表 2 消融实验显著性复核",
      confirmButtonText: "保存",
      cancelButtonText: "取消",
      inputValidator: value => {
        const normalized = normalizeDraftTitle(value ?? "");
        if (!normalized || normalized.length > maxSessionTitleLength) {
          return `请输入 1–${maxSessionTitleLength} 个字符的研讨标题`;
        }
        if (hasDisallowedControlChars(normalized)) {
          return "标题不能包含控制字符";
        }
        return true;
      },
    })
    .catch(() => null);
  if (!result || props.directory !== capturedDirectory || streaming.value || sessionActionBusy.value) return;
  const nextTitle = normalizeDraftTitle(result.value);
  if (!nextTitle || nextTitle === target.title) return;

  sessionActionBusy.value = true;
  try {
    const updated = await scienceApi.renameSession({
      directory: capturedDirectory,
      sessionId: target.sessionId,
      title: nextTitle,
    });
    if (props.directory !== capturedDirectory) return;
    applyScienceSessionSummary(updated);
    toast.success("已更新研讨标题");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "重命名研讨标题失败"));
  } finally {
    sessionActionBusy.value = false;
  }
}

function applyScienceSessionSummary(updated: ScienceSessionSummary) {
  const index = sessions.value.findIndex(item => item.sessionId === updated.sessionId);
  if (index >= 0) {
    sessions.value.splice(index, 1, updated);
  } else {
    sessions.value = [updated, ...sessions.value];
  }
}

async function openArchivedSession(sessionId: string) {
  if (streaming.value || sessionActionBusy.value) return;
  archivedModalOpen.value = false;
  await selectSession(sessionId);
}

async function toggleSessionArchive(sessionId: string, archived: boolean) {
  if (isGuidePreview.value || streaming.value || sessionActionBusy.value || !sessionId) return;
  const capturedDirectory = props.directory;
  const wasCurrent = sessionId === activeSessionId.value;
  sessionActionBusy.value = true;
  try {
    const updated = await scienceApi.archiveSession({ directory: capturedDirectory, sessionId, archived });
    if (props.directory !== capturedDirectory) return;
    applyScienceSessionSummary(updated);
    if (updated.archived) {
      if (wasCurrent) {
        clearPendingApprovals();
        const nextActive = activeSessions.value[0];
        if (nextActive) {
          activeSessionId.value = nextActive.sessionId;
          await loadSessionHistory(nextActive.sessionId);
        } else {
          activeSessionId.value = "";
          messages.value = [];
        }
      }
      dismissArchiveToast(sessionId);
      const handle = toast.archive({
        onUndo: async () => {
          archiveToasts.delete(sessionId);
          try {
            const restored = await scienceApi.archiveSession({
              directory: capturedDirectory,
              sessionId,
              archived: false,
            });
            if (props.directory !== capturedDirectory) return;
            applyScienceSessionSummary(restored);
            if (wasCurrent && !streaming.value) {
              clearPendingApprovals();
              activeSessionId.value = restored.sessionId;
              void loadSessionHistory(restored.sessionId);
            }
          } catch (error) {
            toast.error(scienceErrorMessage(error, "取消归档失败"));
            throw error;
          }
        },
        onComplete: () => {
          archiveToasts.delete(sessionId);
        },
      });
      archiveToasts.set(sessionId, handle);
    } else {
      dismissArchiveToast(sessionId);
      if (!archivedSessions.value.length) archivedModalOpen.value = false;
      toast.success("已恢复研讨会话");
    }
  } catch (error) {
    toast.error(scienceErrorMessage(error, archived ? "归档研讨会话失败" : "取消归档失败"));
  } finally {
    sessionActionBusy.value = false;
  }
}

async function deleteArchivedSession(target: ScienceSessionSummary) {
  if (isGuidePreview.value || streaming.value || sessionActionBusy.value || !target.sessionId || !target.archived) return;
  const capturedDirectory = props.directory;
  const confirmed = await confirmDialog
    .confirm(
      `确定永久删除已归档的研讨会话「${target.title}」吗？删除后会话记录将无法恢复，已沉淀的知识卡与图表文件不受影响。`,
      "删除已归档研讨会话",
      {
        type: "error",
        confirmButtonText: "删除",
        cancelButtonText: "取消",
      },
    )
    .then(() => true, () => false);
  if (!confirmed || props.directory !== capturedDirectory || streaming.value || sessionActionBusy.value) return;

  const wasCurrent = target.sessionId === activeSessionId.value;
  sessionActionBusy.value = true;
  try {
    await scienceApi.deleteSession({ directory: capturedDirectory, sessionId: target.sessionId });
    if (props.directory !== capturedDirectory) return;
    dismissArchiveToast(target.sessionId);
    sessions.value = sessions.value.filter(item => item.sessionId !== target.sessionId);
    if (!archivedSessions.value.length) archivedModalOpen.value = false;
    if (wasCurrent) {
      clearPendingApprovals();
      const nextActive = activeSessions.value[0];
      if (nextActive) {
        activeSessionId.value = nextActive.sessionId;
        await loadSessionHistory(nextActive.sessionId);
      } else {
        activeSessionId.value = "";
        messages.value = [];
      }
    }
    toast.success("已删除归档研讨会话");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "删除归档研讨会话失败"));
  } finally {
    sessionActionBusy.value = false;
  }
}

function markSessionActive(session: ScienceSessionSummary | undefined) {
  if (!session?.archived) return;
  session.archived = false;
  session.archivedAt = undefined;
}

async function ensureActiveSession(mode: "single" | "roundtable"): Promise<string> {
  if (activeSessionId.value) {
    markSessionActive(activeSession.value);
    return activeSessionId.value;
  }
  const created = await scienceApi.createSession({ directory: props.directory, mode });
  sessions.value = [created, ...sessions.value];
  activeSessionId.value = created.sessionId;
  return created.sessionId;
}

async function handleSendSingle(payload: { prompt: string; quotes?: ScienceQuote[]; modelId: string; thinkingLevel: ThinkingLevel }) {
  if (streaming.value || sessionActionBusy.value) return;
  const capturedDirectory = props.directory;
  let sessionId = "";
  try {
    sessionId = await ensureActiveSession("single");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "初始化会话失败"));
    return;
  }

  const boundQuotes = payload.quotes?.length ? payload.quotes.map(q => ({ ...q })) : undefined;
  const userMsg: ScienceChatMessage = {
    id: `u-${Date.now()}`,
    role: "user",
    content: payload.prompt,
    pinnedRefs: props.pinnedRefs.length ? [...props.pinnedRefs] : undefined,
    quotes: boundQuotes,
    createdAt: new Date().toISOString(),
  };
  const assistantMsg = reactive<ScienceChatMessage>({
    id: `a-${Date.now()}`,
    role: "assistant",
    content: "",
    thinking: "",
    thinkingCollapsed: false,
    tools: [],
    parts: [],
    modelId: payload.modelId,
    modelLabel: modelLabelFor(payload.modelId),
    thinkingLevel: payload.thinkingLevel,
    quotes: boundQuotes,
    streaming: true,
    createdAt: new Date().toISOString(),
  });
  messages.value.push(userMsg, assistantMsg);
  scrollToBottom();

  streamController?.abort();
  streamController = new AbortController();
  streaming.value = true;
  activeStreamKind.value = "single";
  singleStreamPhase.value = "thinking";
  const thinkingStarted = performance.now();

  const syncAggregateProse = () => {
    const parts = assistantMsg.parts ?? [];
    assistantMsg.thinking = parts
      .filter((p): p is Extract<typeof p, { type: "thinking" }> => p.type === "thinking" && Boolean(p.content))
      .map(p => p.content)
      .join("\n\n");
    assistantMsg.content = parts
      .filter((p): p is Extract<typeof p, { type: "text" }> => p.type === "text" && Boolean(p.content))
      .map(p => p.content)
      .join("\n\n");
  };

  try {
    const stream = scienceApi.streamChat(
      {
        directory: props.directory,
        sessionId,
        prompt: payload.prompt,
        modelId: payload.modelId,
        thinkingLevel: payload.thinkingLevel,
        pinnedRefs: [...props.pinnedRefs],
        quotes: boundQuotes,
      },
      streamController.signal,
    );
    for await (const event of stream) {
      if (event.type === "session" && event.sessionId) {
        activeSessionId.value = event.sessionId;
      } else if (event.type === "entry") {
        assistantMsg.entryId = event.entryId;
      } else if (event.type === "thinking") {
        if (!event.done) singleStreamPhase.value = "thinking";
        assistantMsg.parts ??= [];
        const blockId = event.blockId || `${assistantMsg.id}:thinking:0`;
        let part = assistantMsg.parts.find(
          (p): p is Extract<typeof p, { type: "thinking" }> => p.type === "thinking" && p.id === blockId,
        );
        if (!part) {
          part = reactive({
            id: blockId,
            type: "thinking" as const,
            content: "",
            startedAt: event.startedAt ?? Date.now(),
            collapsed: true,
          });
          assistantMsg.parts.push(part);
        }
        part.content = event.content ?? `${part.content}${event.delta ?? ""}`;
        if (typeof event.startedAt === "number" && event.startedAt > 0) part.startedAt = event.startedAt;
        if (typeof event.durationMs === "number" && event.durationMs >= 0) {
          part.durationMs = event.durationMs;
        } else if (part.startedAt) {
          part.durationMs = Math.max(0, Date.now() - part.startedAt);
        }
        syncAggregateProse();
        assistantMsg.thinkingDuration = (performance.now() - thinkingStarted) / 1000;
        if (event.done) assistantMsg.thinkingCollapsed = true;
      } else if (event.type === "text") {
        const piece = event.delta ?? event.content ?? "";
        if (piece.trim().length > 0) singleStreamPhase.value = "text";
        assistantMsg.thinkingCollapsed = true;
        assistantMsg.parts ??= [];
        const blockId = event.blockId || `${assistantMsg.id}:text:0`;
        let part = assistantMsg.parts.find(
          (p): p is Extract<typeof p, { type: "text" }> => p.type === "text" && p.id === blockId,
        );
        if (!part) {
          part = reactive({ id: blockId, type: "text" as const, content: "" });
          assistantMsg.parts.push(part);
        }
        part.content = event.content ?? `${part.content}${event.delta ?? ""}`;
        syncAggregateProse();
        scrollToBottom();
      } else if (event.type === "tool") {
        assistantMsg.tools ??= [];
        assistantMsg.parts ??= [];
        // 同一供应商可跨轮复用工具 ID，只有块 ID 在本条回复内唯一。
        const blockId = event.blockId || `${assistantMsg.id}:tool:${event.tool.id}`;
        const existingPart = assistantMsg.parts.find(
          (p): p is Extract<typeof p, { type: "tool" }> => p.type === "tool" && p.id === blockId,
        );
        if (existingPart) {
          Object.assign(existingPart.tool, event.tool);
          if (event.tool.status !== "awaitingApproval") existingPart.tool.approval = undefined;
          if (typeof event.tool.startedAt === "number") existingPart.startedAt = event.tool.startedAt;
          if (typeof event.tool.durationMs === "number") existingPart.durationMs = event.tool.durationMs;
        } else {
          const tool = reactive({ ...event.tool });
          assistantMsg.tools.push(tool);
          assistantMsg.parts.push({
            id: blockId,
            type: "tool",
            tool,
            startedAt: tool.startedAt,
            durationMs: tool.durationMs,
          });
        }
        const hasActiveTool = assistantMsg.tools.some(
          t => t.status === "running" || t.status === "awaitingApproval",
        );
        singleStreamPhase.value = hasActiveTool ? "tool" : "thinking";
        if (event.tool.status === "success") {
          emit("treeRefresh");
          if (event.tool.name === "scienceManuscript") {
            const resultObj = event.tool.result as { path?: unknown } | undefined;
            const argsObj = event.tool.args as { path?: unknown } | undefined;
            const updatedPath = typeof resultObj?.path === "string"
              ? resultObj.path
              : typeof argsObj?.path === "string"
              ? argsObj.path
              : "";
            if (updatedPath) emit("manuscriptSuggestionsUpdated", updatedPath);
          }
        }
      } else if (event.type === "approval") {
        singleStreamPhase.value = "tool";
        assistantMsg.tools ??= [];
        assistantMsg.parts ??= [];
        let toolObj = assistantMsg.tools.findLast(t =>
          t.id === event.approval.toolCallId && (t.status === "running" || t.status === "awaitingApproval"),
        );
        const approvalState = {
          toolCallId: event.approval.toolCallId,
          request: event.approval.request,
        };
        if (toolObj) {
          toolObj.status = "awaitingApproval";
          toolObj.approval = approvalState;
        } else {
          toolObj = reactive({
            id: event.approval.toolCallId,
            name: "tool",
            status: "awaitingApproval" as const,
            approval: approvalState,
          });
          assistantMsg.tools.push(toolObj);
        }
        if (!assistantMsg.parts.some(p => p.type === "tool" && p.tool === toolObj)) {
          assistantMsg.parts.push({
            id: `${assistantMsg.id}:tool:${event.approval.toolCallId}`,
            type: "tool",
            tool: toolObj,
          });
        }
        scrollToBottom();
      } else if (event.type === "done") {
        if (event.entryId) assistantMsg.entryId = event.entryId;
        if (event.cancelled) assistantMsg.cancelled = true;
      }
    }
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") {
      assistantMsg.cancelled = true;
    } else {
      assistantMsg.error = scienceErrorMessage(error, "对话生成失败");
    }
  } finally {
    clearPendingApprovals(assistantMsg.cancelled ? "interrupted" : "error");
    assistantMsg.streaming = false;
    assistantMsg.thinkingCollapsed = true;
    streaming.value = false;
    activeStreamKind.value = null;
    singleStreamPhase.value = "thinking";
    emit("treeRefresh");
    void refreshSessionSummaries(capturedDirectory);
  }
}

async function handleSendRoundtable(payload: {
  prompt: string;
  quotes?: ScienceQuote[];
  seats: RoundtableSeatConfig[];
  moderator: RoundtableModeratorConfig;
  openingMode: RoundtableOpeningMode;
  enablePeerReview: boolean;
  enableSynthesis: boolean;
  maxIterations: number;
  stopOnConsensus: boolean;
  workflowInstructions?: string;
}) {
  if (streaming.value || sessionActionBusy.value) return;
  const capturedDirectory = props.directory;
  let sessionId = "";
  try {
    sessionId = await ensureActiveSession("roundtable");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "初始化圆桌会话失败"));
    return;
  }

  const boundQuotes = payload.quotes?.length ? payload.quotes.map(q => ({ ...q })) : undefined;
  const normalizedInstructions = payload.workflowInstructions?.trim() || undefined;
  const maxIter = Math.max(1, Math.min(5, Math.trunc(payload.maxIterations || 1)));
  const userMsg: ScienceChatMessage = {
    id: `u-${Date.now()}`,
    role: "user",
    content: payload.prompt,
    pinnedRefs: props.pinnedRefs.length ? [...props.pinnedRefs] : undefined,
    quotes: boundQuotes,
    createdAt: new Date().toISOString(),
  };

  const buildInitialSeats = (initialStatus: RoundtableSeatState["status"]): RoundtableSeatState[] =>
    payload.seats.map(s => ({
      seatId: s.seatId,
      roleName: s.roleName,
      modelId: s.modelId,
      modelLabel: modelLabelFor(s.modelId),
      thinkingLevel: s.thinkingLevel,
      status: initialStatus,
      thinking: "",
      thinkingCollapsed: true,
      content: "",
    }));

  const initialRound1Seats = buildInitialSeats(payload.openingMode === "sequential" ? "pending" : "thinking");
  const turn = reactive<RoundtableTurnData>({
    roundId: `round-${Date.now()}`,
    status: "blind",
    openingMode: payload.openingMode,
    enablePeerReview: payload.enablePeerReview,
    enableSynthesis: payload.enableSynthesis,
    maxIterations: maxIter,
    stopOnConsensus: payload.stopOnConsensus,
    workflowInstructions: normalizedInstructions ?? null,
    completedIterations: 0,
    converged: false,
    currentIteration: 1,
    iterations: [
      {
        iteration: 1,
        consensusReached: false,
        seats: initialRound1Seats,
      },
    ],
    seats: initialRound1Seats,
    moderator: {
      modelId: payload.enableSynthesis ? payload.moderator.modelId : "",
      modelLabel: payload.enableSynthesis && payload.moderator.modelId
        ? modelLabelFor(payload.moderator.modelId)
        : undefined,
      thinkingLevel: payload.moderator.thinkingLevel,
      status: payload.enableSynthesis ? "pending" : "skipped",
      thinking: "",
      thinkingCollapsed: true,
      content: "",
    },
    steers: [],
    followUps: [],
  });

  // 按轮次编号定位或初始化独立席位快照，始终返回响应式代理并同步顶层 seats 为最新轮次。
  const ensureIteration = (iterationNum?: number): RoundtableIterationTurn => {
    const num = Math.max(1, Math.trunc(iterationNum ?? turn.currentIteration ?? 1));
    turn.iterations ??= [];
    if (!turn.iterations.some(it => it.iteration === num)) {
      turn.iterations.push({
        iteration: num,
        consensusReached: false,
        seats: buildInitialSeats("pending"),
      });
      turn.iterations.sort((a, b) => a.iteration - b.iteration);
    }
    const latest = turn.iterations[turn.iterations.length - 1];
    if (latest) {
      turn.seats = latest.seats;
    }
    return turn.iterations.find(it => it.iteration === num)!;
  };

  activeRoundId = turn.roundId;
  messages.value.push(userMsg, {
    id: `rt-${Date.now()}`,
    role: "roundtable",
    content: "",
    quotes: boundQuotes,
    roundtable: turn,
    createdAt: new Date().toISOString(),
  });
  scrollToBottom();

  streamController?.abort();
  streamController = new AbortController();
  streaming.value = true;
  activeStreamKind.value = "roundtable";

  try {
    const stream = scienceApi.streamRoundtable(
      {
        directory: props.directory,
        sessionId,
        prompt: payload.prompt,
        seats: payload.seats,
        moderator: payload.enableSynthesis ? payload.moderator : null,
        openingMode: payload.openingMode,
        enablePeerReview: payload.enablePeerReview,
        enableSynthesis: payload.enableSynthesis,
        maxIterations: maxIter,
        stopOnConsensus: payload.stopOnConsensus,
        workflowInstructions: normalizedInstructions ?? null,
        pinnedRefs: [...props.pinnedRefs],
        quotes: boundQuotes,
      },
      streamController.signal,
    );
    for await (const event of stream) {
      if (event.type === "session" && event.sessionId) {
        activeSessionId.value = event.sessionId;
      } else if (event.type === "roundStarted") {
        turn.roundId = event.roundId;
        activeRoundId = event.roundId;
        if (event.entryId) turn.entryId = event.entryId;
        if (event.openingMode) turn.openingMode = event.openingMode;
        if (typeof event.enablePeerReview === "boolean") turn.enablePeerReview = event.enablePeerReview;
        if (typeof event.enableSynthesis === "boolean") {
          turn.enableSynthesis = event.enableSynthesis;
          if (!event.enableSynthesis) turn.moderator.status = "skipped";
        }
        if (typeof event.maxIterations === "number" && event.maxIterations >= 1) {
          turn.maxIterations = event.maxIterations;
        }
        if (typeof event.stopOnConsensus === "boolean") turn.stopOnConsensus = event.stopOnConsensus;
      } else if (event.type === "stageChanged") {
        turn.status = event.stage;
        if (typeof event.maxIterations === "number" && event.maxIterations >= 1) {
          turn.maxIterations = event.maxIterations;
        }
        if (event.stage === "synthesis") {
          turn.moderator.status = "thinking";
        } else {
          const iterNum = Math.max(1, event.iteration ?? turn.currentIteration ?? 1);
          turn.currentIteration = iterNum;
          ensureIteration(iterNum);
        }
        scrollToBottom();
      } else if (event.type === "seatStatus") {
        const iter = ensureIteration(event.iteration);
        const seat = iter.seats.find(s => s.seatId === event.seatId);
        if (seat) {
          seat.status = event.status;
          if (event.error) seat.error = event.error;
        }
      } else if (event.type === "seatThinking") {
        const iter = ensureIteration(event.iteration);
        const seat = iter.seats.find(s => s.seatId === event.seatId);
        if (seat) {
          if (event.stage === "review") {
            seat.reviewThinking = event.content ?? `${seat.reviewThinking ?? ""}${event.delta ?? ""}`;
          } else {
            if (!event.done) seat.status = "thinking";
            seat.thinking = event.content ?? `${seat.thinking}${event.delta ?? ""}`;
          }
        }
      } else if (event.type === "seatText") {
        const iter = ensureIteration(event.iteration);
        const seat = iter.seats.find(s => s.seatId === event.seatId);
        if (seat) {
          if (event.stage === "review") {
            if (event.targetLabel) seat.reviewTargetLabel = event.targetLabel;
            seat.reviewContent = event.content ?? `${seat.reviewContent ?? ""}${event.delta ?? ""}`;
          } else {
            seat.status = event.done ? "done" : "streaming";
            seat.content = event.content ?? `${seat.content}${event.delta ?? ""}`;
          }
          scrollToBottom();
        }
      } else if (event.type === "seatVote") {
        const iter = ensureIteration(event.iteration);
        const seat = iter.seats.find(s => s.seatId === event.seatId);
        if (seat) {
          seat.vote = event.vote;
          seat.voteReason = event.reason ?? undefined;
          if (event.votes) seat.votes = event.votes;
        }
      } else if (event.type === "iterationCompleted") {
        const iter = ensureIteration(event.iteration);
        iter.consensusReached = event.consensusReached;
        turn.completedIterations = event.iteration;
        if (event.maxIterations >= 1) turn.maxIterations = event.maxIterations;
        if (event.consensusReached && !event.willContinue) {
          turn.converged = true;
        }
      } else if (event.type === "moderatorThinking") {
        turn.status = "synthesis";
        turn.moderator.status = "thinking";
        turn.moderator.thinking = event.content ?? `${turn.moderator.thinking}${event.delta ?? ""}`;
      } else if (event.type === "moderatorText") {
        turn.status = "synthesis";
        turn.moderator.status = event.done ? "done" : "streaming";
        turn.moderator.content = event.content ?? `${turn.moderator.content}${event.delta ?? ""}`;
        scrollToBottom();
      } else if (event.type === "moderatorStructured") {
        turn.moderator.consensus = event.consensus;
        turn.moderator.divergences = event.divergences;
        turn.moderator.openQuestions = event.openQuestions;
      } else if (event.type === "steerAccepted") {
        if (!turn.steers.some(st => st.id === event.id)) {
          turn.steers.push({
            id: event.id,
            content: event.content,
            targetSeatId: event.targetSeatId,
            targetSeatName: event.targetSeatName,
            createdAt: event.createdAt ?? new Date().toISOString(),
          });
        }
      } else if (event.type === "done") {
        if (event.entryId) turn.entryId = event.entryId;
        if (typeof event.completedIterations === "number") {
          turn.completedIterations = event.completedIterations;
        }
        if (typeof event.maxIterations === "number" && event.maxIterations >= 1) {
          turn.maxIterations = event.maxIterations;
        }
        if (typeof event.converged === "boolean") {
          turn.converged = event.converged;
        }
        turn.status = event.cancelled ? "cancelled" : "done";
        for (const iter of turn.iterations ?? []) {
          for (const s of iter.seats) {
            if (s.status === "pending" || s.status === "thinking" || s.status === "streaming") {
              s.status = event.cancelled ? "cancelled" : "done";
            }
          }
        }
        if (turn.enableSynthesis === false) {
          turn.moderator.status = "skipped";
        } else if (turn.moderator.status === "thinking" || turn.moderator.status === "streaming") {
          turn.moderator.status = event.cancelled ? "cancelled" : "done";
        }
      }
    }
    if (turn.status !== "cancelled" && turn.status !== "error") {
      turn.status = "done";
      if (turn.enableSynthesis === false) {
        turn.moderator.status = "skipped";
      }
    }
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") {
      turn.status = "cancelled";
      for (const iter of turn.iterations ?? []) {
        for (const s of iter.seats) {
          if (s.status === "pending" || s.status === "thinking" || s.status === "streaming") {
            s.status = "cancelled";
          }
        }
      }
      if (turn.enableSynthesis === false) {
        turn.moderator.status = "skipped";
      } else if (
        turn.moderator.status === "pending"
        || turn.moderator.status === "thinking"
        || turn.moderator.status === "streaming"
      ) {
        turn.moderator.status = "cancelled";
      }
    } else {
      turn.status = "error";
      turn.error = scienceErrorMessage(error, "圆桌研讨执行失败");
      for (const iter of turn.iterations ?? []) {
        for (const s of iter.seats) {
          if (s.status === "pending" || s.status === "thinking" || s.status === "streaming") {
            s.status = "error";
          }
        }
      }
      if (turn.enableSynthesis === false) {
        turn.moderator.status = "skipped";
      } else if (
        turn.moderator.status === "pending"
        || turn.moderator.status === "thinking"
        || turn.moderator.status === "streaming"
      ) {
        turn.moderator.status = "error";
      }
    }
  } finally {
    streaming.value = false;
    activeStreamKind.value = null;
    scrollToBottom();
    void refreshSessionSummaries(capturedDirectory);
  }
}

async function handleSteer(payload: { content: string; quotes?: ScienceQuote[]; targetSeatId?: string; targetSeatName?: string }) {
  if (!activeSessionId.value) return;
  try {
    const boundQuotes = payload.quotes?.length ? payload.quotes.map(q => ({ ...q })) : undefined;
    const res = await scienceApi.steerRoundtable({
      directory: props.directory,
      sessionId: activeSessionId.value,
      roundId: activeRoundId || undefined,
      content: payload.content,
      quotes: boundQuotes,
      targetSeatId: payload.targetSeatId,
      targetSeatName: payload.targetSeatName,
    });
    if (lastRoundtableRound.value && activeStreamKind.value === "roundtable") {
      lastRoundtableRound.value.steers.push({
        id: res.id || `steer-${Date.now()}`,
        content: payload.content,
        quotes: boundQuotes,
        targetSeatId: payload.targetSeatId,
        targetSeatName: payload.targetSeatName,
        createdAt: new Date().toISOString(),
      });
    }
    toast.success(payload.targetSeatName ? `已向 @${payload.targetSeatName} 发送定向插话` : "已发送全局插话");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "发送插话失败"));
  }
}

async function handleFollowUp(payload: { prompt: string; quotes?: ScienceQuote[]; targetSeatId: string; targetSeatName: string }) {
  const turn = lastRoundtableRound.value;
  if (!turn || !activeSessionId.value || streaming.value) return;
  const session = activeSession.value;
  const seat = turn.seats.find(s => s.seatId === payload.targetSeatId) ?? turn.seats[0];
  if (!seat) return;

  const boundQuotes = payload.quotes?.length ? payload.quotes.map(q => ({ ...q })) : undefined;
  const fu = reactive({
    id: `fu-${Date.now()}`,
    prompt: payload.prompt,
    quotes: boundQuotes,
    targetSeatId: payload.targetSeatId,
    targetSeatName: payload.targetSeatName,
    modelId: seat.modelId,
    thinkingLevel: seat.thinkingLevel,
    status: "streaming" as "streaming" | "done" | "error" | "cancelled",
    thinking: "",
    content: "",
    createdAt: new Date().toISOString(),
  });
  turn.followUps.push(fu);
  scrollToBottom();

  streamController?.abort();
  streamController = new AbortController();
  streaming.value = true;
  activeStreamKind.value = "roundtable";

  try {
    const stream = scienceApi.streamRoundtableFollowUp(
      {
        directory: props.directory,
        sessionId: activeSessionId.value,
        roundId: turn.roundId,
        targetSeatId: payload.targetSeatId,
        targetSeatName: payload.targetSeatName,
        prompt: payload.prompt,
        pinnedRefs: [...props.pinnedRefs],
        quotes: boundQuotes,
      },
      streamController.signal,
    );
    for await (const event of stream) {
      if (event.type === "followUpThinking" || event.type === "seatThinking") {
        fu.thinking = event.content ?? `${fu.thinking}${event.delta ?? ""}`;
      } else if (event.type === "followUpText" || event.type === "seatText") {
        fu.content = event.content ?? `${fu.content}${event.delta ?? ""}`;
        scrollToBottom();
      } else if (event.type === "done") {
        fu.status = event.cancelled ? "cancelled" : "done";
        if (!event.cancelled) markSessionActive(session);
      }
    }
    if (fu.status === "streaming") fu.status = "done";
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") fu.status = "cancelled";
    else {
      fu.status = "error";
      toast.error(scienceErrorMessage(error, "席位续答失败"));
    }
  } finally {
    streaming.value = false;
    activeStreamKind.value = null;
  }
}

function clearPendingApprovals(fallbackStatus: "interrupted" | "error" = "interrupted") {
  for (const msg of messages.value) {
    if (!msg.tools?.length) continue;
    for (const tool of msg.tools) {
      if (tool.approval || tool.status === "awaitingApproval") {
        tool.approval = undefined;
        if (tool.status === "awaitingApproval") {
          tool.status = fallbackStatus;
        }
      }
    }
  }
}

function approvalOptions(request: ScienceChatApprovalRequest): string[] {
  return request.options?.length ? request.options : ["允许", "本轮都允许", "拒绝"];
}

async function submitToolApproval(tool: ScienceToolCall, choice: string) {
  const approval = tool.approval;
  if (!approval || approval.submitting || !activeSessionId.value) return;
  approval.submitting = choice;
  // 同一工具调用可能紧接着推来第二张卡（如浏览器外传确认，toolCallId 相同），只清掉本次作答的这张。
  try {
    await answerScienceChatApproval({
      directory: props.directory,
      sessionId: activeSessionId.value,
      toolCallId: approval.toolCallId,
      answer: choice,
    });
    if (tool.approval === approval) {
      tool.approval = undefined;
      tool.status = choice === "拒绝" ? "error" : "running";
      singleStreamPhase.value = choice === "拒绝" ? "thinking" : "tool";
    }
  } catch (error) {
    toast.error(scienceErrorMessage(error, "提交工具授权失败"));
    if (tool.approval === approval) {
      tool.approval = undefined;
      tool.status = "error";
    }
  }
}

function stopActiveStream() {
  clearPendingApprovals();
  if (!streaming.value) return;
  const kind = activeStreamKind.value;
  streamController?.abort();
  if (activeSessionId.value) {
    if (kind === "roundtable") {
      void scienceApi.stopRoundtable(props.directory, activeSessionId.value, activeRoundId || undefined).catch(() => {});
    } else {
      void scienceApi.stopChat(props.directory, activeSessionId.value).catch(() => {});
    }
  }
}

function onMentionSeat(seat: RoundtableSeatState) {
  composerRef.value?.fillSeatMention(seat.roleName);
}

function openSaveCardModal(payload: {
  title: string;
  content: string;
  entryId?: string;
  seats?: RoundtableSeatMeta[];
  voteSummary?: string;
  paperSlugs?: string[];
  linkSession?: boolean;
}) {
  saveCardDraft.title = payload.title;
  saveCardDraft.content = payload.content;
  saveCardDraft.entryId = payload.entryId;
  saveCardDraft.seats = payload.seats;
  saveCardDraft.voteSummary = payload.voteSummary;
  saveCardDraft.paperSlugs = payload.paperSlugs;
  saveCardDraft.linkSession = payload.linkSession ?? true;
  saveCardOpen.value = true;
}

async function confirmSaveCard() {
  if (!saveCardDraft.title.trim() || savingCard.value) return;
  savingCard.value = true;
  try {
    const paperSlugs = saveCardDraft.paperSlugs ?? props.pinnedRefs
      .filter(item => item.kind === "paper")
      .map(item => item.slug || item.id);
    const res = await scienceApi.saveKnowledgeCard({
      directory: props.directory,
      title: saveCardDraft.title.trim(),
      content: saveCardDraft.content,
      sessionId: saveCardDraft.linkSession ? activeSessionId.value || undefined : undefined,
      entryId: saveCardDraft.entryId,
      seats: saveCardDraft.seats,
      voteSummary: saveCardDraft.voteSummary,
      paperSlugs: paperSlugs.length ? paperSlugs : undefined,
    });
    saveCardOpen.value = false;
    toast.success(`已沉淀知识卡「${res.item.title}」`);
    emit("treeRefresh");
    emit("cardSaved", res.item);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "沉淀知识卡失败"));
  } finally {
    savingCard.value = false;
  }
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);

async function copyContent(text: string) {
  try {
    if (isLinux && writeClipboardText) await writeClipboardText(text);
    else await navigator.clipboard.writeText(text);
    toast.success("已复制");
  } catch {
    toast.error("复制失败");
  }
}

// 受控浏览器来自宿主内置工具，卡片上给出可读名称与动作；科研工具沿用工具名。
function toolDisplayName(tool: ScienceToolCall): string {
  if (tool.name !== "browser") return tool.name;
  const action = readScienceToolString(tool.args, "action");
  return action ? `网页浏览器 · ${action}` : "网页浏览器";
}

function toolStateLabel(status: ScienceToolCall["status"]): string {
  if (status === "running") return "运行中";
  if (status === "awaitingApproval") return "等待授权";
  if (status === "success") return "已完成";
  if (status === "interrupted") return "已中断";
  return "失败";
}

function readScienceToolString(args: unknown, key: string): string {
  if (!args || typeof args !== "object") return "";
  const value = (args as Record<string, unknown>)[key];
  return typeof value === "string" ? value.replace(/\s+/g, " ").trim() : "";
}

function scienceImageGenStatus(tool: ScienceToolCall): string {
  if (tool.name === "runScienceFigure") {
    const action = readScienceToolString(tool.args, "action");
    const hint = readScienceToolString(tool.args, "title") || readScienceToolString(tool.args, "figId");
    const base = action === "rollback" ? "正在回滚重绘科研图表" : "正在绘制科研图表";
    if (!hint) return base;
    const short = hint.length > 24 ? `${hint.slice(0, 24)}…` : hint;
    return `${base} · ${short}`;
  }
  const prompt = readScienceToolString(tool.args, "prompt");
  if (!prompt) return "正在生成图片";
  const short = prompt.length > 28 ? `${prompt.slice(0, 28)}…` : prompt;
  return `正在生成图片 · ${short}`;
}

function scienceImageGenAspectRatio(tool: ScienceToolCall): string | number {
  for (const key of ["ratio", "aspectRatio", "aspect_ratio", "size"]) {
    const raw = readScienceToolString(tool.args, key);
    if (raw) return raw;
  }
  return tool.name === "runScienceFigure" ? 4 / 3 : 1;
}

function formatToolPayload(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

function extractQuotedPaperSlugs(quotes?: readonly ScienceQuote[]): string[] | undefined {
  if (!quotes?.length) return undefined;
  const fromQuotes = quotes.map(q => q.paperSlug).filter((s): s is string => Boolean(s));
  const fromPinned = props.pinnedRefs.filter(item => item.kind === "paper").map(item => item.slug || item.id);
  const merged = [...new Set([...fromQuotes, ...fromPinned])];
  return merged.length ? merged : undefined;
}

function quoteAssistantReply(msg: ScienceChatMessage) {
  const { text, truncated } = normalizeQuoteText(msg.content);
  if (!text) return;
  const title = msg.modelLabel || (msg.modelId ? modelLabelFor(msg.modelId) : "学术助手");
  composerRef.value?.attachQuote({
    text,
    kind: "reply",
    title,
    sourceMessageId: msg.id,
    truncated: truncated || undefined,
  });
}

function locateQuote(quote: ScienceQuote) {
  if (quote.kind === "reply" && quote.sourceMessageId) {
    const viewport = scrollViewportRef.value;
    const target = viewport?.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(quote.sourceMessageId)}"]`);
    if (target) {
      const reduce = typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      target.scrollIntoView({ behavior: reduce ? "auto" : "smooth", block: "center" });
      flashMessageId.value = quote.sourceMessageId;
      if (flashTimer) clearTimeout(flashTimer);
      flashTimer = setTimeout(() => {
        flashMessageId.value = undefined;
      }, 1600);
      return;
    }
  }
  emit("openQuote", quote);
}

function quoteSelection(quote: ScienceQuote, options?: { focus?: boolean }) {
  return composerRef.value?.attachQuote(quote, undefined, options);
}

function quickAskQuote(quote: ScienceQuote, action: keyof typeof quoteActionPrompts) {
  if (composerRef.value?.sendQuickQuote(quote, quoteActionPrompts[action])) return;
  toast.info(streaming.value ? "当前回复仍在生成，已把引用放进输入框" : "请先选择模型，已把引用放进输入框");
}

// 划词存卡：文献来源写入 citedPapers；只有引自对话回复时才关联当前会话。
function saveQuoteAsCard(quote: ScienceQuote) {
  openSaveCardModal({
    title: `${quoteSourceLabel(quote)}摘录`.slice(0, 100),
    content: quoteMarkdown(quote),
    paperSlugs: quote.paperSlug ? [quote.paperSlug] : quote.kind === "reply" ? undefined : [],
    linkSession: quote.kind === "reply",
  });
}

function sendQuickSinglePrompt(prompt: string): boolean {
  const ok = composerRef.value?.sendQuickSingle(prompt) ?? false;
  if (!ok) {
    toast.info(streaming.value ? "当前回复仍在生成，已把改写请求填入输入框" : "请先选择单模型，已把改写请求填入输入框");
  }
  return ok;
}

function sendQuickRoundtablePrompt(prompt: string): boolean {
  const ok = composerRef.value?.sendQuickRoundtable(prompt) ?? false;
  if (!ok) {
    toast.info(streaming.value ? "当前回合仍在运行，已把挑刺请求填入输入框" : "请先配置至少 2 个圆桌席位，已把挑刺请求填入输入框");
  }
  return ok;
}

defineExpose({
  activeSessionId,
  isStreaming: () => streaming.value,
  stopStream: stopActiveStream,
  createNewSession,
  quoteSelection,
  quickAskQuote,
  saveQuoteAsCard,
  sendQuickSinglePrompt,
  sendQuickRoundtablePrompt,
});
</script>

<style scoped lang="scss">
.centerStage {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-width: 0;
  height: 100%;
  min-height: 0;
  color: var(--uiTextPrimary);

  .stageTopBar {
    container-type: inline-size;
    container-name: stageTopBar;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace6) var(--uiSpace8);
    flex-shrink: 0;
    width: 100%;
    min-height: 44px;
    margin: 0;
    padding: var(--uiSpace8) var(--uiSpace12) var(--uiSpace4);
    box-sizing: border-box;
    background: transparent;
    -webkit-user-select: none;
    user-select: none;
    transition:
      padding-left var(--uiDurationFold) var(--uiEaseOutExpo),
      padding-right var(--uiDurationFold) var(--uiEaseOutExpo);

    &.reserveLeft {
      padding-left: calc(var(--workspaceToggleInset, var(--uiSpace10)) + 28px + var(--uiSpace6));
    }

    &.reserveRight {
      padding-right: calc(var(--workspaceToggleInset, var(--uiSpace10)) + 28px + var(--uiSpace6));
    }

    .barLeft,
    .barRight {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      max-width: 100%;
    }

    .barLeft {
      flex: 1 1 auto;
    }

    .barRight {
      flex-shrink: 0;
      margin-left: auto;
    }

    .sessionSelect {
      flex: 0 1 200px;
      width: auto;
      min-width: 96px;
      max-width: 248px;
    }

    .barIconBtn {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 28px;
      height: 28px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:active:not(:disabled) { transform: scale(0.94); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }

      &.danger {
        &:hover:not(:disabled),
        &:focus-visible {
          background: var(--uiDangerTint);
          color: var(--uiDangerIcon);
        }
      }
    }

    .archivedEntryBtn {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      flex-shrink: 0;
      height: 24px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-family: inherit;
      font-size: var(--uiFontCaption);
      font-weight: 500;
      line-height: 1;
      cursor: pointer;
      -webkit-user-select: none;
      user-select: none;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &:active:not(:disabled) {
        transform: scale(0.96);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }

      .archivedEntryCount {
        font-variant-numeric: tabular-nums;
      }
    }

    .pinnedCountPill {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      flex-shrink: 0;
      height: 24px;
      padding: 0 var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: 1;
      white-space: nowrap;

      &.active {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
        font-weight: 500;
      }
    }

    @container stageTopBar (max-width: 520px) {
      .pinnedCountPill {
        padding: 0 var(--uiSpace6);

        .pinnedLabel {
          display: none;
        }
      }
    }
  }

  .streamStage {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    min-height: 0;
  }

  .streamViewport {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace16) var(--uiSpace12) var(--uiSpace24);
    -webkit-mask-image: linear-gradient(
      to bottom,
      transparent 0,
      #000 14px,
      #000 calc(100% - 14px),
      transparent 100%
    );
    mask-image: linear-gradient(
      to bottom,
      transparent 0,
      #000 14px,
      #000 calc(100% - 14px),
      transparent 100%
    );

    &.withLocator {
      padding-left: var(--uiSpace32);
    }

    // 窄宽度：不分屏时按视口，分屏时按所在分区宽度（docs/moduleSplitDesign.md §4.3）；无悬停设备照旧按媒体查询。
    @media (max-width: 640px) {
      :where(:root:not(.moduleSplit)) &.withLocator {
        padding-left: var(--uiSpace12);
      }
    }
    @container codaPane (max-width: 640px) {
      &.withLocator {
        padding-left: var(--uiSpace12);
      }
    }
    @media (hover: none) {
      &.withLocator {
        padding-left: var(--uiSpace12);
      }
    }
  }

  .streamEmpty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    min-height: 60%;
    padding: var(--uiSpace32) var(--uiSpace16);
    text-align: center;

    .emptyBadge {
      display: grid;
      place-items: center;
      width: 56px;
      height: 56px;
      margin-bottom: var(--uiSpace12);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
    }

    .emptyHeading {
      margin: 0 0 var(--uiSpace6);
      font-size: var(--uiFontTitleSm);
      font-weight: 600;
    }

    .emptyText {
      max-width: 480px;
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }

  .messagesColumn {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace20);
    width: min(100%, 760px);
    margin: 0 auto;

    .messageItem {
      display: flex;
      flex-direction: column;
      border-radius: var(--uiRadiusMd);
      transition: background-color var(--uiDurationNormal) var(--uiEaseStandard);

      // 跳转定位的消息短暂铺一层品牌淡底，不画描边环（规则 3、D15）。
      &.flashTarget {
        background: var(--uiBrandTint);
      }

      &.user {
        align-items: flex-end;
      }

      .userBubble {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        max-width: 82%;
        padding: var(--uiSpace10) var(--uiSpace16);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillDefault);

        .msgPinnedTags {
          display: flex;
          flex-wrap: wrap;
          gap: var(--uiSpace4);

          .msgPinnedTag {
            padding: 0 var(--uiSpace6);
            border-radius: var(--uiRadiusFull);
            background: var(--uiBgElevated);
            color: var(--uiBrandText);
            font-size: var(--uiFontCaption);
          }
        }

        .userText {
          font-size: var(--uiFontBody);
          line-height: var(--uiLineBody);
          white-space: pre-wrap;
          overflow-wrap: anywhere;
        }

        .userBoundQuotes {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace6);
          margin-top: var(--uiSpace2);

          .userBoundQuoteItem {
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace4);
            padding: var(--uiSpace6) var(--uiSpace10);
            border-radius: var(--uiRadiusSm);
            background: var(--uiBgElevated);
            box-shadow: none;

            .userBoundQuoteSource {
              display: flex;
              flex-direction: column;
              gap: 2px;
              width: 100%;
              padding: 0 0 0 var(--uiSpace8);
              border: 0;
              border-left: 2px solid var(--uiBorderControl);
              background: transparent;
              color: var(--uiTextPrimary);
              text-align: left;
              cursor: pointer;
              transition:
                opacity var(--uiDurationFast) var(--uiEaseStandard),
                transform var(--uiDurationInstant) var(--uiEaseStandard);

              &:hover { opacity: 0.85; }
              &:active { transform: scale(0.99); }

              .quoteCardHead {
                display: flex;
                align-items: center;
                gap: var(--uiSpace6);
                color: var(--uiBrandText);
                font-size: var(--uiFontCaption);
                font-weight: 500;

                .quoteNum {
                  padding: 0 var(--uiSpace4);
                  border-radius: var(--uiRadiusFull);
                  background: var(--uiBrandTint);
                }

                .quoteInlineIcon { flex-shrink: 0; }

                .quoteSourceName {
                  flex: 1;
                  min-width: 0;
                  overflow: hidden;
                  text-overflow: ellipsis;
                  white-space: nowrap;
                }

                .quoteJumpIcon { flex-shrink: 0; opacity: 0.75; }
              }

              .quoteCardBody {
                display: -webkit-box;
                overflow: hidden;
                color: var(--uiTextSecondary);
                font-family: var(--uiFontSerif);
                font-size: var(--uiFontBodySm);
                line-height: var(--uiLineBodySm);
                -webkit-box-orient: vertical;
                -webkit-line-clamp: 2;
              }
            }

            .userBoundQuoteComment {
              display: flex;
              align-items: flex-start;
              gap: var(--uiSpace6);
              padding-top: var(--uiSpace4);
              border-top: 1px solid var(--uiBorderSubtle);
              color: var(--uiTextPrimary);
              font-size: var(--uiFontBodySm);
              line-height: var(--uiLineBodySm);

              .commentArrow {
                flex-shrink: 0;
                margin-top: 3px;
                color: var(--uiBrandText);
              }

              .commentBody {
                flex: 1;
                min-width: 0;
                white-space: pre-wrap;
                overflow-wrap: anywhere;
              }
            }
          }
        }

        .userQuote {
          max-height: calc(var(--uiLineBodySm) * 8);
          margin: 0;
          padding: var(--uiSpace2) var(--uiSpace10);
          overflow-y: auto;
          border-left: 2px solid var(--uiBorderControl);
          color: var(--uiTextSecondary);
          font-family: var(--uiFontSerif);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          white-space: pre-wrap;
          overflow-wrap: anywhere;
        }
      }

      .assistantCard {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace12);
        width: 100%;
        box-sizing: border-box;
        padding: var(--uiSpace16) var(--uiSpace20);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);
        box-shadow: none;

        .assistantHead {
          display: flex;
          flex-wrap: wrap;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace8);

          .modelIdentity {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace6);

            .modelLabel {
              font-size: var(--uiFontBodySm);
              font-weight: 600;
            }

            .thinkingBadge {
              padding: 0 var(--uiSpace6);
              border-radius: var(--uiRadiusFull);
              background: var(--uiFillSubtle);
              color: var(--uiTextTertiary);
              font-size: var(--uiFontCaption);
            }
          }

          .msgActions {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace4);
            opacity: 0.72;
            transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
          }
        }

        &:hover .assistantHead .msgActions,
        &:focus-within .assistantHead .msgActions {
          opacity: 1;
        }

        .replyBoundQuotes {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace6);
          padding: var(--uiSpace8) var(--uiSpace10);
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillSubtle);

          .boundTitle {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace4);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            font-weight: 500;
          }

          .boundQuoteList {
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace4);
          }

          .boundQuoteCard {
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace2);
            width: 100%;
            padding: var(--uiSpace6) var(--uiSpace8);
            border: 0;
            border-left: 2px solid var(--uiBorderControl);
            border-radius: var(--uiRadiusSm);
            background: var(--uiBgElevated);
            box-shadow: none;
            color: var(--uiTextPrimary);
            font-size: var(--uiFontCaption);
            text-align: left;
            cursor: pointer;
            transition:
              background-color var(--uiDurationFast) var(--uiEaseStandard),
              color var(--uiDurationFast) var(--uiEaseStandard),
              transform var(--uiDurationInstant) var(--uiEaseStandard);

            &:hover { background: var(--uiBrandTint); }
            &:active { transform: scale(0.99); }

            .boundCardTop {
              display: flex;
              align-items: center;
              gap: var(--uiSpace4);
              min-width: 0;
            }

            .pillIdx {
              flex-shrink: 0;
              font-weight: 600;
              color: var(--uiBrandText);
            }

            .pillSource {
              flex-shrink: 0;
              font-weight: 500;
              color: var(--uiBrandText);
              white-space: nowrap;
            }

            .pillExcerpt {
              flex: 1;
              min-width: 0;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
              color: var(--uiTextSecondary);
            }

            .pillArrow {
              flex-shrink: 0;
              color: var(--uiTextTertiary);
              opacity: 0.75;
            }

            .boundCardComment {
              display: flex;
              align-items: flex-start;
              gap: var(--uiSpace4);
              color: var(--uiTextPrimary);
              font-size: var(--uiFontBodySm);
              line-height: var(--uiLineBodySm);

              .commentArrow {
                flex-shrink: 0;
                margin-top: 3px;
                color: var(--uiBrandText);
              }

              .commentText {
                display: -webkit-box;
                flex: 1;
                min-width: 0;
                overflow: hidden;
                -webkit-box-orient: vertical;
                -webkit-line-clamp: 2;
              }
            }
          }
        }

        .thinkingBlock {
          padding: var(--uiSpace6) var(--uiSpace8);
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillSubtle);

          .thinkingToggle {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace4);
            padding: 0;
            border: 0;
            background: transparent;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            cursor: pointer;
          }

          .thinkingBody {
            margin-top: var(--uiSpace6);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontLabel);
          }
        }

        .scienceTrajectory {
          margin: var(--uiSpace2) 0;
        }

        .scienceStepThinking {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineBodySm);
        }

        .scienceImageGenCard {
          margin: var(--uiSpace2) 0;
        }

        .toolDetailBox {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace4);
          margin-top: var(--uiSpace4);

          .toolPre {
            margin: 0;
            max-height: 180px;
            overflow: auto;
            padding: var(--uiSpace6);
            border-radius: var(--uiRadiusSm);
            background: var(--uiBgCanvas);
            font-family: var(--uiFontMono);
            font-size: var(--uiFontCaption);
            white-space: pre-wrap;
            overflow-wrap: anywhere;
          }
        }

        .toolApprovalCard {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace8);
          padding: var(--uiSpace10) var(--uiSpace12);
          border-radius: var(--uiRadiusMd);
          background: var(--uiFillSubtle);
          box-shadow: none;

          .approvalHeader {
            display: flex;
            align-items: flex-start;
            gap: var(--uiSpace8);
            color: var(--uiTextPrimary);
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);

            .approvalShield {
              flex-shrink: 0;
              margin-top: 2px;
              color: var(--uiBrandText);
            }

            .approvalBody {
              display: flex;
              flex-direction: column;
              gap: var(--uiSpace2);
              min-width: 0;

              .approvalTitle {
                font-size: var(--uiFontCaption);
                font-weight: 600;
                color: var(--uiTextSecondary);
              }

              .approvalQuestion {
                overflow-wrap: anywhere;
              }
            }
          }

          .approvalActions {
            display: flex;
            flex-wrap: wrap;
            gap: var(--uiSpace8);
          }
        }

        .toolCallsList {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace6);

          .toolStatusRow {
            padding: var(--uiSpace4) var(--uiSpace8);
            border-radius: var(--uiRadiusSm);
            background: var(--uiFillSubtle);
            font-size: var(--uiFontLabel);

            .toolSummary {
              display: flex;
              align-items: center;
              gap: var(--uiSpace6);
              cursor: pointer;
              color: var(--uiTextSecondary);

              .toolName { font-weight: 600; color: var(--uiTextPrimary); }
              .toolState { margin-left: auto; font-size: var(--uiFontCaption); }
              .approvalIcon { color: var(--uiBrandText); }
              .errIcon { color: var(--uiDangerIcon); }
            }
          }
        }

        .assistantBody {
          min-width: 0;
          font-size: var(--uiFontProse);
          line-height: var(--uiLineProse);
          text-wrap: pretty;
          text-autospace: normal;

          :deep(h1),
          :deep(h2) {
            font-family: var(--uiFontSerif);
            font-weight: 600;
            letter-spacing: -0.012em;
            margin: var(--uiSpace16) 0 var(--uiSpace8);
          }

          :deep(h1) { font-size: var(--uiFontHeading); line-height: var(--uiLineHeading); }
          :deep(h2) { font-size: var(--uiFontTitle); line-height: var(--uiLineTitle); }

          :deep(h3),
          :deep(h4) {
            font-size: var(--uiFontTitleSm);
            line-height: var(--uiLineTitleSm);
            font-weight: 600;
            margin: var(--uiSpace12) 0 var(--uiSpace6);
          }

          :deep(blockquote) {
            margin: var(--uiSpace12) 0;
            padding: var(--uiSpace6) var(--uiSpace12);
            border-left: 2px solid var(--uiBorderControl);
            color: var(--uiTextSecondary);
            font-family: var(--uiFontSerif);
            font-size: var(--uiFontBody);
            line-height: var(--uiLineBody);
          }

          :deep([data-stream-markdown="table-wrapper"]) {
            position: relative;
            display: flex;
            flex-direction: column;
            align-items: stretch;
            gap: var(--uiSpace6);
            width: 100%;
            max-width: 100%;
          }

          :deep([data-stream-markdown="table-wrapper"] > [data-stream-markdown="table-controls"]) {
            position: sticky;
            top: var(--uiSpace8);
            z-index: 3;
            align-self: flex-end;
            width: auto;
            padding: var(--uiSpace2) var(--uiSpace4);
            border-radius: var(--uiRadiusFull);
            background: var(--uiMaterialGlass);
            -webkit-backdrop-filter: blur(12px) saturate(160%);
            backdrop-filter: blur(12px) saturate(160%);
            box-shadow: var(--uiShadowFloat);
          }

          :deep([data-stream-markdown="table-inner-wrapper"]) {
            width: 100%;
            max-width: 100%;
            max-height: min(56cqh, 440px);
            overflow-x: auto;
            overflow-y: auto;
            border-radius: var(--uiRadiusSm);
          }

          :deep(table) {
            width: max-content;
            min-width: 100%;
            border-collapse: collapse;
            margin: 0;
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);
          }

          :deep(th) {
            position: sticky;
            top: 0;
            z-index: 1;
            white-space: nowrap;
            padding: var(--uiSpace8) var(--uiSpace10);
            border-bottom: 1.5px solid var(--uiBorderDefault);
            background: linear-gradient(var(--uiFillSubtle), var(--uiFillSubtle)), var(--uiBgSurface);
            color: var(--uiTextSecondary);
            font-weight: 600;
            text-align: left;
          }

          :deep(td) {
            min-width: 120px;
            max-width: 320px;
            padding: var(--uiSpace8) var(--uiSpace10);
            border-bottom: 1px solid var(--uiBorderSubtle);
            white-space: normal;
            word-break: break-word;
            vertical-align: top;
          }

          :deep(th:first-child),
          :deep(td:first-child) {
            min-width: 44px;
          }
        }

        .thinkingPulse {
          display: inline-flex;
          align-items: center;
          // §9.4 思考光点（8px 实心点 + 32px 光云，与输入浮岛光云同一呼吸）。
          gap: var(--uiSpace10);
          padding: var(--uiSpace6) 0 var(--uiSpace6) 2px;

          .pulseLabel {
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);
            color: var(--uiTextTertiary);
            background: linear-gradient(
              90deg,
              var(--uiTextTertiary) 0%,
              var(--uiTextPrimary) 50%,
              var(--uiTextTertiary) 100%
            );
            background-size: 200% 100%;
            -webkit-background-clip: text;
            background-clip: text;
            -webkit-text-fill-color: transparent;
            animation: scienceShimmer var(--uiDurationShimmer) linear infinite;
          }
        }

        .errorBlock {
          padding: var(--uiSpace6) var(--uiSpace12);
          border-radius: var(--uiRadiusSm);
          background: var(--uiDangerTint);
          color: var(--uiDangerText);
          font-size: var(--uiFontLabel);
        }

        .cancelledNote {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
        }
      }
    }
  }
}

.archivedSessionList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  max-height: 360px;
  overflow-y: auto;

  .archivedSessionRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace6) var(--uiSpace8);
    border-radius: var(--uiRadiusMd);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &.selected {
      background: var(--uiFillSubtle);
    }

    &:hover,
    &:focus-within {
      background: var(--uiFillDefault);
    }

    .archivedSessionMain {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;
      padding: var(--uiSpace2) 0;
      border: 0;
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      text-align: left;
      cursor: pointer;
      -webkit-user-select: none;
      user-select: none;

      &:focus-visible {
        outline: none;
      }

      .archivedRowIcon {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
      }

      .archivedRowMeta {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: 2px;
        min-width: 0;

        .archivedRowTitle {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          font-size: var(--uiFontBodySm);
          font-weight: 500;
          line-height: var(--uiLineBodySm);
        }

        .archivedRowSub {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-variant-numeric: tabular-nums;
        }
      }
    }
    .archivedRowActions {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      flex-shrink: 0;
    }
  }
}

.archivedSessionEmpty {
  margin: var(--uiSpace16) 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontBodySm);
  text-align: center;
}

.saveCardForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  text-align: left;

  .fieldLabel {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
  }
}

.tabularNums { font-variant-numeric: tabular-nums; }

.spin { animation: scienceSpin 1s linear infinite; }
@keyframes scienceSpin { to { transform: rotate(360deg); } }
@keyframes scienceShimmer {
  0% { background-position: 100% 0; }
  100% { background-position: -100% 0; }
}
@media (prefers-reduced-motion: reduce) {
  .spin,
  .thinkingPulse .pulseLabel {
    animation: none;
  }

  .stageTopBar,
  .userBoundQuoteSource,
  .boundQuoteCard,
  .archivedEntryBtn,
  .archivedSessionList .archivedSessionRow {
    transition: none;
  }

  .thinkingPulse .pulseLabel {
    background: none;
    -webkit-text-fill-color: currentColor;
  }
}
</style>
