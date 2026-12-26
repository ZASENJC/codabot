<template>
  <transition name="dockPill">
    <div
      v-if="pillVisible"
      class="browserStatusDock electrobun-webkit-app-region-no-drag"
      :class="{
        mobileDock: isMobile,
        moduleOffsetDock,
        attentionDock: priorityAttention,
        humanDock: priorityHuman,
      }"
    >
      <button
        type="button"
        class="dockCapsuleButton"
        :aria-label="pillAriaLabel"
        @click="openPrioritySession"
      >
        <span class="dockDot" />
        <span class="dockIconWrap" aria-hidden="true">
          <iconLock v-if="priorityAttention" :size="15" />
          <iconHandStop v-else-if="priorityHuman" :size="15" />
          <iconBrowser v-else :size="15" />
        </span>
        <span class="dockPrimaryText">{{ pillStatusText }}</span>
        <span v-if="priorityMetaText" class="dockMetaText">{{ priorityMetaText }}</span>
        <span v-if="browserSessions.length > 1" class="dockCount tabularNums">{{ browserSessions.length }} 个</span>
      </button>
    </div>
  </transition>

  <modalDialog
    v-model="browserModalOpen"
    dialogClass="browserDockDialog"
    width="min(960px, calc(100vw - 24px))"
    alignCenter
    :showClose="false"
    :closeOnClickModal="false"
    :closeOnPressEscape="false"
  >
    <template #header="{ titleId }">
      <div class="dockModalHeader">
        <div class="dockHeaderMain">
          <span
            class="dockHeaderBadge"
            :class="{ attention: activeAttention, human: isHumanControl }"
            aria-hidden="true"
          >
            <iconLock v-if="activeAttention" :size="17" />
            <iconHandStop v-else-if="isHumanControl" :size="17" />
            <iconBrowser v-else :size="17" />
          </span>
          <div class="dockTitleBlock">
            <div class="dockTitleRow">
              <span :id="titleId" class="dockModalTitle">{{ displayTitle }}</span>
              <span v-if="activeSourceLabel" class="dockSourceChip">{{ activeSourceLabel }}</span>
              <span
                class="dockControlChip"
                :class="{ attention: activeAttention, human: isHumanControl }"
              >
                {{ controlBadgeText }}
              </span>
            </div>
            <div v-if="displayHost" class="dockHeaderSubtitle">{{ displayHost }}</div>
          </div>
        </div>

        <div class="dockHeaderActions">
          <template v-if="canHandback">
            <actionButton
              v-if="!handbackConfirming"
              variant="secondary"
              size="small"
              :disabled="handbackPending || closingSession"
              @click="openHandbackConfirm"
            >
              <iconRobot :size="15" aria-hidden="true" />
              <span>交还</span>
            </actionButton>
            <div v-else class="dockHandbackConfirm">
              <span class="dockConfirmText">交还给 Agent？</span>
              <actionButton
                variant="brand"
                size="small"
                :loading="handbackPending"
                @click="confirmHandback"
              >
                确认交还
              </actionButton>
              <actionButton
                variant="ghost"
                size="small"
                :disabled="handbackPending"
                @click="cancelHandbackConfirm"
              >
                取消
              </actionButton>
            </div>
          </template>

          <actionButton
            v-if="showTouchKeyboardButton"
            variant="ghost"
            size="small"
            iconOnly
            aria-label="呼出键盘"
            title="呼出键盘"
            :disabled="!canInteract || closingSession"
            @click="focusInput"
          >
            <iconKeyboard :size="16" aria-hidden="true" />
          </actionButton>

          <actionButton
            variant="danger"
            size="small"
            :loading="closingSession"
            :disabled="!displaySession"
            @click="handleCloseBrowserSession"
          >
            <iconPower v-if="!closingSession" :size="15" aria-hidden="true" />
            <span>关闭浏览器</span>
          </actionButton>

          <actionButton
            variant="secondary"
            size="small"
            @click="collapseModal"
          >
            收起
          </actionButton>
        </div>
      </div>
    </template>

    <div class="dockModalBody">
      <div v-if="browserSessions.length > 1" class="dockSessionStrip" role="tablist" aria-label="运行中的浏览器">
        <button
          v-for="item in browserSessions"
          :key="item.browserSessionId"
          type="button"
          role="tab"
          class="dockSessionChip"
          :class="{
            active: item.browserSessionId === activeBrowserSessionId,
            attention: item.attention === 'sensitiveInput',
            human: item.control === 'human',
          }"
          :aria-selected="item.browserSessionId === activeBrowserSessionId"
          @click="switchSession(item.browserSessionId)"
        >
          <span class="dockSessionDot" />
          <span class="dockSessionSource">{{ formatSessionSource(item) }}</span>
          <span class="dockSessionHost">{{ formatBrowserHost(item.url) || item.title || "新标签页" }}</span>
        </button>
      </div>

      <div class="dockTabStrip">
        <div class="dockTabList" role="tablist" aria-label="浏览器标签页">
          <div
            v-for="tab in currentTabs"
            :key="tab.tabId"
            class="dockTabItem"
            :class="{ active: tab.tabId === currentTabId }"
          >
            <button
              type="button"
              role="tab"
              class="dockTabButton"
              :aria-selected="tab.tabId === currentTabId"
              :title="tab.title || tab.url || '新标签页'"
              :disabled="!canInteract || navigationPending || closingSession"
              @click="selectTab(tab.tabId)"
            >
              {{ formatTabLabel(tab) }}
            </button>
            <button
              v-if="currentTabs.length > 1"
              type="button"
              class="dockTabClose"
              aria-label="关闭标签页"
              :disabled="!canInteract || navigationPending || closingSession"
              @click.stop="closeTab(tab.tabId)"
            >
              <iconX :size="13" />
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
          @click="newTab()"
        >
          <iconPlus :size="15" aria-hidden="true" />
        </actionButton>
      </div>

      <div class="dockNavBar">
        <div class="dockNavButtons">
          <actionButton
            variant="ghost"
            size="compact"
            iconOnly
            aria-label="后退"
            title="后退"
            :disabled="!canNavigate || !canGoBack || closingSession"
            @click="navigateBrowser({ type: 'back' })"
          >
            <iconArrowLeft :size="15" aria-hidden="true" />
          </actionButton>
          <actionButton
            variant="ghost"
            size="compact"
            iconOnly
            aria-label="前进"
            title="前进"
            :disabled="!canNavigate || !canGoForward || closingSession"
            @click="navigateBrowser({ type: 'forward' })"
          >
            <iconArrowRight :size="15" aria-hidden="true" />
          </actionButton>
          <actionButton
            variant="ghost"
            size="compact"
            iconOnly
            aria-label="刷新"
            title="刷新"
            :disabled="!canNavigate || closingSession"
            @click="navigateBrowser({ type: 'reload' })"
          >
            <iconRefresh :size="15" aria-hidden="true" />
          </actionButton>
        </div>
        <textInput
          v-model="addressDraft"
          size="small"
          class="dockAddressInput"
          aria-label="网页地址"
          placeholder="输入网址后按回车访问"
          :disabled="!canNavigate || closingSession"
          @focus="onAddressFocus"
          @blur="onAddressBlur"
          @keydown.enter="submitAddress"
        />
      </div>

      <div v-if="handbackConfirming && canHandback" class="dockNotice dockConfirmNotice" role="region" aria-label="确认交还控制权">
        <iconRobot :size="15" />
        <span>交还后，若你在此会话中登录过账号，Agent 将以该身份继续操作；会话关闭时临时资料会一并删除。确认交还即视为授权。</span>
      </div>

      <div v-if="activeAttention" class="dockNotice dockWarningNotice" role="status" aria-live="polite">
        <iconLock :size="15" />
        <span>检测到密码、支付卡或验证码输入框，已交由你亲自输入，完成后点击右上角“交还”。若当前通过跨端接力访问，在画面中输入的内容会经过中继连接，建议在电脑本机输入。</span>
      </div>

      <div v-if="bannerErrorText" class="dockNotice dockErrorNotice" role="alert">
        <iconAlertCircle :size="15" />
        <span>{{ bannerErrorText }}</span>
      </div>

      <div class="dockViewportOuter">
        <div
          class="dockScreenFrame"
          :class="{ interactive: canInteract && !closingSession }"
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
          @wheel.prevent="wheelScreen"
        >
          <textarea
            ref="keyboardInput"
            class="dockHiddenInput"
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
            @compositionend="commitComposition"
          />
          <img
            v-if="frame"
            ref="frameImage"
            class="dockScreenImage"
            :src="frame"
            :alt="displayTitle"
            draggable="false"
            @error="frameError"
          />
          <div v-else class="dockPlaceholder">
            <spinnerIcon v-if="status === 'connecting' || status === 'waiting'" :size="20" />
            <span>{{ placeholderText }}</span>
          </div>
        </div>
      </div>

      <div class="dockFooterMeta">
        <span>{{ footerStatusText }}</span>
        <span class="tabularNums">1280 × 800</span>
      </div>
    </div>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute } from "vue-router";
import {
  IconAlertCircle as iconAlertCircle,
  IconArrowLeft as iconArrowLeft,
  IconArrowRight as iconArrowRight,
  IconBrowser as iconBrowser,
  IconHandStop as iconHandStop,
  IconKeyboard as iconKeyboard,
  IconLock as iconLock,
  IconPlus as iconPlus,
  IconPower as iconPower,
  IconRefresh as iconRefresh,
  IconRobot as iconRobot,
  IconX as iconX,
} from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import { isMobile } from "@/lib/platform";
import { setupGuidePending } from "@/lib/setupGuide";
import { createBrowserViewer } from "./browserClient";
import {
  activeBrowserSessionId,
  allBrowserSessionsVisibleInline,
  browserModalOpen,
  browserSessions,
  browserSidebarVisible,
  closeBrowserModal,
  closeRemoteBrowserSession,
  formatBrowserHost,
  openBrowserModal,
  priorityBrowserSession,
  refreshBrowserSessions,
  requestBrowserSidebar,
  resolveBrowserSourceLabel,
  startBrowserPolling,
  stopBrowserPolling,
} from "./browserState";
import type { BrowserSessionSummary, BrowserTabSummary } from "./browserTypes";

const route = useRoute();
const addressDraft = ref("");
const addressFocused = ref(false);
const closingSession = ref(false);
const moduleOffsetDock = computed(() => !isMobile && route.path !== "/coda");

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
  getSessionId: () => activeBrowserSessionId.value,
  isActive: () => browserModalOpen.value,
  isInteractive: () => browserModalOpen.value && !closingSession.value,
  onClosed: () => {
    void refreshBrowserSessions().then(() => {
      if (!browserSessions.value.length) closeBrowserModal();
    });
  },
});

const pillVisible = computed(() => (
  !browserModalOpen.value
  && !browserSidebarVisible.value
  && !allBrowserSessionsVisibleInline.value
  && browserSessions.value.length > 0
  && !setupGuidePending.value
));

const priorityAttention = computed(() => priorityBrowserSession.value?.attention === "sensitiveInput");
const priorityHuman = computed(() => !priorityAttention.value && priorityBrowserSession.value?.control === "human");

const pillStatusText = computed(() => {
  if (priorityAttention.value) return "浏览器需你输入";
  if (priorityHuman.value) return "你正在操控浏览器";
  return "浏览器运行中";
});

const priorityMetaText = computed(() => {
  const session = priorityBrowserSession.value;
  if (!session) return "";
  const source = resolveBrowserSourceLabel(session);
  const host = formatBrowserHost(session.url);
  if (source && host) return `${source} · ${host}`;
  return source || host;
});

const pillAriaLabel = computed(() => {
  const meta = priorityMetaText.value ? `，${priorityMetaText.value}` : "";
  return `${pillStatusText.value}${meta}，点击打开远程浏览器面板`;
});

const summarySession = computed(() => (
  browserSessions.value.find(item => item.browserSessionId === activeBrowserSessionId.value)
));

const displaySession = computed(() => {
  const live = liveSession.value;
  if (live && live.browserSessionId === activeBrowserSessionId.value) return live;
  return summarySession.value;
});

const activeAttention = computed(() => displaySession.value?.attention === "sensitiveInput");

const activeSourceLabel = computed(() => {
  const summary = summarySession.value;
  if (summary) return resolveBrowserSourceLabel(summary);
  return "";
});

const displayTitle = computed(() => (
  displaySession.value?.title?.trim() || "受控浏览器"
));

const displayHost = computed(() => formatBrowserHost(displaySession.value?.url));

const currentTabId = computed(() => displaySession.value?.tabId || "");

const currentTabs = computed<BrowserTabSummary[]>(() => {
  const tabs = displaySession.value?.tabs;
  if (tabs && tabs.length > 0) return tabs;
  const session = displaySession.value;
  if (!session?.tabId) return [];
  return [{
    tabId: session.tabId,
    url: session.url,
    title: session.title,
    active: true,
  }];
});

const canGoBack = computed(() => Boolean(displaySession.value?.canGoBack));
const canGoForward = computed(() => Boolean(displaySession.value?.canGoForward));

const controlBadgeText = computed(() => {
  if (activeAttention.value) return "需你输入";
  if (isHumanControl.value) return "我控制中";
  return "Agent 控制中";
});

const showTouchKeyboardButton = computed(() => (
  isMobile || (typeof window !== "undefined" && window.matchMedia("(pointer: coarse)").matches)
));

const bannerErrorText = computed(() => (
  inputError.value || (status.value === "error" || (status.value === "ended" && frame.value) ? connectionMessage.value : "")
));

const placeholderText = computed(() => {
  if (!displaySession.value) return "当前没有活动浏览器";
  if (status.value === "connecting") return "正在连接浏览器画面…";
  if (status.value === "waiting") return "正在等待浏览器画面…";
  if (status.value === "error" || status.value === "ended") {
    return connectionMessage.value || "浏览器画面连接已断开";
  }
  if (status.value === "paused") return "画面流已暂停";
  return "等待画面首帧…";
});

const footerStatusText = computed(() => {
  if (controlHint.value) return controlHint.value;
  if (status.value === "live") {
    return isHumanControl.value
      ? "你正在直接操作页面；完成后可点击右上角“交还”"
      : "实时查看中；直接点击或输入画面即可接管控制";
  }
  return connectionMessage.value || "等待画面同步";
});

function refreshViewerStream() {
  syncStream(
    browserModalOpen.value,
    activeBrowserSessionId.value,
    undefined,
    summarySession.value?.status === "closed",
    false,
  );
}

watch(() => displaySession.value?.url, url => {
  if (!addressFocused.value) {
    addressDraft.value = url || "";
  }
}, { immediate: true });

watch(
  [browserModalOpen, activeBrowserSessionId, () => summarySession.value?.status === "closed"] as const,
  ([open, nextSessionId], previous) => {
    addressFocused.value = false;
    addressDraft.value = displaySession.value?.url || "";
    if (!open || nextSessionId !== previous?.[1]) {
      cancelHandbackConfirm();
    }
    refreshViewerStream();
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

function openPrioritySession() {
  const targetId = priorityBrowserSession.value?.browserSessionId;
  if (route.path === "/harness") {
    requestBrowserSidebar(targetId);
    return;
  }
  openBrowserModal(targetId);
}

function switchSession(sessionId: string) {
  if (!sessionId || sessionId === activeBrowserSessionId.value) return;
  activeBrowserSessionId.value = sessionId;
}

function collapseModal() {
  closeBrowserModal();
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
  const targetId = activeBrowserSessionId.value || displaySession.value?.browserSessionId;
  if (!targetId || closingSession.value) return;
  closingSession.value = true;
  try {
    await closeRemoteBrowserSession(targetId);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "关闭浏览器失败");
  } finally {
    closingSession.value = false;
  }
}

onMounted(() => {
  startBrowserPolling();
  bindLifecycle();
});

onBeforeUnmount(() => {
  stopBrowserPolling();
  disposeLifecycle();
});
</script>

<style scoped lang="scss">
.browserStatusDock {
  position: fixed;
  top: var(--browserStatusDockTop, calc(var(--windowInsetTop, 0px) + var(--uiSpace12)));
  left: 50%;
  transform: translateX(-50%);
  z-index: var(--uiZModeSwitch);
  max-width: min(560px, calc(100vw - 24px));
  transition: top 0.18s var(--uiEaseStandard);

  &.moduleOffsetDock {
    top: var(--browserStatusDockTop, calc(var(--windowInsetTop, 0px) + 64px));
  }

  &.mobileDock {
    top: calc(env(safe-area-inset-top, 0px) + 76px);
    max-width: calc(100vw - 24px);
  }
}

.dockCapsuleButton {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace8);
  max-width: 100%;
  min-height: var(--uiControlSm);
  padding: 5px var(--uiSpace12);
  border: 1px solid var(--uiBorderDefault);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(18px) saturate(1.15);
  backdrop-filter: blur(18px) saturate(1.15);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-weight: 500;
  cursor: pointer;
  transition: transform 0.16s var(--uiEaseStandard), background 0.16s var(--uiEaseStandard), border-color 0.16s var(--uiEaseStandard);

  &:hover {
    background: var(--uiBgElevated);
    border-color: var(--uiBorderControl);
  }

  &:active {
    transform: scale(0.985);
    box-shadow: var(--uiShadowPress);
  }
}

.dockDot {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrand);
}

.dockIconWrap {
  display: inline-flex;
  align-items: center;
  color: var(--uiBrandText);
  flex: none;
}

.browserStatusDock.humanDock {
  .dockCapsuleButton {
    border-color: var(--uiBrandFillPressed);
    background: var(--uiBrandTint);
  }

  .dockDot {
    background: var(--uiBrandText);
  }
}

.browserStatusDock.attentionDock {
  .dockCapsuleButton {
    border-color: var(--uiWarningIcon);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
  }

  .dockDot {
    background: var(--uiWarningIcon);
  }

  .dockIconWrap {
    color: var(--uiWarningText);
  }
}

.dockPrimaryText {
  flex: none;
  white-space: nowrap;
}

.dockMetaText {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.dockCount {
  flex: none;
  padding: 1px 6px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.dockModalHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  width: 100%;
  flex-wrap: wrap;
}

.dockHeaderMain {
  display: flex;
  align-items: center;
  gap: var(--uiSpace10);
  min-width: 0;
  flex: 1 1 280px;
}

.dockHeaderBadge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  width: var(--uiControlMd);
  height: var(--uiControlMd);
  border-radius: var(--uiRadiusControl);
  background: var(--uiBrandTint);
  color: var(--uiBrandText);

  &.human {
    background: var(--uiBrandContainer);
    color: var(--uiOnBrandContainer);
  }

  &.attention {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
  }
}

.dockTitleBlock {
  min-width: 0;
  flex: 1;
}

.dockTitleRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  flex-wrap: wrap;
}

.dockModalTitle {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--uiFontTitleSm);
  line-height: var(--uiLineTitleSm);
  font-weight: 600;
  color: var(--uiTextPrimary);
  max-width: 320px;
}

.dockSourceChip,
.dockControlChip {
  flex: none;
  padding: 2px 8px;
  border-radius: var(--uiRadiusFull);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  font-weight: 500;
}

.dockSourceChip {
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
}

.dockControlChip {
  background: var(--uiBrandTint);
  color: var(--uiBrandText);

  &.human {
    background: var(--uiBrandContainer);
    color: var(--uiOnBrandContainer);
  }

  &.attention {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
  }
}

.dockHeaderSubtitle {
  margin-top: 2px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.dockHeaderActions {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  flex-wrap: wrap;
}

.dockHandbackConfirm {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  padding: 2px 6px;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillSubtle);
}

.dockConfirmText {
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
  white-space: nowrap;
}

.dockModalBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.dockSessionStrip {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  overflow-x: auto;
  padding-bottom: var(--uiSpace2);
}

.dockSessionChip {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  flex: none;
  max-width: 240px;
  padding: 5px var(--uiSpace10);
  border: 1px solid var(--uiBorderDefault);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  cursor: pointer;

  &.active {
    border-color: var(--uiBrandFillPressed);
    background: var(--uiBrandTint);
    color: var(--uiTextPrimary);
  }

  &.attention .dockSessionDot {
    background: var(--uiWarningIcon);
  }

  &.human .dockSessionDot {
    background: var(--uiBrandText);
  }
}

.dockSessionDot {
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrand);
}

.dockSessionSource {
  flex: none;
  font-weight: 500;
}

.dockSessionHost {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--uiTextTertiary);
}

.dockTabStrip {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
}

.dockTabList {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  flex: 1;
  min-width: 0;
  overflow-x: auto;
}

.dockTabItem {
  display: inline-flex;
  align-items: center;
  max-width: 196px;
  border: 1px solid var(--uiBorderSubtle);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);

  &.active {
    border-color: var(--uiBorderDefault);
    background: var(--uiBgSurface);
  }
}

.dockTabButton {
  min-width: 0;
  max-width: 168px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  padding: 5px var(--uiSpace8);
  border: 0;
  background: transparent;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  cursor: pointer;

  &:disabled {
    opacity: 0.6;
    cursor: default;
  }
}

.dockTabClose {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  margin-right: 2px;
  border: 0;
  border-radius: var(--uiRadiusXs);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }
}

.dockNavBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.dockNavButtons {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace2);
  flex: none;
}

.dockAddressInput {
  flex: 1;
  min-width: 0;
}

.dockNotice {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  > svg {
    flex: none;
    margin-top: 1px;
  }
}

.dockConfirmNotice {
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
}

.dockWarningNotice {
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
}

.dockErrorNotice {
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
}

.dockViewportOuter {
  display: flex;
  justify-content: center;
  width: 100%;
  border: 1px solid var(--uiBorderDefault);
  border-radius: var(--uiRadiusControl);
  background: var(--uiTerminalBg);
  padding: var(--uiSpace6);
}

.dockScreenFrame {
  position: relative;
  width: min(100%, calc((100dvh - 320px) * 1.6));
  max-width: 100%;
  min-width: min(280px, 100%);
  aspect-ratio: 16 / 10;
  overflow: hidden;
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgSurface);

  &.interactive {
    cursor: pointer;
    touch-action: none;
  }
}

.dockHiddenInput {
  position: fixed;
  top: 0;
  left: -9999px;
  width: 1px;
  height: 1px;
  opacity: 0;
  pointer-events: none;
  resize: none;
  font-size: 16px;
}

.dockScreenImage {
  display: block;
  width: 100%;
  height: 100%;
  user-select: none;
  -webkit-user-drag: none;
}

.dockPlaceholder {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace8);
  width: 100%;
  height: 100%;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontBodySm);
}

.dockFooterMeta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.dockPill-enter-active,
.dockPill-leave-active {
  transition: opacity 0.18s var(--uiEaseStandard), transform 0.18s var(--uiEaseStandard);
}

.dockPill-enter-from,
.dockPill-leave-to {
  opacity: 0;
  transform: translateX(-50%) translateY(-8px);
}

:global(.modalDialogPanel.browserDockDialog) {
  max-height: calc(100dvh - 24px);
}

@media (max-width: 640px) {
  .dockMetaText {
    display: none;
  }

  .dockScreenFrame {
    width: 100%;
  }
}

@media (prefers-reduced-motion: reduce) {
  .browserStatusDock,
  .dockCapsuleButton,
  .dockPill-enter-active,
  .dockPill-leave-active {
    transition: none;
  }
}
</style>
