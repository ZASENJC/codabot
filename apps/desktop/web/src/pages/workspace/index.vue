<template>
  <main class="workspacePage" :inert="workspaceStore.projectLoadingVisible || refreshing" :style="{ '--agentWidth': `${agentVisible ? agentWidth : 0}px`, '--workspaceHeaderHeight': `calc(${headerHeight + 24}px + var(--windowInsetTop))` }">
    <div class="workspaceTools" :class="{ workActive: workMode === 'work' }">
      <header ref="workspaceHeader" class="workspaceHeader">
        <div class="headerStart">
          <workspaceMenu />
          <div v-show="workMode === 'builtin'" class="canvasProjectSelector" />
        </div>
        <el-segmented :modelValue="topMode" class="panelSwitcher" :options="topOptions" size="small" aria-label="切换工作台、文件与 Work" :disabled="switchingMode" @change="switchTop">
          <template #default="{ item }">
            <span class="panelOption">
              <component :is="item.icon" :size="15" aria-hidden="true" />
              {{ item.label }}
            </span>
          </template>
        </el-segmented>
        <div class="headerEnd">
          <el-tooltip v-if="hostCapabilities.agent && (!agentVisible || isNarrowViewport) && workMode === 'builtin'" content="Coda Bot" placement="bottom" :showArrow="false" :hideAfter="0">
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
      <div v-show="workMode === 'builtin'" class="bottomTools">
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
    <canvasPanel
      :key="workspaceStore.project?.directory"
      v-model:selectedTool="selectedTool"
      ref="canvasPanelRef"
      class="canvasPanel"
      :class="{ backgroundPanel: activePanel !== 'canvas' }"
      :inert="activePanel !== 'canvas'"
      :aria-hidden="activePanel !== 'canvas'"
      :active="activePanel === 'canvas'"
      :settingsVisible="settingsVisible || workMode === 'work'"
      :refreshing="refreshing"
      @refresh="refreshWorkspace" />
    <keep-alive :key="workspaceStore.project?.directory" :max="1">
      <documentPanel
        v-if="activePanel === 'document'"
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
    <codaWork
      v-if="workMode === 'work' || (piWorkOpened && isBuiltinHarness(workModule))"
      v-show="workMode === 'work'"
      ref="codaWorkRef"
      class="codaWorkLayer"
      :embeddedName="workModule"
      :projectDirectory="workDirectory"
      @exit="workMode = 'builtin'"
      @changeHarness="changeWorkHarness" />
    <floatingAgent v-if="hostCapabilities.agent" ref="agentPanel" :active="workMode === 'builtin'" v-model="agentVisible" :inert="workspaceStore.projectLoadingVisible" @resize="agentWidth = $event" />
    <!-- 与首页一致的用户/设置入口：自身定位在模式开关正上方；设置由本页自己的 settings 实例承载。 -->
    <userMenu externalSettings @openSettings="openSettingsPanel" />
    <settings v-model="settingsVisible" :panel="settingsPanel" @closed="settingsPanel = undefined" />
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
import { onBeforeRouteLeave } from "vue-router";
import axios from "axios";
import { IconVector, IconFileText, IconPointer, IconHandStop, IconPlus, IconSearch, IconHelp, IconBook, IconBug, IconBrandWechat, IconBriefcase, IconSparkles, IconTerminal2 } from "@tabler/icons-vue";
import { ElMessage, ElMessageBox } from "element-plus";
import { useCanvasTasks } from "@coda/nodes-scaffold/nodeAi";
import qrCode from "@/components/qrCode.vue";
import userMenu from "@/components/bot/userMenu.vue";
import settings from "@/components/settings/index.vue";
import { appMode } from "@/lib/appMode";
import { useMenuCommand } from "@/lib/menuCommand";
import { useWorkspaceStore } from "@/stores/workspace";
import { saveSettings } from "@/stores/settings";
import { mcpEnabled, registerWorkspaceControl, setMcpEnabled, waitForControlValue } from "@/lib/mcpControl";
import { isBuiltinHarness, selectedHarness } from "@/lib/codaWork";
import { hostCapabilities } from "@/lib/host";
import { narrowScreen } from "@/lib/viewport";
import anonymousData from "@/lib/anonymousData";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { leaveWorkspace } from "@/lib/modeRoute";
import canvasPanel from "./panels/canvas/canvasHost.vue";
import type { DocumentNodeOptions } from "./panels/canvas/canvasFiles";
import workspaceMenu from "./components/workspaceMenu.vue";
import floatingAgent from "./components/floatingAgent.vue";

const documentPanel = defineAsyncComponent(() => import("./panels/document/index.vue"));
const codaWork = defineAsyncComponent(() => import("@/pages/module/index.vue"));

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
const workspaceStore = useWorkspaceStore();

// 单端占用：刷新页面后重新确认本页仍持有项目；被其他客户端接管时提示并关闭工作台，已保存的内容保留。
// 在 Coda 时工作台在后台，只关闭它，主人留在 Coda。
let leaseLost = false;
function onLeaseLost(event: Event) {
  // 立即停止保存并关闭工作台，不等用户关闭提示：接管方的修改不能再被本页的排队保存覆盖。
  leaseLost = true;
  documentPanelRef.value?.cancelSave();
  canvasPanelRef.value?.cancelSave();
  void leaveWorkspace();
  const message = (event as CustomEvent<{ message?: string }>).detail?.message || "项目已在其他客户端打开";
  void ElMessageBox.alert(`${message}。本端已停止编辑，接管前已保存的内容保留在项目中。`, "项目已被其他客户端接管", { type: "warning" })
    .catch(() => {});
}
onMounted(() => {
  window.addEventListener("coda:lease-lost", onLeaseLost);
  const directory = workspaceStore.project?.directory;
  if (directory) void acquireLease(directory, false).catch(error => {
    ElMessage.error(error instanceof Error ? error.message : "项目占用失败");
    void leaveWorkspace();
  });
});
onScopeDispose(() => window.removeEventListener("coda:lease-lost", onLeaseLost));
// 工作台 / Work：Work 覆盖在工作区之上，工作区保持挂载，内置 pi-coding-agent 直接复用工作区上下文，外部本地 harness 经现有 MCP 控制连接操作当前工作区。
const workMode = ref<"builtin" | "work">("builtin");
const workModule = ref("");
const workDirectory = ref("");
const piWorkOpened = ref(false);
const switchingMode = ref(false);
const enabledModuleIds = ref<string[]>([]);
const codaWorkAvailable = computed(() =>
  hostCapabilities.agent || (hostCapabilities.modules && enabledModuleIds.value.includes(selectedHarness().module)),
);
let codaWorkCheck = 0;
async function checkCodaWork() {
  if (!hostCapabilities.modules) {
    enabledModuleIds.value = [];
    return;
  }
  const request = ++codaWorkCheck;
  const list = await axios.get<{ code?: number; data?: { id?: string; enabled?: boolean }[] }>("/api/modules/list", { headers: { "x-coda-workspace": "1" } })
    .then(({ data }) => data?.code === 200 && Array.isArray(data.data) ? data.data : [], () => []);
  if (request === codaWorkCheck) {
    enabledModuleIds.value = list.filter(item => item?.enabled === true && typeof item.id === "string").map(item => item.id!);
  }
}
watch(codaWorkAvailable, available => { if (!available) workMode.value = "builtin"; });
watch(() => workspaceStore.project?.directory, directory => { if (workMode.value === "work") workDirectory.value = directory ?? ""; });
onMounted(() => {
  void checkCodaWork();
  window.addEventListener("coda:modules-updated", checkCodaWork);
});
onScopeDispose(() => window.removeEventListener("coda:modules-updated", checkCodaWork));

function resolveWorkModule() {
  const module = selectedHarness().module;
  if (isBuiltinHarness(module)) return hostCapabilities.agent ? module : "";
  if (hostCapabilities.modules && enabledModuleIds.value.includes(module)) return module;
  return hostCapabilities.agent ? "piCodingAgent" : "";
}

async function ensureWorkMcp(targetModule: string) {
  if (isBuiltinHarness(targetModule) || mcpEnabled()) return true;
  // 关闭对话框视为放弃切换；明确选择不开启时仍进入 Work，只是不能控制工作区。
  const enable = await ElMessageBox.confirm(
    "Coda Bot Work 通过 MCP 控制当前工作区。开启后，Coda Bot 会在本机 127.0.0.1 启动带访问令牌的 MCP 服务，并把令牌保存在本机运行信息文件中；本机持有该令牌的其他 MCP 客户端也能读取和修改工作区、设置与插件。可随时在「设置 → MCP」关闭。不开启也能使用 Coda Bot Work，但不能控制当前工作区。",
    "开启 MCP 以控制工作区",
    { confirmButtonText: "开启并进入 Work", cancelButtonText: "不开启，直接进入", distinguishCancelAndClose: true, type: "warning" },
  ).then(() => true, action => action === "cancel" ? false : undefined);
  if (enable === undefined) return false;
  if (enable) await setMcpEnabled(true);
  return true;
}

async function switchMode(value: string | number | boolean) {
  if (value === workMode.value || switchingMode.value) return;
  if (value !== "work") {
    workMode.value = "builtin";
    return;
  }
  const targetModule = resolveWorkModule();
  if (!targetModule) return;
  switchingMode.value = true;
  try {
    if (!(await ensureWorkMcp(targetModule))) return;
    workModule.value = targetModule;
    if (isBuiltinHarness(targetModule)) piWorkOpened.value = true;
    workDirectory.value = workspaceStore.project?.directory ?? "";
    workMode.value = "work";
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "开启 MCP 失败");
  } finally {
    switchingMode.value = false;
  }
}

async function changeWorkHarness(targetModule: string) {
  if (!targetModule || targetModule === workModule.value || switchingMode.value) return;
  switchingMode.value = true;
  try {
    if (!(await ensureWorkMcp(targetModule))) return;
    workModule.value = targetModule;
    if (isBuiltinHarness(targetModule)) piWorkOpened.value = true;
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "开启 MCP 失败");
  } finally {
    switchingMode.value = false;
  }
}
const panelOptions = [
  { label: "工作台", value: "canvas", icon: IconVector },
  { label: "文件", value: "document", icon: IconFileText },
];
// 顶部唯一切换：工作台、文件面板与 Work 模式；离开 Work 时回到所选面板。
const topOptions = computed(() => [...panelOptions, ...(codaWorkAvailable.value ? [{ label: "Work", value: "work", icon: IconTerminal2 }] : [])]);
const topMode = computed(() => workMode.value === "work" ? "work" : activePanel.value);
async function switchTop(value: string | number | boolean) {
  if (value === "work") return switchMode("work");
  if (workMode.value === "work") workMode.value = "builtin";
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
// 工作台在 Coda 时隐藏保留，这时由 Coda 打开设置。
useMenuCommand("settings", () => { if (appMode.value !== "bot") openSettingsPanel(); });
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
watch(() => canvasPanelRef.value?.canvasListReady, ready => {
  workspaceStore.projectLoading = !ready;
}, { immediate: true });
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
const codaWorkRef = ref<InstanceType<typeof codaWork>>();

// 还有任务在运行时提醒一次，主人仍可退出。带 requestId 的媒体与音乐任务在服务端运行，退出只停止跟踪，重新打开节点后续查原任务；
// 文本、局部重绘和 Agent 回复依赖这个页面，退出后会中止，如实告知。
async function confirmLeaveWithTasks() {
  const directory = workspaceStore.project?.directory;
  const running = canvasTasks.value.filter(task => task.directory === directory && (task.state === "queued" || task.state === "running"));
  const detached = running.filter(task => task.requestId).length;
  const attached = running.length - detached;
  const agentBusy = (agentPanel.value?.isBusy() ?? false) || (codaWorkRef.value?.isBusy() ?? false);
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
  if (leaseLost) return true;
  // 切到 Coda 时工作台留在后台继续运行，不保存也不释放占用；回到 Work 时原样继续。
  if (to.path === "/coda" && hostCapabilities.agent) return true;
  if (canvasPanelRef.value?.saveBusy) {
    ElMessage.warning("工作台操作尚未完成，请稍后退出");
    return false;
  }
  if (!await confirmLeaveWithTasks()) return false;
  try {
    await flushSave();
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
  background-color: var(--uiBgCanvas);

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

  .codaWorkLayer {
    position: absolute;
    inset: 0;
    z-index: 30;
  }

  .workspaceTools {
    position: absolute;
    inset: 0;
    z-index: 5;
    width: calc(100% - var(--agentWidth, 0px));
    container: workspaceTools / inline-size;
    pointer-events: none;

    // Work 模式只保留顶栏，并位于 Work 层之上。
    &.workActive {
      z-index: 40;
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
      font-size: 13px;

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
              color: var(--uiBgCanvas);
              background: var(--uiTextPrimary);
              border: 0;

              &:hover:not(:disabled) {
                opacity: 0.85;
                background: var(--uiTextPrimary);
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
      color: #ffffff;
      pointer-events: auto;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard);

      &:hover {
        background: var(--uiBrandFillHover);
        color: #ffffff;
      }

      &:active {
        background: var(--uiBrandFillPressed);
        transform: scale(0.96);
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandFillHover);
      }
    }
  }
}

.helpMenu {
  display: flex;
  flex-direction: column;
  gap: 4px;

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
    font-size: 12px;
    line-height: 1.7;
  }
}
</style>
