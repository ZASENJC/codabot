<template>
  <section
    v-if="tools.length"
    ref="panelRoot"
    class="browserPanel"
    :class="{
      isLive: effectiveStatus === 'live',
      isRunning: isActionRunning,
      isHuman: isHumanControl && showControlBar,
      isAttention: showSensitivePrompt,
      isSidebarHost: hasSidebarHost,
      isSidebarSynced: inSidebar,
      isClickableCard: canOpenInSidebar,
    }"
    aria-label="应用内浏览器">
    <header class="browserCardHead">
      <span class="browserHeadBadge" aria-hidden="true">
        <icon-browser :size="20" :strokeWidth="1.65" />
        <span class="browserHeadDot" :class="statusDotClass" />
      </span>
      <div class="browserHeadCopy">
        <div class="browserHeadTitle" :title="primaryTitle">{{ primaryTitle }}</div>
        <div class="browserHeadSub" :title="session?.url || secondarySubtitle">{{ secondarySubtitle }}</div>
      </div>
      <div class="browserHeadActions">
        <button
          v-if="canHandback && !hasSidebarHost"
          type="button"
          class="browserHeadPill"
          :disabled="handbackPending"
          @click="openHandbackConfirm">
          <icon-arrow-back-up :size="13" aria-hidden="true" />
          <span>交还</span>
        </button>
        <button
          v-if="canOpenInSidebar"
          type="button"
          class="browserHeadIconBtn"
          :class="{ active: inSidebar }"
          :aria-label="inSidebar ? '已在右侧边栏显示，点击定位' : '在右侧边栏打开浏览器'"
          :title="inSidebar ? '已在右侧边栏显示，点击定位' : '在右侧边栏打开浏览器'"
          @click="openInSidebar">
          <icon-layout-sidebar-right-expand :size="16" aria-hidden="true" />
        </button>
        <button
          v-else-if="!hasSidebarHost && (displayFrame || effectiveStatus === 'live')"
          type="button"
          class="browserHeadIconBtn"
          aria-label="放大查看并操控浏览器"
          title="放大查看并操控浏览器"
          @click="expanded = true">
          <icon-maximize :size="15" aria-hidden="true" />
        </button>
      </div>
    </header>

    <div v-if="showControlBar && !hasSidebarHost && handbackConfirming && canHandback" class="browserHandbackConfirm" role="region" aria-label="确认交还控制权">
      <p class="handbackConfirmText">交还后，若你在此会话中登录过账号，Agent 将以该身份继续操作；会话关闭时临时资料会一并删除。确认交还即视为授权。</p>
      <div class="handbackConfirmActions">
        <button type="button" class="handbackCancelButton" :disabled="handbackPending" @click="cancelHandbackConfirm">取消</button>
        <button type="button" class="handbackSubmitButton" :disabled="handbackPending" :aria-busy="handbackPending || undefined" @click="confirmHandback">
          <spinnerIcon v-if="handbackPending" :size="12" />
          <span>{{ handbackPending ? "交还中…" : "确认交还" }}</span>
        </button>
      </div>
    </div>

    <p v-if="showControlBar && !hasSidebarHost && controlHint && !inputError" class="browserControlHint" role="status" aria-live="polite">{{ controlHint }}</p>

    <div v-if="showSensitivePrompt" class="browserSensitiveNotice" role="status" aria-live="polite">
      <div class="sensitiveBody">
        <icon-lock class="sensitiveIcon" :size="14" aria-hidden="true" />
        <p class="sensitiveText">检测到密码、支付卡或验证码输入框，已交由你亲自输入。若当前通过跨端接力访问，在画面中输入的密码会经过中继连接，建议在电脑本机输入。</p>
      </div>
      <div v-if="hasSidebarHost" class="sensitiveActions">
        <button type="button" class="sensitiveExpandButton" @click="openInSidebar">
          <icon-layout-sidebar-right-expand :size="12" aria-hidden="true" />
          <span>在侧边栏输入</span>
        </button>
      </div>
      <div v-else-if="!expanded && displayFrame" class="sensitiveActions">
        <button type="button" class="sensitiveExpandButton" @click="expanded = true">
          <icon-maximize :size="12" aria-hidden="true" />
          <span>放大输入</span>
        </button>
      </div>
    </div>

    <p v-if="displayError" class="browserToolError" role="alert">{{ displayError }}</p>

    <div class="browserViewportWrap">
      <teleport :to="dialogScreenTarget || 'body'" :disabled="!expanded || !dialogScreenTarget">
        <div
          class="browserPanelScreen"
          :class="{
            expandedScreen: expanded,
            clickablePreview: canOpenInSidebar && !expanded,
            interactiveScreen: canInteract && (!hasSidebarHost || expanded),
            hasFrame: Boolean(displayFrame),
            endedFrame: Boolean(displayFrame) && effectiveStatus === 'ended',
          }"
          :role="canOpenInSidebar && !expanded ? 'button' : undefined"
          :tabindex="canOpenInSidebar && !expanded ? 0 : undefined"
          :aria-label="canOpenInSidebar && !expanded ? (inSidebar ? '定位侧边栏中的浏览器' : '点击在侧边栏中打开浏览器') : undefined"
          :aria-busy="effectiveStatus === 'connecting' || effectiveStatus === 'waiting'"
          @pointerdown="capturePointer"
          @mousedown="onScreenMousedown"
          @pointermove="moveScreen"
          @pointerup="upScreen"
          @mouseup="upScreen"
          @pointercancel="resetInput"
          @lostpointercapture="lostPointer"
          @pointerleave="leaveScreen"
          @click.prevent="onScreenClick"
          @keydown.enter.prevent="onScreenKeyActivate"
          @keydown.space.prevent="onScreenKeyActivate"
          @auxclick.prevent
          @contextmenu.prevent
          @wheel="onScreenWheel">
          <img
            v-if="displayFrame"
            ref="frameImage"
            class="browserFrame"
            :src="displayFrame"
            :alt="session?.title ? `${session.title}的浏览器画面` : '应用内浏览器画面'"
            draggable="false"
            @error="frameError" />
          <div v-if="!displayFrame" class="browserNotice" role="status" aria-live="polite">
            <spinnerIcon v-if="effectiveStatus === 'connecting' || effectiveStatus === 'waiting'" class="is-loading" :size="20" />
            <icon-alert-circle v-else-if="effectiveStatus === 'error'" :size="20" aria-hidden="true" />
            <icon-browser v-else :size="22" aria-hidden="true" />
            <span class="noticeText">{{ connectionMessage || statusLabel }}</span>
            <span v-if="browserAddress && effectiveStatus === 'ended'" class="noticeUrl">{{ browserAddress }}</span>
          </div>
          <textarea
            ref="keyboardInput"
            class="browserKeyboardInput"
            aria-label="输入到网页"
            autocomplete="off"
            autocapitalize="off"
            spellcheck="false"
            :disabled="!canInteract"
            @keydown="keyScreen"
            @keyup="keyScreen"
            @blur="resetInput"
            @input="textScreen"
            @compositionstart="composing = true"
            @compositionend="commitComposition" />
        </div>
      </teleport>
    </div>

    <modalDialog
      v-model="expanded"
      dialogClass="browserPanelDialog"
      width="min(960px, calc(100vw - 24px))"
      alignCenter
      destroyOnClose
      :showClose="false"
      :closeOnClickModal="false"
      :closeOnPressEscape="false"
      @closed="keyboardInput?.blur()">
      <template #header="{ titleId }">
        <div class="browserDialogHeader">
          <div class="browserDialogMain">
            <icon-browser :size="17" aria-hidden="true" />
            <span :id="titleId" class="browserDialogTitle" :title="session?.url">{{ session?.title || browserAddress || "应用内浏览器" }}</span>
          </div>
          <div class="browserDialogRight">
            <div v-if="showControlBar" class="browserDialogControl">
              <span class="browserControlBadge" :class="{ humanControl: isHumanControl }" role="status">
                <icon-hand-stop v-if="isHumanControl" :size="13" aria-hidden="true" />
                <icon-robot v-else :size="13" aria-hidden="true" />
                <span>{{ isHumanControl ? "我控制中" : "Agent 控制中" }}</span>
              </span>
              <button v-if="canHandback" type="button" class="browserHandbackTrigger" :disabled="handbackPending" @click="openHandbackConfirm">
                <icon-arrow-back-up :size="13" aria-hidden="true" />
                <span>交还</span>
              </button>
            </div>
            <actionButton variant="secondary" size="small" @click="expanded = false">
              <icon-x :size="14" aria-hidden="true" />
              <span>关闭</span>
            </actionButton>
          </div>
        </div>
        <nav class="browserNavigation" aria-label="网页导航">
          <div class="browserNavButtons">
            <actionButton variant="ghost" size="compact" iconOnly aria-label="后退" title="后退" :disabled="!canNavigate || !session?.canGoBack" @click="navigateBrowser({ type: 'back' })">
              <icon-arrow-left :size="15" aria-hidden="true" />
            </actionButton>
            <actionButton variant="ghost" size="compact" iconOnly aria-label="前进" title="前进" :disabled="!canNavigate || !session?.canGoForward" @click="navigateBrowser({ type: 'forward' })">
              <icon-arrow-right :size="15" aria-hidden="true" />
            </actionButton>
            <actionButton variant="ghost" size="compact" iconOnly aria-label="刷新" title="刷新" :disabled="!canNavigate" :loading="navigationPending" @click="navigateBrowser({ type: 'reload' })">
              <icon-refresh v-if="!navigationPending" :size="15" aria-hidden="true" />
            </actionButton>
          </div>
          <textInput
            v-model="addressDraft"
            size="small"
            class="browserAddressInput"
            aria-label="网页地址"
            placeholder="输入网址，按 Enter 访问"
            :disabled="!canNavigate"
            @focus="addressFocused = true"
            @blur="finishAddressEdit"
            @keydown.enter="navigateAddress" />
        </nav>
        <div v-if="showControlBar && handbackConfirming && canHandback" class="browserHandbackConfirm dialogHandbackConfirm" role="region" aria-label="确认交还控制权">
          <p class="handbackConfirmText">交还后，若你在此会话中登录过账号，Agent 将以该身份继续操作；会话关闭时临时资料会一并删除。确认交还即视为授权。</p>
          <div class="handbackConfirmActions">
            <button type="button" class="handbackCancelButton" :disabled="handbackPending" @click="cancelHandbackConfirm">取消</button>
            <button type="button" class="handbackSubmitButton" :disabled="handbackPending" :aria-busy="handbackPending || undefined" @click="confirmHandback">
              <spinnerIcon v-if="handbackPending" :size="12" />
              <span>{{ handbackPending ? "交还中…" : "确认交还" }}</span>
            </button>
          </div>
        </div>
      </template>

      <div v-if="showSensitivePrompt" class="browserSensitiveNotice dialogSensitiveNotice" role="status" aria-live="polite">
        <div class="sensitiveBody">
          <icon-lock class="sensitiveIcon" :size="15" aria-hidden="true" />
          <p class="sensitiveText">检测到密码、支付卡或验证码输入框，已交由你亲自输入。若当前通过跨端接力访问，在画面中输入的密码会经过中继连接，建议在电脑本机输入。</p>
        </div>
      </div>
      <p v-if="showControlBar && controlHint && !inputError" class="browserControlHint dialogControlHint" role="status" aria-live="polite">{{ controlHint }}</p>
      <p v-if="displayError" class="browserNavigationError" role="alert">{{ displayError }}</p>
      <div ref="dialogScreenTarget" class="browserDialogScreenSlot" />
    </modalDialog>
  </section>
</template>

<script lang="ts">
let inlineViewerSeq = 0;
</script>

<script setup lang="ts">
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import textInput from "@/components/ui/textInput.vue";
import { useAgentScope } from "@/components/agent/scope";
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import {
  IconAlertCircle,
  IconArrowBackUp,
  IconArrowLeft,
  IconArrowRight,
  IconBrowser,
  IconHandStop,
  IconLayoutSidebarRightExpand,
  IconLock,
  IconMaximize,
  IconRefresh,
  IconRobot,
  IconX,
} from "@tabler/icons-vue";
import type { ToolCall } from "@coda/contracts/agent/toolCalls";
import {
  createBrowserViewer,
  parseBrowserToolSession,
  type BrowserViewerStatus,
  type ParsedBrowserToolSession,
} from "./browserClient";
import {
  browserLatestFrames,
  browserSessions,
  browserSidebarSessionId,
  browserSidebarVisible,
  clearInlineBrowserVisible,
  formatBrowserHost,
  notifyBrowserActivity,
  requestBrowserSidebar,
  setInlineBrowserVisible,
} from "./browserState";
import type { BrowserInput } from "./browserTypes";

const props = withDefaults(defineProps<{
  tools: ToolCall[];
  fallbackSessionId?: string;
  directory?: string;
  toolSessionId?: string;
  active: boolean;
  live?: boolean;
  interactive?: boolean;
}>(), { interactive: true });

type BrowserScope = { directory: string } | { toolSessionId: string };

const viewerId = `inlineBrowser-${++inlineViewerSeq}`;
const agentScope = useAgentScope();
const hasSidebarHost = computed(() => Boolean(agentScope.openBrowserInSidebar));
const browserScope = computed<BrowserScope | undefined>(() => (
  props.toolSessionId
    ? { toolSessionId: props.toolSessionId }
    : props.directory
      ? { directory: props.directory }
      : undefined
));

const panelRoot = ref<HTMLElement>();
const isOnScreen = ref(true);
const latestTool = computed(() => props.tools.at(-1));
const toolSession = shallowRef<ParsedBrowserToolSession>();
const expanded = ref(false);
const dialogScreenTarget = ref<HTMLElement>();
const addressDraft = ref("");
const addressFocused = ref(false);

const directoryBasename = computed(() => {
  const dir = props.directory?.trim();
  if (!dir) return "";
  return dir.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "";
});

// 首次调用 `open` 尚未返回 `browserSessionId`（或上游包装结果未携带 ID）时，从当前运行会话里匹配同工作区/同来源会话。
const inferredLiveSession = computed(() => {
  if (props.live === false || toolSession.value?.browserSessionId) return undefined;
  const running = browserSessions.value.filter(item => item.status === "running");
  if (!running.length) return undefined;
  if (directoryBasename.value) {
    const matched = running
      .filter(item => item.sourceKind === "workspace" && item.workspaceName === directoryBasename.value)
      .sort((a, b) => b.updatedAt - a.updatedAt);
    if (matched.length) return matched[0];
  }
  if (agentScope.kind === "bot") {
    const matched = running
      .filter(item => item.sourceKind === "bot")
      .sort((a, b) => b.updatedAt - a.updatedAt);
    if (matched.length === 1) return matched[0];
  }
  if (running.length === 1 && (latestTool.value?.status === "running" || hasSidebarHost.value)) {
    return running[0];
  }
  return undefined;
});

const resolvedSessionId = computed(() => (
  toolSession.value?.browserSessionId || inferredLiveSession.value?.browserSessionId
));

const sharedSession = computed(() => {
  const id = resolvedSessionId.value;
  return id ? browserSessions.value.find(item => item.browserSessionId === id) : undefined;
});

const inSidebar = computed(() => Boolean(
  hasSidebarHost.value
  && props.live !== false
  && browserSidebarVisible.value
  && resolvedSessionId.value
  && browserSidebarSessionId.value === resolvedSessionId.value,
));

const viewer = createBrowserViewer({
  getSessionId: () => resolvedSessionId.value,
  getScope: () => browserScope.value,
  isActive: () => props.active && props.live !== false && !inSidebar.value,
  isInteractive: () => props.interactive && (!hasSidebarHost.value || expanded.value),
});

const {
  liveSession,
  streamSynced,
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
  canHandback,
  resetInput,
  openHandbackConfirm,
  cancelHandbackConfirm,
  confirmHandback,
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
} = viewer;

const session = computed<ParsedBrowserToolSession | undefined>(() => {
  const base = toolSession.value ?? (resolvedSessionId.value ? { browserSessionId: resolvedSessionId.value } : undefined);
  const merged = sharedSession.value ? { ...(base ?? {}), ...sharedSession.value } : base;
  if (liveSession.value) return { ...(merged ?? {}), ...liveSession.value };
  return merged;
});

const isHumanControl = computed(() => session.value?.control === "human");
const isActionRunning = computed(() => latestTool.value?.status === "running");

const displayFrame = computed(() => {
  const id = session.value?.browserSessionId;
  if (props.live === false) return frame.value || (id ? browserLatestFrames[id] : "") || "";
  if (inSidebar.value && id && browserLatestFrames[id]) return browserLatestFrames[id];
  return frame.value || (id ? browserLatestFrames[id] : "") || "";
});

const effectiveStatus = computed<BrowserViewerStatus>(() => {
  if (inSidebar.value && session.value?.status !== "closed") return displayFrame.value ? "live" : "connecting";
  if (props.live !== false && sharedSession.value?.status === "closed") return "ended";
  return status.value;
});

const canOpenInSidebar = computed(() => Boolean(
  hasSidebarHost.value
  && effectiveStatus.value !== "ended"
  && (
    (session.value?.browserSessionId && (props.live !== false || sharedSession.value?.status === "running"))
    || (props.live !== false && latestTool.value?.status === "running")
  ),
));

const canNavigate = computed(() => viewer.canNavigate.value && Boolean(browserScope.value));
const showControlBar = computed(() => props.live !== false && session.value?.status === "running" && effectiveStatus.value !== "ended");

const requestedUrl = computed(() => {
  const raw = latestTool.value?.args?.url;
  return typeof raw === "string" ? raw.trim() : "";
});

const browserAddress = computed(() => (
  formatBrowserHost(session.value?.url || requestedUrl.value)
));

const statusLabel = computed(() => ({
  waiting: session.value ? "正在等待网页画面…" : latestTool.value?.status === "running" ? "正在启动应用内浏览器…" : "暂无浏览器画面",
  connecting: "正在连接浏览器画面…",
  live: "正在使用应用内浏览器",
  paused: "浏览器画面快照",
  ended: "浏览器会话已结束",
  error: "画面连接失败",
})[effectiveStatus.value]);

const toolError = computed(() => {
  const tool = latestTool.value;
  if (tool?.status === "interrupted") return "浏览器操作已中断";
  if (tool?.status !== "error") return "";
  try {
    const result: unknown = JSON.parse(tool.result ?? "null");
    if (result && typeof result === "object" && "error" in result && typeof result.error === "string") return result.error;
  } catch { /* 工具失败也可能返回普通文本。 */ }
  return tool.result?.trim() || "浏览器操作失败";
});

const sensitiveInputBlocked = computed(() => {
  const tool = latestTool.value;
  if (tool?.status !== "error") return false;
  const raw = tool.result?.trim() || "";
  if (!raw) return false;
  try {
    const parsed: unknown = JSON.parse(raw.split("\n", 1)[0]!);
    if (parsed && typeof parsed === "object") {
      const record = parsed as Record<string, unknown>;
      if (record.code === "SENSITIVE_INPUT") return true;
      if (record.details && typeof record.details === "object" && (record.details as Record<string, unknown>).code === "SENSITIVE_INPUT") return true;
      if (typeof record.error === "string" && record.error.includes("SENSITIVE_INPUT")) return true;
    }
  } catch { /* 工具失败也可能返回普通文本。 */ }
  return raw.includes("SENSITIVE_INPUT") || /敏感输入|(密码|支付卡|验证码).*(输入框|亲自输入|代填)/.test(raw);
});

const liveClearedAttention = computed(() => (
  props.live !== false
  && effectiveStatus.value !== "ended"
  && (
    (streamSynced.value && liveSession.value?.status === "running" && liveSession.value.attention === undefined)
    || (inSidebar.value && sharedSession.value?.status === "running" && sharedSession.value.attention === undefined)
  )
));

const showSensitivePrompt = computed(() => (
  session.value?.attention === "sensitiveInput"
  || (sensitiveInputBlocked.value && !liveClearedAttention.value)
));

const displayError = computed(() => inputError.value || (showSensitivePrompt.value ? "" : toolError.value));

const runningActionLabels: Record<string, string> = {
  open: "正在打开网页",
  navigate: "正在访问网页",
  snapshot: "正在读取页面结构",
  read: "正在读取页面正文",
  hover: "正在悬停页面元素",
  click: "正在点击页面元素",
  type: "正在页面中输入内容",
  pressKey: "正在发送按键",
  scroll: "正在滚动页面",
  screenshot: "正在截取网页画面",
  tabs: "正在查看标签页",
  newTab: "正在打开新标签页",
  selectTab: "正在切换标签页",
  closeTab: "正在关闭标签页",
  close: "正在关闭浏览器",
};

const doneActionLabels: Record<string, string> = {
  open: "已打开网页",
  navigate: "已访问网页",
  snapshot: "已读取页面",
  read: "已读取页面正文",
  hover: "已悬停页面",
  click: "已点击页面",
  type: "已填写内容",
  pressKey: "已发送按键",
  scroll: "已滚动页面",
  screenshot: "已截取网页画面",
  tabs: "已查看标签页",
  newTab: "已打开标签页",
  selectTab: "已切换标签页",
  closeTab: "已关闭标签页",
  close: "已关闭浏览器",
};

const cleanedPageTitle = computed(() => {
  const title = session.value?.title?.trim() || "";
  if (!title || title.toLowerCase() === "about:blank") return "";
  return title;
});

// 卡片主标题（类似 P2 第一行：执行动作或当前页面标题）。
const primaryTitle = computed(() => {
  if (showSensitivePrompt.value) return "需要你亲自输入";
  const tool = latestTool.value;
  const action = typeof tool?.args?.action === "string" ? tool.args.action : "";
  if (tool?.status === "running") {
    if ((action === "open" || action === "navigate" || action === "newTab") && requestedUrl.value) {
      const host = formatBrowserHost(requestedUrl.value);
      return host ? `正在打开 ${host}` : "正在打开网页";
    }
    return runningActionLabels[action] || (cleanedPageTitle.value || "正在操作浏览器");
  }
  if (tool?.status === "error") return "浏览器操作未完成";
  if (tool?.status === "interrupted") return "浏览器操作已中断";
  if (action === "close") return "已关闭浏览器";
  if (cleanedPageTitle.value) return cleanedPageTitle.value;
  if (browserAddress.value) return browserAddress.value;
  return doneActionLabels[action] || "应用内浏览器";
});

// 卡片副标题（类似 P2 第二行：「正在使用应用内浏览器」及当前状态/域名）。
const secondarySubtitle = computed(() => {
  const host = browserAddress.value;
  const suffix = host && host !== primaryTitle.value ? ` · ${host}` : "";
  if (showSensitivePrompt.value) return `等待你在浏览器中输入${suffix}`;
  if (inSidebar.value && effectiveStatus.value === "live") {
    return `${isHumanControl.value ? "我控制中" : "已在右侧边栏同步"}${suffix}`;
  }
  if (effectiveStatus.value === "live") {
    return `${isHumanControl.value ? "我控制中" : "正在使用应用内浏览器"}${suffix}`;
  }
  if (effectiveStatus.value === "connecting" || effectiveStatus.value === "waiting") {
    return `正在启动应用内浏览器${suffix}`;
  }
  if (effectiveStatus.value === "ended") {
    return `已结束应用内浏览器${suffix}`;
  }
  if (effectiveStatus.value === "paused") {
    return `应用内浏览器画面${suffix}`;
  }
  return connectionMessage.value || `应用内浏览器连接异常${suffix}`;
});

const statusDotClass = computed(() => {
  if (showSensitivePrompt.value) return "attention";
  if (effectiveStatus.value === "error") return "error";
  if (effectiveStatus.value === "live") {
    if (isHumanControl.value) return "human";
    return isActionRunning.value ? "live pulsing" : "live";
  }
  if (effectiveStatus.value === "connecting" || effectiveStatus.value === "waiting") return "connecting";
  return "idle";
});

function readSession(tool: ToolCall): ParsedBrowserToolSession | undefined {
  return parseBrowserToolSession(tool.result);
}

watch(
  () => [
    latestTool.value?.id,
    latestTool.value?.result,
    latestTool.value?.status,
    latestTool.value?.args?.browserSessionId,
    props.tools.length,
    props.fallbackSessionId,
  ] as const,
  (current, previous) => {
    const tool = latestTool.value;
    if (!tool) {
      toolSession.value = undefined;
      return;
    }
    if (props.live !== false) notifyBrowserActivity();
    const direct = readSession(tool);
    let next = direct;
    const requestedId = tool.args?.browserSessionId;
    if (!next && typeof requestedId === "string" && requestedId.trim()) {
      const trimmedId = requestedId.trim();
      next = toolSession.value?.browserSessionId === trimmedId ? toolSession.value : { browserSessionId: trimmedId };
      for (let index = props.tools.length - 2; index >= 0; index--) {
        const candidate = readSession(props.tools[index]!);
        if (candidate?.browserSessionId === trimmedId) {
          next = candidate;
          break;
        }
      }
    }
    if (!next && (current[0] !== previous?.[0] || !toolSession.value)) {
      for (let index = props.tools.length - 2; index >= 0; index--) {
        next = readSession(props.tools[index]!);
        if (next) break;
      }
    }
    if (!next && props.fallbackSessionId) {
      next = toolSession.value?.browserSessionId === props.fallbackSessionId
        ? toolSession.value
        : { browserSessionId: props.fallbackSessionId };
    }
    if (next) {
      const currentSession = toolSession.value;
      if (currentSession && next.browserSessionId === currentSession.browserSessionId) {
        toolSession.value = direct ? { ...currentSession, ...direct } : { ...next, ...currentSession };
      } else {
        toolSession.value = next;
      }
    }
  },
  { immediate: true },
);

watch(() => session.value?.url, url => {
  if (!addressFocused.value) addressDraft.value = url || "";
}, { immediate: true });

function finishAddressEdit() {
  addressFocused.value = false;
  addressDraft.value = session.value?.url || "";
}

function navigateAddress(event: Event | KeyboardEvent) {
  if (event instanceof KeyboardEvent && event.isComposing) return;
  event.preventDefault();
  if (!canNavigate.value) return;
  const raw = addressDraft.value.trim();
  if (!raw) return;
  const candidate = /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(raw) ? raw : `https://${raw}`;
  try {
    const url = new URL(candidate);
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) throw new Error();
    navigateBrowser({ type: "navigate", url: url.href });
    addressFocused.value = false;
  } catch {
    inputError.value = "请输入不含账号密码的有效 HTTP/HTTPS 网页地址";
  }
}

function navigateBrowser(input: Extract<BrowserInput, { type: "navigate" | "back" | "forward" | "reload" }>) {
  if (!canNavigate.value) return;
  viewer.navigateBrowser(input);
}

function openInSidebar() {
  expanded.value = false;
  const id = session.value?.browserSessionId;
  if (agentScope.openBrowserInSidebar?.(id)) return;
  requestBrowserSidebar(id, props.directory);
}

function onScreenMousedown(event: MouseEvent) {
  if (hasSidebarHost.value && !expanded.value) return;
  event.preventDefault();
  downScreen(event);
}

function onScreenWheel(event: WheelEvent) {
  if (hasSidebarHost.value && !expanded.value) return;
  event.preventDefault();
  wheelScreen(event);
}

function onScreenClick() {
  if (canOpenInSidebar.value && !expanded.value) openInSidebar();
}

function onScreenKeyActivate() {
  if (canOpenInSidebar.value && !expanded.value) openInSidebar();
}

watch(expanded, () => {
  resetInput();
  handbackConfirming.value = false;
});

watch(() => props.interactive, interactive => {
  if (!interactive) resetInput();
}, { flush: "sync" });

watch(
  () => [session.value?.browserSessionId, session.value?.status, session.value?.control, canInteract.value] as const,
  ([id, sessionStatus, control, interactive], previous) => {
    if (id !== previous?.[0] || sessionStatus !== "running" || control !== "human" || !interactive) {
      handbackConfirming.value = false;
    }
    if (id !== previous?.[0] || sessionStatus !== "running" || control !== "human") {
      controlHint.value = "";
    }
  },
);

watch(
  [
    () => props.active,
    browserScope,
    resolvedSessionId,
    () => toolSession.value?.status === "closed",
    () => props.live,
    inSidebar,
  ] as const,
  ([active, scope, sessionId, closed, live, mirrored]) => {
    if (!active || live === false) expanded.value = false;
    if (mirrored) {
      // 侧边栏已持有该会话的实时流：暂停内嵌卡片独立连接，共享最新帧零重复连接。
      viewer.syncStream(false, sessionId, scope, closed, true);
      return;
    }
    if (!scope && !hasSidebarHost.value) {
      viewer.syncStream(false, sessionId, undefined, closed, false);
      if (active && live !== false) status.value = "waiting";
      return;
    }
    // ACT: 同一浏览器可跨轮复用；旧轮只保留已收到的末帧，不重连获取后续轮次的画面。
    viewer.syncStream(active, sessionId, scope, closed, live === false);
  },
  { immediate: true },
);

// 对话内可见且处于活动态时告知全局状态胶囊，避免顶部胶囊与对话内方块重复叠放；滚出视口、切换会话或切走模式时自动恢复胶囊。
watch(
  [() => props.active, () => props.live, isOnScreen, effectiveStatus, resolvedSessionId] as const,
  ([active, live, visible, st, sessionId]) => {
    if (active && live !== false && visible && st !== "ended") {
      setInlineBrowserVisible(viewerId, sessionId);
    } else {
      clearInlineBrowserVisible(viewerId);
    }
  },
  { immediate: true },
);

let visibilityObserver: IntersectionObserver | undefined;

onMounted(() => {
  viewer.bindLifecycle();
  if (typeof IntersectionObserver !== "undefined" && panelRoot.value) {
    visibilityObserver = new IntersectionObserver(
      entries => {
        const entry = entries[entries.length - 1];
        if (entry) isOnScreen.value = entry.isIntersecting;
      },
      { threshold: 0.05 },
    );
    visibilityObserver.observe(panelRoot.value);
  }
});

onBeforeUnmount(() => {
  visibilityObserver?.disconnect();
  visibilityObserver = undefined;
  clearInlineBrowserVisible(viewerId);
  viewer.disposeLifecycle();
});
</script>

<style lang="scss">
.browserPanel {
  position: relative;
  display: flex;
  flex-direction: column;
  align-self: flex-start;
  flex-shrink: 0;
  gap: var(--uiSpace10);
  width: min(100%, 520px);
  min-width: 0;
  padding: var(--uiSpace10);
  box-sizing: border-box;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  box-shadow: inset 0 0 0 1px var(--uiBorderSubtle);
  transition: box-shadow var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);

  &.isClickableCard:hover {
    box-shadow: inset 0 0 0 1px var(--uiBorderDefault);
  }

  &.isClickableCard:has(.browserPanelScreen:focus-visible) {
    background: color-mix(in srgb, var(--uiBrand) 16%, var(--uiFillSubtle));
  }

  &.isSidebarSynced {
    box-shadow: inset 0 0 0 1px color-mix(in oklch, var(--uiBrand) 42%, var(--uiBorderSubtle));
  }

  &.isAttention {
    box-shadow: inset 0 0 0 1px color-mix(in oklch, var(--uiWarningIcon) 46%, var(--uiBorderSubtle));
  }

  .browserCardHead {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace10);
    min-width: 0;
    padding: var(--uiSpace2) var(--uiSpace4) 0;

    .browserHeadBadge {
      position: relative;
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      justify-content: center;
      width: 30px;
      height: 30px;
      color: var(--uiTextSecondary);

      .browserHeadDot {
        position: absolute;
        right: 2px;
        bottom: 2px;
        width: 8px;
        height: 8px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiTextDisabled);
        box-shadow: 0 0 0 2px color-mix(in srgb, var(--uiBgSurface) 95%, var(--uiTextPrimary));

        &.live {
          background: var(--uiSuccessIcon);
        }

        &.pulsing {
          animation: browserDotPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
        }

        &.human {
          background: var(--uiBrand);
        }

        &.attention {
          background: var(--uiWarningIcon);
        }

        &.connecting {
          background: var(--uiBrand);
          animation: browserDotPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
        }

        &.error {
          background: var(--uiDangerIcon);
        }
      }
    }

    .browserHeadCopy {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: 1px;
      min-width: 0;

      .browserHeadTitle {
        overflow: hidden;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        line-height: 18px;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .browserHeadSub {
        overflow: hidden;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .browserHeadActions {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace6);

      .browserHeadPill {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 26px;
        padding: 0 var(--uiSpace10);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font: inherit;
        font-size: var(--uiFontCaption);
        font-weight: 500;
        line-height: var(--uiLineCaption);
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationSpringPress) var(--uiSpringPress);

        &:hover:not(:disabled) {
          background: var(--uiFillStrong);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
        }

        &:active:not(:disabled) {
          transform: translateY(0.5px) scale(0.96);
          transition-duration: var(--uiDurationPress);
          transition-timing-function: var(--uiEaseStandard);
        }

        &:disabled {
          opacity: 0.4;
          cursor: not-allowed;
        }
      }

      .browserHeadIconBtn {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 28px;
        height: 28px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationSpringPress) var(--uiSpringPress);

        &:hover {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          color: var(--uiTextPrimary);
        }

        &:active {
          transform: translateY(0.5px) scale(0.94);
          transition-duration: var(--uiDurationPress);
          transition-timing-function: var(--uiEaseStandard);
        }

        &.active {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }
      }
    }
  }

  .browserViewportWrap {
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 10;
    min-height: 0;
  }

  .browserToolError {
    flex-shrink: 0;
    max-height: 112px;
    margin: 0;
    padding: var(--uiSpace8) var(--uiSpace10);
    overflow: auto;
    border-radius: var(--uiRadiusControl);
    color: var(--uiDangerText);
    background: var(--uiDangerTint);
    font-size: var(--uiFontLabel);
    line-height: 1.45;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
}

.browserPanel,
.browserPanelDialog {
  .browserControlBadge {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    min-width: 0;
    height: 24px;
    padding: 0 var(--uiSpace10);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    line-height: var(--uiLineLabel);
    white-space: nowrap;

    > svg { flex-shrink: 0; }

    &.humanControl {
      background: var(--uiBrandContainer);
      color: var(--uiOnBrandContainer);
    }
  }

  .browserHandbackTrigger {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    height: 24px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontLabel);
    font-weight: 500;
    line-height: var(--uiLineLabel);
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      box-shadow var(--uiDurationSpringPress) var(--uiEaseStandard),
      transform var(--uiDurationSpringPress) var(--uiSpringPress);

    > svg { flex-shrink: 0; }
    &:hover:not(:disabled) { background: var(--uiFillStrong); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    &:active:not(:disabled) {
      box-shadow: var(--uiShadowPress);
      transform: translateY(0.5px) scale(0.96);
      transition-duration: var(--uiDurationPress);
      transition-timing-function: var(--uiEaseStandard);
    }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  .browserHandbackConfirm {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusControl);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontCaption);
    line-height: 1.45;

    .handbackConfirmText {
      margin: 0;
      color: var(--uiTextPrimary);
      overflow-wrap: anywhere;
    }

    .handbackConfirmActions {
      display: flex;
      flex-shrink: 0;
      align-items: center;
      justify-content: flex-end;
      gap: var(--uiSpace6);
    }

    .handbackCancelButton,
    .handbackSubmitButton {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace4);
      height: 26px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      font: inherit;
      font-size: var(--uiFontCaption);
      font-weight: 500;
      line-height: var(--uiLineCaption);
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        box-shadow var(--uiDurationSpringPress) var(--uiEaseStandard),
        transform var(--uiDurationSpringPress) var(--uiSpringPress);

      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }

    .handbackCancelButton {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      &:hover:not(:disabled) { background: var(--uiFillStrong); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      &:active:not(:disabled) {
        box-shadow: var(--uiShadowPress);
        transform: translateY(0.5px) scale(0.96);
        transition-duration: var(--uiDurationPress);
        transition-timing-function: var(--uiEaseStandard);
      }
    }

    .handbackSubmitButton {
      background: var(--uiInkFill);
      color: var(--uiTextOnInk);
      &:hover:not(:disabled) { background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk)); }
      &:focus-visible { outline: none; background: color-mix(in srgb, var(--uiInkFill) 88%, var(--uiTextOnInk)); }
      &:active:not(:disabled) {
        background: var(--uiInkFillPressed);
        box-shadow: var(--uiShadowPressStrong);
        transform: translateY(0.5px) scale(0.96);
        transition-duration: var(--uiDurationPress);
        transition-timing-function: var(--uiEaseStandard);
      }
    }
  }

  .browserControlHint {
    margin: 0;
    padding: var(--uiSpace6) var(--uiSpace10);
    border-radius: var(--uiRadiusControl);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    overflow-wrap: anywhere;
  }

  .browserSensitiveNotice {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusControl);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: var(--uiFontCaption);
    line-height: 1.45;

    .sensitiveBody {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace6);
    }

    .sensitiveIcon {
      flex-shrink: 0;
      margin-top: 2px;
      color: var(--uiWarningIcon);
    }

    .sensitiveText {
      flex: 1;
      min-width: 0;
      margin: 0;
      overflow-wrap: anywhere;
    }

    .sensitiveActions {
      display: flex;
      justify-content: flex-end;
    }

    .sensitiveExpandButton {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      height: 24px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: color-mix(in srgb, var(--uiWarningText) 12%, transparent);
      color: var(--uiWarningText);
      font: inherit;
      font-size: var(--uiFontCaption);
      font-weight: 500;
      line-height: var(--uiLineCaption);
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationSpringPress) var(--uiSpringPress);

      > svg { flex-shrink: 0; }
      &:hover { background: color-mix(in srgb, var(--uiWarningText) 18%, transparent); }
      &:focus-visible { outline: none; background: color-mix(in srgb, var(--uiWarningText) 22%, transparent); }
      &:active {
        transform: translateY(0.5px) scale(0.96);
        transition-duration: var(--uiDurationPress);
        transition-timing-function: var(--uiEaseStandard);
      }
    }
  }
}

.browserPanelScreen {
  position: relative;
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 100%;
  height: 100%;
  min-height: 0;
  aspect-ratio: 16 / 10;
  overflow: hidden;
  border-radius: var(--uiRadiusControl);
  user-select: none;
  touch-action: none;
  background: var(--uiBgSurface);

  &::after {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: inherit;
    box-shadow: inset 0 0 0 1px var(--uiBorderSubtle);
    pointer-events: none;
  }

  &.clickablePreview {
    cursor: pointer;

    &:focus-visible {
      outline: none;
    }
  }

  &.interactiveScreen {
    cursor: default;
  }

  &.endedFrame .browserFrame {
    opacity: 0.94;
  }

  &.expandedScreen {
    aspect-ratio: 16 / 10;
    width: 100%;
    height: auto;
    max-height: min(72vh, calc(100dvh - 180px));
    border-radius: var(--uiRadiusControl);
  }

  .browserFrame {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .browserKeyboardInput {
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

  .browserNotice {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace20);
    color: var(--uiTextSecondary);
    background: var(--uiBgSurface);
    font-size: var(--uiFontLabel);
    text-align: center;
    overflow-wrap: anywhere;

    .noticeText {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }

    .noticeUrl {
      max-width: 100%;
      overflow: hidden;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }
}

.modalDialogPanel.browserPanelDialog {
  .modalDialogHeader {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: var(--uiSpace10);
    padding: var(--uiSpace16) var(--uiSpace16) var(--uiSpace10);
  }

  .modalDialogBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: 0 var(--uiSpace16) var(--uiSpace16);
  }

  .browserDialogHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    min-width: 0;

    .browserDialogMain {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;
      color: var(--uiTextSecondary);

      > svg { flex-shrink: 0; }

      .browserDialogTitle {
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontTitleSm);
        font-weight: 600;
        line-height: var(--uiLineTitleSm);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .browserDialogRight {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace8);
    }

    .browserDialogControl {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace6);
    }
  }

  .browserNavigation {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .browserNavButtons {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace2);
    }

    .browserAddressInput {
      flex: 1;
      min-width: 0;
    }
  }

  .dialogHandbackConfirm {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace8) var(--uiSpace12);
    background: var(--uiFillSubtle);
    font-size: var(--uiFontLabel);
    line-height: 1.5;
  }

  .dialogSensitiveNotice,
  .dialogControlHint {
    font-size: var(--uiFontLabel);
    line-height: 1.5;
  }

  .browserNavigationError {
    margin: 0;
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
    overflow-wrap: anywhere;
  }

  .browserDialogScreenSlot {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    min-height: 0;
  }

  @media (max-width: 600px) {
    .browserDialogHeader { flex-wrap: wrap; }
    .browserNavigation { flex-wrap: wrap; .browserAddressInput { flex-basis: 100%; } }
    .dialogHandbackConfirm { flex-direction: column; align-items: stretch; }
  }
}

@keyframes browserDotPulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.45; }
}

@media (prefers-reduced-motion: reduce) {
  .browserPanel,
  .browserPanel .browserCardHead .browserHeadActions .browserHeadPill,
  .browserPanel .browserCardHead .browserHeadActions .browserHeadIconBtn,
  .browserPanel .browserHandbackTrigger,
  .browserPanelDialog .browserHandbackTrigger,
  .browserPanel .browserHandbackConfirm .handbackCancelButton,
  .browserPanel .browserHandbackConfirm .handbackSubmitButton,
  .browserPanelDialog .browserHandbackConfirm .handbackCancelButton,
  .browserPanelDialog .browserHandbackConfirm .handbackSubmitButton,
  .browserPanel .browserSensitiveNotice .sensitiveExpandButton,
  .browserPanelDialog .browserSensitiveNotice .sensitiveExpandButton {
    transition: none;
  }

  .browserPanel .browserCardHead .browserHeadBadge .browserHeadDot.pulsing,
  .browserPanel .browserCardHead .browserHeadBadge .browserHeadDot.connecting {
    animation: none;
  }
}
</style>
