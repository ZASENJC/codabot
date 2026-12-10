<template>
  <section class="browserSidebarPane" aria-label="侧边栏受控浏览器">
    <div v-if="browserSessions.length > 1" class="sidebarSessionStrip" role="tablist" aria-label="运行中的浏览器会话">
      <button
        v-for="item in browserSessions"
        :key="item.browserSessionId"
        type="button"
        role="tab"
        class="sidebarSessionChip"
        :class="{
          active: item.browserSessionId === effectiveSessionId,
          attention: item.attention === 'sensitiveInput',
          human: item.control === 'human',
        }"
        :aria-selected="item.browserSessionId === effectiveSessionId"
        @click="switchSession(item.browserSessionId)">
        <span class="sessionChipDot" aria-hidden="true" />
        <span class="sessionChipSource">{{ formatSessionSource(item) }}</span>
        <span class="sessionChipHost">{{ formatBrowserHost(item.url) || item.title || "新标签页" }}</span>
      </button>
    </div>

    <div v-if="displaySession && status !== 'ended'" class="sidebarTabStrip">
      <div class="sidebarTabList" role="tablist" aria-label="浏览器标签页">
        <div
          v-for="tab in currentTabs"
          :key="tab.tabId"
          class="sidebarTabItem"
          :class="{ active: tab.tabId === currentTabId }">
          <button
            type="button"
            role="tab"
            class="sidebarTabBtn"
            :aria-selected="tab.tabId === currentTabId"
            :title="tab.title || tab.url || '新标签页'"
            :disabled="!canInteract || navigationPending || closingSession"
            @click="selectTab(tab.tabId)">
            {{ formatTabLabel(tab) }}
          </button>
          <button
            v-if="currentTabs.length > 1"
            type="button"
            class="sidebarTabClose"
            aria-label="关闭标签页"
            :disabled="!canInteract || navigationPending || closingSession"
            @click.stop="closeTab(tab.tabId)">
            <icon-x :size="12" aria-hidden="true" />
          </button>
        </div>
      </div>
      <actionButton
        variant="ghost"
        size="compact"
        iconOnly
        aria-label="新建标签页"
        title="新建标签页"
        :disabled="!canInteract || navigationPending || closingSession"
        @click="newTab()">
        <icon-plus :size="14" aria-hidden="true" />
      </actionButton>
    </div>

    <div class="sidebarNavBar">
      <div class="sidebarNavButtons">
        <actionButton
          variant="ghost"
          size="compact"
          iconOnly
          aria-label="后退"
          title="后退"
          :disabled="!canNavigate || !canGoBack || closingSession"
          @click="navigateBrowser({ type: 'back' })">
          <icon-arrow-left :size="14" aria-hidden="true" />
        </actionButton>
        <actionButton
          variant="ghost"
          size="compact"
          iconOnly
          aria-label="前进"
          title="前进"
          :disabled="!canNavigate || !canGoForward || closingSession"
          @click="navigateBrowser({ type: 'forward' })">
          <icon-arrow-right :size="14" aria-hidden="true" />
        </actionButton>
        <actionButton
          variant="ghost"
          size="compact"
          iconOnly
          aria-label="刷新"
          title="刷新"
          :disabled="!canNavigate || closingSession"
          @click="navigateBrowser({ type: 'reload' })">
          <icon-refresh :size="14" aria-hidden="true" />
        </actionButton>
      </div>
      <textInput
        v-model="addressDraft"
        size="small"
        class="sidebarAddressInput"
        aria-label="网页地址"
        placeholder="输入网址后按回车访问"
        :disabled="!canNavigate || closingSession"
        @focus="onAddressFocus"
        @blur="onAddressBlur"
        @keydown.enter="submitAddress" />
    </div>

    <div class="sidebarControlBar">
      <div class="sidebarControlInfo">
        <span
          class="sidebarControlChip"
          :class="{ attention: activeAttention, human: isHumanControl, live: status === 'live' }"
          role="status">
          <icon-lock v-if="activeAttention" :size="12" aria-hidden="true" />
          <icon-hand-stop v-else-if="isHumanControl" :size="12" aria-hidden="true" />
          <icon-robot v-else :size="12" aria-hidden="true" />
          <span>{{ controlBadgeText }}</span>
        </span>
        <span v-if="activeSourceLabel" class="sidebarSourceTag">{{ activeSourceLabel }}</span>
        <span v-if="displayHost" class="sidebarHostText" :title="displaySession?.url">{{ displayHost }}</span>
      </div>
      <div class="sidebarControlActions">
        <actionButton
          v-if="canHandback && !handbackConfirming"
          variant="secondary"
          size="small"
          :disabled="handbackPending || closingSession"
          @click="openHandbackConfirm">
          <icon-arrow-back-up :size="13" aria-hidden="true" />
          <span>交还</span>
        </actionButton>
        <actionButton
          v-if="showTouchKeyboardButton"
          variant="ghost"
          size="compact"
          iconOnly
          aria-label="呼出键盘"
          title="呼出键盘"
          :disabled="!canInteract || closingSession"
          @click="focusInput">
          <icon-keyboard :size="14" aria-hidden="true" />
        </actionButton>
        <actionButton
          v-if="displaySession && status !== 'ended'"
          variant="danger"
          size="compact"
          iconOnly
          :loading="closingSession"
          aria-label="关闭浏览器会话"
          title="关闭浏览器会话"
          @click="handleCloseBrowserSession">
          <icon-power v-if="!closingSession" :size="14" aria-hidden="true" />
        </actionButton>
      </div>
    </div>

    <div v-if="handbackConfirming && canHandback" class="sidebarHandbackConfirm" role="region" aria-label="确认交还控制权">
      <p class="confirmBody">交还后，若你在此会话中登录过账号，Agent 将以该身份继续操作；会话关闭时临时资料会一并删除。确认交还即视为授权。</p>
      <div class="confirmButtons">
        <actionButton variant="ghost" size="small" :disabled="handbackPending" @click="cancelHandbackConfirm">取消</actionButton>
        <actionButton variant="ink" size="small" :loading="handbackPending" @click="confirmHandback">确认交还</actionButton>
      </div>
    </div>

    <div v-if="activeAttention" class="sidebarNotice warningNotice" role="status" aria-live="polite">
      <icon-lock :size="14" aria-hidden="true" />
      <span>检测到密码、支付卡或验证码输入框，已交由你亲自输入，完成后点击上方「交还」。若经跨端接力访问，建议在电脑本机输入。</span>
    </div>

    <div v-if="controlHint && !bannerErrorText" class="sidebarNotice infoNotice" role="status" aria-live="polite">
      <span>{{ controlHint }}</span>
    </div>

    <div v-if="bannerErrorText" class="sidebarNotice errorNotice" role="alert">
      <icon-alert-circle :size="14" aria-hidden="true" />
      <span>{{ bannerErrorText }}</span>
    </div>

    <div class="sidebarViewportStage">
      <div
        class="sidebarScreenFrame"
        :class="{ interactive: canInteract && !closingSession }"
        :aria-busy="status === 'connecting' || status === 'waiting'"
        @pointerdown="capturePointer"
        @mousedown.prevent="downScreen"
        @pointermove="moveScreen"
        @pointerup="upScreen"
        @mouseup="upScreen"
        @pointercancel="resetInput"
        @lostpointercapture="lostPointer"
        @pointerleave="leaveScreen"
        @click.prevent
        @auxclick.prevent
        @contextmenu.prevent
        @wheel.prevent="wheelScreen">
        <textarea
          ref="keyboardInput"
          class="sidebarHiddenInput"
          tabindex="-1"
          aria-label="输入到网页"
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
          :disabled="!canInteract || closingSession"
          @keydown="keyScreen"
          @keyup="keyScreen"
          @blur="resetInput"
          @input="textScreen"
          @compositionstart="composing = true"
          @compositionend="commitComposition" />
        <img
          v-if="displayFrame"
          ref="frameImage"
          class="sidebarScreenImage"
          :src="displayFrame"
          :alt="displayTitle"
          draggable="false"
          @error="frameError" />
        <div v-if="!displayFrame || status === 'ended' || status === 'error'" class="sidebarPlaceholder" role="status" aria-live="polite">
          <spinnerIcon v-if="status === 'connecting' || status === 'waiting'" :size="20" />
          <icon-alert-circle v-else-if="status === 'error'" :size="20" aria-hidden="true" />
          <icon-browser v-else :size="22" aria-hidden="true" />
          <span class="placeholderTitle">{{ placeholderText }}</span>
          <span v-if="!effectiveSessionId" class="placeholderHint">Agent 打开受控浏览器后，画面将在这里实时呈现</span>
        </div>
      </div>
    </div>

    <footer class="sidebarFooter">
      <span class="footerHint">{{ footerStatusText }}</span>
      <span class="footerSize tabularNums">1280 × 800</span>
    </footer>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconArrowBackUp,
  IconArrowLeft,
  IconArrowRight,
  IconBrowser,
  IconHandStop,
  IconKeyboard,
  IconLock,
  IconPlus,
  IconPower,
  IconRefresh,
  IconRobot,
  IconX,
} from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import { isMobile } from "@/lib/platform";
import { createBrowserViewer } from "./browserClient";
import {
  activeBrowserSessionId,
  browserLatestFrames,
  browserModalOpen,
  browserSessions,
  closeRemoteBrowserSession,
  formatBrowserHost,
  notifyBrowserActivity,
  priorityBrowserSession,
  refreshBrowserSessions,
  resolveBrowserSourceLabel,
  setBrowserSidebarState,
} from "./browserState";
import type { BrowserSessionSummary, BrowserTabSummary } from "./browserTypes";

const props = defineProps<{
  active: boolean;
  sessionId?: string;
  directory?: string;
}>();

const emit = defineEmits<{
  "update:sessionId": [sessionId: string | undefined];
}>();

const selectedSessionId = ref<string | undefined>(
  props.sessionId || activeBrowserSessionId.value || priorityBrowserSession.value?.browserSessionId,
);
const addressDraft = ref("");
const addressFocused = ref(false);
const closingSession = ref(false);

const effectiveSessionId = computed(() => (
  selectedSessionId.value
  || activeBrowserSessionId.value
  || priorityBrowserSession.value?.browserSessionId
));

const streamActive = computed(() => props.active && !browserModalOpen.value);

const {
  liveSession,
  frame,
  frameImage,
  keyboardInput,
  inputError,
  navigationPending,
  handbackConfirming,
  handbackPending,
  controlHint,
  composing,
  status,
  connectionMessage,
  canInteract,
  canNavigate,
  isHumanControl,
  canHandback,
  syncStream,
  resetInput,
  navigateBrowser,
  selectTab,
  newTab,
  closeTab,
  openHandbackConfirm,
  cancelHandbackConfirm,
  confirmHandback,
  focusInput,
  frameError,
  capturePointer,
  downScreen,
  moveScreen,
  upScreen,
  lostPointer,
  leaveScreen,
  wheelScreen,
  keyScreen,
  textScreen,
  commitComposition,
  bindLifecycle,
  disposeLifecycle,
} = createBrowserViewer({
  getSessionId: () => effectiveSessionId.value,
  isActive: () => streamActive.value,
  isInteractive: () => streamActive.value && !closingSession.value,
  onClosed: closedId => {
    void refreshBrowserSessions().then(() => {
      if (selectedSessionId.value === closedId) {
        const fallback = priorityBrowserSession.value?.browserSessionId;
        if (fallback && fallback !== closedId) {
          selectedSessionId.value = fallback;
          activeBrowserSessionId.value = fallback;
          emit("update:sessionId", fallback);
        }
      }
    });
  },
});

const summarySession = computed(() => (
  effectiveSessionId.value
    ? browserSessions.value.find(item => item.browserSessionId === effectiveSessionId.value)
    : undefined
));

const displaySession = computed(() => {
  const live = liveSession.value;
  if (live && live.browserSessionId === effectiveSessionId.value) return live;
  return summarySession.value;
});

const displayFrame = computed(() => (
  frame.value || (effectiveSessionId.value ? browserLatestFrames[effectiveSessionId.value] : "") || ""
));

const activeAttention = computed(() => displaySession.value?.attention === "sensitiveInput");

const activeSourceLabel = computed(() => (
  summarySession.value ? resolveBrowserSourceLabel(summarySession.value) : ""
));

const displayTitle = computed(() => displaySession.value?.title?.trim() || "受控浏览器");
const displayHost = computed(() => formatBrowserHost(displaySession.value?.url));
const currentTabId = computed(() => displaySession.value?.tabId || "");

const currentTabs = computed<BrowserTabSummary[]>(() => {
  const tabs = displaySession.value?.tabs;
  if (tabs && tabs.length > 0) return tabs;
  const current = displaySession.value;
  if (!current?.tabId) return [];
  return [{
    tabId: current.tabId,
    url: current.url,
    title: current.title,
    active: true,
  }];
});

const canGoBack = computed(() => Boolean(displaySession.value?.canGoBack));
const canGoForward = computed(() => Boolean(displaySession.value?.canGoForward));

const controlBadgeText = computed(() => {
  if (status.value === "ended") return "已结束";
  if (activeAttention.value) return "需你输入";
  if (isHumanControl.value) return "我控制中";
  return "Agent 控制中";
});

const showTouchKeyboardButton = computed(() => (
  isMobile || (typeof window !== "undefined" && window.matchMedia("(pointer: coarse)").matches)
));

const bannerErrorText = computed(() => (
  inputError.value || (status.value === "error" || (status.value === "ended" && displayFrame.value) ? connectionMessage.value : "")
));

const placeholderText = computed(() => {
  if (!effectiveSessionId.value) return "当前没有运行中的浏览器";
  if (status.value === "connecting") return "正在连接浏览器画面…";
  if (status.value === "waiting") return "正在等待浏览器画面…";
  if (status.value === "error") return connectionMessage.value || "浏览器画面连接失败";
  if (status.value === "ended") return connectionMessage.value || "该浏览器会话已结束";
  if (status.value === "paused") return "画面流已暂停";
  return "等待画面首帧…";
});

const footerStatusText = computed(() => {
  if (status.value === "ended") return "该浏览器会话已结束";
  if (status.value === "live") {
    return isHumanControl.value
      ? "你正在直接操控页面，完成后点击上方「交还」"
      : "实时画面中，点击或输入即可接管控制";
  }
  return connectionMessage.value || "等待画面同步";
});

watch(() => props.sessionId, nextId => {
  if (nextId) {
    selectedSessionId.value = nextId;
    activeBrowserSessionId.value = nextId;
  }
}, { immediate: true });

watch(browserSessions, list => {
  if (!list.length) return;
  if (!selectedSessionId.value) {
    const preferred = priorityBrowserSession.value?.browserSessionId;
    if (preferred) {
      selectedSessionId.value = preferred;
      activeBrowserSessionId.value = preferred;
    }
  }
});

watch(() => displaySession.value?.url, url => {
  if (!addressFocused.value) addressDraft.value = url || "";
}, { immediate: true });

watch(
  [streamActive, effectiveSessionId, () => summarySession.value?.status === "closed"] as const,
  ([active, sessionId, closed], previous) => {
    setBrowserSidebarState(active, active ? sessionId : undefined);
    addressFocused.value = false;
    addressDraft.value = displaySession.value?.url || "";
    if (!active || sessionId !== previous?.[1]) {
      cancelHandbackConfirm();
    }
    syncStream(active, sessionId, undefined, closed, false);
  },
  { immediate: true },
);

function formatSessionSource(item: BrowserSessionSummary): string {
  return resolveBrowserSourceLabel(item);
}

function formatTabLabel(tab: BrowserTabSummary): string {
  const title = tab.title.trim();
  if (title) return title;
  return formatBrowserHost(tab.url) || "新标签页";
}

function switchSession(sessionId: string) {
  if (!sessionId || sessionId === effectiveSessionId.value) return;
  selectedSessionId.value = sessionId;
  activeBrowserSessionId.value = sessionId;
  emit("update:sessionId", sessionId);
}

function onAddressFocus() {
  addressFocused.value = true;
}

function onAddressBlur() {
  addressFocused.value = false;
  addressDraft.value = displaySession.value?.url || "";
}

function submitAddress(event: Event | KeyboardEvent) {
  if (event instanceof KeyboardEvent && event.isComposing) return;
  event.preventDefault();
  if (!canNavigate.value || closingSession.value) return;
  const target = addressDraft.value.trim();
  if (!target) return;
  const candidate = /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(target) ? target : `https://${target}`;
  try {
    const parsed = new URL(candidate);
    if (!["http:", "https:"].includes(parsed.protocol) || parsed.username || parsed.password) {
      throw new Error();
    }
    navigateBrowser({ type: "navigate", url: parsed.href });
    addressFocused.value = false;
  } catch {
    inputError.value = "请输入不含账号密码的有效 HTTP/HTTPS 网页地址";
  }
}

async function handleCloseBrowserSession() {
  const targetId = effectiveSessionId.value || displaySession.value?.browserSessionId;
  if (!targetId || closingSession.value) return;
  closingSession.value = true;
  try {
    await closeRemoteBrowserSession(targetId);
    const next = priorityBrowserSession.value?.browserSessionId;
    selectedSessionId.value = next;
    emit("update:sessionId", next);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "关闭浏览器失败");
  } finally {
    closingSession.value = false;
  }
}

onMounted(() => {
  bindLifecycle();
  if (props.active) notifyBrowserActivity();
});

onBeforeUnmount(() => {
  setBrowserSidebarState(false, undefined);
  disposeLifecycle();
});
</script>

<style scoped lang="scss">
.browserSidebarPane {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;
  padding: var(--uiSpace8) var(--uiSpace10) var(--uiSpace10);
  overflow: hidden;
  color: var(--uiTextPrimary);

  .sidebarSessionStrip {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    overflow-x: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar { display: none; }

    .sidebarSessionChip {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace6);
      max-width: 220px;
      height: 26px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &.active {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
        font-weight: 500;
      }

      .sessionChipDot {
        flex-shrink: 0;
        width: 6px;
        height: 6px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiSuccessIcon);
      }

      &.human .sessionChipDot { background: var(--uiBrandText); }
      &.attention .sessionChipDot { background: var(--uiWarningIcon); }

      .sessionChipSource {
        flex-shrink: 0;
        font-weight: 500;
      }

      .sessionChipHost {
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextTertiary);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
  }

  .sidebarTabStrip {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    min-width: 0;

    .sidebarTabList {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace4);
      min-width: 0;
      overflow-x: auto;
      scrollbar-width: none;

      &::-webkit-scrollbar { display: none; }
    }

    .sidebarTabItem {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace2);
      max-width: 170px;
      height: 26px;
      padding: 0 var(--uiSpace4) 0 var(--uiSpace8);
      border-radius: var(--uiRadiusControl);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }

      &.active {
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        box-shadow: var(--uiShadowCard);
      }

      .sidebarTabBtn {
        min-width: 0;
        padding: 0 var(--uiSpace4) 0 0;
        border: 0;
        background: transparent;
        color: inherit;
        font: inherit;
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        cursor: pointer;

        &:focus-visible { outline: none; }
        &:disabled { cursor: not-allowed; opacity: 0.6; }
      }

      .sidebarTabClose {
        display: inline-flex;
        flex-shrink: 0;
        align-items: center;
        justify-content: center;
        width: 18px;
        height: 18px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;

        &:hover:not(:disabled) { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &:disabled { cursor: not-allowed; opacity: 0.4; }
      }
    }
  }

  .sidebarNavBar {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;

    .sidebarNavButtons {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace2);
    }

    .sidebarAddressInput {
      flex: 1;
      min-width: 0;
    }
  }

  .sidebarControlBar {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    min-width: 0;

    .sidebarControlInfo {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
    }

    .sidebarControlChip {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace4);
      height: 22px;
      padding: 0 var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      line-height: var(--uiLineCaption);
      white-space: nowrap;

      &.live {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &.human {
        background: var(--uiBrandContainer);
        color: var(--uiOnBrandContainer);
      }

      &.attention {
        background: var(--uiWarningTint);
        color: var(--uiWarningText);
      }
    }

    .sidebarSourceTag {
      flex-shrink: 0;
      padding: 1px var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }

    .sidebarHostText {
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .sidebarControlActions {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace4);
    }
  }

  .sidebarHandbackConfirm {
    display: flex;
    flex-shrink: 0;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillSubtle);
    font-size: var(--uiFontCaption);
    line-height: 1.5;

    .confirmBody {
      margin: 0;
      color: var(--uiTextPrimary);
    }

    .confirmButtons {
      display: flex;
      align-items: center;
      justify-content: flex-end;
      gap: var(--uiSpace6);
    }
  }

  .sidebarNotice {
    display: flex;
    flex-shrink: 0;
    align-items: flex-start;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusControl);
    font-size: var(--uiFontCaption);
    line-height: 1.45;
    overflow-wrap: anywhere;

    > svg {
      flex-shrink: 0;
      margin-top: 2px;
    }

    &.warningNotice {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &.infoNotice {
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
    }

    &.errorNotice {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }
  }

  .sidebarViewportStage {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    min-width: 0;
    min-height: 180px;
    overflow: hidden;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .sidebarScreenFrame {
      position: relative;
      display: flex;
      align-items: center;
      justify-content: center;
      width: 100%;
      height: 100%;
      min-width: 0;
      min-height: 0;
      overflow: hidden;
      user-select: none;
      touch-action: none;

      &.interactive { cursor: default; }

      .sidebarHiddenInput {
        position: absolute;
        bottom: 8px;
        left: 8px;
        width: 1px;
        height: 1px;
        padding: 0;
        border: 0;
        opacity: 0;
        pointer-events: none;
      }

      .sidebarScreenImage {
        display: block;
        max-width: 100%;
        max-height: 100%;
        width: 100%;
        height: 100%;
        object-fit: contain;
      }

      .sidebarPlaceholder {
        position: absolute;
        inset: 0;
        display: flex;
        flex-direction: column;
        align-items: center;
        justify-content: center;
        gap: var(--uiSpace8);
        padding: var(--uiSpace16);
        background: color-mix(in oklch, var(--uiBgSurface) 90%, transparent);
        color: var(--uiTextSecondary);
        text-align: center;

        .placeholderTitle {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontLabel);
          font-weight: 500;
        }

        .placeholderHint {
          max-width: 260px;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: 1.5;
        }
      }
    }
  }

  .sidebarFooter {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);

    .footerHint {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .footerSize {
      flex-shrink: 0;
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }
}
</style>
