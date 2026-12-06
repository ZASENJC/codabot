<template>
  <div
    ref="messageInputRef"
    class="messageInput"
    :aria-busy="modelSaving || undefined"
    :class="{
      compact,
      harnessSurface,
      harnessExpanded: harnessSurface && harnessExpanded,
      harnessCollapsed: harnessSurface && !harnessExpanded,
      harnessOverflowVisible: harnessSurface && harnessOverflowVisible,
      mobileChat,
      draggingAttachments,
      voiceActive,
    }"
    @pointerdown="onHarnessPointerDown"
    @focusin="onHarnessFocusIn"
    @focusout="onHarnessFocusOut"
    @dragenter.capture="dragEnterAttachments"
    @dragover.capture="dragOverAttachments"
    @dragleave.capture="dragLeaveAttachments"
    @drop.capture="dropAttachments">
    <span
      v-if="harnessSurface"
      class="harnessGlowField"
      :class="{ isSweeping: harnessIntroPhase === 'sweeping', isResting: harnessIntroPhase === 'resting' }"
      :style="harnessSweepStyle"
      aria-hidden="true">
      <span class="harnessGlowRestLayer">
        <span class="glowCloud cloudLeft" />
        <span class="glowCloud cloudMidLeft" />
        <span class="glowCloud cloudMidRight" />
        <span class="glowCloud cloudRight" />
        <span class="glowCloud cloudDrift" />
      </span>
      <span v-if="harnessIntroPhase === 'sweeping'" class="harnessGlowTrack">
        <span class="sweepOrb sweepOrbRight" />
        <span class="sweepOrb sweepOrbLeft" />
        <span class="sweepOrb sweepTrail sweepTrailRight" />
        <span class="sweepOrb sweepTrail sweepTrailLeft" />
      </span>
    </span>
    <div :class="harnessSurface ? 'harnessCardShell' : 'composerPassThrough'">
      <div v-if="draggingAttachments" class="attachmentDropHint" role="status">
        <icon-paperclip :size="20" aria-hidden="true" />
        <span>松开添加附件</span>
        <small>图片、视频、文档或代码文件</small>
      </div>
      <div v-if="editingId" class="editingBanner"><span>编辑消息</span><actionButton compactTouch :disabled="busy || voiceActive" @click="cancelEdit">取消</actionButton></div>
      <div v-if="directName" class="editingBanner"><span>只对 @{{ directName }} 说，其他成员不回应</span><actionButton compactTouch :disabled="busy || voiceActive" @click="emit('clearDirect')">取消</actionButton></div>
      <div
        v-if="!compact && !harnessSurface"
        class="senderResizeHandle"
        role="separator"
        aria-orientation="horizontal"
        aria-label="调整输入框高度"
        aria-valuemin="44"
        :aria-valuemax="senderMaxHeight"
        :aria-valuenow="senderHeight"
        tabindex="0"
        title="拖动调整输入框高度"
        @focus="senderHeight = sender?.chatElement.rollBox.clientHeight ?? 44"
        @pointerdown="startSenderResize"
        @pointermove="moveSenderResize"
        @pointerup="stopSenderResize"
        @pointercancel="stopSenderResize"
        @lostpointercapture="stopSenderResize"
        @keydown.up.prevent="setSenderHeight((sender?.chatElement.rollBox.clientHeight ?? 44) + 16)"
        @keydown.down.prevent="setSenderHeight((sender?.chatElement.rollBox.clientHeight ?? 44) - 16)" />
      <div v-if="mobileChat" class="mobileModelBar">
        <modelPopover v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" v-model:contextLimit="contextLimit" v-model:outputLimit="outputLimit" circle limits :active="active" :disabled="modelDisabled" :fallback="botLastModel" @picked="emit('modelPicked', $event)" />
        <thinkingSlider
          v-if="showThinkingSlider"
          v-model="reasoningEffort"
          :levels="thinkingLevelsForModel"
          :active="active"
          :disabled="thinkingDisabled"
          variant="mobile"
          @commit="commitThinkingEffort" />
      </div>
      <attachmentList v-if="draftAttachments.length" class="draftAttachments" :attachments="draftAttachments" :directory="directory" removable restorable :disabled="attachmentLocked" @remove="draftAttachments.splice($event, 1)" @restore="restoreTextAttachment" />
      <div class="senderBody">
        <actionButton v-if="mobileChat" class="mobileAddButton" iconOnly compactTouch aria-label="添加附件" :disabled="attachmentLocked" @pointerdown.prevent @click="attachmentInput?.click()">
          <icon-plus :size="23" aria-hidden="true" />
        </actionButton>
        <div v-else-if="compact" class="modelSlot"><modelPopover v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" v-model:contextLimit="contextLimit" v-model:outputLimit="outputLimit" compact limits hideEffortBadge :active="active" :disabled="modelDisabled" :fallback="botLastModel" @picked="emit('modelPicked', $event)" /></div>
        <div class="senderInput" @pointerdown.capture="armVoiceInput" @contextmenu="voiceActive && $event.preventDefault()" @dragstart="voiceActive && $event.preventDefault()">
          <div ref="senderElement" class="senderEditor" @keydown.capture="handleSenderKeydown" @focusin="handleEditorFocus" @click="handleEditorClick"></div>
          <div v-if="voiceActive" class="voiceOverlay" :class="{ hasTranscript: !!voiceText }" role="status" aria-live="polite">
            <div class="voiceFeedback">
              <span class="voiceWave" aria-hidden="true"><span v-for="(level, index) in voiceWave" :key="index" :style="{ transform: `scaleY(${level})` }" /></span>
              <span class="voiceHint">{{ voiceState === 'starting' ? '正在启动语音识别…' : voiceState === 'listening' ? '开始说话，松开结束' : '正在识别…' }}</span>
            </div>
            <div v-if="voiceText" class="voiceTranscript"><span>{{ voiceText }}</span></div>
          </div>
        </div>
        <mentionMenu
          v-if="harnessSurface && scope.kind === 'project'"
          ref="mentionMenuRef"
          hideTrigger
          :directory="directory"
          :active="active"
          :disabled="locked || !directory"
          :query="mentionQuery"
          :editor="senderElement"
          :currentCanvasId="createCanvasContext?.()?.id"
          @open="captureMentionPosition"
          @select="insertMentions"
          @dismiss="mentionQuery = undefined" />
        <skillMenu
          v-if="harnessSurface && scope.kind === 'project'"
          ref="skillMenuRef"
          hideTrigger
          :directory="directory"
          :active="active"
          :disabled="locked || !directory"
          :query="skillQuery"
          :editor="senderElement"
          @select="selectSkill"
          @dismiss="skillQuery = undefined" />
        <div
          class="senderActionsShell"
          :class="{ harnessActionsDrawer: harnessSurface }"
          :inert="harnessSurface && !harnessExpanded ? true : undefined"
          :aria-hidden="harnessSurface && !harnessExpanded ? 'true' : undefined">
          <div class="senderActionsInner">
            <div class="senderActions">
              <div v-if="harnessSurface && !compact" class="harnessLeadingControls">
                <dropdownMenu
                  trigger="click"
                  placement="top-start"
                  :offset="8"
                  :disabled="harnessPlusDisabled"
                  menuClass="harnessPlusMenu"
                  menuLabel="添加附件与功能"
                  @command="onHarnessPlusCommand">
                  <actionButton
                    class="harnessPlusButton"
                    iconOnly
                    compactTouch
                    :disabled="harnessPlusDisabled"
                    aria-label="更多功能"
                    title="添加附件、引用上下文或调用技能">
                    <icon-plus :size="16" aria-hidden="true" />
                  </actionButton>
                  <template #dropdown>
                    <dropdownItem command="attachment" :icon="IconPaperclip" :disabled="attachmentLocked">
                      <span class="harnessPlusItemLabel">添加附件</span>
                    </dropdownItem>
                    <dropdownItem v-if="scope.kind === 'project'" command="mention" :icon="IconAt" :disabled="locked || !directory">
                      <span class="harnessPlusItemLabel">引用上下文</span>
                      <kbd class="harnessPlusShortcut" aria-hidden="true">@</kbd>
                    </dropdownItem>
                    <dropdownItem v-if="scope.kind === 'project'" command="skill" :icon="IconBook" :disabled="locked || !directory">
                      <span class="harnessPlusItemLabel">调用技能</span>
                      <kbd class="harnessPlusShortcut" aria-hidden="true">/</kbd>
                    </dropdownItem>
                  </template>
                </dropdownMenu>
                <div
                  class="harnessModelSlot"
                  :class="{ isCompact: harnessCompactModel }"
                  :style="harnessCompactModel ? { '--harnessModelPillW': `${harnessCompactModelPillWidth}px` } : undefined">
                  <modelPopover v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" v-model:contextLimit="contextLimit" v-model:outputLimit="outputLimit" :compact="harnessCompactModel" limits hideEffortBadge :active="active" :disabled="disabled || voiceActive" />
                </div>
              </div>
              <template v-else-if="!compact">
                <modelPopover v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" v-model:contextLimit="contextLimit" v-model:outputLimit="outputLimit" limits hideEffortBadge :active="active" :disabled="disabled || voiceActive" />
              </template>
              <input ref="attachmentInput" type="file" :accept="attachmentAccept" multiple hidden :disabled="attachmentLocked" @change="selectAttachments" />
              <actionButton v-if="!harnessSurface && !mobileChat && (!compact || touchInput || narrowScreen)" iconOnly compactTouch :disabled="attachmentLocked" aria-label="添加附件" title="添加附件" @click="attachmentInput?.click()"><icon-paperclip :size="16" aria-hidden="true" /></actionButton>
              <mentionMenu v-if="!harnessSurface && scope.kind === 'project'" ref="mentionMenuRef" :directory="directory" :active="active" :disabled="locked || !directory" :query="mentionQuery" :editor="senderElement" :currentCanvasId="createCanvasContext?.()?.id" @open="captureMentionPosition" @select="insertMentions" @dismiss="mentionQuery = undefined" />
              <groupMentionMenu v-if="scope.kind === 'bot' && groupMembers.length" ref="groupMentionMenuRef" :members="groupMembers" :active="active" :disabled="locked" :query="mentionQuery" :editor="senderElement" @select="insertGroupMention" @dismiss="mentionQuery = undefined" />
              <skillMenu v-if="!harnessSurface && scope.kind === 'project'" ref="skillMenuRef" :directory="directory" :active="active" :disabled="locked || !directory" :query="skillQuery" :editor="senderElement" @select="selectSkill" @dismiss="skillQuery = undefined" />
              <thinkingSlider
                v-if="!mobileChat && showThinkingSlider"
                v-model="reasoningEffort"
                :levels="thinkingLevelsForModel"
                :active="active"
                :disabled="thinkingDisabled"
                @commit="commitThinkingEffort" />
              <contextUsagePopover v-model:visible="contextMenuVisible" :usage="contextUsage" :stats="stats" :contextWindow="contextWindow" :disabled="voiceActive" />
              <permissionMode v-if="(compact || harnessSurface) && !mobileChat" :disabled="disabled || voiceActive" />
              <!-- Coda 不放麦克风按钮，按住输入框即可语音输入（占位文字有提示）。 -->
              <actionButton v-if="scope.kind !== 'bot'" class="voiceButton" :class="{ voiceActive }" iconOnly compactTouch :disabled="!voiceSupported || (!voiceActive && locked)" :aria-label="voiceButtonLabel" :aria-pressed="voiceActive" :title="voiceButtonLabel" @click="voiceActive ? cancelVoiceInput() : startVoiceInput()"><icon-microphone :size="18" aria-hidden="true" /></actionButton>
              <template v-if="!harnessSurface">
                <actionButton v-if="running && appendReady" class="sendButton stopButton" variant="brand" iconOnly compactTouch :aria-label="translate('停止生成')" :title="translate('停止生成')" @click="emit('stop')">
                  <icon-player-stop-filled :size="14" aria-hidden="true" />
                </actionButton>
                <actionButton class="sendButton" :variant="running && !appendReady ? 'brand' : 'ink'" iconOnly compactTouch :disabled="!running && locked" :aria-label="sendLabel" :title="sendLabel" @click="running && !appendReady ? emit('stop') : trySubmit()">
                  <icon-player-stop-filled v-if="running && !appendReady" :size="14" aria-hidden="true" />
                  <icon-arrow-up v-else :size="16" aria-hidden="true" />
                </actionButton>
              </template>
            </div>
          </div>
        </div>
        <div v-if="harnessSurface" class="harnessSendCluster">
          <actionButton v-if="running && appendReady" class="sendButton stopButton" variant="brand" iconOnly compactTouch :aria-label="translate('停止生成')" :title="translate('停止生成')" @click="emit('stop')">
            <icon-player-stop-filled :size="14" aria-hidden="true" />
          </actionButton>
          <actionButton class="sendButton" :variant="running && !appendReady ? 'brand' : 'ink'" iconOnly compactTouch :disabled="!running && locked" :aria-label="sendLabel" :title="sendLabel" @click="onHarnessSendClick">
            <icon-player-stop-filled v-if="running && !appendReady" :size="14" aria-hidden="true" />
            <icon-arrow-up v-else :size="16" aria-hidden="true" />
          </actionButton>
        </div>
      </div>
    </div>
    <teleport v-for="target in draftMentionTargets" :key="target.key" :to="target.element"><mentionThumbnail v-bind="mentionThumbnailProps(target.mention)" :directory="directory"><icon-photo :size="14" /></mentionThumbnail></teleport>
    <mentionContent ref="draftMentionPreview" :mentions="draftMentions" :directory="directory" removable @remove="removeDraftMention" />
  </div>
</template>

<script lang="ts">
import { ref as moduleRef, watch as moduleWatch } from "vue";
import { appMode } from "@/lib/appMode";

// 每次从其他一级入口（Coda / Work / Science）切入 Harness 时递增序号，触发一次开场绕转辉光；
// 停留在 Harness 内部切换工程或会话时不递增，避免频繁重播。
const harnessGlowEntrySeq = moduleRef(appMode.value === "harness" ? 1 : 0);
let lastHarnessGlowSweptSeq = 0;

moduleWatch(appMode, (mode, prev) => {
  if (mode === "harness" && prev !== "harness") {
    harnessGlowEntrySeq.value += 1;
  }
});
</script>

<script setup lang="ts">
import { locale, t, translate } from "@coda/i18n/vue";
import { computed, inject, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { IconArrowUp, IconAt, IconBook, IconMicrophone, IconPaperclip, IconPhoto, IconPlayerStopFilled, IconPlus } from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";
import { getReadableFileMimeType, readableFileAccept } from "@coda/contracts/documentFormats";
import type { AgentContext, AgentMention, AgentStats } from "@coda/contracts/agent/types";
import type { CanvasContext } from "@coda/contracts/canvas";
import { readNodeModelId } from "@coda/nodes-scaffold/nodeAi";
import { modelChoices } from "@/stores/settings";
import { supportsThinkingAdjustment } from "@/lib/thinkingLevel";
import modelPopover from "@/components/modelPopover.vue";
import thinkingSlider from "@/components/thinkingSlider.vue";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import skillMenu from "../skillMenu.vue";
import mentionMenu from "../mentionMenu.vue";
import mentionContent from "../mentionContent.vue";
import mentionThumbnail from "../mentionThumbnail.vue";
import { mentionName, mentionParts, mentionThumbnailProps } from "../mentionText";
import attachmentList from "../attachmentList.vue";
import { createPastedTextFile, readTextAttachment } from "../textAttachments";
import type { AgentAttachment, AgentMessage } from "../types";
import { useAgentScope, type GroupMentionMember } from "../scope";
import contextUsagePopover from "./contextUsage.vue";
import permissionMode from "@/components/bot/permissionMode.vue";
import groupMentionMenu from "@/components/bot/groupMentionMenu.vue";
import { botLastModel, type BotModelPick } from "@/components/bot/botState";
import useVoiceInput from "./useVoiceInput";
import { keyboardOpen, narrowScreen, touchInput } from "@/lib/viewport";
import { isMobile } from "@/lib/platform";
import xSender, { type AnyTagProps } from "x-sender";
import "x-sender/lib/XSender.css";
import { guardXSenderComposition } from "@coda/node-shared/xSenderComposition";

const props = defineProps<{ active: boolean; disabled: boolean; modelSaving?: boolean; busy: boolean; remoteRunning: boolean; appendable?: boolean; deletingId?: string; directory?: string; contextUsage?: AgentContext; stats?: AgentStats; contextWindow: number; placeholder?: string; directName?: string; inputHistory?: string[] }>();
const emit = defineEmits<{ submit: []; stop: []; clearDirect: []; openKeyboard: []; modelPicked: [pick: BotModelPick] }>();
const selectedModel = defineModel<string>("selectedModel", { required: true });
const reasoningEffort = defineModel<string>("reasoningEffort", { required: true });
const contextLimit = defineModel<number | undefined>("contextLimit");
const outputLimit = defineModel<number | undefined>("outputLimit");
const editingId = defineModel<string>("editingId");
const recording = defineModel<boolean>("voiceActive", { default: false });
const restoringAttachment = defineModel<boolean>("restoringAttachment", { default: false });
const createCanvasContext = inject<(() => CanvasContext | undefined) | undefined>("canvas", undefined);
// bot 的会话不在工程里，不提供工程内的节点提及与技能选择。
const scope = useAgentScope();
// Coda 的输入框是一横条：左边模型图标，中间输入，右边上下文、语音和发送；高度跟随内容。附件仍可粘贴或拖入。
const compact = scope.kind === "bot";
const harnessSurface = scope.surface === "harness";
const mobileChat = isMobile && compact;
const selectedModelChoice = computed(() =>
  modelChoices.value.find(item => item.modelId === readNodeModelId(selectedModel.value)),
);
const thinkingLevelsForModel = computed(() => selectedModelChoice.value?.reasoningLevels);
const showThinkingSlider = computed(() =>
  Boolean(selectedModelChoice.value && supportsThinkingAdjustment(thinkingLevelsForModel.value)),
);
const mobileActionsVisible = ref(false);
const draftAttachments = ref<AgentAttachment[]>([]);
const attachmentInput = ref<HTMLInputElement>();
const draggingAttachments = ref(false);
let attachmentDragDepth = 0;
const attachmentAccept = `image/*,video/*,audio/*,${readableFileAccept}`;
const draftMentions = ref<AgentMention[]>([]);
const draftMentionTargets = shallowRef<{ key: symbol; element: HTMLElement; mention: AgentMention }[]>([]);
const draftMentionPreview = ref<InstanceType<typeof mentionContent>>();
let editDraft: { model: AnyTagProps[][]; mentions: AgentMention[]; attachments: AgentAttachment[] } | undefined;
let sender: xSender | undefined;
const messageInputRef = ref<HTMLElement>();
const senderElement = ref<HTMLElement>();
const harnessEngaged = ref(false);
const harnessOverflowVisible = ref(false);
const harnessContainerWidth = ref(0);
const harnessIntroPhase = ref<"pending" | "sweeping" | "resting">("pending");
const harnessSweepDims = ref({ halfW: 220, height: 42 });
const harnessSweepStyle = computed(() => ({
  "--sweepHalfW": `${harnessSweepDims.value.halfW}px`,
  "--sweepH": `${harnessSweepDims.value.height}px`,
}));
let harnessIntroTimer: ReturnType<typeof setTimeout> | undefined;
let harnessIntroDelayTimer: ReturnType<typeof setTimeout> | undefined;
let harnessOverflowTimer: ReturnType<typeof setTimeout> | undefined;
let harnessBlurRaf: number | undefined;
const composerOverlaySelector =
  ".codaModelSelectPopper, .codaModelDetailPopover, .botPermissionPopper, .thinkingSliderPopper, .mentionOverlay, .skillPopup, .popoverSurface, .selectPopper, .dropdownMenuSurface";
const skillMenuRef = ref<InstanceType<typeof skillMenu>>();
const skillQuery = ref<string>();
const mentionMenuRef = ref<InstanceType<typeof mentionMenu>>();
const groupMentionMenuRef = ref<InstanceType<typeof groupMentionMenu>>();
const groupMembers = computed(() => scope.groupMembers?.() ?? []);
const mentionQuery = ref<string>();
let mentionPosition: { node: ReturnType<xSender["getCurrentNode"]>; remove: number } | undefined;
let insertingMentions = false;
let suppressMentionDepth = 0;
let suppressedMentionUntilEdit = false;

async function resetWithoutMentionTrigger(
  instance: xSender,
  config?: Parameters<xSender["reset"]>[0],
  afterReset?: () => void,
) {
  suppressMentionDepth++;
  suppressedMentionUntilEdit = true;
  mentionQuery.value = undefined;
  mentionPosition = undefined;
  try {
    await instance.reset(config);
    afterReset?.();
    await instance.nextTick();
  } finally {
    mentionQuery.value = undefined;
    mentionPosition = undefined;
    suppressMentionDepth--;
    if (suppressMentionDepth === 0) suppressedMentionUntilEdit = Boolean(getDraftContent().trim());
  }
}
const senderHeight = ref(44);
const senderMaxHeight = ref(Math.max(44, window.innerHeight / 2));
let senderResize: { pointerId: number; y: number; height: number } | undefined;
const contextMenuVisible = ref(false);
const running = computed(() => props.busy || props.remoteRunning);
const modelDisabled = computed(() => props.disabled || props.modelSaving || voiceActive.value || (compact && running.value));
const thinkingDisabled = computed(() => (compact ? modelDisabled.value : props.disabled || voiceActive.value));
function commitThinkingEffort(value: string) {
  const modelId = selectedModelChoice.value?.modelId ?? readNodeModelId(selectedModel.value);
  if (!modelId) return;
  emit("modelPicked", {
    modelId,
    thinkingLevel: value,
    contextWindow: contextLimit.value,
    maxOutputTokens: outputLimit.value,
  });
}
// appendable：回复进行中仍可输入并追加文字（Coda），附件要等回复结束。
const locked = computed(() => props.disabled || (running.value && !props.appendable) || props.deletingId !== undefined || restoringAttachment.value || voiceActive.value);
const attachmentLocked = computed(() => locked.value || running.value);
const hasDraft = ref(false);
// 回复中输入了文字时发送键改为追加，清空输入后恢复为停止。
const appendReady = computed(() => running.value && !!props.appendable && hasDraft.value);
const sendLabel = computed(() => running.value ? appendReady.value ? translate("追加消息") : translate("停止生成")
  : editingId.value ? translate("重发消息") : translate("发送消息"));
const { voiceSupported, voiceState, voiceText, voiceActive, voiceButtonLabel, voiceLevel, armVoiceInput, startVoiceInput, clearVoicePress, cancelVoiceInput } = useVoiceInput({
  getSender: () => sender,
  active: () => props.active,
  disabled: () => props.disabled,
  locked: () => locked.value,
  onStart() {
    mentionQuery.value = undefined;
    skillQuery.value = undefined;
    contextMenuVisible.value = false;
  },
});

const harnessHasContent = computed(() =>
  hasDraft.value
  || draftAttachments.value.length > 0
  || draftMentions.value.length > 0
  || Boolean(editingId.value)
  || voiceActive.value
  || draggingAttachments.value
  || mentionQuery.value !== undefined
  || skillQuery.value !== undefined
  || contextMenuVisible.value,
);
const harnessExpanded = computed(() => !harnessSurface || harnessEngaged.value || harnessHasContent.value);
const harnessExpandedWidth = computed(() =>
  harnessContainerWidth.value > 0
    ? Math.min(660, Math.max(0, harnessContainerWidth.value - 48))
    : 660,
);
// 窄宽自动把模型框收成 28px 图标，保证底栏始终单行不换行（显示思考滑块时提高收起阈值）。
const harnessCompactModel = computed(() => {
  if (!harnessSurface || compact || mobileChat) return false;
  const threshold = showThinkingSlider.value ? 464 : 360;
  return harnessExpandedWidth.value < threshold;
});
const harnessCompactModelPillWidth = computed(() =>
  Math.max(160, Math.min(220, harnessExpandedWidth.value - 54)),
);
const harnessPlusDisabled = computed(() =>
  props.disabled
  || voiceActive.value
  || (attachmentLocked.value && (scope.kind !== "project" || locked.value || !props.directory)),
);

function onHarnessPlusCommand(command: unknown) {
  if (command === "attachment") {
    if (!attachmentLocked.value) attachmentInput.value?.click();
    return;
  }
  if (command === "mention") {
    if (locked.value || !props.directory) return;
    skillMenuRef.value?.closeMenu();
    sender?.chatElement.richText.focus({ preventScroll: true });
    mentionMenuRef.value?.openMenu();
    return;
  }
  if (command === "skill") {
    if (locked.value || !props.directory) return;
    mentionMenuRef.value?.closeMenu();
    sender?.chatElement.richText.focus({ preventScroll: true });
    skillMenuRef.value?.openMenu();
  }
}

function hasOpenHarnessPopover(): boolean {
  if (contextMenuVisible.value || mentionQuery.value !== undefined || skillQuery.value !== undefined) return true;
  return Boolean(messageInputRef.value?.querySelector('[aria-expanded="true"]'));
}

function expandHarnessComposer(focusEditor = false) {
  if (!harnessSurface) return;
  harnessEngaged.value = true;
  if (focusEditor && !locked.value && sender) {
    sender.focus("last");
  }
}

function onHarnessPointerDown(event: PointerEvent) {
  if (!harnessSurface) return;
  const target = event.target as HTMLElement | null;
  if (target?.closest(".harnessSendCluster")) return;
  if (harnessBlurRaf !== undefined) {
    cancelAnimationFrame(harnessBlurRaf);
    harnessBlurRaf = undefined;
  }
  if (!harnessEngaged.value) {
    harnessEngaged.value = true;
    if (!locked.value && !target?.closest(".senderEditor, button, input, [role='button']")) {
      requestAnimationFrame(() => {
        if (harnessEngaged.value && !locked.value) sender?.focus("last");
      });
    }
  }
}

function onHarnessFocusIn() {
  if (!harnessSurface) return;
  if (harnessBlurRaf !== undefined) {
    cancelAnimationFrame(harnessBlurRaf);
    harnessBlurRaf = undefined;
  }
  harnessEngaged.value = true;
}

function onHarnessFocusOut(event: FocusEvent) {
  if (!harnessSurface || !harnessEngaged.value) return;
  const nextTarget = event.relatedTarget as HTMLElement | null;
  if (nextTarget && (messageInputRef.value?.contains(nextTarget) || nextTarget.closest(composerOverlaySelector))) {
    return;
  }
  if (harnessBlurRaf !== undefined) cancelAnimationFrame(harnessBlurRaf);
  harnessBlurRaf = requestAnimationFrame(() => {
    harnessBlurRaf = undefined;
    const activeEl = document.activeElement as HTMLElement | null;
    // macOS WKWebView 点击内部 <button>（权限模式、思考滑块、附件等）不会聚焦按钮而会把焦点退回 body；
    // 点击外部已由 handleHarnessOutsidePointerDown 捕获，此处仅在焦点明确移往外部控件（如 Tab 切走）时收起。
    if (!activeEl || activeEl === document.body || activeEl === document.documentElement) return;
    if (messageInputRef.value?.contains(activeEl) || activeEl.closest(composerOverlaySelector)) {
      return;
    }
    if (hasOpenHarnessPopover()) return;
    harnessEngaged.value = false;
  });
}

function handleHarnessOutsidePointerDown(event: PointerEvent) {
  const target = event.target as HTMLElement | null;
  if (!target) return;
  if (messageInputRef.value?.contains(target)) return;
  if (target.closest(composerOverlaySelector)) return;
  harnessEngaged.value = false;
  const activeEl = document.activeElement as HTMLElement | null;
  if (activeEl && messageInputRef.value?.contains(activeEl)) {
    activeEl.blur();
  }
}

function onHarnessSendClick() {
  if (running.value && !appendReady.value) {
    emit("stop");
    return;
  }
  if (harnessSurface && !harnessExpanded.value) {
    expandHarnessComposer(true);
    return;
  }
  trySubmit();
}

watch(messageInputRef, (el, _previous, onCleanup) => {
  if (!harnessSurface || !el) return;
  const host = el.parentElement ?? el;
  const syncWidth = () => {
    const width = Math.round(host.getBoundingClientRect().width);
    if (width > 0) harnessContainerWidth.value = width;
  };
  syncWidth();
  if (typeof ResizeObserver === "undefined") return;
  const observer = new ResizeObserver(syncWidth);
  observer.observe(host);
  onCleanup(() => observer.disconnect());
}, { immediate: true });

watch(() => harnessSurface && harnessEngaged.value, active => {
  if (typeof document === "undefined") return;
  if (active) document.addEventListener("pointerdown", handleHarnessOutsidePointerDown, true);
  else document.removeEventListener("pointerdown", handleHarnessOutsidePointerDown, true);
}, { immediate: true });

watch([harnessExpanded, () => skillQuery.value !== undefined], ([expanded, skillActive]) => {
  clearTimeout(harnessOverflowTimer);
  harnessOverflowTimer = undefined;
  if (!harnessSurface || !expanded) {
    harnessOverflowVisible.value = false;
    return;
  }
  if (skillActive) {
    harnessOverflowVisible.value = true;
    return;
  }
  harnessOverflowTimer = setTimeout(() => {
    harnessOverflowVisible.value = true;
  }, 240);
}, { immediate: true });

watch(harnessExpanded, expanded => {
  if (!harnessSurface || !sender) return;
  sender.chatElement.rollBox.style.minHeight = expanded ? "36px" : "42px";
});

function triggerHarnessGlowSweep(delayMs = 40) {
  clearTimeout(harnessIntroDelayTimer);
  clearTimeout(harnessIntroTimer);
  harnessIntroDelayTimer = undefined;
  harnessIntroTimer = undefined;
  const prefersReduced = typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  if (prefersReduced) {
    harnessIntroPhase.value = "resting";
    return;
  }
  harnessIntroPhase.value = "pending";
  harnessIntroDelayTimer = setTimeout(() => {
    harnessIntroDelayTimer = undefined;
    const el = messageInputRef.value;
    if (el) {
      const w = el.offsetWidth;
      const h = el.offsetHeight;
      if (w > 0 && h > 0) {
        harnessSweepDims.value = { halfW: Math.round(w / 2), height: Math.round(h) };
      }
    }
    harnessIntroPhase.value = "sweeping";
    harnessIntroTimer = setTimeout(() => {
      harnessIntroTimer = undefined;
      harnessIntroPhase.value = "resting";
    }, 860);
  }, delayMs);
}

watch(
  () => [harnessSurface, props.active, !props.disabled, Boolean(messageInputRef.value), appMode.value, harnessGlowEntrySeq.value] as const,
  ([isHarness, isActive, isReady, mounted, mode, entrySeq]) => {
    // 必须等会话加载就绪（!props.disabled）再认领序号，避免 agent/index.vue 首帧占位空会话抢先消耗掉绕转动画。
    if (!isHarness || !isActive || !isReady || !mounted) return;
    if (mode === "harness") {
      if (entrySeq > lastHarnessGlowSweptSeq) {
        lastHarnessGlowSweptSeq = entrySeq;
        triggerHarnessGlowSweep();
      } else if (harnessIntroPhase.value === "pending") {
        harnessIntroPhase.value = "resting";
      }
      return;
    }
    // Work 顶栏切入的嵌入版 Harness：每次打开覆盖层挂载时播一次绕转，不与独立 Harness 序号冲突。
    if (harnessIntroPhase.value === "pending") {
      triggerHarnessGlowSweep();
    }
  },
  { immediate: true },
);
// 声纹：录音时定时取一次音量推入历史，波形从右向左流动；中间的柱子略高，两端收窄。
const voiceWaveSize = 24;
const voiceWaveInterval = 70;
const voiceHistory = ref<number[]>(Array(voiceWaveSize).fill(0));
const voiceWave = computed(() => voiceHistory.value.map((level, index) => {
  const taper = 0.55 + 0.45 * Math.sin(Math.PI * (index + 0.5) / voiceWaveSize);
  return Math.max(0.12, Math.min(1, level * taper * 1.15));
}));
let voiceWaveTimer: ReturnType<typeof setInterval> | undefined;
watch(voiceActive, active => {
  clearInterval(voiceWaveTimer);
  voiceWaveTimer = undefined;
  voiceHistory.value = Array(voiceWaveSize).fill(0);
  if (active) voiceWaveTimer = setInterval(() => { voiceHistory.value = [...voiceHistory.value.slice(1), voiceLevel.value]; }, voiceWaveInterval);
});
onBeforeUnmount(() => {
  clearInterval(voiceWaveTimer);
  clearTimeout(harnessOverflowTimer);
  clearTimeout(harnessIntroDelayTimer);
  clearTimeout(harnessIntroTimer);
  if (harnessBlurRaf !== undefined) cancelAnimationFrame(harnessBlurRaf);
  if (typeof document !== "undefined") {
    document.removeEventListener("pointerdown", handleHarnessOutsidePointerDown, true);
  }
});
function inputPlaceholder() {
  if (props.placeholder) return props.placeholder;
  if (scope.kind === "bot") return translate(voiceSupported ? "输入消息，长按语音输入…" : "输入消息…");
  if (harnessSurface) return translate(voiceSupported ? "描述开发需求，@ 引用上下文，/ 调用技能…" : "描述开发需求，@ 引用上下文，/ 调用技能…");
  return translate(voiceSupported ? "输入消息，长按语音输入，@ 提及节点输出或全局素材…" : "输入消息，@ 提及节点输出或全局素材…");
}
watch(voiceActive, value => { recording.value = value; }, { flush: "sync" });
watch(() => props.placeholder, () => sender?.updateConfig({ placeholder: inputPlaceholder() }));
watch(locale, () => {
  if (!sender) return;
  sender.updateConfig({ placeholder: inputPlaceholder() });
  sender.chatElement.richText.setAttribute("aria-label", translate("消息"));
  for (const line of sender.chatEditor.NODES) for (const tag of line.children) {
    if (tag.type === "Mention") tag.$el.setAttribute("aria-label", t`预览 ${tag.name}`);
  }
});
function setEditorEnabled(instance: xSender, enabled: boolean) {
  if (!enabled) {
    instance.disable();
    return;
  }
  // Harness 默认折叠待命，解锁编辑器时不抢焦点，避免会话载入或回复结束后意外展开输入框。
  if (harnessSurface && !harnessEngaged.value) {
    instance.chatElement.richText.setAttribute("contenteditable", "true");
    instance.chatElement.rollBox.classList.remove("disabled");
    return;
  }
  instance.enable();
}

watch([locked, () => props.active], ([locked, active]) => {
  if (!active || locked) resetAttachmentDrag();
  if (sender) setEditorEnabled(sender, active && !locked);
});
watch(() => props.active, active => {
  if (!active) {
    harnessEngaged.value = false;
    contextMenuVisible.value = false;
    mobileActionsVisible.value = false;
    mentionQuery.value = undefined;
    mentionPosition = undefined;
  }
}, { flush: "sync" });

function handleEditorFocus(event: FocusEvent) {
  if (!props.active || (!isMobile && !touchInput.value)) return;
  if (event.relatedTarget instanceof Node && senderElement.value?.contains(event.relatedTarget)) return;
  emit("openKeyboard");
}

function handleEditorClick() {
  if (props.active && (isMobile || touchInput.value) && !keyboardOpen.value) emit("openKeyboard");
  if (historyIndex < 0) suppressedMentionUntilEdit = false;
  if (scope.kind === "bot" && groupMembers.value.length) void sender?.nextTick(() => updateMentionQuery());
}

watch(keyboardOpen, open => {
  if (open && props.active && senderElement.value?.contains(document.activeElement)) emit("openKeyboard");
});

function getDraftContent() {
  return sender?.getModel().map((line, lineIndex) => line.map((tag, tagIndex) => {
    if (tag.type === "Mention") return `{{mention:${tag.id}}}`;
    if (tag.type === "Write") return tag.text;
    return sender?.chatEditor.NODES[lineIndex]?.children[tagIndex]?.$el.textContent ?? "";
  }).join("")).join("\n").replace(/[\ufeff\u200b]/g, "") ?? "";
}

function captureMentionPosition() {
  const node = sender?.getCurrentNode();
  mentionPosition = node?.instance?.$el.isConnected ? { node: { ...node }, remove: mentionQuery.value === undefined ? 0 : mentionQuery.value.length + 1 } : undefined;
  skillQuery.value = undefined;
}

function updateMentionQuery() {
  if (!sender || insertingMentions || suppressMentionDepth > 0 || suppressedMentionUntilEdit || historyIndex >= 0 || sender.chatEditor.isComposition || !sender.chatElement.richText.contains(sender.getSelection().anchorNode)) return;
  if (scope.kind === "bot" && !groupMembers.value.length) {
    mentionQuery.value = undefined;
    return;
  }
  const current = sender.getCurrentNode();
  const before = current?.instance?.type === "Write" ? current.instance.text.slice(0, current.offset) : "";
  const pattern = scope.kind === "bot" ? /(?:^|[^\w@＠])[@＠]([^\s@＠]*)$/ : /(?:^|[^\w@])@([^\s@]*)$/;
  mentionQuery.value = pattern.exec(before)?.[1];
  if (mentionQuery.value !== undefined) captureMentionPosition();
}

function handleSenderKeydown(event: KeyboardEvent) {
  const id = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>("[data-agent-mention]")?.dataset.agentMention : undefined;
  if (id && ["Enter", " "].includes(event.key)) {
    event.preventDefault();
    event.stopPropagation();
    draftMentionPreview.value?.preview(id);
    return;
  }
  if (mentionMenuRef.value?.handleKeydown(event)) return;
  if (groupMentionMenuRef.value?.handleKeydown(event)) return;
  skillMenuRef.value?.handleKeydown(event);
  if (
    harnessSurface
    && event.key === "Escape"
    && !event.defaultPrevented
    && !harnessHasContent.value
    && !hasOpenHarnessPopover()
  ) {
    harnessEngaged.value = false;
    (document.activeElement as HTMLElement | null)?.blur();
    return;
  }
  if (!event.defaultPrevented) browseInputHistory(event);
}

// Coda 输入框：输入框为空时按上方向键回填上一条发送过的消息，继续按上下键前后翻看，翻过最新一条回到空白。
// 回填内容被改动后不再翻看，方向键恢复为移动光标。编辑器模型要到下一帧才同步输入，
// 所以原生 input 事件一到就结束翻看，判空也读编辑区当前文字，避免覆盖刚输入还没同步的内容。
// ACT: 历史只取当前会话主人发过的文字；回填的多行消息里上下键用于翻看而不是换行移动光标，需要时先改动内容。
let historyIndex = -1;
function endHistoryBrowsing() {
  historyIndex = -1;
  suppressedMentionUntilEdit = false;
}
function browseInputHistory(event: KeyboardEvent) {
  if (scope.kind !== "bot" || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return;
  if (event.isComposing || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
  const history = props.inputHistory ?? [];
  if (!history.length || locked.value || editingId.value || !sender) return;
  const draft = getDraftContent();
  const browsing = historyIndex >= 0 && historyIndex < history.length && draft === history[historyIndex];
  if (!browsing) {
    historyIndex = -1;
    const liveText = sender.chatElement.richText.textContent?.replace(/[\ufeff\u200b]/g, "").trim();
    if (event.key === "ArrowDown" || draft.trim() || liveText || draftMentions.value.length) return;
  }
  const next = event.key === "ArrowUp"
    ? (browsing ? Math.max(historyIndex - 1, 0) : history.length - 1)
    : historyIndex + 1;
  event.preventDefault();
  event.stopPropagation();
  historyIndex = next < history.length ? next : -1;
  const text = historyIndex >= 0 ? history[historyIndex]! : "";
  const instance = sender;
  void resetWithoutMentionTrigger(
    instance,
    { clearHistory: false, chatNode: text.split("\n").map(line => [{ type: "Write", text: line }]) },
    () => {
      hasDraft.value = !!text.trim();
      if (sender === instance) instance.focus("last");
    },
  );
}

async function insertMentions(mentions: AgentMention[]) {
  const instance = sender;
  if (!instance || locked.value || !props.active) return;
  const currentIds = new Set(instance.getTagData().mention.map(item => item.id));
  if (currentIds.size + mentions.length > 20) return toast.warning("每条消息最多提及 20 个输出或素材");
  insertingMentions = true;
  try {
    if (mentionPosition?.node.instance.$el.isConnected) mentionPosition.node.instance.focus(mentionPosition.node.offset);
    else instance.focus("last");
    if (mentionPosition?.remove) await instance.backspace(-mentionPosition.remove);
    for (const mention of mentions) {
      if (sender !== instance || !props.active) break;
      draftMentions.value.push(mention);
      await instance.setMention({ id: mention.id, name: mentionName(mention) });
    }
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "添加提及失败");
  } finally {
    mentionQuery.value = undefined;
    mentionPosition = undefined;
    insertingMentions = false;
  }
}

async function insertGroupMention(_member: GroupMentionMember, insertText: string) {
  const instance = sender;
  if (!instance || locked.value || !props.active) return;
  insertingMentions = true;
  try {
    if (mentionPosition?.node.instance.$el.isConnected) mentionPosition.node.instance.focus(mentionPosition.node.offset);
    else instance.focus("last");
    if (mentionPosition?.remove) await instance.backspace(-mentionPosition.remove);
    if (sender === instance && props.active) {
      await instance.setText(insertText);
      hasDraft.value = !!getDraftContent().trim();
    }
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "添加提及失败");
  } finally {
    mentionQuery.value = undefined;
    mentionPosition = undefined;
    insertingMentions = false;
  }
}

async function removeDraftMention(id: string) {
  if (!locked.value) await sender?.removeMention([id]);
}

async function selectSkill(name: string) {
  const instance = sender;
  if (!instance || locked.value) return;
  const model = instance.getModel();
  const first = model[0]?.[0];
  if (first?.type === "Write") first.text = `/skill:${name} ${first.text.replace(skillQuery.value !== undefined ? /^\/\S*/ : /^\s*\/skill:\S+(?:\s+|$)/, "")}`;
  if (!model.length) model.push([]);
  if (first?.type !== "Write") model[0]!.unshift({ type: "Write", text: `/skill:${name} ` });
  skillQuery.value = undefined;
  mentionMenuRef.value?.closeMenu();
  await resetWithoutMentionTrigger(instance, { clearHistory: false, chatNode: model }, () => {
    hasDraft.value = !!getDraftContent().trim();
    if (sender === instance) instance.focus("last");
  });
}

async function fillPrompt(prompt: string, attachments?: AgentAttachment[]) {
  const instance = sender;
  if (!instance || locked.value) return;
  historyIndex = -1;
  draftMentions.value = [];
  if (attachments) draftAttachments.value = [...attachments];
  await resetWithoutMentionTrigger(instance, { clearHistory: false, chatNode: [[{ type: "Write", text: prompt }]] }, () => {
    hasDraft.value = !!prompt.trim();
    if (sender === instance) instance.focus("last");
  });
}

async function editMessage(item: AgentMessage) {
  const instance = sender;
  if (!instance || locked.value || props.remoteRunning || item.role !== "user") return;
  historyIndex = -1;
  if (!editingId.value) editDraft = { model: instance.getModel(), mentions: [...draftMentions.value], attachments: [...draftAttachments.value] };
  editingId.value = item.id;
  draftMentions.value = [...item.mentions ?? []];
  draftAttachments.value = [...item.attachments ?? []];
  mentionMenuRef.value?.closeMenu();
  groupMentionMenuRef.value?.closeMenu();
  const model: AnyTagProps[][] = item.content.split("\n").map(line => mentionParts(line, item.mentions).map(part => part.mention
    ? { type: "Mention", id: part.mention.id, name: mentionName(part.mention) } : { type: "Write", text: part.text }));
  await resetWithoutMentionTrigger(instance, { chatNode: model }, () => {
    if (sender === instance) instance.focus("last");
  });
}

async function restoreEditingDraft() {
  const draft = editDraft;
  editDraft = undefined;
  editingId.value = undefined;
  draftMentions.value = draft?.mentions ?? [];
  draftAttachments.value = draft?.attachments ?? [];
  if (sender) await resetWithoutMentionTrigger(sender, { chatNode: draft?.model });
}

async function cancelEdit() {
  if (props.busy || props.deletingId !== undefined || voiceActive.value) return;
  clearVoicePress();
  await restoreEditingDraft();
}

function setSenderHeight(height: number) {
  if (!sender) return;
  senderMaxHeight.value = Math.max(44, window.innerHeight / 2);
  senderHeight.value = Math.max(44, Math.min(senderMaxHeight.value, Math.round(height)));
  sender.chatElement.rollBox.style.height = `${senderHeight.value}px`;
}

function startSenderResize(event: PointerEvent) {
  if (event.button !== 0 || senderResize || !sender || voiceActive.value) return;
  event.preventDefault();
  senderResize = { pointerId: event.pointerId, y: event.clientY, height: sender.chatElement.rollBox.getBoundingClientRect().height };
  senderHeight.value = senderResize.height;
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
}

function moveSenderResize(event: PointerEvent) {
  if (senderResize?.pointerId !== event.pointerId) return;
  setSenderHeight(senderResize.height + senderResize.y - event.clientY);
}

function stopSenderResize(event: PointerEvent) {
  if (senderResize?.pointerId === event.pointerId) senderResize = undefined;
}

async function restoreTextAttachment(index: number) {
  const instance = sender;
  const attachment = draftAttachments.value[index];
  if (!instance || attachmentLocked.value || !props.active || attachment?.mimeType !== "text/plain") return;
  restoringAttachment.value = true;
  try {
    const text = await readTextAttachment(attachment, props.directory);
    if (sender !== instance || !props.active || props.disabled || !draftAttachments.value.includes(attachment)) return;
    instance.focus("last");
    await instance.setText(`${instance.isEmpty(false) ? "" : "\n"}${text}`);
    if (sender === instance) draftAttachments.value = draftAttachments.value.filter(item => item !== attachment);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "还原文本附件失败，请重试");
  } finally {
    restoringAttachment.value = false;
  }
}

const standaloneCfTokenPattern = /^[A-Za-z0-9_-]{40}$/;
const hexHash40Pattern = /^[0-9a-fA-F]{40}$/;
const labeledCfSecretPattern = /(?:cfApiToken|cf_api_token|CLOUDFLARE_API_TOKEN|coda_ws_agent_|ADMIN_SECRET)\s*[:=]\s*["']?[A-Za-z0-9_-]{16,}/i;

function looksLikeCloudflareToken(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed) return false;
  if (labeledCfSecretPattern.test(trimmed)) return true;
  if (standaloneCfTokenPattern.test(trimmed) && !hexHash40Pattern.test(trimmed)) {
    return /[A-Z]/.test(trimmed) && /[a-z]/.test(trimmed) && /\d/.test(trimmed);
  }
  return false;
}

function trySubmit() {
  if (looksLikeCloudflareToken(getDraftContent())) {
    toast.warning("检测到疑似 Cloudflare API Token 或密钥：为防泄露已拦截发送，请等待预检卡片弹出后在密码框内提交");
    return;
  }
  emit("submit");
}

function pasteAttachments(event: ClipboardEvent) {
  const pastedText = event.clipboardData?.getData("text/plain") ?? "";
  if (looksLikeCloudflareToken(pastedText)) {
    event.preventDefault();
    event.stopImmediatePropagation();
    toast.warning("检测到疑似 Cloudflare API Token 或密钥：请勿在聊天框粘贴密钥，请等待预检卡片弹出后在密码框内提交");
    return;
  }
  // 回复进行中不收附件，粘贴照常作为文字进入输入框。
  if (props.busy) return;
  const files = Array.from(event.clipboardData?.files ?? []);
  if (!files.length) {
    try {
      const file = createPastedTextFile(pastedText);
      if (file) files.push(file);
    } catch (error) {
      event.preventDefault();
      event.stopImmediatePropagation();
      toast.warning(error instanceof Error ? error.message : "无法添加文本附件");
      return;
    }
  }
  if (!files.length) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  addAttachments(files);
}

function selectAttachments(event: Event) {
  const input = event.target as HTMLInputElement;
  addAttachments(Array.from(input.files ?? []));
  input.value = "";
}

function resetAttachmentDrag() {
  attachmentDragDepth = 0;
  draggingAttachments.value = false;
}

function dragEnterAttachments(event: DragEvent) {
  if (!event.dataTransfer?.types.includes("Files")) return;
  attachmentDragDepth++;
  dragOverAttachments(event);
}

function dragOverAttachments(event: DragEvent) {
  if (!event.dataTransfer?.types.includes("Files")) return;
  event.preventDefault();
  event.stopPropagation();
  draggingAttachments.value = !attachmentLocked.value && props.active;
  if (draggingAttachments.value) attachmentDragDepth = Math.max(1, attachmentDragDepth);
  event.dataTransfer.dropEffect = draggingAttachments.value ? "copy" : "none";
}

function dragLeaveAttachments(event: DragEvent) {
  if (!attachmentDragDepth) return;
  event.stopPropagation();
  if (--attachmentDragDepth === 0) resetAttachmentDrag();
}

function dropAttachments(event: DragEvent) {
  resetAttachmentDrag();
  const files = Array.from(event.dataTransfer?.files ?? []);
  if (!files.length) return;
  event.preventDefault();
  event.stopPropagation();
  addAttachments(files);
}

function addAttachments(files: File[]) {
  if (attachmentLocked.value) return;
  for (const file of files) {
    const readableMimeType = getReadableFileMimeType(file.name, file.type);
    const mimeType = readableMimeType ?? file.type.split(";")[0]!.trim().toLowerCase();
    if (!readableMimeType && !/^(image|video|audio)\//.test(mimeType)) {
      toast.warning("只支持图片、视频、音频和受支持的文本或文档文件");
      continue;
    }
    if (!file.size || file.size > 100 * 1024 * 1024) {
      toast.warning("附件不能为空且不能超过 100 MB");
      continue;
    }
    if (mimeType === "text/plain" && file.size > 400000) {
      toast.warning("文本附件不能超过 400000 字节");
      continue;
    }
    if (draftAttachments.value.length >= 20) {
      toast.warning("每条消息最多添加 20 个附件");
      break;
    }
    draftAttachments.value.push({ name: file.name, path: "", mimeType, file });
  }
}

watch(senderElement, (element, _previous, onCleanup) => {
  if (!element) return;
  // 对话异步打开时，用户可能已在别处输入（如在卡牌上改名），此时不抢焦点。
  const typing = document.activeElement instanceof HTMLInputElement || document.activeElement instanceof HTMLTextAreaElement || (document.activeElement as HTMLElement | null)?.isContentEditable;
  const instance = new xSender(element, {
    autoFocus: !harnessSurface && props.active && !typing && !touchInput.value,
    placeholder: inputPlaceholder(),
    chatStyle: harnessSurface
      ? { minHeight: harnessExpanded.value ? "36px" : "42px", maxHeight: "164px", fontSize: "14px", lineHeight: "22px" }
      : { minHeight: compact ? "40px" : "44px", maxHeight: "50vh", fontSize: "14px", lineHeight: "24px" },
    keyboardSendFun: event => event.key === "Enter" && !event.shiftKey && !event.isComposing && (!touchInput.value || event.ctrlKey || event.metaKey),
    keyboardWrapFun: event => event.key === "Enter" && !event.isComposing && (event.shiftKey || touchInput.value && !event.ctrlKey && !event.metaKey),
  });
  sender = instance;
  const stopCompositionGuard = guardXSenderComposition(instance);
  if (!props.active || locked.value) instance.disable();
  instance.bus.on("agentConversation", xSender.EventSet.EVENT_COMMON_SEND, () => trySubmit());
  instance.bus.on("agentConversation", xSender.EventSet.EVENT_COMMON_CHANGE, () => {
    if (suppressMentionDepth === 0 && !insertingMentions) endHistoryBrowsing();
    skillQuery.value = /^\/([^\s/]*)$/.exec(instance.getText())?.[1];
    hasDraft.value = !!getDraftContent().trim();
    const targets: typeof draftMentionTargets.value = [];
    for (const line of instance.chatEditor.NODES) for (const tag of line.children) {
      if (tag.type !== "Mention") continue;
      tag.$el.dataset.agentMention = tag.id;
      tag.$el.setAttribute("role", "button");
      tag.$el.setAttribute("tabindex", "0");
      tag.$el.setAttribute("aria-label", t`预览 ${tag.name}`);
      const mention = draftMentions.value.find(item => item.id === tag.id);
      if (!mention || !mentionThumbnailProps(mention).thumbnail) continue;
      const content = tag.$el.querySelector<HTMLElement>(".chat-tag-mention");
      if (!content) continue;
      let element = content.querySelector<HTMLElement>(".agentMentionThumbnail");
      if (!element) {
        element = document.createElement("span");
        element.className = "agentMentionThumbnail";
        const label = document.createElement("span");
        label.className = "agentMentionLabel";
        label.textContent = content.textContent;
        content.replaceChildren(element, label);
      }
      targets.push({ key: draftMentionTargets.value.find(target => target.element === element)?.key ?? Symbol(), element, mention });
    }
    draftMentionTargets.value = targets;
    void instance.nextTick(() => { if (sender === instance) updateMentionQuery(); });
  });
  instance.bus.on("agentConversation", xSender.EventSet.EVENT_COMMON_TAG_CLICK, (tag: { type: string; id?: string }) => {
    if (tag.type === "Mention" && tag.id) draftMentionPreview.value?.preview(tag.id);
  });
  const editor = instance.chatElement.richText;
  const nextTick = instance.nextTick.bind(instance);
  instance.nextTick = callback => nextTick(() => { if (sender === instance && editor.isConnected) return typeof callback === "function" ? callback() : callback; });
  const chatEditor = instance.chatEditor as typeof instance.chatEditor & { insertNodes(nodes: AnyTagProps[][]): Promise<void> };
  const insertNodes = chatEditor.insertNodes.bind(chatEditor);
  chatEditor.insertNodes = async nodes => {
    // 异步粘贴和输入法回调在编辑器卸载后不再新建输入节点。
    if (sender !== instance || !editor.isConnected) return;
    // 剪贴板节点不可信，而编辑器把 Custom 的 html 直接赋给 innerHTML；消息框不使用 Custom，一律降为纯文本。
    await insertNodes(nodes.map(line => line.map((tag): AnyTagProps => {
      if (tag.type !== "Custom") return tag;
      const template = document.createElement("template");
      template.innerHTML = tag.html;
      return { type: "Write", text: template.content.textContent ?? "" };
    })));
  };
  editor.setAttribute("role", "textbox");
  editor.setAttribute("aria-label", translate("消息"));
  editor.setAttribute("aria-multiline", "true");
  element.addEventListener("paste", pasteAttachments, true);
  element.addEventListener("input", endHistoryBrowsing, true);
  window.addEventListener("dragend", resetAttachmentDrag, true);
  window.addEventListener("drop", resetAttachmentDrag, true);
  window.addEventListener("blur", resetAttachmentDrag);
  const updateCursor = (event: Event) => {
    if (event instanceof KeyboardEvent) {
      if (event.key === "Escape") return;
      if (historyIndex < 0 && ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
        suppressedMentionUntilEdit = false;
      }
    }
    updateMentionQuery();
  };
  editor.addEventListener("keyup", updateCursor);
  editor.addEventListener("compositionend", updateCursor);
  onCleanup(() => {
    stopCompositionGuard();
    cancelVoiceInput();
    draftMentionTargets.value = [];
    sender = undefined;
    senderResize = undefined;
    element.removeEventListener("paste", pasteAttachments, true);
    element.removeEventListener("input", endHistoryBrowsing, true);
    window.removeEventListener("dragend", resetAttachmentDrag, true);
    window.removeEventListener("drop", resetAttachmentDrag, true);
    window.removeEventListener("blur", resetAttachmentDrag);
    resetAttachmentDrag();
    editor.removeEventListener("keyup", updateCursor);
    editor.removeEventListener("compositionend", updateCursor);
    // ACT: XSender 1.4.6 的排队聚焦不会随 destroy 取消；保留回调所需字段，库修复后可恢复直接销毁。
    Object.assign(instance.chatEditor, { focusFirst: () => {}, focusLast: () => {}, focusMark: () => {}, cursorView: () => {} });
    for (const line of instance.chatEditor.NODES) for (const tag of line.children) {
      if (tag.type === "Write" || tag.type === "Input") tag.focus = () => {};
    }
    instance.bus.offKeyEvent("agentConversation");
    instance.bus.emit(xSender.EventSet.EVENT_COMMON_DESTROY);
  });
});


type DraftSnapshot = {
  model: AnyTagProps[][] | undefined;
  mentions: AgentMention[];
  attachments: AgentAttachment[];
};

function getDraft() {
  return { prompt: getDraftContent(), attachments: draftAttachments.value, mentions: draftMentions.value, mentionedIds: sender?.getTagData().mention.map(mention => mention.id) ?? [] };
}

function snapshotDraft(): DraftSnapshot {
  return {
    model: sender?.getModel(),
    mentions: draftMentions.value.map(item => ({ ...item })),
    attachments: draftAttachments.value.map(item => ({ ...item })),
  };
}

function hasUserDraft(): boolean {
  const liveText = sender?.chatElement.richText.textContent?.replace(/[\ufeff\u200b]/g, "").trim();
  return Boolean(getDraftContent().trim() || liveText || draftAttachments.value.length || draftMentions.value.length);
}

async function restoreDraft(draft: DraftSnapshot) {
  historyIndex = -1;
  draftMentions.value = draft.mentions.map(item => ({ ...item }));
  draftAttachments.value = draft.attachments.map(item => ({ ...item }));
  if (sender) {
    const instance = sender;
    await resetWithoutMentionTrigger(instance, { chatNode: draft.model }, () => {
      hasDraft.value = Boolean(getDraftContent().trim());
      if (sender === instance) instance.focus("last");
    });
  }
}

async function clearDraft() {
  historyIndex = -1;
  draftAttachments.value = [];
  draftMentions.value = [];
  if (sender) await resetWithoutMentionTrigger(sender);
  hasDraft.value = false;
  if (harnessSurface) harnessEngaged.value = false;
}

defineExpose({
  getDraft,
  snapshotDraft,
  hasUserDraft,
  restoreDraft,
  clearDraft,
  fillPrompt,
  editMessage,
  cancelEdit,
  restoreEditingDraft,
  focus: () => {
    if (harnessSurface) harnessEngaged.value = true;
    if (!locked.value && sender) {
      sender.chatElement.richText.focus({ preventScroll: true });
      sender.focus("last");
    }
  },
});
</script>

<style lang="scss">
// 纯 GPU translate3d 轨迹：切入 Harness 时两团柔和漫反射光自顶部中点向左右高速匀滑绕转一周，零布局重排、零外框裁切。
@keyframes harnessSweepRight {
  0% {
    transform: translate3d(0, 0, 0) scale(0.45, 0.72);
    opacity: 0;
  }
  10% {
    transform: translate3d(calc(var(--sweepHalfW) * 0.24), 0, 0) scale(0.96, 0.92);
    opacity: 1;
  }
  34% {
    transform: translate3d(calc(var(--sweepHalfW) * 0.92), calc(var(--sweepH) * 0.06), 0) scale(1.06, 0.95);
    opacity: 1;
  }
  50% {
    transform: translate3d(var(--sweepHalfW), calc(var(--sweepH) * 0.5), 0) scale(0.86, 1.15);
    opacity: 1;
  }
  66% {
    transform: translate3d(calc(var(--sweepHalfW) * 0.9), calc(var(--sweepH) * 0.96), 0) scale(1.06, 0.95);
    opacity: 0.94;
  }
  86% {
    transform: translate3d(calc(var(--sweepHalfW) * 0.24), var(--sweepH), 0) scale(1.12, 0.92);
    opacity: 0.72;
  }
  100% {
    transform: translate3d(0, var(--sweepH), 0) scale(1.18, 0.85);
    opacity: 0;
  }
}

@keyframes harnessSweepLeft {
  0% {
    transform: translate3d(0, 0, 0) scale(0.45, 0.72);
    opacity: 0;
  }
  10% {
    transform: translate3d(calc(var(--sweepHalfW) * -0.24), 0, 0) scale(0.96, 0.92);
    opacity: 1;
  }
  34% {
    transform: translate3d(calc(var(--sweepHalfW) * -0.92), calc(var(--sweepH) * 0.06), 0) scale(1.06, 0.95);
    opacity: 1;
  }
  50% {
    transform: translate3d(calc(var(--sweepHalfW) * -1), calc(var(--sweepH) * 0.5), 0) scale(0.86, 1.15);
    opacity: 1;
  }
  66% {
    transform: translate3d(calc(var(--sweepHalfW) * -0.9), calc(var(--sweepH) * 0.96), 0) scale(1.06, 0.95);
    opacity: 0.94;
  }
  86% {
    transform: translate3d(calc(var(--sweepHalfW) * -0.24), var(--sweepH), 0) scale(1.12, 0.92);
    opacity: 0.72;
  }
  100% {
    transform: translate3d(0, var(--sweepH), 0) scale(1.18, 0.85);
    opacity: 0;
  }
}

@keyframes harnessGlowFieldReveal {
  0%, 42% {
    opacity: 0;
  }
  80%, 100% {
    opacity: 1;
  }
}

// 正常人类平静呼吸节奏（约 12 次/分钟，5.0s 一周期：略长舒缓呼气 → 静息停顿 → 柔和吸气 → 饱满微停）。
@keyframes harnessHumanBreathe {
  0% {
    opacity: 1;
  }
  44% {
    opacity: 0.42;
  }
  58% {
    opacity: 0.4;
  }
  94% {
    opacity: 1;
  }
  100% {
    opacity: 1;
  }
}

// 互质周期有机漂移（纯 GPU translate3d），让底部与两侧不同位置的辉光明暗错落。
@keyframes harnessCloudDriftA {
  0%, 100% { transform: translate3d(0, 0, 0) scale(1, 1); opacity: 0.92; }
  38% { transform: translate3d(12px, 1px, 0) scale(1.06, 0.95); opacity: 0.54; }
  72% { transform: translate3d(5px, -1px, 0) scale(0.96, 1.03); opacity: 1; }
}

@keyframes harnessCloudDriftB {
  0%, 100% { transform: translate3d(-8px, 0, 0) scale(0.96, 1.02); opacity: 0.62; }
  46% { transform: translate3d(16px, -1px, 0) scale(1.08, 0.93); opacity: 1; }
  78% { transform: translate3d(4px, 1px, 0) scale(0.92, 1.04); opacity: 0.46; }
}

@keyframes harnessCloudDriftC {
  0%, 100% { transform: translate3d(10px, 0, 0) scale(1.05, 0.96); opacity: 0.96; }
  34% { transform: translate3d(-12px, 1px, 0) scale(0.94, 1.04); opacity: 0.5; }
  68% { transform: translate3d(2px, -1px, 0) scale(1.03, 0.98); opacity: 0.88; }
}

@keyframes harnessCloudDriftD {
  0%, 100% { transform: translate3d(0, 0, 0) scale(0.98, 1.03); opacity: 0.58; }
  42% { transform: translate3d(-10px, -1px, 0) scale(1.05, 0.95); opacity: 0.96; }
  76% { transform: translate3d(-3px, 1px, 0) scale(0.94, 1.02); opacity: 0.72; }
}

@keyframes harnessCloudDriftE {
  0%, 100% { transform: translate3d(-18px, 0, 0) scale(0.95, 1); opacity: 0.34; }
  52% { transform: translate3d(22px, 0, 0) scale(1.08, 0.96); opacity: 0.82; }
}

.agentConversation {
  .messageInput {
    --chat-text: var(--uiTextPrimary);
    --chat-text-placeholder: var(--uiTextTertiary);
    --chat-rect-padding: 12px;
    --chat-mention-text: var(--uiBrand);
    position: relative;
    z-index: 3;
    isolation: isolate;
    flex-shrink: 0;
    margin: 0 12px 8px;
    border: 0;
    border-radius: var(--uiRadiusLg);
    background: var(--uiFillDefault);
    box-shadow: none;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    .composerPassThrough,
    .senderActionsShell:not(.harnessActionsDrawer),
    .senderActionsShell:not(.harnessActionsDrawer) > .senderActionsInner {
      display: contents;
    }

    &.harnessSurface {
      --chat-rect-padding: 10px;
      --harnessRadius: 21px;
      --harnessCloudCore: 32%;
      --harnessCloudMid: 17%;
      --harnessCloudSoft: 6%;
      --harnessSweepCore: 54%;
      --harnessSweepMid: 26%;
      --harnessSweepSoft: 8%;
      width: calc(100% - 48px);
      max-width: 440px;
      margin: 14px auto 28px;
      border-radius: var(--harnessRadius);
      background: transparent;
      box-shadow: none;
      overflow: visible;
      transition:
        max-width 220ms cubic-bezier(0.22, 1, 0.36, 1),
        border-radius 220ms cubic-bezier(0.22, 1, 0.36, 1);

      // 独立卡片实体层位于辉光场之上，彻底免去 mask 外围裁切框与逐帧位图重绘，保持 120Hz 顺滑。
      > .harnessCardShell {
        position: relative;
        z-index: 2;
        border-radius: inherit;
        background: var(--uiBgSurface);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          box-shadow var(--uiDurationFast) var(--uiEaseStandard);
      }

      // 纯漫反射无界辉光场（overflow: visible、零 mask 裁切框）：
      // 切入 Harness 时双光团以纯 GPU translate3d 快速绕转一周，落定后转为底部与两侧 5 团错落光云并按 5s 平静人类节律呼吸。
      .harnessGlowField {
        position: absolute;
        inset: 0;
        z-index: 1;
        overflow: visible;
        pointer-events: none;

        .harnessGlowRestLayer {
          position: absolute;
          inset: 0;
          overflow: visible;
          pointer-events: none;
          opacity: 0;
        }

        &.isSweeping .harnessGlowRestLayer {
          opacity: 1;
          animation: harnessGlowFieldReveal 0.8s cubic-bezier(0.22, 1, 0.36, 1) forwards;
        }

        &.isResting .harnessGlowRestLayer {
          opacity: 1;
          animation: harnessHumanBreathe 5s ease-in-out infinite;
        }

        .harnessGlowTrack {
          position: absolute;
          inset: 0;
          overflow: visible;
          pointer-events: none;

          .sweepOrb {
            position: absolute;
            top: 0;
            left: 50%;
            width: 108px;
            height: 36px;
            margin-top: -18px;
            margin-left: -54px;
            border-radius: var(--uiRadiusFull);
            pointer-events: none;
            background: radial-gradient(
              ellipse 50% 50% at 50% 50%,
              color-mix(in oklch, var(--uiBrand) var(--harnessSweepCore), transparent) 0%,
              color-mix(in oklch, var(--uiBrand) var(--harnessSweepMid), transparent) 30%,
              color-mix(in oklch, var(--uiBrand) var(--harnessSweepSoft), transparent) 54%,
              transparent 72%
            );
            will-change: transform, opacity;
          }

          .sweepOrbRight {
            animation: harnessSweepRight 0.78s cubic-bezier(0.25, 0.1, 0.25, 1) forwards;
          }

          .sweepOrbLeft {
            animation: harnessSweepLeft 0.78s cubic-bezier(0.25, 0.1, 0.25, 1) forwards;
          }

          .sweepTrail {
            width: 132px;
            height: 40px;
            margin-top: -20px;
            margin-left: -66px;
            opacity: 0;
            background: radial-gradient(
              ellipse 50% 50% at 50% 50%,
              color-mix(in oklch, var(--uiBrand) var(--harnessSweepMid), transparent) 0%,
              color-mix(in oklch, var(--uiBrand) var(--harnessSweepSoft), transparent) 44%,
              transparent 72%
            );
          }

          .sweepTrailRight {
            animation: harnessSweepRight 0.78s cubic-bezier(0.25, 0.1, 0.25, 1) 45ms forwards;
          }

          .sweepTrailLeft {
            animation: harnessSweepLeft 0.78s cubic-bezier(0.25, 0.1, 0.25, 1) 45ms forwards;
          }
        }

        .glowCloud {
          position: absolute;
          border-radius: var(--uiRadiusFull);
          pointer-events: none;
          background: radial-gradient(
            ellipse 50% 50% at 50% 50%,
            color-mix(in oklch, var(--uiBrand) var(--harnessCloudCore), transparent) 0%,
            color-mix(in oklch, var(--uiBrand) var(--harnessCloudMid), transparent) 28%,
            color-mix(in oklch, var(--uiBrand) var(--harnessCloudSoft), transparent) 52%,
            transparent 72%
          );
          will-change: transform, opacity;
        }

        .cloudLeft {
          left: -14px;
          bottom: -14px;
          width: 38%;
          height: 42px;
          animation: harnessCloudDriftA 11.3s ease-in-out infinite;
        }

        .cloudMidLeft {
          left: 16%;
          bottom: -16px;
          width: 34%;
          height: 38px;
          animation: harnessCloudDriftB 13.7s ease-in-out infinite;
        }

        .cloudMidRight {
          left: 46%;
          bottom: -17px;
          width: 38%;
          height: 40px;
          animation: harnessCloudDriftC 16.9s ease-in-out infinite;
        }

        .cloudRight {
          right: -14px;
          bottom: -13px;
          width: 34%;
          height: 40px;
          animation: harnessCloudDriftD 9.7s ease-in-out infinite;
        }

        .cloudDrift {
          left: 30%;
          bottom: -15px;
          width: 34%;
          height: 36px;
          animation: harnessCloudDriftE 19.3s ease-in-out infinite;
        }
      }

      &.harnessCollapsed {
        cursor: text;

        &:hover {
          --harnessCloudCore: 38%;
          --harnessCloudMid: 21%;
          --harnessCloudSoft: 8%;
        }

        .senderEditor .chat-rich-text {
          padding: 10px 44px 10px 14px;
        }

        .senderEditor .chat-placeholder-wrap {
          padding: 10px 44px 10px 14px;
          font-size: 14px;
          line-height: 22px;
          white-space: nowrap;
          overflow: hidden;
          text-overflow: ellipsis;
        }
      }

      &.harnessExpanded {
        --harnessRadius: 14px;
        max-width: 660px;
        border-radius: var(--harnessRadius);
        transition:
          max-width 250ms cubic-bezier(0.22, 1, 0.36, 1),
          border-radius 240ms cubic-bezier(0.22, 1, 0.36, 1);

        .senderEditor .chat-rich-text {
          padding: 10px 14px 4px 14px;
        }

        .senderEditor .chat-placeholder-wrap {
          padding: 10px 14px 4px 14px;
          font-size: 14px;
          line-height: 22px;
        }
      }

      .senderBody {
        position: relative;
        display: flex;
        flex-direction: column;
      }

      .senderEditor .chat-rich-text {
        &::-webkit-scrollbar {
          width: 5px;
        }

        &::-webkit-scrollbar-track {
          background: transparent;
          box-shadow: none;
        }

        &::-webkit-scrollbar-thumb {
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillStrong);
          box-shadow: none;
        }
      }

      .senderInput .voiceOverlay {
        border-radius: inherit;
      }

      .harnessActionsDrawer {
        display: grid;
        grid-template-rows: 0fr;
        transition: grid-template-rows 200ms cubic-bezier(0.22, 1, 0.36, 1);

        > .senderActionsInner {
          min-height: 0;
          overflow: hidden;
        }

        .senderActions {
          flex-wrap: nowrap;
          gap: 4px;
          padding: 4px 44px 7px 10px;
          opacity: 0;
          transform: translate3d(0, -4px, 0);
          pointer-events: none;
          transition:
            opacity 110ms var(--uiEaseExit),
            transform 140ms var(--uiEaseExit);
          will-change: transform, opacity;

          > :not(.harnessLeadingControls) {
            flex-shrink: 0;
          }
        }
      }

      &.harnessExpanded .harnessActionsDrawer {
        grid-template-rows: 1fr;
        transition: grid-template-rows 240ms cubic-bezier(0.22, 1, 0.36, 1);

        .senderActions {
          opacity: 1;
          transform: translate3d(0, 0, 0);
          pointer-events: auto;
          transition:
            opacity 170ms cubic-bezier(0.22, 1, 0.36, 1) 25ms,
            transform 220ms cubic-bezier(0.22, 1, 0.36, 1) 20ms;
        }
      }

      &.harnessOverflowVisible .harnessActionsDrawer > .senderActionsInner {
        overflow: visible;
      }

      .harnessSendCluster {
        position: absolute;
        right: 6px;
        bottom: 6px;
        z-index: 12;
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);

        .sendButton {
          width: 30px;
          height: 30px;
          margin-left: 0;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

          &:active:not(:disabled) {
            transform: scale(0.92);
          }
        }
      }

      .senderActions {
        .harnessLeadingControls {
          display: flex;
          flex: 1 1 0;
          flex-wrap: nowrap;
          align-items: center;
          gap: var(--uiSpace4);
          min-width: 0;
          margin-right: auto;

          .harnessPlusButton {
            width: 28px;
            height: 28px;
            flex-shrink: 0;
            margin: 0;
            padding: 0;
            border-radius: var(--uiRadiusFull);
            color: var(--uiTextSecondary);

            &[aria-expanded="true"] {
              background: var(--uiFillDefault);
              color: var(--uiTextPrimary);
            }
          }

          .harnessModelSlot {
            flex: 1 1 0;
            min-width: 0;
            max-width: 196px;

            .modelPopover {
              width: 100%;
              max-width: 196px;
              margin-right: 0;
            }

            &.isCompact {
              position: relative;
              z-index: 14;
              flex: 0 0 28px;
              width: 28px;
              height: 28px;
              max-width: 28px;

              .modelPopover.compact {
                position: absolute;
                bottom: 0;
                left: 0;
                width: var(--harnessModelPillW, 220px);
                max-width: none;
                height: 28px;
                clip-path: inset(0 calc(100% - 28px) 0 0 round var(--uiRadiusFull));

                &:hover,
                &:focus-within,
                &.expanded {
                  background: var(--uiBgElevated);
                  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
                  clip-path: inset(0 0 0 0 round var(--uiRadiusFull));
                }

                .modelSelectInput .selectTrigger {
                  gap: 6px;
                  min-height: 28px;
                  padding: 0 8px 0 6px;
                }
              }
            }
          }
        }
      }
    }

    &:focus-within:not(.harnessSurface) {
      background: var(--uiFillDefault);
    }

    &.draggingAttachments:not(.harnessSurface) {
      background: var(--uiFillDefault);
    }

    &.voiceActive:not(.harnessSurface) {
      background: var(--uiBrandTint);
    }

    &.harnessSurface.voiceActive > .harnessCardShell {
      background: var(--uiBrandTint);
    }

    &.voiceActive {
      .senderInput {
        min-height: 100px;
        touch-action: none;
        user-select: none;
      }

      .senderEditor { opacity: 0; }
    }

    .senderInput {
      position: relative;

      .voiceOverlay {
        position: absolute;
        inset: 0;
        z-index: 12;
        overflow: auto;
        padding: 12px;
        border-radius: var(--uiRadiusLg);
        background: var(--uiFillDefault);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontBody);
        line-height: 24px;
        white-space: pre-wrap;
        overflow-wrap: anywhere;
        pointer-events: none;

        .voiceFeedback {
          display: flex;
          align-items: center;
          gap: var(--uiSpace10);
          min-height: 24px;
          color: var(--uiBrand);

          .voiceWave {
            display: inline-flex;
            align-items: center;
            justify-content: center;
            gap: 3px;
            height: 24px;
            flex-shrink: 0;

            > span {
              width: 3px;
              height: 22px;
              border-radius: var(--uiRadiusFull);
              background: currentColor;
              transform-origin: center;
              transition: transform 70ms linear;
            }
          }
        }

        .voiceTranscript { color: var(--uiTextPrimary); }

        @media (prefers-reduced-motion: reduce) {
          .voiceFeedback .voiceWave > span { transition: none; }
        }
      }
    }

    .attachmentDropHint {
      position: absolute;
      inset: 0;
      z-index: 13;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace4);
      border-radius: inherit;
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      font-weight: 500;
      pointer-events: none;

      > svg {
        color: var(--uiTextSecondary);
      }

      small {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        font-weight: 400;
      }
    }

    .senderResizeHandle {
      position: absolute;
      z-index: 12;
      top: -4px;
      right: 12px;
      left: 12px;
      height: 8px;
      border-radius: var(--uiRadiusFull);
      cursor: ns-resize;
      touch-action: none;
      user-select: none;

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTint);
      }
    }

    .draftAttachments {
      padding: 12px 12px 0;
    }

    .senderEditor .chat-placeholder-wrap {
      font-size: 13px;
      font-style: normal;
      line-height: 20px;
    }

    .editingBanner {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 4px 12px;
      color: var(--uiTextSecondary);
      font-size: 12px;
    }

    .senderEditor .chat-tag-mention {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      min-height: 22px;
      padding: 0 6px;
      max-width: 100%;
      vertical-align: middle;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBrandTint);
      color: var(--uiBrand);
      font-size: 12px;
      font-weight: 500;
      white-space: normal;
      overflow-wrap: anywhere;
      cursor: pointer;

      .agentMentionThumbnail {
        display: inline-flex;
        flex-shrink: 0;

        .mentionThumbnail { width: 18px; height: 18px; border-radius: var(--uiRadiusSm); }
      }
      .agentMentionLabel { min-width: 0; }
    }

    .senderActions {
      display: flex;
      justify-content: flex-end;
      align-items: center;
      gap: 4px;
      padding: 4px 8px 8px;

      > .actionButton:not(.sendButton) {
        width: 28px;
        height: 28px;
        margin-left: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
      }

      .modelPopover {
        flex: 1;
        min-width: 0;
        max-width: 244px;
        margin-right: auto;
      }

      .contextButton {
        width: 24px;
        height: 24px;
        flex-shrink: 0;
        margin: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
      }

      .voiceButton {
        width: 28px;
        height: 28px;
        flex-shrink: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
        color: var(--uiTextSecondary);

        &.voiceActive {
          background-color: var(--uiBrandFill);
          color: var(--uiTextOnBrand);
        }
      }

      .sendButton {
        width: 32px;
        height: 32px;
        margin-left: var(--uiSpace12);
      }
    }

    // 单行时整条 48px，按钮与第一行垂直居中；内容变多时按钮留在底部。
    &.compact {
      --chat-rect-padding: 8px;

      // 占位符与输入的文字同样字号和行高，和两侧按钮对齐在同一条中线上。
      .senderEditor .chat-placeholder-wrap {
        font-size: 14px;
        line-height: 24px;
      }

      .senderBody {
        display: flex;
        align-items: flex-end;
        gap: 4px;
        padding: 4px 8px;
      }

      .modelSlot {
        position: relative;
        // x-sender 内部 .chat-area-wrap 使用 z-index: 10，需在 .messageInput 的 isolation 上下文内压过输入区。
        z-index: 12;
        flex-shrink: 0;
        width: 32px;
        height: 32px;
        margin-bottom: 4px;
      }

      .senderInput {
        flex: 1;
        min-width: 0;
      }

      .senderActions {
        flex-shrink: 0;
        margin-bottom: 4px;
        padding: 0;

        .sendButton { margin-left: 4px; }
      }
    }

    @media (min-width: 641px) and (pointer: coarse) {
      &.compact:not(.mobileChat) .senderActions .stopButton + .sendButton { margin-left: var(--uiSpace8); }
    }
    @media (max-width: 640px) {
      .senderResizeHandle { display: none; }
      .senderEditor .chat-rich-text, .senderEditor .chat-placeholder-wrap { font-size: 16px; }
      .senderActions {
        flex-wrap: wrap;
        gap: 4px;
        > .actionButton:not(.sendButton), .contextButton, .voiceButton, .sendButton {
          width: 40px;
          height: 40px;
          flex-shrink: 0;
        }
        .modelPopover { flex-basis: 100%; max-width: none; }
      }
      &.harnessSurface {
        .harnessActionsDrawer .senderActions {
          flex-wrap: nowrap;
          padding-right: 44px;

          .contextButton {
            width: 24px;
            height: 24px;
          }

          .permissionButton,
          .voiceButton {
            width: 28px;
            height: 28px;
          }
        }
        .harnessSendCluster .sendButton {
          width: 30px;
          height: 30px;
        }
      }
      &.compact {
        .senderBody { display: grid; grid-template-columns: 40px minmax(0, 1fr); gap: 4px; padding: 8px; }
        .senderInput { grid-column: 1 / -1; grid-row: 1; }
        .modelSlot { grid-column: 1; grid-row: 2; width: 40px; height: 40px; margin: 0; }
        .senderActions { grid-column: 2; grid-row: 2; margin: 0; }
      }
    }
    &.mobileChat.compact {
      margin: 0 var(--uiSpace16) var(--uiSpace12);
      border-radius: 0;
      background: transparent;
      box-shadow: none;

      .mobileModelBar {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        padding: 0 var(--uiSpace6) var(--uiSpace8);
        pointer-events: none;

        > * { pointer-events: auto; }
      }

      .draftAttachments {
        margin-bottom: var(--uiSpace8);
        padding: var(--uiSpace8) var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      }

      .senderBody {
        display: flex;
        align-items: flex-end;
        gap: var(--uiSpace4);
        padding: var(--uiSpace6);
        border-radius: var(--uiRadiusLg);
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

        &:focus-within {
          box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);
        }
      }

      &.voiceActive .senderBody {
        background: var(--uiBrandTint);
      }

      // 语音模式与输入框同高：编辑器保持原高度只隐藏文字，声纹与识别文字单行叠在上面，最新文字靠右可见。
      &.voiceActive .senderInput { min-height: 0; }
      .senderInput .voiceOverlay {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        overflow: hidden;
        padding: 0 var(--uiSpace8);
        border-radius: var(--uiRadiusMd);
        background: transparent;
        white-space: nowrap;

        .voiceFeedback { flex-shrink: 0; min-height: 0; }
        // 还没有识别文字时提示可收窄：声纹保持完整，放不下的提示以省略号结尾。
        &:not(.hasTranscript) .voiceFeedback { flex-shrink: 1; min-width: 0; }
        .voiceHint { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
        &.hasTranscript .voiceHint { display: none; }
        .voiceTranscript {
          display: flex;
          flex: 1;
          justify-content: flex-end;
          min-width: 0;
          overflow: hidden;
          > span { flex-shrink: 0; }
        }
      }

      .mobileAddButton {
        flex-shrink: 0;
        width: 44px;
        height: 44px;
        margin: 0;
        padding: 0;
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
        &:focus-visible { background: var(--uiBrandTintStrong); }
      }

      .senderInput { flex: 1; min-width: 0; }
      .senderActions {
        flex-wrap: nowrap;
        align-items: center;
        gap: var(--uiSpace4);
        margin: 0;
        padding: 0;

        .contextButton {
          width: 40px;
          height: 40px;
        }
      }
      .senderActions > .actionButton {
        width: 44px;
        height: 44px;
        margin: 0;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
      }
      // 只缩放图标；紧凑输入栏的按钮在按住时仍有完整的触控区。
      .mobileAddButton, .senderActions > .actionButton {
        > svg { transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy); }
        &:active:not(:disabled) > svg { transform: scale(0.92); transition-duration: var(--uiDurationInstant); }
      }
      .senderEditor .chat-placeholder-wrap { font-size: 16px; }
    }
  }
}

.dropdownMenuSurface.harnessPlusMenu {
  min-width: 184px;

  .harnessPlusItemLabel {
    flex: 1;
    min-width: 0;
  }

  .harnessPlusShortcut {
    flex-shrink: 0;
    min-width: 18px;
    padding: 1px 5px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    line-height: 16px;
    text-align: center;
  }
}

:root.dark,
:root[data-theme="dark"] {
  .agentConversation .messageInput.harnessSurface {
    --harnessCloudCore: 46%;
    --harnessCloudMid: 25%;
    --harnessCloudSoft: 9%;
    --harnessSweepCore: 66%;
    --harnessSweepMid: 34%;
    --harnessSweepSoft: 12%;

    &.harnessCollapsed:hover {
      --harnessCloudCore: 54%;
      --harnessCloudMid: 30%;
      --harnessCloudSoft: 11%;
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .agentConversation .messageInput.harnessSurface {
    transition: none;

    .harnessGlowField,
    .harnessGlowField .harnessGlowRestLayer,
    .harnessGlowField .glowCloud,
    .harnessGlowField .sweepOrb {
      animation: none;
      transition: none;
    }

    .harnessActionsDrawer,
    .harnessActionsDrawer .senderActions,
    .senderEditor .chat-rich-text {
      transition: none;
      filter: none;
      transform: none;
    }
  }
}
</style>
