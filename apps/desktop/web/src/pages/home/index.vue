<template>
  <div class="home" :inert="creating || opening || workspaceStore.projectLoadingVisible">
    <h1 class="visuallyHidden">Coda Bot</h1>
    <div class="homeBackdrop" aria-hidden="true">
      <bg class="homeTide" />
    </div>
    <homeHero v-if="!sortedProjects.length" :busy="creating || relocationPicker?.selecting" @create="createProject" @connect="accountMenu?.openConnect()" />
    <template v-else>
      <div class="viewSwitch" role="group" aria-label="项目展示方式">
        <button
          v-for="option in viewOptions"
          :key="option.value"
          type="button"
          class="viewButton"
          :class="{ active: homeView === option.value }"
          :aria-label="option.label"
          :aria-pressed="homeView === option.value"
          :title="option.label"
          @click="homeView = option.value">
          <component :is="option.icon" :size="18" aria-hidden="true" />
        </button>
      </div>
      <transition name="homeView" mode="out-in">
        <div v-if="homeView === 'film'" key="film" class="homeStage">
          <projectCarousel :projects="sortedProjects" :disabled="creating || opening || relocationPicker?.selecting" :busy="creating || relocationPicker?.selecting" @open="openProject" @create="createProject()" @rename="renameProject" @remove="removeProject" @menu="openProjectMenu" />
        </div>
        <projectGrid v-else key="grid" :projects="sortedProjects" :disabled="creating || opening || relocationPicker?.selecting" :busy="creating || relocationPicker?.selecting" @open="openProject" @create="createProject()" @rename="renameProject" @remove="removeProject" @menu="openProjectMenu" />
      </transition>
    </template>
    <userMenu ref="accountMenu" />
    <homeRail :items="railItems" @select="selectRailItem" />
    <el-dialog v-if="exploreEnabled" v-model="exploreVisible" class="homeSectionDialog" :title="translate('探索')" width="600px" alignCenter appendToBody>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="brand"><icon-compass aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">{{ translate("探索") }}</span>
      </template>
      <div ref="exploreScroll" class="exploreScroll"><explore :scrollElement="exploreScroll" /></div>
    </el-dialog>
    <assetLibraryDialog v-model="assetsVisible" />
    <harnessPicker v-model="harnessPickerVisible" @select="openHarness" />
    <workspacePicker ref="relocationPicker" hideTrigger />
    <el-dropdown ref="projectMenu" trigger="contextmenu" virtualTriggering :virtualRef="projectMenuAnchor" placement="bottom-start" :showArrow="false" @command="handleProjectCommand">
      <template #dropdown>
        <el-dropdown-menu v-if="projectMenuTarget" :aria-label="projectMenuTarget.name">
          <el-dropdown-item command="open" :icon="IconFolderOpen" :disabled="creating || opening">打开项目</el-dropdown-item>
          <el-dropdown-item command="rename" :icon="IconEdit" divided>重命名</el-dropdown-item>
          <el-dropdown-item command="remove" :icon="IconTrash" class="dangerAction">从列表移除</el-dropdown-item>
        </el-dropdown-menu>
      </template>
    </el-dropdown>
  </div>
</template>

<script setup lang="ts">
import { translate } from "@coda/i18n/vue";
import axios from "axios";
import { storeToRefs } from "pinia";
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, ref, shallowRef, watch, type Component } from "vue";
import type { ElDropdown } from "element-plus";
import { useRouter } from "vue-router";
import { ElMessage, ElMessageBox } from "element-plus";
import {
  IconBox, IconCarouselHorizontal, IconCompass, IconEdit, IconFolderOpen,
  IconLayoutBoard, IconLibraryPhoto, IconTerminal2, IconTrash,
} from "@tabler/icons-vue";
import { useWorkspaceStore, type Project } from "@/stores/workspace";
import { hostCapabilities, isWeb } from "@/lib/host";
import { requireLogin, sessionUser } from "@/lib/webSession";
import { forgetLocalDirectory, localDirectorySupported } from "@/lib/localDirectory";
import { isCloudRelay, isRemoteConnection } from "@/lib/platform";
import { acquireLease } from "@/lib/projectLease";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { blankCanvas } from "@/lib/projectManifest";
import { settingsStorage } from "@/stores/settings";
import userMenu from "@/components/bot/userMenu.vue";
import assetLibraryDialog from "./assetLibraryDialog.vue";
import { exploreEnabled } from "./explore/api";
import workspacePicker from "./workspacePicker.vue";
import homeHero from "./homeHero.vue";
import homeRail, { type RailItem } from "./homeRail.vue";
import projectCarousel from "./projectCarousel.vue";
import projectGrid from "./projectGrid.vue";
import harnessPicker from "@/components/harnessPicker.vue";
import { isBuiltinHarness, isCodaWorkModule, type LocalHarness } from "@/lib/codaWork";
import { drawDialogFrom, expandIntoPage } from "./dockMotion";
import bg from "@/pages/hello/bg.vue";

type HostModule = {
  id: string;
  label: string;
  enabled: boolean;
};

const assetsVisible = ref(false);
const canUseModules = hostCapabilities.modules;
const moduleHeaders = { "x-coda-workspace": "1" };
const moduleList = ref<HostModule[]>([]);
const enabledModules = computed(() => moduleList.value.filter(item => item.enabled));
const hasLocalHarness = computed(() =>
  hostCapabilities.agent || (canUseModules && enabledModules.value.some(item => isCodaWorkModule(item.id))),
);
let moduleRequestId = 0;
// 探索与素材库、模块都从右下角的竖排按钮打开；用户、互联与设置合并在左下角的用户按钮里。
const exploreVisible = ref(false);
const exploreScroll = ref<HTMLElement>();
const railItems = computed<RailItem[]>(() => [
  ...(hostCapabilities.assetLibrary ? [{ id: "assets", label: "素材库", icon: IconLibraryPhoto, dialog: true, active: assetsVisible.value }] : []),
  ...(hasLocalHarness.value ? [{ id: "harness", label: "本地 harness", icon: IconTerminal2, dialog: true, active: harnessPickerVisible.value }] : []),
  ...(canUseModules ? enabledModules.value.filter(item => !isCodaWorkModule(item.id)).map(item => ({ id: `module:${item.id}`, label: item.label, icon: IconBox })) : []),
  // 探索的模板克隆在服务端目录中进行，浏览器本地文件夹暂不支持。
  ...(exploreEnabled && !isWeb ? [{ id: "explore", label: translate("探索"), icon: IconCompass, dialog: true, active: exploreVisible.value }] : []),
]);
const explore = defineAsyncComponent(() => import("./explore/index.vue"));
const router = useRouter();
const pageLifetime = new AbortController();
const creating = ref(false);
const opening = ref(false);
const relocationPicker = ref<InstanceType<typeof workspacePicker>>();
const accountMenu = ref<InstanceType<typeof userMenu>>();
const workspaceStore = useWorkspaceStore();
const { projectList } = storeToRefs(workspaceStore);

// 项目的两种展示方式：默认排列，也可切到幻灯片，按安装记住上次的选择。
type HomeView = "film" | "grid";
const homeViewKey = "coda:homeView";
const viewOptions: { value: HomeView; label: string; icon: Component }[] = [
  { value: "grid", label: "排列", icon: IconLayoutBoard },
  { value: "film", label: "幻灯片", icon: IconCarouselHorizontal },
];
function savedHomeView(): HomeView {
  return settingsStorage.getItem(homeViewKey) === JSON.stringify("film") ? "film" : "grid";
}
const homeView = ref<HomeView>(savedHomeView());
watch(homeView, value => settingsStorage.setItem(homeViewKey, JSON.stringify(value)));

function normalizeModule(raw: unknown): HostModule | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const id = typeof record.id === "string" && record.id.trim()
    ? record.id.trim()
    : typeof record.name === "string" && record.name.trim()
    ? record.name.trim()
    : "";
  if (!id) return null;
  const label = typeof record.label === "string" && record.label.trim()
    ? record.label.trim()
    : typeof record.displayName === "string" && record.displayName.trim()
    ? record.displayName.trim()
    : id;
  return { id, label, enabled: record.enabled === true };
}

async function loadModules() {
  if (!canUseModules) return;
  const requestId = ++moduleRequestId;
  try {
    const { data } = await axios.get<{ code?: number; data?: unknown }>("/api/modules/list", {
      headers: moduleHeaders,
      signal: pageLifetime.signal,
    });
    if (requestId !== moduleRequestId || pageLifetime.signal.aborted) return;
    if (data?.code === 200 && Array.isArray(data.data)) {
      moduleList.value = data.data.map(normalizeModule).filter((item): item is HostModule => item !== null);
    } else {
      moduleList.value = [];
    }
  } catch {
    if (requestId === moduleRequestId && !pageLifetime.signal.aborted) {
      moduleList.value = [];
    }
  }
}

function refreshHomeModules() {
  void loadModules();
}

async function openModule(id: string) {
  if (!id || pageLifetime.signal.aborted) return;
  if (isBuiltinHarness(id) ? !hostCapabilities.agent : !canUseModules) return;
  await router.push(`/module/${encodeURIComponent(id)}`);
}

// Coda Bot Work 先选择本地 harness，再从同一入口按钮展开进入所选 harness 的模块。
const harnessPickerVisible = ref(false);
let harnessOrigin: HTMLElement | undefined;
function openHarness(harness: LocalHarness) {
  void expandIntoPage(harnessOrigin?.isConnected ? harnessOrigin : undefined, () => openModule(harness.module));
}

function selectRailItem(id: string, origin: HTMLElement) {
  if (id === "harness" || (id.startsWith("module:") && isCodaWorkModule(id.slice(7)))) {
    harnessOrigin = origin;
    drawDialogFrom(origin);
    harnessPickerVisible.value = true;
    return;
  }
  if (id.startsWith("module:")) return void expandIntoPage(origin, () => openModule(id.slice(7)));
  const dialogs: Record<string, typeof assetsVisible> = { explore: exploreVisible, assets: assetsVisible };
  if (!dialogs[id]) return;
  drawDialogFrom(origin);
  dialogs[id].value = true;
}

onMounted(() => {
  void loadModules();
  // 接力页面或远端连接显示主机登记的项目；不能选择本地文件夹的浏览器（如手机）直接打开接力。
  if (isCloudRelay || isRemoteConnection) void workspaceStore.loadRelayProjects().catch(err => showProjectError(err, "无法读取电脑上的项目"));
  if (isWeb && !localDirectorySupported && sessionUser()) accountMenu.value?.openConnect();
  window.addEventListener("coda:modules-updated", refreshHomeModules);
  window.addEventListener("coda:plugin-installed", refreshHomeModules);
});

onUnmounted(() => {
  pageLifetime.abort();
  if (router.currentRoute.value.path !== "/workspace") workspaceStore.projectLoading = false;
  window.removeEventListener("coda:modules-updated", refreshHomeModules);
  window.removeEventListener("coda:plugin-installed", refreshHomeModules);
});
watch([creating, opening], ([creating, opening]) => {
  if (creating || opening) {
    workspaceStore.projectLoading = true;
  } else if (router.currentRoute.value.path !== "/workspace") {
    workspaceStore.projectLoading = false;
  }
}, { flush: "sync" });

const sortedProjects = computed(() => [...projectList.value].sort((left, right) => right.lastOpenedAt - left.lastOpenedAt));

// 项目右键菜单：幻灯片与排列共用，操作与卡片右上角按钮一致。
const projectMenu = ref<InstanceType<typeof ElDropdown>>();
const projectMenuAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const projectMenuTarget = shallowRef<Project>();
async function openProjectMenu(event: MouseEvent, project: Project) {
  projectMenu.value?.handleClose();
  projectMenuTarget.value = project;
  const rect = new DOMRect(event.clientX, event.clientY, 0, 0);
  projectMenuAnchor.value = { getBoundingClientRect: () => rect };
  await nextTick();
  projectMenu.value?.handleOpen();
}
function handleProjectCommand(command: string) {
  const project = projectMenuTarget.value;
  if (!project) return;
  if (command === "open") void openProject(project);
  else if (command === "rename") void renameProject(project);
  else if (command === "remove") removeProject(project);
}

async function enterWorkspace() {
  if (pageLifetime.signal.aborted) return;
  await router.push("/workspace");
}

async function openProject(project: Project) {
  if (creating.value || opening.value || !requireLogin()) return;
  opening.value = true;
  try {
    const directory = project.directory;
    let opened: Awaited<ReturnType<typeof workspaceStore.openProject>>;
    try { opened = await workspaceStore.openProject(directory); }
    catch (err) {
      if (!axios.isAxiosError(err) || err.response?.status !== 404) throw err;
      const reselect = await ElMessageBox.confirm(`项目“${project.name}”的文件夹不存在，是否重新选择文件夹？`, "工作目录不存在", {
        confirmButtonText: "重新选择", cancelButtonText: "取消", type: "warning",
      }).then(() => true, () => false);
      if (!reselect) return;
      const directory = await relocationPicker.value?.chooseDirectory();
      if (!directory) return;
      opened = await workspaceStore.openProject(directory, project.directory);
    }
    // 同一项目同一时间只在一个客户端编辑：其他端正在使用时由用户决定是否接管。
    if (!await acquireLease(opened.project.directory)) return;
    await enterWorkspace();
  } catch (err) {
    ElMessage.error(axios.isAxiosError<{ message?: string }>(err)
      ? err.response?.data.message || "无法打开项目，请重试"
      : err instanceof Error ? err.message : "无法打开项目，请重试");
  } finally { opening.value = false; }
}

function showProjectError(err: unknown, fallback: string) {
  ElMessage.error(axios.isAxiosError<{ message?: string }>(err)
    ? err.response?.data.message || fallback
    : err instanceof Error ? err.message : fallback);
}

async function renameProject(project: Project) {
  const result = await ElMessageBox.prompt("请输入项目名称", "重命名项目", {
    inputValue: project.name, confirmButtonText: "保存", cancelButtonText: "取消",
    inputValidator: value => !!value?.trim() || "项目名称不能为空",
  }).catch(() => null);
  if (!result) return;
  workspaceStore.renameProject(project.directory, result.value);
}

function removeProject(project: Project) {
  workspaceStore.removeProject(project.directory);
  // 线上 Web 同时忘记该文件夹的浏览器授权；文件本身不删除，之后可重新选择文件夹打开。
  if (isWeb) void forgetLocalDirectory(project.directory).catch(err => showProjectError(err, "清除文件夹授权失败"));
}

// 工作区必选；name 留空时项目名取工作区文件夹名称。
async function createProject(name?: string) {
  if (creating.value || opening.value || !requireLogin()) return;
  const path = await relocationPicker.value?.chooseDirectory();
  if (!path || creating.value || opening.value || pageLifetime.signal.aborted) return;
  creating.value = true;
  try {
    const { directory, empty } = await useWorkspaceFiles(path).list();
    const files = useWorkspaceFiles(directory);
    // 新工程只分配本地 UUID 与清单；来源由清单决定，普通新建不联网、不绑定站点、不创建云端记录。
    const opened = await workspaceStore.addProject(directory, name);
    if (opened.created && empty) await files.writeJson(opened.manifest.canvas, blankCanvas(), true);
    workspaceStore.project = opened.project;
    workspaceStore.manifest = opened.manifest;
    if (!await acquireLease(opened.project.directory)) return;
    await enterWorkspace();
  } catch (err) {
    ElMessage.error(axios.isAxiosError<{ message?: string }>(err)
      ? err.response?.data.message || "无法打开或创建项目，请重试"
      : err instanceof Error ? err.message : "无法打开或创建项目，请重试");
  } finally {
    creating.value = false;
  }
}
</script>

<style lang="scss" scoped>
.home {
  position: relative;
  display: flex;
  height: var(--appHeight);
  overflow: hidden;
  color: var(--uiTextPrimary);
  background: var(--uiBgCanvas);

  .visuallyHidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }

  // 背景始终是字符潮汐，首次进入也一样，不加光晕。
  .homeBackdrop {
    position: absolute;
    inset: 0;
    z-index: 0;

    .homeTide { z-index: 0; }
  }

  .homeStage {
    position: absolute;
    inset: calc(var(--uiSpace64) + var(--windowInsetTop)) clamp(12px, 3vw, 40px) var(--uiSpace64);
    z-index: 1;
    display: grid;
    place-items: center;
  }

  .projectGrid, .homeHero { z-index: 1; }

  // 右上角的独立胶囊（规范 §11.2）：当前方式用 fillStrong 底板。
  .viewSwitch {
    position: absolute;
    top: calc(var(--uiSpace16) + var(--windowInsetTop));
    right: max(var(--uiSpace16), env(safe-area-inset-right));
    z-index: 2;
    display: flex;
    gap: var(--uiSpace2);
    box-sizing: border-box;
    height: 40px;
    padding: var(--uiSpace4);
    border-radius: var(--uiRadiusFull);
    background: var(--uiMaterialGlass);
    box-shadow: var(--uiShadowFloat);
    backdrop-filter: blur(20px) saturate(180%);

    .viewButton {
      display: grid;
      place-items: center;
      width: 32px;
      height: 32px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
      &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    }
  }
}

.homeView-enter-active { transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo); }
.homeView-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit); }
.homeView-enter-from, .homeView-leave-to { opacity: 0; }

// 探索对话框挂载到 body，样式放在顶层；内容区保留滚动元素供虚拟列表测量。
.exploreScroll {
  max-height: min(64dvh, calc(85dvh - 160px));
  overflow-y: auto;
  overscroll-behavior: contain;

  :deep(.explore) {
    margin-top: 0;
    padding-top: 0;
    border-top: 0;

    .exploreToolbar {
      gap: 12px;

      h2 { display: none; }
      .toolbarActions {
        width: 100%;
        margin-left: 0;

        .searchInput { flex: 1; width: 0; }
      }
    }

    .categoryFilters { margin: 12px 0 16px; }
  }
}
:global(.el-dropdown-menu__item.dangerAction) { color: var(--uiDangerText); }
</style>
