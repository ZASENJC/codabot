<template>
  <main class="workspacePage" :inert="workspaceStore.projectLoadingVisible || refreshing" :style="{ '--agentWidth': `${agentVisible ? agentWidth : 0}px`, '--workspaceHeaderHeight': `calc(${headerHeight + 24}px + var(--windowInsetTop))` }">
    <div class="workspaceTools" :class="{ harnessActive: harnessOpen }">
      <header ref="workspaceHeader" class="workspaceHeader">
        <div class="headerStart">
          <workspaceMenu />
          <div v-show="!harnessOpen" class="canvasProjectSelector" />
        </div>
        <el-segmented :modelValue="topMode" class="panelSwitcher" :options="topOptions" size="small" aria-label="切换工作台、文件与 Harness" @change="switchTop">
          <template #default="{ item }">
            <span class="panelOption">
              <component :is="item.icon" :size="15" aria-hidden="true" />
              {{ item.label }}
            </span>
          </template>
        </el-segmented>
        <div class="headerEnd">
          <el-tooltip v-if="hostCapabilities.agent && (!agentVisible || isNarrowViewport) && !harnessOpen" content="Coda Bot" placement="bottom" :showArrow="false" :hideAfter="0">
            <el-button
              class="agentButton"
              type="primary"
              :aria-expanded="agentVisible"
              aria-label="Coda Bot"
              aria-controls="agentPanel"
              @click="agentVisible = !agentVisible">
              <icon-sparkles :size="20" aria-hidden="true" />
            </el-button>
          </el-tooltip>
        </div>
      </header>
      <div v-show="!harnessOpen" class="bottomTools">
        <el-card v-if="activePanel === 'canvas'" class="toolMenu" shadow="never" :bodyStyle="{ padding: '4px' }">
          <div class="toolMenuContent" role="toolbar" aria-label="工作台工具">
            <el-tooltip content="添加节点" placement="top" :showArrow="false" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button class="toolButton addNodeButton" :disabled="!canvasPanelRef?.canvasReady || settingsVisible" aria-label="添加节点" aria-haspopup="menu" @click="canvasPanelRef?.addNodeAtPointer()">
                <icon-plus :size="18" aria-hidden="true" />
              </el-button>
            </el-tooltip>
            <el-tooltip :content="selectedTool === 'move' ? '移动工具，点击切换为抓手' : '抓手工具，点击切换为移动'" placement="top" :showArrow="false" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button
                class="toolButton"
                :class="{ activeTool: selectedTool === 'hand' }"
                text
                :aria-pressed="selectedTool === 'hand'"
                aria-label="切换抓手/移动工具"
                @click="selectedTool = selectedTool === 'move' ? 'hand' : 'move'">
                <component :is="selectedTool === 'move' ? IconPointer : IconHandStop" :size="18" aria-hidden="true" />
              </el-button>
            </el-tooltip>
            <el-tooltip content="搜索节点" placement="top" :showArrow="false" :hideAfter="0" :enterable="false" :triggerKeys="[]">
              <el-button class="toolButton" text :disabled="!canvasPanelRef?.canvasReady || settingsVisible" aria-label="搜索节点" @click="canvasPanelRef?.openNodeSearch()">
                <icon-search :size="18" aria-hidden="true" />
              </el-button>
            </el-tooltip>
            <el-tooltip :showArrow="false" content="帮助" placement="top" :hideAfter="0" :enterable="false" :triggerKeys="[]" :disabled="helpVisible">
              <span class="toolTrigger">
                <el-popover v-model:visible="helpVisible" trigger="click" placement="top-end" :width="196">
                  <template #reference>
                    <el-button class="toolButton" :class="{ activeTool: helpVisible }" text aria-label="帮助">
                      <icon-help :size="18" />
                    </el-button>
                  </template>
                  <div class="helpMenu">
                    <el-button
                      class="helpAction"
                      tag="a"
                      text
                      :icon="IconBook"
                      href="https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf"
                      target="_blank"
                      rel="noopener noreferrer"
                      @click="helpVisible = false">
                      使用教程
                    </el-button>
                    <el-button
                      class="helpAction"
                      tag="a"
                      text
                      :icon="IconBug"
                      href="https://docs.qq.com/smartsheet/form/EmvmQBrmlPmr%2Fss_vsqk2v%2FvhiGzE?tab=ss_vsqk2v"
                      target="_blank"
                      rel="noopener noreferrer"
                      title="Coda Bot 需求/BUG反馈表"
                      @click="helpVisible = false">
                      汇报 BUG
                    </el-button>
                    <el-button class="helpAction" text :icon="IconBrandWechat" @click="showContact('community')">加入交流群</el-button>
                    <el-button class="helpAction" text :icon="IconBriefcase" @click="showContact('business')">商务合作</el-button>
                  </div>
                </el-popover>
              </span>
            </el-tooltip>
          </div>
        </el-card>
      </div>
    </div>
    <div v-if="isGuidePreview" class="guideCanvasPreview" aria-hidden="true">
      <svg class="previewEdges" viewBox="0 0 1280 800" preserveAspectRatio="none" fill="none">
        <path class="edgeLine" d="M268 176 C 390 176, 420 380, 540 380" />
        <path class="edgeLine brandEdge" d="M740 380 C 850 380, 880 184, 994 184" />
        <path class="edgeLine" d="M740 380 C 850 380, 880 564, 994 564" />
      </svg>

      <div class="previewNode" style="left: 72px; top: 112px; width: 204px">
        <div class="nodeHead"><span class="nodeTag toneText">文本</span><strong>新品发布企划</strong></div>
        <p class="nodeDesc">「暖纸与墨」极简硬件系列，强调低噪秩序与真实材质。</p>
      </div>

      <div class="previewNode" style="left: 72px; bottom: 108px; width: 204px">
        <div class="nodeHead"><span class="nodeTag toneText">提示词</span><strong>光线与构图约束</strong></div>
        <p class="nodeDesc">柔焦漫反射搭配亚麻纹理桌面，保留克制留白。</p>
      </div>

      <div class="previewNode" style="left: 540px; top: 300px; width: 200px">
        <div class="nodeHead"><span class="nodeTag toneImage">图片</span><strong>KV 主视觉</strong></div>
        <svg class="nodeArt" viewBox="0 0 160 84" fill="none">
          <rect width="160" height="84" rx="6" fill="var(--uiFillSubtle)" />
          <path d="M28 70 L66 20 L104 70 Z" fill="var(--uiTextPrimary)" />
          <rect x="108" y="18" width="26" height="26" rx="4" fill="var(--uiBrand)" />
        </svg>
      </div>

      <div class="previewNode" style="right: 72px; top: 112px; width: 214px">
        <div class="nodeHead"><span class="nodeTag toneVideo">视频</span><strong>15s 动效片头</strong></div>
        <div class="videoStrip"><span v-for="i in 5" :key="i" /></div>
        <span class="nodeMeta">00:15 · 24fps · 1080p</span>
      </div>

      <div class="previewNode" style="right: 72px; bottom: 108px; width: 214px">
        <div class="nodeHead"><span class="nodeTag toneAudio">音频</span><strong>极简环境配乐</strong></div>
        <svg class="waveArt" viewBox="0 0 180 28" fill="none">
          <path
            d="M4 14 H18 V7 H23 V21 H28 V4 H33 V24 H38 V9 H43 V19 H48 V6 H53 V22 H58 V11 H63 V17 H68 V4 H73 V24 H78 V10 H83 V18 H88 V7 H93 V21 H98 V12 H103 V16 H108 V6 H113 V22 H118 V8 H123 V20 H128 V11 H133 V17 H138 V7 H143 V21 H148 V14 H176"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round" />
        </svg>
        <span class="nodeMeta">30s · Stereo · FLAC</span>
      </div>
    </div>
    <canvasPanel
      v-else
      :key="workspaceStore.project?.directory"
      v-model:selectedTool="selectedTool"
      ref="canvasPanelRef"
      class="canvasPanel"
      :class="{ backgroundPanel: activePanel !== 'canvas' || harnessOpen }"
      :inert="activePanel !== 'canvas' || harnessOpen"
      :aria-hidden="activePanel !== 'canvas' || harnessOpen"
      :active="activePanel === 'canvas' && !harnessOpen"
      :settingsVisible="settingsVisible || harnessOpen"
      :refreshing="refreshing"
      @refresh="refreshWorkspace" />
    <keep-alive :key="workspaceStore.project?.directory" :max="1">
      <documentPanel
        v-if="activePanel === 'document'"
        v-show="!harnessOpen"
        :key="workspaceStore.project?.directory"
        :ref="setDocumentPanel"
        :readNode="readDocumentNode"
        :readNodes="readDocumentNodes"
        :focusNode="focusDocumentNode"
        :mountNode="mountDocumentNode"
        :resolveNodeFile="resolveDocumentNodeFile"
        :observeNode="observeDocumentNode"
        :flushNodes="flushDocumentNodes"
        :fileAction="performFileAction"
        :saveNode="saveDocumentNode" />
    </keep-alive>
    <embeddedHarness
      v-if="canUseHarness && (harnessOpen || harnessOpened)"
      v-show="harnessOpen"
      ref="harnessRef"
      class="harnessOverlay"
      :projectDirectory="workspaceStore.project?.directory ?? ''"
      @exit="harnessOpen = false" />
    <floatingAgent v-if="hostCapabilities.agent && !isGuidePreview" ref="agentPanel" :active="!harnessOpen" v-model="agentVisible" :inert="workspaceStore.projectLoadingVisible" @resize="agentWidth = $event" />
    <!-- 与首页一致的用户/设置入口：自身固定锚定在视口左下角；设置由本页自己的 settings 实例承载。 -->
    <userMenu externalSettings @openSettings="openSettingsPanel" />
    <settings v-if="appMode === 'work'" v-model="settingsVisible" :panel="settingsPanel" @closed="settingsPanel = undefined" />
    <el-dialog v-model="contactVisible" :title="contactInfo.title" width="300px" alignCenter appendToBody>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="brand">
          <icon-brand-wechat v-if="contactType === 'community'" aria-hidden="true" />
          <icon-briefcase v-else aria-hidden="true" />
        </span>
        <span :id="titleId" :class="titleClass">{{ contactInfo.title }}</span>
      </template>
      <div class="contactContent">
        <qrCode
          :value="contactInfo.url"
          :size="192"
          type="svg"
          color="#000000"
          bgColor="#ffffff"
          borderless
          role="img"
          :aria-label="`${contactInfo.title}二维码`" />
        <p class="contactTip dialogMessage">{{ contactInfo.tip }}</p>
      </div>
    </el-dialog>
  </main>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onMounted, onScopeDispose, provide, ref, shallowRef, watch, type ComponentPublicInstance } from "vue";
import { onBeforeRouteLeave, useRoute } from "vue-router";
import axios from "axios";
import { IconVector, IconFileText, IconPointer, IconHandStop, IconPlus, IconSearch, IconHelp, IconBook, IconBug, IconBrandWechat, IconBriefcase, IconSparkles, IconTerminal2 } from "@tabler/icons-vue";
import { ElMessage, ElMessageBox } from "element-plus";
import { useCanvasTasks } from "@coda/nodes-scaffold/nodeAi";
import { useHost } from "../host";
import canvasPanel from "./panels/canvas/canvasHost.vue";
import type { DocumentNodeOptions } from "./panels/canvas/canvasFiles";
import workspaceMenu from "./components/workspaceMenu.vue";
import floatingAgent from "./components/floatingAgent.vue";

const {
  appMode, harnessAvailable, useMenuCommand, workspace: workspaceStore, saveSettings, registerWorkspaceControl, waitForControlValue,
  hostCapabilities, narrowScreen, anonymousData, acquireLease, releaseLease, leaveWorkspace, staysInBackground,
  components: { qrCode, userMenu, settings, embeddedHarness },
} = useHost();
const documentPanel = defineAsyncComponent(() => import("./panels/document/index.vue"));

const route = useRoute();
const isGuidePreview = computed(() => route.query.guidePreview === "1" && !workspaceStore.project?.directory);
const activePanel = ref<"canvas" | "document">("canvas");
const selectedTool = ref<"move" | "hand">("move");
const refreshing = ref(false);
const sideButtonEvents = ["mousedown", "mouseup", "auxclick"] as const;
// 鼠标侧键会直接触发原生历史导航，需在 DOM 事件阶段拦截，避免生成中的工作区被误关闭。
function preventSideButtonNavigation(event: MouseEvent) {
  if (event.button === 3 || event.button === 4) event.preventDefault();
}
onMounted(() => {
  anonymousData.track("workspace.canvas");
  for (const eventName of sideButtonEvents) window.addEventListener(eventName, preventSideButtonNavigation, true);
});
onScopeDispose(() => {
  for (const eventName of sideButtonEvents) window.removeEventListener(eventName, preventSideButtonNavigation, true);
});

// 单端占用：刷新页面后重新确认本页仍持有项目；被其他客户端接管时提示并关闭工作台，已保存的内容保留。
// 在 Coda 时工作台在后台，只关闭它，主人留在 Coda。
let leaseLost = false;
function onLeaseLost(event: Event) {
  // 立即停止本地活跃对话流与保存并关闭工作台，不等用户关闭提示：接管方的修改不能再被本页的排队保存或会话续跑覆盖。
  leaseLost = true;
  stopActiveAgents();
  documentPanelRef.value?.cancelSave();
  canvasPanelRef.value?.cancelSave();
  void leaveWorkspace();
  const message = (event as CustomEvent<{ message?: string }>).detail?.message || "项目已在其他客户端打开";
  void ElMessageBox.alert(`${message}。本端已停止编辑，接管前已保存的内容保留在项目中。`, "项目已被其他客户端接管", { type: "warning" })
    .catch(() => {});
}
onMounted(() => {
  window.addEventListener("coda:lease-lost", onLeaseLost);
  if (isGuidePreview.value) return;
  const directory = workspaceStore.project?.directory;
  if (directory) void acquireLease(directory, false).catch(error => {
    ElMessage.error(error instanceof Error ? error.message : "项目占用失败");
    void leaveWorkspace();
  });
});
onScopeDispose(() => window.removeEventListener("coda:lease-lost", onLeaseLost));
// 工作台 / Harness：Harness 覆盖在工作区之上，经宿主转接 `@coda/harness` 并复用当前工程目录。
const harnessOpen = ref(false);
const harnessOpened = ref(false);
const canUseHarness = computed(() => hostCapabilities.agent && harnessAvailable.value);
watch(canUseHarness, available => {
  if (!available) {
    harnessRef.value?.stopAll?.();
    harnessOpen.value = false;
    harnessOpened.value = false;
  }
});
const panelOptions = [
  { label: "工作台", value: "canvas", icon: IconVector },
  { label: "文件", value: "document", icon: IconFileText },
];
// 顶部唯一切换：工作台、文件面板与 Harness 覆盖层；离开 Harness 时回到所选面板。
const topOptions = computed(() => [...panelOptions, ...(canUseHarness.value ? [{ label: "Harness", value: "harness", icon: IconTerminal2 }] : [])]);
const topMode = computed(() => harnessOpen.value ? "harness" : activePanel.value);
async function switchTop(value: string | number | boolean) {
  if (value === "harness") {
    if (!canUseHarness.value) return;
    harnessOpened.value = true;
    harnessOpen.value = true;
    return;
  }
  if (harnessOpen.value) harnessOpen.value = false;
  await switchPanel(value);
}
const isNarrowViewport = narrowScreen;
const agentVisible = ref(true);
const agentWidth = ref(0);
// 三种模式共用一条顶栏；按其实际高度（含窄屏换行）写入 --workspaceHeaderHeight，文件、Work 与工作台工具让出相同空间。
const workspaceHeader = ref<HTMLElement>();
const headerHeight = ref(40);
const headerObserver = new ResizeObserver(([entry]) => { if (entry) headerHeight.value = Math.ceil(entry.borderBoxSize[0]?.blockSize ?? entry.contentRect.height); });
onMounted(() => { if (workspaceHeader.value) headerObserver.observe(workspaceHeader.value); });
onScopeDispose(() => headerObserver.disconnect());
const settingsVisible = ref(false);
const settingsPanel = ref<string>();
function openSettingsPanel(panel?: string) {
  settingsPanel.value = panel;
  settingsVisible.value = true;
}
// 工作台在 Coda 时隐藏保留，这时由前台页打开设置或新建；切离 Work 时关闭本页设置弹窗。
watch(appMode, mode => { if (mode !== "work") settingsVisible.value = false; });
useMenuCommand("settings", () => {
  if (appMode.value === "work" && route.path === "/workbench") openSettingsPanel();
});
useMenuCommand("new", () => {
  if (appMode.value !== "work" || route.path !== "/workbench" || harnessOpen.value) return;
  if (activePanel.value === "canvas") void canvasPanelRef.value?.addCanvas?.();
});
const helpVisible = ref(false);
const contactVisible = ref(false);
const contactType = ref<"community" | "business">("community");
const contacts = {
  community: {
    title: "加入交流群",
    url: "https://work.weixin.qq.com/u/vc36adcc89845edcbe?v=5.0.3.63936&bb=85b8d228e8",
    tip: "Coda Bot 是为爱发电的开源项目。欢迎文明交流、友善反馈；回复可能需要一些时间，请避免责问或命令式沟通，感谢你的理解与尊重。",
  },
  business: {
    title: "商务合作",
    url: "https://work.weixin.qq.com/u/vc0f54596c5837d05a?v=5.0.8.70675",
    tip: "此联系方式仅用于商务合作接洽，不提供问题答疑。使用问题欢迎在交流群交流，需求与 BUG 可通过反馈表提交。感谢理解。",
  },
};
const contactInfo = computed(() => contacts[contactType.value]);

function showContact(type: "community" | "business") {
  contactType.value = type;
  helpVisible.value = false;
  contactVisible.value = true;
}
const canvasPanelRef = ref<InstanceType<typeof canvasPanel>>();
watch(
  [isGuidePreview, () => canvasPanelRef.value?.canvasListReady],
  ([preview, ready]) => {
    workspaceStore.projectLoading = preview ? false : !ready;
  },
  { immediate: true },
);
onScopeDispose(() => { workspaceStore.projectLoading = false; });
const documentPanelCache = shallowRef<{ directory: string; instance: InstanceType<typeof documentPanel> }>();
const documentPanelRef = computed(() => documentPanelCache.value?.directory === workspaceStore.project?.directory ? documentPanelCache.value?.instance : undefined);
watch(() => workspaceStore.project?.directory, () => {
  documentPanelCache.value?.instance.cancelSave();
  documentPanelCache.value = undefined;
}, { flush: "sync" });
function setDocumentPanel(value: Element | ComponentPublicInstance | null) {
  const directory = workspaceStore.project?.directory;
  // KeepAlive 失活会清空模板 ref，保留同一工作区实例以协调后台文档保存和文件操作。
  if (value && directory) documentPanelCache.value = { directory, instance: value as InstanceType<typeof documentPanel> };
}
provide("canvas", () => canvasPanelRef.value?.getCanvasContext());
provide("mentionCanvas", () => canvasPanelRef.value?.mentionSource);
provide("activateCanvasPanel", () => switchPanel("canvas"));
provide("performWorkspaceFileAction", (directory: string, action: "copy" | "rename" | "move" | "delete", path: string, target?: string, entryType: "canvas" | "directory" = "canvas") =>
  documentPanelRef.value ? documentPanelRef.value.performFileAction(directory, action, path, target, entryType) : performFileAction(directory, action, path, target));

const controlLifetime = new AbortController();
onScopeDispose(() => {
  controlLifetime.abort(new Error("工作区已关闭"));
  // 离开守卫已完成保存，先释放文档观察者，避免工作台卸载被当成节点删除。
  documentPanelRef.value?.cancelSave();
});
registerWorkspaceControl({
  getState: () => ({
    directory: workspaceStore.project?.directory ?? null,
    canvasId: canvasPanelRef.value?.canvasId || null,
    panel: activePanel.value,
    tools: canvasPanelRef.value?.canvasReady ? canvasPanelRef.value.getCanvasContext()?.tools ?? [] : [],
    document: documentPanelRef.value?.getDocument(false),
  }),
  flushSave,
  stopAgents: stopActiveAgents,
  async call(request, signal) {
    const directory = workspaceStore.project?.directory;
    if (!directory) throw new Error("请先打开工作区");
    const callSignal = AbortSignal.any([signal, controlLifetime.signal]);
    const checkDirectory = () => {
      callSignal.throwIfAborted();
      if (directory !== workspaceStore.project?.directory) throw new Error("工作区已切换，本次调用已停止");
    };
    checkDirectory();
    if (request.name === "switchPanel") {
      if (request.args.panel !== "canvas" && request.args.panel !== "document") throw new Error("未知面板");
      if (!(await switchPanel(request.args.panel))) throw new Error("面板切换失败，请检查文档是否保存成功");
      if (request.args.panel === "document") await waitForControlValue(() => documentPanelRef.value?.ready ? documentPanelRef.value : undefined, callSignal);
      checkDirectory();
      return { panel: activePanel.value };
    }
    if (["getDocument", "openDocument", "writeDocument"].includes(request.name)) {
      if (!(await switchPanel("document"))) throw new Error("文档面板无法打开");
      const panel = await waitForControlValue(() => documentPanelRef.value?.ready ? documentPanelRef.value : undefined, callSignal);
      checkDirectory();
      if (request.name === "openDocument") await panel.openDocument(request.args, callSignal);
      if (request.name === "writeDocument") await panel.writeDocument(request.args, callSignal);
      checkDirectory();
      return panel.getDocument();
    }
    if (!(await switchPanel("canvas"))) throw new Error("工作台面板无法打开");
    const context = await waitForControlValue(
      () => (canvasPanelRef.value?.canvasReady || (!canvasPanelRef.value?.canvasId && canvasPanelRef.value?.canvasListReady) ? canvasPanelRef.value.getCanvasContext() : undefined),
      callSignal
    );
    checkDirectory();
    return context.call({ name: request.name, args: request.args }, callSignal);
  },
});

async function flushSave() {
  await documentPanelRef.value?.flushSave();
  await canvasPanelRef.value?.flushSave();
}

async function refreshWorkspace() {
  const panel = canvasPanelRef.value;
  const directory = workspaceStore.project?.directory;
  if (refreshing.value || !panel || !directory) return;
  const currentCanvas = panel.canvasId;
  refreshing.value = true;
  try {
    await panel.prepareRefresh();
    await flushSave();
    await saveSettings();
    if (workspaceStore.project?.directory !== directory || canvasPanelRef.value !== panel || panel.canvasId !== currentCanvas) throw new Error("工作台尚未就绪");
    if (currentCanvas) sessionStorage.setItem("coda:refreshCanvas", JSON.stringify({ directory, canvasId: currentCanvas }));
    window.location.reload();
  } catch (error) {
    ElMessage.error(axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data.message || error.message
      : error instanceof Error ? error.message : "操作失败");
  } finally {
    refreshing.value = false;
  }
}

const { tasks: canvasTasks } = useCanvasTasks();
const agentPanel = ref<InstanceType<typeof floatingAgent>>();
const harnessRef = ref<{ isBusy(): boolean; stopAll?(): void }>();

function stopActiveAgents() {
  agentPanel.value?.stopAll?.();
  harnessRef.value?.stopAll?.();
}

// 还有任务在运行时提醒一次，主人仍可退出。带 requestId 的媒体与音乐任务在服务端运行，退出只停止跟踪，重新打开节点后续查原任务；
// 文本、局部重绘和 Agent 回复依赖这个页面，退出后会中止，如实告知。
async function confirmLeaveWithTasks() {
  const directory = workspaceStore.project?.directory;
  const running = canvasTasks.value.filter(task => task.directory === directory && (task.state === "queued" || task.state === "running"));
  const detached = running.filter(task => task.requestId).length;
  const attached = running.length - detached;
  const agentBusy = (agentPanel.value?.isBusy() ?? false) || (harnessRef.value?.isBusy() ?? false);
  if (!running.length && !agentBusy) return true;
  const stopped = [attached ? `${attached} 个文本或局部重绘任务` : "", agentBusy ? "Agent 的回复" : ""].filter(Boolean).join("和");
  const message = [
    detached ? `${detached} 个生成任务会继续在后台完成，下次打开项目时自动取回结果。` : "",
    stopped ? `${stopped}依赖工作台，退出后会中止。` : "",
  ].join("");
  return ElMessageBox.confirm(message, "还有任务在运行", {
    type: "warning",
    confirmButtonText: "退出",
    cancelButtonText: "留在工作台",
  }).then(() => true, () => false);
}

onBeforeRouteLeave(async to => {
  if (isGuidePreview.value || leaseLost) return true;
  // 切到 Coda 时工作台留在后台继续运行，不保存也不释放占用；回到 Work 时原样继续。
  if (staysInBackground(to)) return true;
  if (canvasPanelRef.value?.saveBusy) {
    ElMessage.warning("工作台操作尚未完成，请稍后退出");
    return false;
  }
  if (!await confirmLeaveWithTasks()) return false;
  try {
    await flushSave();
    stopActiveAgents();
    await releaseLease();
    return true;
  } catch (error) {
    const message = axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || error.message
      : error instanceof Error
      ? error.message
      : "项目保存失败";
    const leave = await ElMessageBox.confirm(`无法保存项目：${message}。文件或目录可能已被移动或删除。仍然退出将丢弃尚未保存的修改。`, "项目未保存", {
      type: "warning",
      confirmButtonText: "仍然退出",
      cancelButtonText: "留在项目",
      closeOnClickModal: false,
    }).then(
      () => true,
      () => false
    );
    if (leave) {
      documentPanelRef.value?.cancelSave();
      canvasPanelRef.value?.cancelSave();
      stopActiveAgents();
      await releaseLease();
    }
    return leave;
  }
});

async function switchPanel(value: string | number | boolean) {
  if (value !== "canvas" && value !== "document") return false;
  try {
    if (activePanel.value === "document") await documentPanelRef.value?.flushSave();
    const changed = activePanel.value !== value;
    activePanel.value = value;
    await nextTick();
    if (changed) anonymousData.track(value === "canvas" ? "workspace.canvas" : "workspace.document");
    return true;
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "文本保存失败");
    return false;
  }
}

function readDocumentNode(directory: string, canvasPath: string, nodeId: string) {
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  return canvasPanelRef.value.readDocumentNode(directory, canvasPath, nodeId);
}

function readDocumentNodes(directory: string, options?: DocumentNodeOptions) {
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  return canvasPanelRef.value.readDocumentNodes(directory, options);
}

async function focusDocumentNode(directory: string, canvasPath: string, nodeId: string) {
  if (!directory || workspaceStore.project?.directory !== directory) throw new Error("工作目录已切换，请重新选择节点");
  if (!await switchPanel("canvas")) throw new Error("工作台面板无法打开");
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  await canvasPanelRef.value.focusDocumentNode(directory, canvasPath, nodeId);
}

function mountDocumentNode(directory: string, canvasPath: string, nodeId: string, target: HTMLElement) {
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  return canvasPanelRef.value.mountDocumentNode(directory, canvasPath, nodeId, target);
}

function resolveDocumentNodeFile(directory: string, path: string) {
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  return canvasPanelRef.value.resolveDocumentNodeFile(directory, path);
}

function observeDocumentNode(directory: string, canvasPath: string, nodeId: string, onState: (state: { dirty: boolean; error: string; deleted: boolean }) => void) {
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  return canvasPanelRef.value.observeDocumentNode(directory, canvasPath, nodeId, onState);
}

async function flushDocumentNodes() {
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  await canvasPanelRef.value.flushSave();
}

function performFileAction(directory: string, action: "copy" | "rename" | "move" | "delete", path: string, target?: string, nodeId?: string) {
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  return canvasPanelRef.value.performFileAction(directory, action, path, target, nodeId);
}

function saveDocumentNode(directory: string, canvasPath: string, nodeId: string, handleId: string, text: string, expectedText?: string) {
  if (!canvasPanelRef.value) throw new Error("工作台尚未就绪");
  return canvasPanelRef.value.saveDocumentNode(directory, canvasPath, nodeId, handleId, text, expectedText);
}
</script>

<style scoped lang="scss">
.workspacePage {
  position: relative;
  width: 100%;
  height: var(--appHeight);
  background-color: var(--uiBgApp, var(--uiBgCanvas));

  .canvasPanel {
    position: absolute;
    inset: 0;
    width: calc(100% - var(--agentWidth, 0px));
    container: canvasWorkspace / inline-size;

    &.backgroundPanel {
      opacity: 0;
      visibility: hidden;
      pointer-events: none;
    }
  }

  .harnessOverlay {
    position: absolute;
    inset: 0;
    z-index: var(--uiZFloatingPanel);
  }

  .workspaceTools {
    position: absolute;
    inset: 0;
    z-index: 5;
    width: calc(100% - var(--agentWidth, 0px));
    container: workspaceTools / inline-size;
    pointer-events: none;

    // Harness 覆盖层只保留顶栏，并位于覆盖层之上。
    &.harnessActive {
      z-index: var(--uiZSticky);
      width: 100%;
    }

    // 左侧菜单与项目/工作台选择、居中模式切换、右侧 Agent 按钮；空白处不拦截画布操作。
    .workspaceHeader {
      position: absolute;
      top: calc(16px + var(--windowInsetTop));
      inset-inline: 16px;
      z-index: 5;
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
      grid-template-areas: "start switcher end";
      align-items: center;
      gap: 8px 12px;
      pointer-events: none;

      .headerStart, .headerEnd {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 8px;
        min-width: 0;
        pointer-events: auto;
      }

      .headerStart { grid-area: start; justify-self: start; }
      .headerEnd { grid-area: end; justify-self: end; }
    }

    // 窄屏时模式切换换到第二行居中，顶栏高度随之增加，各模式内容同步下移。
    @container workspaceTools (max-width: 780px) {
      .workspaceHeader {
        grid-template-columns: minmax(0, 1fr) auto;
        grid-template-areas: "start end" "switcher switcher";
      }
    }

    .canvasProjectSelector {
      min-width: 0;
      &:empty { display: none; }
    }

    .panelSwitcher {
      grid-area: switcher;
      justify-self: center;
      pointer-events: auto;
      --el-border-radius-base: var(--uiRadiusFull);
      --el-segmented-color: var(--uiTextSecondary);
      --el-segmented-item-selected-color: var(--uiTextPrimary);
      --el-segmented-item-selected-bg-color: var(--uiFillStrong);
      --el-segmented-item-hover-bg-color: var(--uiFillDefault);
      --el-segmented-item-active-bg-color: var(--uiFillStrong);
      height: 40px;
      padding: 4px;
      box-sizing: border-box;
      flex-shrink: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiMaterialGlass);
      -webkit-backdrop-filter: blur(16px) saturate(140%);
      backdrop-filter: blur(16px) saturate(140%);
      box-shadow: var(--uiShadowFloat);
      font-size: var(--uiFontBodySm);

      :deep(.el-segmented__item) {
        height: 32px;
        padding: 0 12px;
        border-radius: var(--uiRadiusFull);
      }

      .panelOption {
        display: flex;
        align-items: center;
        justify-content: center;
        gap: 6px;
        line-height: 20px;
        font-weight: 500;
      }
    }

    .bottomTools {
      position: absolute;
      bottom: max(16px, env(safe-area-inset-bottom));
      left: 50%;
      z-index: 5;
      display: flex;
      align-items: center;
      gap: 8px;
      transform: translateX(-50%);
      pointer-events: auto;

      .toolMenu {
        height: 40px;
        box-sizing: border-box;
        flex-shrink: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiMaterialGlass);
        -webkit-backdrop-filter: blur(16px) saturate(140%);
        backdrop-filter: blur(16px) saturate(140%);
        box-shadow: var(--uiShadowFloat);
        transition: none;

        .toolMenuContent {
          display: flex;
          align-items: center;
          gap: 4px;
          height: 32px;

          .toolButton {
            width: 32px;
            height: 32px;
            margin: 0;
            padding: 0;
            border-radius: var(--uiRadiusFull);
            color: var(--uiTextPrimary);

            &:hover:not(:disabled) {
              background: var(--uiFillDefault);
            }

            &.activeTool {
              background: var(--uiFillStrong);
              color: var(--uiTextPrimary);
            }

            &.addNodeButton {
              color: var(--uiTextOnInk);
              background: var(--uiInkFill);
              border: 0;

              &:hover:not(:disabled) {
                background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk));
                color: var(--uiTextOnInk);
              }

              &:active:not(:disabled),
              &:focus-visible:not(:disabled) {
                background: var(--uiInkFillPressed);
                color: var(--uiTextOnInk);
              }

              &.is-disabled { opacity: 0.4; }
            }
          }

          .toolTrigger { display: inline-flex; }
        }
      }
    }

    @container workspaceTools (max-width: 460px) {
      .bottomTools {
        left: auto;
        right: 12px;
        transform: none;
      }
    }

    @media (max-width: 640px) {
      .workspaceHeader { inset-inline: 12px; }
      .bottomTools .toolMenu {
        height: 48px;
        .toolMenuContent {
          height: 40px;
          .toolButton { width: 40px; height: 40px; }
        }
      }
    }

    .agentButton {
      width: 40px;
      height: 40px;
      flex-shrink: 0;
      margin: 0;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandFill);
      box-shadow: var(--uiShadowFloat);
      color: var(--uiTextOnBrand);
      pointer-events: auto;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover {
        background: color-mix(in srgb, var(--uiBrandFill) 92%, var(--uiTextOnBrand));
        color: var(--uiTextOnBrand);
      }

      &:active {
        background: var(--uiBrandFillPressed);
        color: var(--uiTextOnBrand);
        transform: scale(0.96);
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandFillPressed);
        color: var(--uiTextOnBrand);
      }
    }
  }
}

.helpMenu {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  .helpAction {
    justify-content: flex-start;
    margin-left: 0;
  }
}

.contactContent {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 16px;

  .contactTip {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: 1.7;
  }
}

.guideCanvasPreview {
  position: absolute;
  inset: 0;
  overflow: hidden;
  pointer-events: none;
  background:
    radial-gradient(circle, var(--uiCanvasDot) 1px, transparent 1px) 0 0 / 22px 22px,
    var(--uiBgCanvas);

  .previewEdges {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;

    .edgeLine {
      stroke: var(--uiBorderControl);
      stroke-width: 1.8;
    }

    .brandEdge {
      stroke: var(--uiBrand);
    }
  }

  .previewNode {
    position: absolute;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace10);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: none;

    .nodeHead {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);

      strong {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontLabel);
        font-weight: 600;
      }
    }

    .nodeTag {
      padding: 1px var(--uiSpace6);
      border-radius: var(--uiRadiusSm);
      font-size: 10px;
      font-weight: 600;

      &.toneText { background: var(--uiNode1Tint); color: var(--uiNode1Mid); }
      &.toneImage { background: var(--uiNode7Tint); color: var(--uiNode7Mid); }
      &.toneVideo { background: var(--uiNode4Tint); color: var(--uiNode4Mid); }
      &.toneAudio { background: var(--uiNode10Tint); color: var(--uiNode10Mid); }
    }

    .nodeDesc {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }

    .nodeArt {
      display: block;
      width: 100%;
      height: auto;
    }

    .videoStrip {
      display: grid;
      grid-template-columns: repeat(5, 1fr);
      gap: 3px;

      span {
        height: 20px;
        border-radius: 3px;
        background: var(--uiFillDefault);
      }
    }

    .waveArt {
      width: 100%;
      height: 24px;
      color: var(--uiNode10Mid);
    }

    .nodeMeta {
      color: var(--uiTextTertiary);
      font-family: var(--uiFontMono);
      font-size: 10px;
    }
  }
}
</style>
