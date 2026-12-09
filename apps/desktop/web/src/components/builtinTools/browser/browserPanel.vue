<template>
  <section
    v-if="tools.length"
    class="browserPanel"
    :class="{ nestedSidebarCard: hasSidebarHost, syncedInSidebar: inSidebar }"
    aria-label="浏览器画面">
    <header class="browserHeader">
      <icon-browser :size="14" aria-hidden="true" />
      <span class="browserTitle" :title="session?.url || session?.title">{{ browserAddress || session?.title || "网页浏览器" }}</span>
      <button
        v-if="canOpenInSidebar"
        type="button"
        class="browserSidebarBtn"
        :class="{ active: inSidebar }"
        :aria-label="inSidebar ? '已在右侧边栏显示，点击定位' : '在右侧边栏打开浏览器'"
        :title="inSidebar ? '已在右侧边栏显示，点击定位' : '在右侧边栏打开浏览器'"
        @click="openInSidebar">
        <icon-layout-sidebar-right-expand :size="12" aria-hidden="true" />
        <span>{{ inSidebar ? "已在侧栏" : "在侧边栏打开" }}</span>
      </button>
      <template v-else-if="!hasSidebarHost">
        <el-button v-if="session?.browserSessionId && effectiveStatus !== 'ended' && live !== false" text size="small" aria-label="在常驻面板打开" title="在常驻面板打开" @click="openDockPanel"><icon-layout-navbar-expand :size="12" aria-hidden="true" /><span>面板</span></el-button>
        <el-button text size="small" :disabled="!displayFrame" @click="expanded = true"><icon-maximize :size="12" aria-hidden="true" /><span>放大</span></el-button>
      </template>
    </header>
    <teleport :to="dialogScreenTarget || 'body'" :disabled="!expanded || !dialogScreenTarget">
      <div
        class="browserPanelScreen"
        :class="{ expandedScreen: expanded, clickablePreview: canOpenInSidebar && !expanded }"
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
        <img v-if="displayFrame" ref="frameImage" class="browserFrame" :src="displayFrame" :alt="session?.title ? `${session.title}的浏览器画面` : '浏览器实时画面'" draggable="false" @error="frameError" />
        <div v-if="effectiveStatus !== 'live' && !(effectiveStatus === 'paused' && displayFrame)" class="browserNotice" role="status" aria-live="polite">
          <spinnerIcon v-if="effectiveStatus === 'connecting' || effectiveStatus === 'waiting'" class="is-loading" :size="20" />
          <icon-alert-circle v-else-if="effectiveStatus === 'error'" :size="20" aria-hidden="true" />
          <icon-browser v-else :size="20" aria-hidden="true" />
          <span>{{ connectionMessage || statusLabel }}</span>
        </div>
        <span v-if="canOpenInSidebar && !expanded" class="sidebarOpenHint" aria-hidden="true">
          <icon-layout-sidebar-right-expand :size="13" />
          <span>{{ inSidebar ? "已在侧边栏显示" : "点击在侧边栏展开" }}</span>
        </span>
        <textarea ref="keyboardInput" class="browserKeyboardInput" aria-label="输入到网页" autocomplete="off" autocapitalize="off" spellcheck="false" :disabled="!canInteract" @keydown="keyScreen" @keyup="keyScreen" @blur="resetInput" @input="textScreen" @compositionstart="composing = true" @compositionend="commitComposition" />
      </div>
    </teleport>
    <div v-if="showControlBar && !hasSidebarHost" class="browserControlBar">
      <span class="browserControlBadge" :class="{ humanControl: isHumanControl }" role="status">
        <icon-hand-stop v-if="isHumanControl" :size="12" aria-hidden="true" />
        <icon-robot v-else :size="12" aria-hidden="true" />
        <span>{{ isHumanControl ? "我控制中" : "Agent 控制中" }}</span>
      </span>
      <button v-if="canHandback" type="button" class="browserHandbackTrigger" :disabled="handbackPending" @click="openHandbackConfirm">
        <icon-arrow-back-up :size="12" aria-hidden="true" />
        <span>交还</span>
      </button>
    </div>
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
    <footer class="browserFooter">
      <span class="browserOperation" role="status">{{ showSensitivePrompt ? "需你亲自输入" : toolError ? "操作未完成" : operationLabel || "网页浏览器" }}</span>
      <span class="browserStatus" :class="{ liveStatus: effectiveStatus === 'live', humanStatus: isHumanControl && showControlBar }" role="status"><span class="statusDot" aria-hidden="true" />{{ footerStatusLabel }}</span>
    </footer>
    <p v-if="displayError" class="browserToolError" role="alert">{{ displayError }}</p>
    <el-dialog v-model="expanded" class="browserPanelDialog wideDialog" title="浏览器画面" width="80%" alignCenter appendToBody destroyOnClose :showClose="false" :closeOnClickModal="false" :closeOnPressEscape="false" @closed="keyboardInput?.blur()">
      <template #header>
        <div class="browserHeader">
          <icon-browser :size="16" aria-hidden="true" />
          <span class="browserTitle" :title="session?.url">{{ session?.title || browserAddress || "网页浏览器" }}</span>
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
          <el-button text size="small" @click="expanded = false"><icon-x :size="15" aria-hidden="true" /><span>关闭</span></el-button>
        </div>
        <nav class="browserNavigation" aria-label="网页导航">
          <el-button text size="small" :disabled="!canNavigate || !session?.canGoBack" @click="navigateBrowser({ type: 'back' })"><icon-arrow-left :size="14" aria-hidden="true" /><span>返回</span></el-button>
          <el-button text size="small" :disabled="!canNavigate || !session?.canGoForward" @click="navigateBrowser({ type: 'forward' })"><icon-arrow-right :size="14" aria-hidden="true" /><span>前进</span></el-button>
          <el-button text size="small" :disabled="!canNavigate" :loading="navigationPending" @click="navigateBrowser({ type: 'reload' })"><icon-refresh v-if="!navigationPending" :size="14" aria-hidden="true" /><span>刷新</span></el-button>
          <el-input ref="addressInput" v-model="addressDraft" class="browserAddressInput" size="small" aria-label="网页地址" placeholder="输入网址，按 Enter 访问" :disabled="!canNavigate" @blur="finishAddressEdit" @keydown.enter="navigateAddress" />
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
      <div ref="dialogScreenTarget" />
    </el-dialog>
  </section>
</template>

<script setup lang="ts">
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { useAgentScope } from "@/components/agent/scope";
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { ElButton, ElDialog, ElInput } from "element-plus";
import { IconAlertCircle, IconArrowBackUp, IconArrowLeft, IconArrowRight, IconBrowser, IconHandStop, IconLayoutNavbarExpand, IconLayoutSidebarRightExpand, IconLock, IconMaximize, IconRefresh, IconRobot, IconX } from "@tabler/icons-vue";
import type { ToolCall } from "@coda/contracts/agent/toolCalls";
import { createBrowserViewer, parseBrowserControl, type BrowserViewerStatus } from "./browserClient";
import { browserLatestFrames, browserSessions, browserSidebarSessionId, browserSidebarVisible, notifyBrowserActivity, openBrowserModal, requestBrowserSidebar } from "./browserState";
import type { BrowserInput, BrowserSessionState } from "./browserTypes";

type PanelSession = Pick<BrowserSessionState, "browserSessionId"> & Partial<Omit<BrowserSessionState, "browserSessionId">>;
const props = withDefaults(defineProps<{ tools: ToolCall[]; fallbackSessionId?: string; directory?: string; toolSessionId?: string; active: boolean; live?: boolean; interactive?: boolean }>(), { interactive: true });
type BrowserScope = { directory: string } | { toolSessionId: string };
const agentScope = useAgentScope();
const hasSidebarHost = computed(() => Boolean(agentScope.openBrowserInSidebar));
const browserScope = computed<BrowserScope | undefined>(() => props.toolSessionId ? { toolSessionId: props.toolSessionId } : props.directory ? { directory: props.directory } : undefined);
const latestTool = computed(() => props.tools.at(-1));
const toolSession = shallowRef<PanelSession>();
const expanded = ref(false);
const dialogScreenTarget = ref<HTMLElement>();
const addressDraft = ref("");
const addressInput = ref<InstanceType<typeof ElInput>>();

const sharedSession = computed(() => {
  const id = toolSession.value?.browserSessionId;
  return id ? browserSessions.value.find(item => item.browserSessionId === id) : undefined;
});

const inSidebar = computed(() => Boolean(
  hasSidebarHost.value
  && props.live !== false
  && browserSidebarVisible.value
  && toolSession.value?.browserSessionId
  && browserSidebarSessionId.value === toolSession.value.browserSessionId,
));

const viewer = createBrowserViewer({
  getSessionId: () => toolSession.value?.browserSessionId,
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

const session = computed<PanelSession | undefined>(() => {
  const base = toolSession.value;
  const merged = sharedSession.value ? { ...(base ?? {}), ...sharedSession.value } : base;
  if (liveSession.value) return { ...(merged ?? {}), ...liveSession.value };
  return merged;
});
const isHumanControl = computed(() => session.value?.control === "human");
const displayFrame = computed(() => {
  const id = session.value?.browserSessionId;
  if (props.live === false) return frame.value;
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
const browserAddress = computed(() => {
  const url = session.value?.url || "";
  try { return new URL(url).host || url; } catch { return url; }
});
const statusLabel = computed(() => ({
  waiting: session.value ? "等待画面…" : latestTool.value?.status === "running" ? "正在启动浏览器…" : "暂无浏览器画面",
  connecting: "正在连接…", live: "实时画面", paused: "已暂停观看", ended: "会话已结束", error: "画面连接失败",
})[effectiveStatus.value]);
const footerStatusLabel = computed(() => {
  if (inSidebar.value && effectiveStatus.value === "live") {
    return isHumanControl.value ? "我控制中" : "侧栏同步";
  }
  if (hasSidebarHost.value && showControlBar.value && isHumanControl.value) return "我控制中";
  return statusLabel.value;
});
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
const operationLabel = computed(() => {
  const tool = latestTool.value;
  if (!tool || tool.status === "error" || tool.status === "interrupted") return "";
  const labels: Record<string, string> = { open: "打开网页", navigate: "访问网页", snapshot: "读取页面快照", read: "读取正文", hover: "悬停页面", click: "点击页面", type: "填写内容", pressKey: "发送按键", scroll: "滚动页面", screenshot: "截取画面", tabs: "查看标签页", newTab: "打开标签页", selectTab: "切换标签页", closeTab: "关闭标签页", close: "关闭浏览器" };
  const label = typeof tool.args?.action === "string" ? labels[tool.args.action] : undefined;
  return label ? `${label}${tool.status === "running" ? "…" : "完成"}` : "";
});

function parseSessionObject(raw: unknown): PanelSession | undefined {
  if (!raw || typeof raw !== "object") return;
  const record = raw as Record<string, unknown>;
  const data = (
    typeof record.browserSessionId === "string"
      ? record
      : record.details && typeof record.details === "object"
        ? record.details as Record<string, unknown>
        : record.result && typeof record.result === "object"
          ? record.result as Record<string, unknown>
          : undefined
  );
  if (!data || typeof data.browserSessionId !== "string" || !data.browserSessionId.trim()) return;
  if (data.status !== "running" && data.status !== "closed") return;
  const parsed: PanelSession = { browserSessionId: data.browserSessionId.trim(), status: data.status };
  if (typeof data.tabId === "string") parsed.tabId = data.tabId;
  if (typeof data.title === "string") parsed.title = data.title;
  if (typeof data.url === "string") parsed.url = data.url;
  if (typeof data.canGoBack === "boolean") parsed.canGoBack = data.canGoBack;
  if (typeof data.canGoForward === "boolean") parsed.canGoForward = data.canGoForward;
  if (data.attention === "sensitiveInput") parsed.attention = "sensitiveInput";
  const control = parseBrowserControl(data.control);
  if (control) parsed.control = control;
  return parsed;
}

function readSession(tool: ToolCall): PanelSession | undefined {
  const raw = (tool.result ?? "").trim();
  if (!raw) return;
  // 截图结果的图片块会追加为 [image]，会话信息优先位于首行 JSON；外部 ACP / MCP 返回多行格式化 JSON 时退回全文解析。
  const firstLine = raw.split("\n", 1)[0]!;
  for (const candidate of firstLine === raw ? [raw] : [firstLine, raw]) {
    try {
      const parsed = parseSessionObject(JSON.parse(candidate));
      if (parsed) return parsed;
    } catch { /* 尝试下一候选 */ }
  }
  return;
}

watch(() => [latestTool.value?.id, latestTool.value?.result, latestTool.value?.status, latestTool.value?.args?.browserSessionId, props.tools.length, props.fallbackSessionId] as const, (current, previous) => {
  const tool = latestTool.value;
  if (!tool) { toolSession.value = undefined; return; }
  if (props.live !== false) notifyBrowserActivity();
  const direct = readSession(tool);
  let next = direct;
  const requestedId = tool.args?.browserSessionId;
  if (!next && typeof requestedId === "string" && requestedId.trim()) {
    next = toolSession.value?.browserSessionId === requestedId ? toolSession.value : { browserSessionId: requestedId };
    for (let index = props.tools.length - 2; index >= 0; index--) {
      const candidate = readSession(props.tools[index]!);
      if (candidate?.browserSessionId === requestedId) { next = candidate; break; }
    }
  }
  if (!next && current[0] !== previous?.[0]) {
    for (let index = props.tools.length - 2; index >= 0; index--) {
      next = readSession(props.tools[index]!);
      if (next) break;
    }
  }
  if (!next && props.fallbackSessionId) {
    next = toolSession.value?.browserSessionId === props.fallbackSessionId ? toolSession.value : { browserSessionId: props.fallbackSessionId };
  }
  if (next) {
    const currentSession = toolSession.value;
    if (currentSession && next.browserSessionId === currentSession.browserSessionId) {
      toolSession.value = direct ? { ...currentSession, ...direct } : { ...next, ...currentSession };
    } else {
      toolSession.value = next;
    }
  }
}, { immediate: true });

watch(() => session.value?.url, url => {
  if (document.activeElement !== addressInput.value?.input) addressDraft.value = url || "";
}, { immediate: true });

function finishAddressEdit() {
  if (document.activeElement === addressInput.value?.input) return;
  addressDraft.value = session.value?.url || "";
}

function navigateAddress(event: Event | KeyboardEvent) {
  if (event instanceof KeyboardEvent && event.isComposing) return;
  event.preventDefault();
  if (!canNavigate.value) return;
  try {
    const url = new URL(addressDraft.value.trim());
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) throw new Error();
    navigateBrowser({ type: "navigate", url: url.href });
  } catch { inputError.value = "请输入不含账号密码的有效 HTTP/HTTPS 网页地址"; }
}

function navigateBrowser(input: Extract<BrowserInput, { type: "navigate" | "back" | "forward" | "reload" }>) {
  if (!canNavigate.value) return;
  viewer.navigateBrowser(input);
}

function openDockPanel() {
  expanded.value = false;
  openBrowserModal(session.value?.browserSessionId);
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
watch(() => props.interactive, interactive => { if (!interactive) resetInput(); }, { flush: "sync" });
watch(() => [session.value?.browserSessionId, session.value?.status, session.value?.control, canInteract.value] as const, ([id, sessionStatus, control, interactive], previous) => {
  if (id !== previous?.[0] || sessionStatus !== "running" || control !== "human" || !interactive) {
    handbackConfirming.value = false;
  }
  if (id !== previous?.[0] || sessionStatus !== "running" || control !== "human") {
    controlHint.value = "";
  }
});

watch([() => props.active, browserScope, () => toolSession.value?.browserSessionId, () => toolSession.value?.status === "closed", () => props.live, inSidebar] as const, ([active, scope, sessionId, closed, live, mirrored]) => {
  if (!active || live === false) expanded.value = false;
  if (mirrored) {
    // 侧边栏已持有该会话的实时流：暂停内嵌小窗独立连接，共享最新帧零重复连接。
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
}, { immediate: true });

onMounted(() => viewer.bindLifecycle());
onBeforeUnmount(() => viewer.disposeLifecycle());
</script>

<style lang="scss">
.browserPanel,
.browserPanelDialog {
  .browserHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    > svg { flex-shrink: 0; color: var(--uiTextSecondary); }
    .browserTitle {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontLabel);
      font-weight: 500;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
    .el-button {
      flex-shrink: 0;
      height: 24px;
      margin: 0;
      padding: var(--uiSpace4) var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }
  }
  .el-button > span { display: inline-flex; align-items: center; gap: var(--uiSpace4); }
  .browserControlBadge {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    min-width: 0;
    height: 22px;
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: var(--uiLineCaption);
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
    height: 22px;
    padding: 0 var(--uiSpace8);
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
    padding: var(--uiSpace8);
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillSubtle);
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
      height: 24px;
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
    padding: var(--uiSpace4) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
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
    padding: var(--uiSpace8);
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
      height: 22px;
      padding: 0 var(--uiSpace8);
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
  @media (prefers-reduced-motion: reduce) {
    .browserHandbackTrigger,
    .browserHandbackConfirm .handbackCancelButton,
    .browserHandbackConfirm .handbackSubmitButton,
    .browserSensitiveNotice .sensitiveExpandButton { transition: none; }
  }
}
.browserPanel {
  position: relative;
  display: flex;
  flex-direction: column;
  width: min(100%, 280px);
  min-width: 0;
  min-height: 0;
  overflow: hidden;
  box-sizing: border-box;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  box-shadow: none;

  &.nestedSidebarCard {
    width: min(100%, 340px);
    border: 1px solid var(--uiBorderSubtle);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowCard);
    transition: border-color var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      border-color: var(--uiBorderDefault);
    }

    &.syncedInSidebar {
      border-color: color-mix(in oklch, var(--uiBrand) 38%, var(--uiBorderDefault));
    }

    .browserPanelScreen {
      max-height: 204px;
    }
  }

  .browserHeader {
    flex-shrink: 0;
    height: 30px;
    padding: 0 var(--uiSpace6) 0 var(--uiSpace8);

    .browserSidebarBtn {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace4);
      height: 22px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontCaption);
      font-weight: 500;
      line-height: var(--uiLineCaption);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &.active {
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }
    }
  }
  .browserControlBar {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace6);
    padding: var(--uiSpace6) var(--uiSpace8) 0;
  }
  .browserHandbackConfirm,
  .browserControlHint,
  .browserSensitiveNotice {
    flex-shrink: 0;
    margin: var(--uiSpace6) var(--uiSpace8) 0;
  }
  .browserFooter {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace8);
    min-height: 24px;
    padding: var(--uiSpace4) var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    .browserOperation { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .browserStatus {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace4);
      .statusDot { width: 5px; height: 5px; border-radius: var(--uiRadiusFull); background: var(--uiTextDisabled); }
      &.liveStatus .statusDot { background: var(--uiSuccessIcon); }
      &.humanStatus .statusDot { background: var(--uiBrandText); }
    }
  }
  .browserToolError {
    flex-shrink: 0;
    max-height: 120px;
    margin: 0;
    padding: var(--uiSpace8) var(--uiSpace12);
    overflow: auto;
    color: var(--uiDangerText);
    background: var(--uiDangerTint);
    font-size: var(--uiFontLabel);
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
}
.browserPanelScreen {
  position: relative;
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 100%;
  min-height: 0;
  aspect-ratio: 1280 / 800;
  max-height: 168px;
  overflow: hidden;
  user-select: none;
  touch-action: none;
  background: var(--uiBgSurface);

  &.clickablePreview {
    cursor: pointer;

    .sidebarOpenHint {
      position: absolute;
      right: var(--uiSpace8);
      bottom: var(--uiSpace8);
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      height: 24px;
      padding: 0 var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: color-mix(in oklch, var(--uiBgElevated) 88%, transparent);
      backdrop-filter: blur(10px);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      box-shadow: var(--uiShadowCard);
      opacity: 0.9;
      transform: translateY(0);
      pointer-events: none;
      transition: opacity var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:hover .sidebarOpenHint,
    &:focus-visible .sidebarOpenHint {
      opacity: 1;
      transform: translateY(-1px);
    }

    &:focus-visible {
      outline: none;
    }
  }

  &.expandedScreen { aspect-ratio: auto; height: min(72vh, calc(100dvh - 130px)); max-height: none; border-radius: var(--uiRadiusSm); }
  .browserFrame { display: block; width: 100%; height: 100%; object-fit: contain; }
  .browserKeyboardInput { position: absolute; bottom: 8px; left: 8px; width: 1px; height: 1px; padding: 0; border: 0; opacity: 0; pointer-events: none; }
  .browserNotice {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace10);
    padding: var(--uiSpace16);
    color: var(--uiTextPrimary);
    background: color-mix(in oklch, var(--uiBgSurface) 92%, transparent);
    font-size: var(--uiFontLabel);
    text-align: center;
    overflow-wrap: anywhere;
  }
}
.browserPanelDialog.el-dialog {
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusLg);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowModal);
  .el-dialog__header { margin: 0; padding: 0 0 var(--uiSpace10); }
  .el-dialog__body { padding: 0; }
  .browserDialogControl {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    .browserControlBadge,
    .browserHandbackTrigger {
      height: 24px;
      padding: 0 var(--uiSpace10);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }
  .browserNavigation {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    margin-top: var(--uiSpace10);
    .el-button {
      flex-shrink: 0;
      height: 28px;
      margin: 0;
      padding: var(--uiSpace4) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      font-size: var(--uiFontLabel);
    }
    .browserAddressInput { flex: 1; min-width: 0; }
  }
  .dialogHandbackConfirm {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    margin-top: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    font-size: var(--uiFontLabel);
    line-height: 1.5;
    .handbackCancelButton,
    .handbackSubmitButton {
      height: 28px;
      padding: 0 var(--uiSpace12);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }
  .dialogSensitiveNotice {
    margin: 0 0 var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    font-size: var(--uiFontLabel);
    line-height: 1.5;
  }
  .dialogControlHint {
    margin: 0 0 var(--uiSpace8);
    padding: var(--uiSpace6) var(--uiSpace10);
    border-radius: var(--uiRadiusControl);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
  .browserNavigationError { margin: 0 0 var(--uiSpace8); color: var(--uiDangerText); font-size: var(--uiFontLabel); overflow-wrap: anywhere; }
  @media (max-width: 600px) {
    .browserHeader { flex-wrap: wrap; }
    .browserNavigation { flex-wrap: wrap; .browserAddressInput { flex-basis: 100%; } }
    .dialogHandbackConfirm { flex-direction: column; align-items: stretch; }
  }
}
</style>
