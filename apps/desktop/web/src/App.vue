<template>
  <mobileStage v-if="isMobile" />
  <template v-else>
    <!-- 画布工作台单独保活：切到 /coda 或 /harness 时隐藏并保留已打开的工作台，切回 /workbench 时不重建实例；切入 Coda 动画期间暂留以免首帧闪空。 -->
    <!-- 分屏时（docs/moduleSplitDesign.md）在屏上的模块层按布局树定位到各自分区，非活动分区照常运行，按下指针即成为活动分区。 -->
    <div
      v-if="workspaceLayerMounted"
      class="harnessLayer"
      :class="{ background: !onWorkbench && !workspaceHolding && !workspacePane, paned: Boolean(workspacePane) }"
      :style="paneStyle(workspacePane)"
      :inert="(!onWorkbench && !workspacePane) || setupGuidePending"
      :data-pane="workspacePane ? 'work' : undefined"
      :tabindex="workspacePane ? -1 : undefined"
      @pointerdown.capture="workspacePane && activatePane('work')"
      @focusin="workspacePane && onPaneFocus('work')">
      <router-view :route="workspaceLayerRoute" />
    </div>
    <!-- 其余模块页面各占一层（Work 首页与协作空间、Harness、Science、News）：切到其他一级入口时最后停留的页面隐藏保留（页面记忆），切回时原样继续；切入 Coda 动画期间暂留在前。 -->
    <div
      v-for="layer in moduleLayers"
      :key="layer.id"
      class="harnessLayer"
      :class="{ background: layer.background, paned: Boolean(layer.pane) }"
      :style="paneStyle(layer.pane)"
      :inert="(!layer.active && !layer.pane) || setupGuidePending"
      :data-pane="layer.pane ? layer.module : undefined"
      :tabindex="layer.pane ? -1 : undefined"
      @pointerdown.capture="layer.pane && activatePane(layer.module)"
      @focusin="layer.pane && onPaneFocus(layer.module)">
      <router-view v-slot="{ Component: currentComponent }" :route="layer.route">
        <transition name="routeFade" mode="out-in">
          <component :is="currentComponent" />
        </transition>
      </router-view>
    </div>
    <!-- Coda 页首次进入时挂载，之后在模块页中隐藏保留，进行中的回复和工作台调用不中断。显式标注 persisted 避免构建期省略导致异步组件首次挂载触发两次 @enter。 -->
    <div
      v-if="!isStandaloneApp && botMounted"
      class="botPaneHost"
      :class="{ paned: Boolean(botPane) }"
      :style="paneStyle(botPane)"
      :data-pane="botPane ? 'bot' : undefined"
      :tabindex="botPane ? -1 : undefined"
      @pointerdown.capture="botPane && activatePane('bot')"
      @focusin="botPane && onPaneFocus('bot')">
      <transition :css="false" persisted @enter="onBotEnter" @leave="onBotLeave">
        <botMode v-show="onCoda || Boolean(botPane)" :inert="setupGuidePending" />
      </transition>
    </div>
    <paneDividers v-if="layoutGeometry" :dividers="layoutGeometry.dividers" />
    <paneGrips v-if="layoutGeometry" />
    <dropOverlay v-if="moduleDrag" />
    <modeSwitch v-if="!isStandaloneApp && modeReady" v-show="hasAvailableModules" :inert="setupGuidePending" />
    <!-- 分屏时导航轨单独占左侧一列，左下角用户按钮随之留在这一列（分区里的用户按钮隐藏）。 -->
    <userMenu v-if="splitRail" rail :inert="setupGuidePending" />
    <transition name="modeLoadingFade">
      <div
        v-if="visibleLoadingMode"
        class="modeLoadingPill"
        role="status"
        aria-live="polite"
        aria-busy="true">
        <spinnerIcon :size="16" />
        <span>正在加载 {{ modeLabel(visibleLoadingMode) }}…</span>
      </div>
    </transition>
    <newsDrawerHost v-if="!isStandaloneApp && modeReady && newsAvailable" :inert="setupGuidePending" />
    <!-- 首次启动先看设置引导（叠在真实界面上，逐页切换模式）。 -->
    <transition name="chooserFade">
      <setupGuide v-if="setupGuidePending" />
    </transition>
    <ffmpegRequired v-if="hostCapabilities.ffmpeg" />
    <!-- 协作空间外部授权收件箱：本机桌面且已下载 Work 时订阅，外部 Agent 的高风险协作空间操作在这里由主人作答。 -->
    <workspaceApprovalStack v-if="hostCapabilities.workspaceApprovals && workbenchInstalled && !isModuleWindow" />
    <webLogin v-if="isWeb" />
    <updateBox
      v-if="updateBoxBuild && !installFailure && !setupGuidePending"
      v-model="updateBoxVisible"
      :version="updateBoxBuild.version"
      :buildCode="updateBoxBuild.hash"
      @opened="rememberUpdateBox"
      @close="rememberUpdateBox" />
    <desktopUpdateDialog v-if="updateDialogMounted" v-model="desktopUpdateDialogVisible" :busy="codaReplying" />
    <modalDialog v-if="installFailure" v-model="installFailureVisible" width="420px" alignCenter :closeOnClickModal="false">
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="danger"><icon-alert-triangle /></span>
        <span :id="titleId" :class="titleClass">更新未成功</span>
      </template>
      <div v-if="installFailure" class="installFailureContent">
        <p class="failureMessage">{{ installFailure.message }}</p>
        <dl class="failureVersions">
          <div>
            <dt>当前运行版本</dt>
            <dd><strong>{{ installFailure.currentVersion ? `v${installFailure.currentVersion}` : "未知版本" }}</strong><span>{{ getVersionStageLabel(installFailure.currentVersion) }}</span><code>{{ installFailure.currentHash || "构建标识未知" }}</code></dd>
          </div>
          <div>
            <dt>本次更新目标</dt>
            <dd><strong>{{ installFailure.targetVersion ? `v${installFailure.targetVersion}` : "未知版本" }}</strong><span>{{ getVersionStageLabel(installFailure.targetVersion) }}</span><code>{{ installFailure.targetHash || "构建标识未知" }}</code></dd>
          </div>
        </dl>
        <p class="failureHint">请从 GitHub 最新发布页下载完整安装包重新安装。</p>
      </div>
      <template #footer>
        <actionButton variant="secondary" size="medium" compactTouch @click="installFailureVisible = false">稍后</actionButton>
        <actionButton v-if="installFailure.downloadUrl" variant="brand" size="medium" compactTouch :href="installFailure.downloadUrl" target="_blank" rel="noopener noreferrer">前往下载页</actionButton>
      </template>
    </modalDialog>
    <hostActiveBanner v-if="isRemoteDesktopHostClient" />
    <harnessRelay v-if="isRemoteDesktopHostClient && !isModuleWindow" />
    <hostConfirmModal v-if="isRemoteDesktopHostClient" />
  </template>
  <browserStatusDock v-if="canMonitorBrowser" />
  <!-- 云端接力页面提供轻量悬浮入口，一键打开远程桌面查看器。 -->
  <div v-if="!isStandaloneApp && isCloudRelay && !remoteDesktopViewerOpen" class="cloudRelayRemoteDock">
    <tooltipHint content="远程查看宿主机桌面" placement="left">
      <button
        type="button"
        class="cloudRelayRemoteButton"
        aria-label="远程查看宿主机桌面"
        @click="openRemoteDesktopViewer()"
      >
        <icon-screen-share :size="18" aria-hidden="true" />
        <span>远程桌面</span>
      </button>
    </tooltipHint>
  </div>
  <remoteDesktopViewer v-if="!isStandaloneApp && remoteDesktopViewerOpen" />
  <!-- 报错通知与反馈弹窗在桌面、安卓与 Web 共用。 -->
  <feedbackNotice />
  <feedbackDialog v-if="activeFeedback" :key="activeFeedback.id" :sessionId="activeFeedback.id" :error="activeFeedback.error" />
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, ref, shallowRef, watch, watchEffect } from "vue";
import { IconAlertTriangle, IconScreenShare } from "@tabler/icons-vue";
import { useRoute, useRouter, type RouteLocationNormalizedLoaded } from "vue-router";
import type { updateSnapshot } from "@coda/contracts/desktop";
import { currentOverlayZIndex } from "@/lib/floating";
import { isStandaloneApp } from "@/lib/appProduct";
import { hostCapabilities, isWeb } from "@/lib/host";
import { mobileConnection } from "@/lib/mobile";
import { isCloudRelay, isMobile, isDesktop, isRemoteConnection, isTauriShell, isMacWindow, isMacGlassWindow, isModuleWindow, isWindowsWindow, syncMacAppearance } from "@/lib/platform";
import { getVersionStageLabel } from "@/lib/versionStage";
import { darkTheme, resolveUiFontStack, saveSettings, settings, stepFontScale, uiSettings } from "@/stores/settings";
import { desktopUpdateDialogVisible, desktopUpdateSnapshot, stopDesktopUpdateObservation } from "@/stores/desktopUpdate";
import { useMcpControl } from "@/lib/mcpControl";
import { useBotWorkbench } from "@/lib/botWorkbench";
import { appMode, hasAvailableModules, newsAvailable, workRoute, type AppMode } from "@/lib/appMode";
import { workbenchInstalled } from "@/lib/workbenchState";
import { canAutoUpdateLeave, canvasOnPane, closePane, keptHarnessRoute, keptNewsRoute, keptScienceRoute, keptWorkPageRoute, loadingMode, modeLabel, onCoda, workspaceInBackground } from "@/lib/modeRoute";
import { isOnPane, isSplit, layoutGeometry, paneModules, splitRail, type PaneFrame, type PaneModule } from "@/lib/moduleLayout";
import { activatePane } from "@/lib/moduleSplit";
import { moduleDrag } from "@/lib/moduleDrag";
import { bots, isBotRunning } from "@/components/bot/botState";
import { setupGuidePending } from "@/lib/setupGuide";
import { installAppShortcuts } from "@/lib/appShortcuts";
import { initNotificationAudio } from "@/lib/notifications";
import { dispatchMenuCommand, useMenuCommand } from "@/lib/menuCommand";
import { requestSettingsReveal, revealInOpenSettings } from "@/lib/settingsReveal";
import { cancelModeWipe, concealBotLayer, finishModeWipe, markInitialBotReady, revealBotLayer, setModeOrigin } from "@/components/bot/modeMotion";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";
import { toast, type ToastHandle } from "@/components/ui/toast";
import feedbackDialog from "@/components/feedback/feedbackDialog.vue";
import feedbackNotice from "@/components/feedback/feedbackNotice.vue";
import { activeFeedback } from "@/lib/feedback";
import {
  isRemoteDesktopHostClient,
  openRemoteDesktopViewer,
  remoteDesktopViewerOpen,
  type RemoteDesktopViewerTarget,
} from "@/components/remoteDesktop/remoteDesktopState";
import updateNotes from "@/components/updateBox.md?raw";

const mobileStage = defineAsyncComponent(() => import("@/components/mobile/mobileStage.vue"));
const botMode = defineAsyncComponent({
  loader: async () => {
    try {
      return await import("@/components/bot/botMode.vue");
    } catch (error) {
      initialBotEnter = false;
      harnessHolding.value = false;
      cancelModeWipe();
      markInitialBotReady();
      throw error;
    }
  },
});
const modeSwitch = defineAsyncComponent(() => import("@/components/bot/modeSwitch.vue"));
const paneDividers = defineAsyncComponent(() => import("@/components/layout/paneDividers.vue"));
const userMenu = defineAsyncComponent(() => import("@/components/bot/userMenu.vue"));
const paneGrips = defineAsyncComponent(() => import("@/components/layout/paneGrips.vue"));
const dropOverlay = defineAsyncComponent(() => import("@/components/layout/dropOverlay.vue"));
const newsDrawerHost = defineAsyncComponent(() => import("@/components/news/newsDrawerHost.vue"));
const setupGuide = defineAsyncComponent(() => import("@/components/setupGuide/setupGuide.vue"));
const ffmpegRequired = defineAsyncComponent(() => import("@/components/settings/ffmpegRequired.vue"));
const updateBox = defineAsyncComponent(() => import("@/components/updateBox.vue"));
const desktopUpdateDialog = defineAsyncComponent(() => import("@/components/desktopUpdateDialog.vue"));
const webLogin = defineAsyncComponent(() => import("@/components/webLogin.vue"));
const harnessRelay = defineAsyncComponent(() => import("@/components/harnessRelay.vue"));
const hostActiveBanner = defineAsyncComponent(() => import("@/components/remoteDesktop/hostActiveBanner.vue"));
const hostConfirmModal = defineAsyncComponent(() => import("@/components/remoteDesktop/hostConfirmModal.vue"));
const remoteDesktopViewer = defineAsyncComponent(() => import("@/components/remoteDesktop/remoteDesktopViewer.vue"));
const workspaceApprovalStack = defineAsyncComponent(() => import("@/components/builtinTools/workspace/workspaceApprovalStack.vue"));
const browserStatusDock = defineAsyncComponent(() => import("@/components/builtinTools/browser/browserStatusDock.vue"));
const canMonitorBrowser = computed(() => (
  !isWeb && !isModuleWindow && (!isMobile || (mobileConnection.value.mode === "remote" && mobileConnection.value.kind === "relay" && mobileConnection.value.online !== false))
));
// MCP 控制连接只在主窗口：模块独立窗口里的工作台经跨窗口通道接受主窗口的调用（lib/workWindowControl.ts）。
if (hostCapabilities.mcp && !isModuleWindow) useMcpControl();
if (isTauriShell && isDesktop && !isRemoteConnection && !isModuleWindow && !isStandaloneApp) useBotWorkbench();

const route = useRoute();
const router = useRouter();
// 首次导航完成前路由停在 "/"，此时不显示一级入口栏。
const modeReady = computed(() => route.path !== "/");
// 跨模式加载超过 120ms 再显示居中玻璃加载胶囊，避免缓存命中或轻量入口切换时闪烁。
const modeLoadingDelayMs = 120;
const visibleLoadingMode = ref<AppMode>();
let modeLoadingTimer: ReturnType<typeof setTimeout> | undefined;

function clearModeLoadingTimer() {
  if (modeLoadingTimer !== undefined) {
    clearTimeout(modeLoadingTimer);
    modeLoadingTimer = undefined;
  }
}

watch(loadingMode, next => {
  clearModeLoadingTimer();
  if (!next) {
    visibleLoadingMode.value = undefined;
    return;
  }
  if (visibleLoadingMode.value) {
    visibleLoadingMode.value = next;
    return;
  }
  modeLoadingTimer = setTimeout(() => {
    modeLoadingTimer = undefined;
    if (loadingMode.value === next) visibleLoadingMode.value = next;
  }, modeLoadingDelayMs);
});
const botMounted = ref(false);
// 切入 Coda 期间（含首次异步加载 botMode 与圆形揭开动画）暂留上一个非 Coda 页面，动画完成后再切回后台或卸载。
const lastNonCodaRoute = shallowRef<RouteLocationNormalizedLoaded>();
watch(() => route.fullPath, () => {
  if (route.path !== "/coda" && route.path !== "/") lastNonCodaRoute.value = { ...route };
}, { immediate: true, flush: "sync" });
const harnessHolding = ref(false);
const onWorkbench = computed(() => route.path === "/workbench");
const workspaceHolding = computed(() => harnessHolding.value && lastNonCodaRoute.value?.path === "/workbench");
const workspaceLayerRoute = computed(() => {
  if (onWorkbench.value) return route;
  if (workspaceInBackground.value || canvasOnPane.value) return workRoute.value;
  if (workspaceHolding.value) return lastNonCodaRoute.value;
  return undefined;
});
const workspaceLayerMounted = computed(() => Boolean(workspaceLayerRoute.value));
// 分屏时各模块所在分区的位置（不分屏时为空）。
function paneOf(module: PaneModule): PaneFrame | undefined {
  return layoutGeometry.value?.panes.get(module);
}
const workspacePane = computed(() => (onWorkbench.value || canvasOnPane.value ? paneOf("work") : undefined));
const botPane = computed(() => paneOf("bot"));
// 模块页面层：在本模块时显示当前页面（route 留空即跟随当前路由）；分屏时不是活动分区的模块显示它保留的页面；切入 Coda 动画期间暂留上一页面；
// 之后最后停留的页面留在后台，没有可保留的页面时卸载。
type ModuleLayer = { id: string; module: PaneModule; route?: RouteLocationNormalizedLoaded; active: boolean; background: boolean; pane?: PaneFrame };
function moduleLayer(id: string, module: PaneModule, owns: (path: string) => boolean, kept: RouteLocationNormalizedLoaded | undefined): ModuleLayer | undefined {
  const pane = paneOf(module);
  if (owns(route.path)) return { id, module, active: true, background: false, pane };
  if (pane && kept) return { id, module, route: kept, active: false, background: false, pane };
  const held = lastNonCodaRoute.value;
  if (harnessHolding.value && held && owns(held.path)) return { id, module, route: held, active: false, background: false };
  return kept && { id, module, route: kept, active: false, background: true };
}
const isWorkPagePath = (path: string) => path === "/work" || path === "/workspace" || path.startsWith("/workspace/");
const moduleLayers = computed(() => [
  moduleLayer("work", "work", isWorkPagePath, keptWorkPageRoute.value),
  moduleLayer("harness", "harness", path => path === "/harness", keptHarnessRoute.value),
  moduleLayer("science", "science", path => path === "/science", keptScienceRoute.value),
  moduleLayer("news", "news", path => path === "/news", keptNewsRoute.value),
].filter(layer => layer !== undefined));

// 分区的定位与分区内的视口变量：--appHeight 换成分区高度；导航轨单独占左侧一列时分区都在它右边，不再避让导航轨，
// 也不会落在交通灯下面；只有贴顶的分区避让窗口拖动带与窗口按钮；窗口四角之外的分区角做圆角，与间隙一起分出分区。
function paneStyle(frame: PaneFrame | undefined) {
  if (!frame) return undefined;
  const { top, right, bottom } = frame.edges;
  const left = frame.edges.left && !splitRail.value;
  const radius = "var(--uiRadiusControl)";
  const style: Record<string, string> = {
    left: `${frame.left}px`,
    top: `${frame.top}px`,
    width: `${frame.width}px`,
    height: `${frame.height}px`,
    "--appHeight": `${frame.height}px`,
    "--paneWidth": `${frame.width}px`,
    "--paneHeight": `${frame.height}px`,
    "--appTop": "0px",
    borderTopLeftRadius: left && top ? "0" : radius,
    borderTopRightRadius: right && top ? "0" : radius,
    borderBottomLeftRadius: left && bottom ? "0" : radius,
    borderBottomRightRadius: right && bottom ? "0" : radius,
  };
  if (!left) style["--modeSwitchRailOffset"] = "0px";
  if (!(left && top)) style["--windowInsetLeft"] = "0px";
  if (!(right && top)) style["--windowInsetRight"] = "0px";
  if (!top) {
    style["--windowInsetTop"] = "0px";
    style["--windowControlsTop"] = "0px";
  }
  return style;
}
// 用键盘（Tab）把焦点移进非活动分区时它成为活动分区；页面自己用脚本聚焦（自动聚焦输入框等）不算，避免后台分区抢走活动分区。
let keyboardFocus = false;
window.addEventListener("keydown", () => { keyboardFocus = true; }, true);
window.addEventListener("pointerdown", () => { keyboardFocus = false; }, true);
function onPaneFocus(module: PaneModule) {
  if (keyboardFocus) activatePane(module);
}

// 分区快捷键（F6 / Shift+F6 在分区间移动焦点，「关闭当前分区」默认不绑定）：激活目标分区并把焦点交给它，之后 Tab 在分区内移动。
function focusPane(step: 1 | -1) {
  const visible = paneModules.value.filter(module => layoutGeometry.value?.panes.has(module));
  if (visible.length < 2) return;
  const index = visible.indexOf(appMode.value);
  const next = visible[(index + step + visible.length) % visible.length]!;
  activatePane(next);
  void nextTick(() => document.querySelector<HTMLElement>(`[data-pane="${next}"]`)?.focus({ preventScroll: true }));
}
useMenuCommand("focusNextPane", () => focusPane(1));
useMenuCommand("focusPrevPane", () => focusPane(-1));
useMenuCommand("closePane", () => { if (isSplit.value) void closePane(appMode.value).catch(() => {}); });

watchEffect(() => {
  document.documentElement.classList.toggle("moduleSplit", isSplit.value);
  document.documentElement.classList.toggle("moduleSplitRail", splitRail.value);
});
let initialBotEnter = !isStandaloneApp && !isMobile && onCoda.value;
let botVisible = false;
if (!initialBotEnter) markInitialBotReady();
watch(onCoda, (active, previous) => {
  if (isStandaloneApp) return;
  if (active) {
    botMounted.value = true;
    if (previous === false && !isMobile && !initialBotEnter && lastNonCodaRoute.value && !isSplit.value) harnessHolding.value = true;
    return;
  }
  if (initialBotEnter) {
    initialBotEnter = false;
    markInitialBotReady();
  }
  harnessHolding.value = false;
}, { immediate: true, flush: "sync" });
// 分屏布局里有 Coda 时（含启动时恢复的布局）挂载 Coda 页。
watch(() => isOnPane("bot"), onPane => { if (onPane && !isStandaloneApp) botMounted.value = true; }, { immediate: true });

function onBotEnter(element: Element, done: () => void) {
  // 分屏时 Coda 直接出现在自己的分区里，不播放圆形揭开动画。
  if (isSplit.value) {
    botVisible = true;
    if (initialBotEnter) initialBotEnter = false;
    markInitialBotReady();
    done();
    harnessHolding.value = false;
    return;
  }
  const finish = () => {
    done();
    harnessHolding.value = false;
    void nextTick(() => finishModeWipe(element));
  };
  if (botVisible) return finish();
  botVisible = true;
  if (initialBotEnter) {
    initialBotEnter = false;
    setModeOrigin("launch");
  }
  revealBotLayer(element, finish);
  markInitialBotReady();
}

function onBotLeave(element: Element, done: () => void) {
  botVisible = false;
  if (isSplit.value) return done();
  concealBotLayer(element, done);
}

const updateBoxVisible = ref(false);
const updateBoxBuild = shallowRef<{ version: string; hash: string }>();
const updateDialogMounted = ref(false);
watch(desktopUpdateDialogVisible, open => { if (open) updateDialogMounted.value = true; }, { immediate: true });
const shownUpdateBuilds = new Set<string>();
const installFailureVisible = ref(false);
const installFailure = shallowRef<updateSnapshot["installFailure"]>();
const shownInstallAttempts = new Set<string>();

watch(desktopUpdateSnapshot, snapshot => {
  if (!isDesktop || isModuleWindow || !snapshot) return;
  if (snapshot.installFailure) {
    installFailure.value = snapshot.installFailure;
    updateBoxVisible.value = false;
    const attemptId = snapshot.installFailure.attemptId;
    if (shownInstallAttempts.has(attemptId)) return;
    shownInstallAttempts.add(attemptId);
    // ACT: 同一 WebView 刷新后仍不重复提醒；退出客户端后新会话可再次提醒。
    try {
      const key = `desktopUpdateFailure:${attemptId}`;
      if (sessionStorage.getItem(key)) return;
      sessionStorage.setItem(key, "1");
    } catch { /* 存储不可用时仍按当前页面去重。 */ }
    installFailureVisible.value = true;
    return;
  }
  if (!snapshot.version || !snapshot.hash || snapshot.channel === "dev") return;
  if (installFailure.value) {
    if (snapshot.error || snapshot.updating || snapshot.version !== installFailure.value.targetVersion || snapshot.hash !== installFailure.value.targetHash) return;
    installFailure.value = undefined;
    installFailureVisible.value = false;
  }
  if (!updateNotes.trim()) return;
  const buildKey = `${snapshot.version}:${snapshot.hash}`;
  const seenBuilds = settings.value.updateBoxSeenBuilds;
  if (shownUpdateBuilds.has(buildKey) || Array.isArray(seenBuilds) && seenBuilds.includes(buildKey)) return;
  shownUpdateBuilds.add(buildKey);
  updateBoxBuild.value = { version: snapshot.version, hash: snapshot.hash };
  updateBoxVisible.value = true;
}, { immediate: true });

// 后台下载好的更新：回到主页、窗口可见且没有 Coda 在回复时提示一次（每个构建一次）；暂不重启而退出的，下次启动由外壳直接安装。
const codaReplying = computed(() => !isStandaloneApp && bots.value.some(isBotRunning));
const pageVisible = ref(document.visibilityState === "visible");
const syncPageVisible = () => { pageVisible.value = document.visibilityState === "visible"; };
document.addEventListener("visibilitychange", syncPageVisible);
const promptedUpdateBuilds = new Set<string>();
watchEffect(() => {
  const snapshot = desktopUpdateSnapshot.value;
  if (!isDesktop || !snapshot?.updateReady || !snapshot.canUpdate || snapshot.updating || snapshot.installFailure || !snapshot.latestHash) return;
  if (!canAutoUpdateLeave.value || codaReplying.value || !pageVisible.value || setupGuidePending.value
    || updateBoxVisible.value || installFailureVisible.value || desktopUpdateDialogVisible.value) return;
  const buildKey = `${snapshot.latestVersion}:${snapshot.latestHash}`;
  if (promptedUpdateBuilds.has(buildKey)) return;
  promptedUpdateBuilds.add(buildKey);
  // ACT: 桌面端口每次启动都会变，sessionStorage 只防同一 WebView 刷新后重复提示。
  try {
    const key = `desktopUpdateReady:${buildKey}`;
    if (sessionStorage.getItem(key)) return;
    sessionStorage.setItem(key, "1");
  } catch { /* 存储不可用时仍按当前页面去重。 */ }
  desktopUpdateDialogVisible.value = true;
});

function rememberUpdateBox() {
  if (!updateBoxBuild.value) return;
  const buildKey = `${updateBoxBuild.value.version}:${updateBoxBuild.value.hash}`;
  // ACT: 桌面端启动端口会变化，复用应用设置；展示完成或提前关闭时记录，保存队列内去重。
  void saveSettings(current => {
    const seenBuilds = Array.isArray(current.updateBoxSeenBuilds) ? current.updateBoxSeenBuilds.filter(value => typeof value === "string") : [];
    return seenBuilds.includes(buildKey) ? undefined : { updateBoxSeenBuilds: [...seenBuilds, buildKey] };
  }).catch(() => { toast.warning("更新说明的展示记录保存失败，下次启动时可能再次显示。"); });
}

function preventPageZoom(event: WheelEvent) {
  if (event.ctrlKey || event.metaKey) event.preventDefault();
}
function preventGestureZoom(event: Event) {
  event.preventDefault();
}
let fontScaleToast: ToastHandle | undefined;
function adjustFontScale(direction: "in" | "out" | "reset") {
  const before = uiSettings.value.fontScale;
  const next = stepFontScale(direction);
  const edge = next === before && direction !== "reset" ? (direction === "in" ? "，已是最大" : "，已是最小") : "";
  fontScaleToast?.close();
  fontScaleToast = toast.info({ message: `字体大小 ${next}%${edge}`, duration: 1500 });
}
// 仅取消浏览器默认缩放，继续传递事件供 Vue Flow 缩放工作台。
window.addEventListener("wheel", preventPageZoom, { capture: true, passive: false });
window.addEventListener("gesturestart", preventGestureZoom, { passive: false });
window.addEventListener("gesturechange", preventGestureZoom, { passive: false });
// 应用快捷键统一在冒泡阶段识别：工作台、终端字号等页面在此之前已处理的按键优先。
const uninstallAppShortcuts = installAppShortcuts();
useMenuCommand("zoomIn", () => adjustFontScale("in"));
useMenuCommand("zoomOut", () => adjustFontScale("out"));
useMenuCommand("zoomReset", () => adjustFontScale("reset"));
// 「查看快捷键」：已有设置弹窗开着就在其中切到快捷键子栏，否则让前台页面照「打开设置」打开自己的设置并切过去。
useMenuCommand("showShortcuts", () => {
  if (revealInOpenSettings("shortcuts")) return;
  requestSettingsReveal("shortcuts");
  dispatchMenuCommand("settings");
});

function isRemoteDesktopQueryEnabled(value: unknown): boolean {
  return value === "1" || (Array.isArray(value) && value.includes("1"));
}

function clearRemoteDesktopLaunchParams(clearSearch: boolean, clearRouteQuery: boolean) {
  if (clearSearch) {
    try {
      const url = new URL(window.location.href);
      if (url.searchParams.has("remoteDesktop")) {
        url.searchParams.delete("remoteDesktop");
        window.history.replaceState(window.history.state, "", url.toString());
      }
    } catch {
      // 忽略异常环境下的历史记录替换失败
    }
  }
  if (clearRouteQuery && "remoteDesktop" in route.query) {
    const nextQuery = { ...route.query };
    delete nextQuery.remoteDesktop;
    void router.replace({ path: route.path, query: nextQuery, hash: route.hash });
  }
}

function checkRemoteDesktopLaunchTrigger() {
  if (isStandaloneApp) return;
  const search = new URLSearchParams(window.location.search);
  const hash = window.location.hash || "";
  const hasSearchFlag = search.get("remoteDesktop") === "1";
  const hasRouteQueryFlag = isRemoteDesktopQueryEnabled(route.query.remoteDesktop);
  const hasHashRoute = /^#\/remoteDesktop(?:[/?]|$)/.test(hash);
  if (hasSearchFlag || hasRouteQueryFlag || hasHashRoute) {
    openRemoteDesktopViewer();
    clearRemoteDesktopLaunchParams(hasSearchFlag, hasRouteQueryFlag);
  }
}

function handleOpenRemoteDesktopEvent(event: Event) {
  if (isStandaloneApp) return;
  const detail = (event as CustomEvent<Partial<RemoteDesktopViewerTarget> | undefined>).detail;
  openRemoteDesktopViewer(detail);
}

initNotificationAudio();
if (!isStandaloneApp) {
  checkRemoteDesktopLaunchTrigger();
  watch(
    () => route.query.remoteDesktop,
    value => {
      if (!isRemoteDesktopQueryEnabled(value)) return;
      openRemoteDesktopViewer();
      clearRemoteDesktopLaunchParams(false, true);
    },
    { immediate: true },
  );
  window.addEventListener("hashchange", checkRemoteDesktopLaunchTrigger);
  window.addEventListener("coda:open-remote-desktop", handleOpenRemoteDesktopEvent);
}

onBeforeUnmount(() => {
  clearModeLoadingTimer();
  cancelModeWipe();
  stopDesktopUpdateObservation();
  window.removeEventListener("wheel", preventPageZoom, true);
  window.removeEventListener("gesturestart", preventGestureZoom);
  window.removeEventListener("gesturechange", preventGestureZoom);
  uninstallAppShortcuts();
  window.removeEventListener("hashchange", checkRemoteDesktopLaunchTrigger);
  window.removeEventListener("coda:open-remote-desktop", handleOpenRemoteDesktopEvent);
  document.removeEventListener("visibilitychange", syncPageVisible);
});

watchEffect(() => document.documentElement.style.setProperty("--markdown-tooltip-z-index", String(currentOverlayZIndex.value + 1)));

watchEffect(() => {
  if (!isMobile) return;
  document.querySelector('meta[name="viewport"]')?.setAttribute("content", "width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content");
});

// 安卓沉浸式系统栏：通知原生外壳按主题切换状态栏与小白条图标颜色；页面加载完成后再发，避免打断首屏导航。
if (isMobile) watch(darkTheme, (dark) => {
  const notify = () => { window.location.href = `coda://systemBars?dark=${dark ? 1 : 0}`; };
  if (document.readyState === "complete") notify();
  else window.addEventListener("load", notify, { once: true });
}, { immediate: true });

// 仅外观字段变化时更新根节点，避免保存模型等无关设置时触发全局主题监听。
watch(() => uiSettings.value.theme, theme => syncMacAppearance(theme), { immediate: true });
watch([
  darkTheme,
  () => uiSettings.value.fontScale,
  () => uiSettings.value.fontFamily,
  () => uiSettings.value.customFontFamily,
], ([dark, fontScale, fontFamily, customFontFamily]) => {
  const root = document.documentElement;
  root.classList.toggle("dark", dark);
  root.classList.toggle("macWindowInset", isMacWindow);
  root.classList.toggle("macGlass", isMacGlassWindow);
  root.classList.toggle("winWindowInset", isWindowsWindow);
  root.setAttribute("theme-mode", dark ? "dark" : "light");
  root.style.colorScheme = dark ? "dark" : "light";
  root.style.fontSize = `${(16 * fontScale) / 100}px`;
  root.style.setProperty("--uiFontScale", String(fontScale / 100));
  const resolvedFont = resolveUiFontStack(fontFamily, customFontFamily);
  if (resolvedFont) {
    root.style.setProperty("--uiFontSans", resolvedFont);
    root.style.setProperty("--uiFontDisplayFamily", resolvedFont);
  } else {
    root.style.removeProperty("--uiFontSans");
    root.style.removeProperty("--uiFontDisplayFamily");
  }
}, { immediate: true });
</script>

<style lang="scss">
// 模块页面层保持常规流块级满幅容器（不建层叠上下文，避免 display: contents ↔ block 切换在 WebKit 中重建渲染树，导致 Harness / Science 内 content-visibility: auto 节点与内联 SVG 失绘）；
// 切到后台时铺满视口垫在最下层并隐藏，后台工作台保留实际尺寸，节点测量与整理照常。
// 左侧一级入口胶囊（modeSwitch）与左下角用户按钮直接悬浮在全幅页面之上，不另占整条左轨。
// Vue Flow 给已初始化节点写内联 visibility: visible，会盖过继承的 hidden；macOS 玻璃窗口下 Coda 底色半透明，须再加 opacity: 0 才不透出画布。
.harnessLayer {
  display: block;
  width: 100%;
  height: 100%;

  // 分屏分区：建立包含块，模块内 position: fixed 相对分区定位，超出分区的内容裁掉。
  &.paned {
    position: fixed;
    z-index: 1;
    overflow: hidden;
    contain: layout paint;
  }

  &.background {
    position: fixed;
    inset: 0;
    z-index: -1;
    overflow: hidden;
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
  }
}

// Coda 页的分区容器：不分屏时只是一个没有尺寸的普通块，Coda 页照旧铺满视口。
.botPaneHost.paned {
  position: fixed;
  z-index: 1;
  overflow: hidden;
  contain: layout paint;
}

// 分区是尺寸容器（codaPane）：模块里的 cqw / cqh 与 @container codaPane 查询按分区尺寸计算；不分屏时没有容器，cq 单位回落到视口。
.harnessLayer.paned,
.botPaneHost.paned {
  container: codaPane / size;
}

// 分区可被 F6 聚焦（tabindex=-1），不画焦点环。
[data-pane]:focus {
  outline: none;
}

// 拖动模块时分区里的页面（含 iframe、画布）不接收指针，光标保持抓取。
html.moduleDragging {
  cursor: grabbing;

  .harnessLayer,
  .botPaneHost,
  iframe {
    pointer-events: none;
  }
}

// 导航轨单独占列时左下角用户按钮只留导航轨那一列的一份，分区里各模块自带的用户 / 更新按钮隐藏。
html.moduleSplitRail .paned {
  .userButton,
  .updateButton {
    display: none;
  }
}

// 分屏时分区之间的间隙露出窗口底色（macOS 玻璃窗口保持透明材质）。
html.moduleSplit:not(.macGlass) #app {
  background: var(--uiBgCanvas);
}

// 设置引导结束后淡出，露出下层真实界面。
.chooserFade-leave-active { transition: opacity var(--uiDurationSlow) var(--uiEaseStandard); }
.chooserFade-leave-to { opacity: 0; }

.routeFade-enter-active,
.routeFade-leave-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseStandard);
}

.routeFade-enter-from,
.routeFade-leave-to {
  opacity: 0;
}

.modeLoadingPill {
  position: fixed;
  top: 50%;
  left: calc(50% + var(--modeSwitchRailOffset, 0px) / 2);
  transform: translate(-50%, -50%);
  z-index: var(--uiZModeSwitch);
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace8);
  height: var(--uiControlMd);
  padding: 0 var(--uiSpace16);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  font-size: var(--uiFontControl);
  font-weight: 500;
  line-height: var(--uiLineControl);
  white-space: nowrap;
  pointer-events: none;
  user-select: none;
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  backdrop-filter: blur(20px) saturate(180%);

  @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
    background: var(--uiBgElevated);
  }

  @media (prefers-reduced-transparency: reduce) {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }
}

.modeLoadingFade-enter-active,
.modeLoadingFade-leave-active {
  transition:
    opacity var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
}

.modeLoadingFade-enter-from,
.modeLoadingFade-leave-to {
  opacity: 0;
  transform: translate(-50%, -50%) scale(0.96);
}

.installFailureContent {
  .failureMessage {
    margin: 0;
    max-height: 160px;
    overflow: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--uiDangerText);
    line-height: 1.7;
  }

  .failureVersions {
    margin: var(--uiSpace20) 0;
    padding: var(--uiSpace12);
    display: grid;
    gap: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    > div {
      dt { margin-bottom: var(--uiSpace6); color: var(--uiTextSecondary); }
      dd {
        margin: 0;
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);
        code { font-size: var(--uiFontLabel); overflow-wrap: anywhere; }
      }
    }
  }

  .failureHint { margin: 0; line-height: 1.7; }
}

// 主题切换采用柔和模糊 + 渐显过渡：旧画面保底防透底，新画面在上方去模糊渐显。
::view-transition-old(root),
::view-transition-new(root) {
  animation-duration: var(--uiDurationSlow);
  animation-timing-function: var(--uiEaseStandard);
  animation-fill-mode: both;
  mix-blend-mode: normal;
}

::view-transition-old(root) {
  animation-name: themeBlurOut;
}

::view-transition-new(root) {
  animation-name: themeBlurIn;
}

@keyframes themeBlurOut {
  from {
    opacity: 1;
    filter: blur(0);
  }
  to {
    opacity: 1;
    filter: blur(6px);
  }
}

@keyframes themeBlurIn {
  from {
    opacity: 0;
    filter: blur(6px);
  }
  to {
    opacity: 1;
    filter: blur(0);
  }
}

@media (prefers-reduced-motion: reduce) {
  .chooserFade-leave-active,
  .routeFade-enter-active,
  .routeFade-leave-active,
  .modeLoadingFade-enter-active,
  .modeLoadingFade-leave-active {
    transition: none;
  }

  ::view-transition-old(root),
  ::view-transition-new(root) {
    animation: none;
  }
}

.cloudRelayRemoteDock {
  position: fixed;
  top: calc(var(--windowInsetTop, 0px) + var(--uiSpace12));
  right: var(--uiSpace16);
  z-index: var(--uiZModeSwitch);
}

.cloudRelayRemoteButton {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: var(--uiControlMd);
  padding: 0 var(--uiSpace16);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  line-height: var(--uiLineBodySm);
  cursor: pointer;
  user-select: none;
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  backdrop-filter: blur(20px) saturate(180%);
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

  @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
    background: var(--uiBgElevated);
  }

  @media (prefers-reduced-transparency: reduce) {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }

  &:hover {
    background: var(--uiFillDefault);
    transform: translateY(-1px);
  }

  &:active {
    transform: translateY(0.5px) scale(0.97);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;
  }
}

.vue-flow {
  --vf-node-bg: var(--uiBgNode);
  --vf-node-text: var(--uiTextPrimary);
  --vf-node-color: transparent;
  --vf-connection-path: var(--uiBrand);
  --vf-handle: var(--uiBorderControl);

  .vue-flow__minimap {
    background-color: var(--uiBgElevated);
  }
}
</style>
