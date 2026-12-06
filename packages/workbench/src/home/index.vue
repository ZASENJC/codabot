<template>
  <div class="home" :inert="creating || opening || workspaceStore.projectLoadingVisible">
    <h1 class="visuallyHidden">Coda for Work</h1>
    <div class="homeBackdrop" aria-hidden="true">
      <bg class="homeTide" />
    </div>

    <div v-if="showTrackSwitch" class="trackSwitch" role="tablist" aria-label="Work 首页视图">
      <button
        type="button"
        role="tab"
        class="trackButton"
        :class="{ active: activeTrack === 'canvas' }"
        :aria-selected="activeTrack === 'canvas'"
        @click="homeTrack = 'canvas'">
        <icon-vector :size="15" aria-hidden="true" />
        <span>画布工程</span>
        <span v-if="displayProjects.length" class="trackCount">{{ displayProjects.length }}</span>
      </button>
      <button
        type="button"
        role="tab"
        class="trackButton"
        :class="{ active: activeTrack === 'collab' }"
        :aria-selected="activeTrack === 'collab'"
        @click="homeTrack = 'collab'">
        <icon-users-group :size="15" aria-hidden="true" />
        <span>协作空间</span>
        <span v-if="displayCollabWorkspaces.length" class="trackCount">{{ displayCollabWorkspaces.length }}</span>
      </button>
    </div>

    <template v-if="activeTrack === 'canvas'">
      <homeHero v-if="!displayProjects.length" :busy="creating || relocationPicker?.selecting" @create="createProject" />
      <template v-else>
        <div class="viewSwitch" role="group" aria-label="项目展示方式">
          <button
            v-for="option in viewOptions"
            :key="option.value"
            type="button"
            class="viewButton"
            :class="{ active: displayHomeView === option.value }"
            :aria-label="option.label"
            :aria-pressed="displayHomeView === option.value"
            :title="option.label"
            @click="homeView = option.value">
            <component :is="option.icon" :size="18" aria-hidden="true" />
          </button>
        </div>
        <transition name="homeView" mode="out-in">
          <div v-if="displayHomeView === 'film'" key="film" class="homeStage">
            <projectCarousel :projects="displayProjects" :disabled="creating || opening || relocationPicker?.selecting" :busy="creating || relocationPicker?.selecting" @open="openProject" @create="createProject()" @rename="renameProject" @remove="removeProject" @menu="openProjectMenu" />
          </div>
          <projectGrid v-else key="grid" :projects="displayProjects" :disabled="creating || opening || relocationPicker?.selecting" :busy="creating || relocationPicker?.selecting" @open="openProject" @create="createProject()" @rename="renameProject" @remove="removeProject" @menu="openProjectMenu" />
        </transition>
      </template>
    </template>

    <section v-else class="collabTrack" :class="{ singleTrack: !showTrackSwitch }" aria-label="团队协作空间列表">
      <div class="collabContainer">
        <header class="collabTopBar">
          <div class="collabHeading">
            <h2 class="collabTitle">Workspace 协作空间</h2>
            <p class="collabSubtitle">既可零配置存在自己电脑，也可免费一键部署到你的 Cloudflare 账号实现多人共享、运维知识库与在线问卷。</p>
          </div>
          <div class="collabActions">
            <actionButton
              variant="secondary"
              size="medium"
              iconOnly
              :disabled="collabLoading"
              aria-label="刷新协作空间列表"
              title="刷新列表"
              @click="refreshCollabList">
              <icon-refresh :size="16" :class="{ spin: collabLoading }" aria-hidden="true" />
            </actionButton>
            <actionButton variant="secondary" size="medium" @click="openSetup('local')">
              <icon-plus :size="16" aria-hidden="true" />
              <span>新建 / 接入</span>
            </actionButton>
            <actionButton variant="brand" size="medium" :loading="aiGuideBusy" @click="triggerQuickAiGuide">
              <icon-sparkles :size="16" aria-hidden="true" />
              <span>AI 向导建云空间</span>
            </actionButton>
          </div>
        </header>

        <div v-if="collabError" class="collabErrorBar" role="alert">
          <icon-alert-triangle :size="16" aria-hidden="true" />
          <span>{{ collabError }}</span>
        </div>

        <div v-if="collabLoading && !displayCollabWorkspaces.length" class="collabEmptyCard">
          <icon-loader-2 :size="32" class="spin emptyIcon" aria-hidden="true" />
          <p class="emptyText">正在读取协作空间列表…</p>
        </div>

        <div v-else-if="!displayCollabWorkspaces.length" class="collabEmptyCard">
          <div class="emptyIconBox" aria-hidden="true">
            <icon-users-group :size="36" stroke="1.25" />
          </div>
          <h3 class="emptyTitle">还没有协作空间，选一种方式马上开始</h3>
          <p class="emptyText">自己电脑记笔记与待办选「本机空间」（无需注册账号）；需要多人共享或对外发问卷，让 AI 向导一步步带你免费建云空间即可。</p>
          <div class="emptyButtons">
            <actionButton variant="secondary" size="medium" @click="openSetup('local')">
              <icon-folder-plus :size="16" aria-hidden="true" />
              <span>新建本机空间（零配置）</span>
            </actionButton>
            <actionButton variant="brand" size="medium" :loading="aiGuideBusy" @click="triggerQuickAiGuide">
              <icon-rocket :size="16" aria-hidden="true" />
              <span>AI 向导建免费云空间</span>
            </actionButton>
          </div>
          <div class="emptySecondaryRow">
            <actionButton variant="ghost" size="small" @click="openSetup('cfManual')">
              <icon-cloud-plus :size="14" aria-hidden="true" />
              <span>表单向导直接建云空间</span>
            </actionButton>
            <actionButton variant="ghost" size="small" @click="openSetup('connect')">
              <icon-link :size="14" aria-hidden="true" />
              <span>输入邀请码加入团队空间</span>
            </actionButton>
          </div>
        </div>

        <div v-else class="collabGrid">
          <article
            v-for="ws in displayCollabWorkspaces"
            :key="ws.workspaceId"
            class="wsCard"
            tabindex="0"
            role="button"
            :aria-label="`进入协作空间 ${ws.name}`"
            @click="enterCollabWorkspace(ws.workspaceId)"
            @keydown.enter.prevent="enterCollabWorkspace(ws.workspaceId)">
            <div class="wsCardTop">
              <div class="wsBadges">
                <span class="wsBadge" :class="ws.mode === 'online' ? 'online' : 'local'">
                  <component :is="ws.mode === 'online' ? IconCloud : IconDeviceDesktop" :size="13" aria-hidden="true" />
                  <span>{{ ws.mode === "online" ? `在线 · ${formatHost(ws.workerOrigin)}` : "本地" }}</span>
                </span>
                <span class="wsRoleBadge">{{ roleLabel(ws.role) }}</span>
                <span v-if="ws.offlineReadOnly" class="wsWarnBadge">只读离线缓存</span>
                <span v-if="ws.pendingKbCount > 0" class="wsPendingBadge">待审 {{ ws.pendingKbCount }}</span>
              </div>
              <button
                type="button"
                class="wsRemoveBtn"
                :aria-label="`移除空间 ${ws.name}`"
                title="从本机列表移除"
                @click.stop="confirmRemoveCollab(ws)">
                <icon-trash :size="15" aria-hidden="true" />
              </button>
            </div>

            <div class="wsIdentity">
              <h3 class="wsName">{{ ws.name }}</h3>
              <p class="wsPath">{{ ws.mode === "online" ? (ws.workerOrigin || "在线 Worker") : (ws.localDirectory || ws.workspaceId) }}</p>
            </div>

            <div class="wsStats">
              <span>文档 {{ ws.docCount ?? 0 }}</span>
              <span class="statSep" aria-hidden="true">·</span>
              <span>待办 {{ ws.todoOpenCount ?? 0 }}</span>
              <span class="statSep" aria-hidden="true">·</span>
              <span>调研 {{ ws.surveyCount ?? 0 }}</span>
              <template v-if="ws.mode === 'online'">
                <span class="statSep" aria-hidden="true">·</span>
                <span>{{ ws.r2Enabled ? "R2 已启用" : "纯文本" }}</span>
              </template>
            </div>
          </article>
        </div>
      </div>
    </section>

    <userMenu />
    <homeRail :items="railItems" @select="selectRailItem" />
    <assetLibraryDialog v-if="assetsMounted" v-model="assetsVisible" />
    <collabSetupDialog
      v-model="setupVisible"
      :initialTab="setupInitialTab"
      @connected="onCollabConnected"
      @openFloatingAgent="floatingAgentVisible = true" />
    <floatingAgent
      v-if="hostCapabilities.agent && isStandaloneWorkApp"
      v-model="floatingAgentVisible" />
    <workspacePicker ref="relocationPicker" hideTrigger />
    <dropdownMenu ref="projectMenu" trigger="contextmenu" virtualTriggering :virtualRef="projectMenuAnchor" placement="bottom-start" :menuLabel="projectMenuTarget?.name" @command="handleProjectCommand">
      <template #dropdown>
        <template v-if="projectMenuTarget">
          <dropdownItem command="open" :icon="IconFolderOpen" :disabled="creating || opening">打开项目</dropdownItem>
          <dropdownItem command="rename" :icon="IconEdit" divided>重命名</dropdownItem>
          <dropdownItem command="remove" :icon="IconTrash" danger>从列表移除</dropdownItem>
        </template>
      </template>
    </dropdownMenu>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, ref, shallowRef, toRef, watch, type Component } from "vue";
import { useRoute, useRouter } from "vue-router";
import {
  IconAlertTriangle,
  IconCarouselHorizontal,
  IconCloud,
  IconCloudPlus,
  IconDeviceDesktop,
  IconEdit,
  IconFolderOpen,
  IconFolderPlus,
  IconLayoutBoard,
  IconLibraryPhoto,
  IconLink,
  IconLoader2,
  IconPlus,
  IconRefresh,
  IconRocket,
  IconSparkles,
  IconTrash,
  IconUsersGroup,
  IconVector,
} from "@tabler/icons-vue";
import { useHost, type WorkbenchProject, type WorkspacePickerHandle } from "../host";
import homeHero from "./homeHero.vue";
import homeRail, { type RailItem } from "./homeRail.vue";
import projectCarousel from "./projectCarousel.vue";
import projectGrid from "./projectGrid.vue";
import collabSetupDialog, { type SetupTab } from "./collabSetupDialog.vue";
import floatingAgent from "../workspace/components/floatingAgent.vue";
import { drawDialogFrom } from "./dockMotion";
import {
  formatWorkspaceError,
  listWorkspaces,
  removeWorkspace,
  type WorkspaceRole,
  type WorkspaceSummary,
} from "../collab/api";

const {
  workspace: workspaceStore,
  appMode,
  useMenuCommand,
  generalSettings,
  hostCapabilities,
  requireLogin,
  isCloudRelay,
  isRemoteConnection,
  isStandaloneWorkApp,
  acquireLease,
  useWorkspaceFiles,
  settingsStorage,
  confirmDialog,
  toast,
  startCfDeployGuide,
  components: { actionButton, userMenu, workspacePicker, dropdownItem, dropdownMenu, bg },
} = useHost();

// 首页双轨显示开关（设置 → 模块 → Coda for Work 设置）：两项都开时显示顶部切换胶囊，仅开一项时直入对应视图。
const rawCanvasVisible = computed(() => generalSettings.value.workCanvasVisible !== false);
const rawCollabVisible = computed(() => generalSettings.value.workCollabVisible !== false);
const showCanvas = computed(() => rawCanvasVisible.value || !rawCollabVisible.value);
const showCollab = computed(() => rawCollabVisible.value);
const showTrackSwitch = computed(() => showCanvas.value && showCollab.value);

// 素材库首次打开时才加载。
const assetLibraryDialog = defineAsyncComponent(() => import("../assetLibraryDialog.vue"));
const assetsVisible = ref(false);
const assetsMounted = ref(false);
watch(assetsVisible, open => { if (open) assetsMounted.value = true; });
// 素材库从右下角的竖排按钮打开；用户、互联与设置合并在左下角的用户按钮里。
const railItems = computed<RailItem[]>(() => [
  ...(showCanvas.value && hostCapabilities.assetLibrary ? [{ id: "assets", label: "素材库", icon: IconLibraryPhoto, dialog: true, active: assetsVisible.value }] : []),
]);
const router = useRouter();
const pageLifetime = new AbortController();
const creating = ref(false);
const opening = ref(false);
const relocationPicker = ref<WorkspacePickerHandle>();
const projectList = toRef(workspaceStore, "projectList");

const route = useRoute();

// 首页双轨切换：画布工程 | 协作空间（支持经 query.track 直接定位子视图）
type HomeTrack = "canvas" | "collab";
const homeTrackKey = "coda:homeTrack";
const savedTrack = settingsStorage.getItem(homeTrackKey);
const queryTrack = (): HomeTrack | undefined =>
  route.query.track === "collab" || route.query.track === "canvas" ? route.query.track : undefined;
const homeTrack = ref<HomeTrack>(queryTrack() ?? (savedTrack === JSON.stringify("collab") ? "collab" : "canvas"));
watch(queryTrack, value => {
  if (value && value !== homeTrack.value) homeTrack.value = value;
});
watch(homeTrack, value => {
  if (!queryTrack()) settingsStorage.setItem(homeTrackKey, JSON.stringify(value));
});
const activeTrack = computed<HomeTrack>(() => {
  if (!showCanvas.value && showCollab.value) return "collab";
  if (showCanvas.value && !showCollab.value) return "canvas";
  return homeTrack.value;
});

// 协作空间列表与接入弹窗
const collabWorkspaces = ref<WorkspaceSummary[]>([]);
const collabLoading = ref(false);
const collabError = ref("");
const setupVisible = ref(false);
const setupInitialTab = ref<SetupTab>("local");
const aiGuideBusy = ref(false);
const floatingAgentVisible = ref(false);

async function refreshCollabList() {
  if (isCloudRelay || isRemoteConnection) return;
  collabLoading.value = true;
  collabError.value = "";
  try {
    const { workspaces } = await listWorkspaces();
    collabWorkspaces.value = workspaces;
  } catch (err) {
    collabError.value = formatWorkspaceError(err, "无法加载协作空间列表");
  } finally {
    collabLoading.value = false;
  }
}

function openSetup(tab: SetupTab) {
  setupInitialTab.value = tab;
  setupVisible.value = true;
}

useMenuCommand("new", () => {
  if (appMode.value !== "work" || route.path !== "/work") return;
  if (activeTrack.value === "collab") {
    openSetup("local");
    return;
  }
  void createProject();
});

async function triggerQuickAiGuide() {
  if (aiGuideBusy.value) return;
  aiGuideBusy.value = true;
  try {
    const result = await startCfDeployGuide();
    if (result === "floatingAgent") {
      if (workspaceStore.project) floatingAgentVisible.value = true;
      openSetup("cfManual");
      toast.info(
        workspaceStore.project
          ? "已打开「一键建云空间」与右侧浮窗，可按需对话或直接手工一键部署"
          : "独立版 Work 已为你打开「一键建云空间」，按提示粘贴令牌即可一键部署",
      );
    }
  } catch (err) {
    toast.error(formatWorkspaceError(err, "无法启动 AI 部署引导"));
  } finally {
    aiGuideBusy.value = false;
  }
}

function onCollabConnected(workspaceId: string) {
  void refreshCollabList();
  void enterCollabWorkspace(workspaceId);
}

async function confirmRemoveCollab(ws: WorkspaceSummary) {
  const confirmed = await confirmDialog.confirm(
    `确定将协作空间「${ws.name}」从本机列表移除吗？${ws.mode === "local" ? "本地文件夹内的文件不会被删除。" : "远端 Worker 数据不会被删除，仅清除本机连接记录。"}`,
    "移除协作空间记录",
    { confirmButtonText: "确认移除", cancelButtonText: "取消", type: "warning" },
  ).then(() => true, () => false);
  if (!confirmed) return;
  try {
    await removeWorkspace({ workspaceId: ws.workspaceId });
    collabWorkspaces.value = collabWorkspaces.value.filter(item => item.workspaceId !== ws.workspaceId);
    toast.success("已移除协作空间记录");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "移除失败"));
  }
}

function formatHost(origin?: string): string {
  if (!origin) return "Worker";
  try {
    return new URL(origin).host;
  } catch {
    return origin;
  }
}

function roleLabel(role: WorkspaceRole): string {
  if (role === "owner") return "所有者";
  if (role === "admin") return "管理员";
  if (role === "editor") return "编辑者";
  return "只读";
}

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

// 首次引导预览模式（?guidePreview=1）：仅在用户尚未创建任何项目或协作空间时呈现只读示例卡片，绝不落盘。
const isGuidePreview = computed(() => route.query.guidePreview === "1");
const previewCanvasProjects: WorkbenchProject[] = [
  { directory: "guidePreview://canvas-1", name: "秋季视觉企划", lastOpenedAt: Date.now() - 15 * 60_000 },
  { directory: "guidePreview://canvas-2", name: "15s 动效片头流水线", lastOpenedAt: Date.now() - 2 * 3600_000 },
  { directory: "guidePreview://canvas-3", name: "极简环境配乐工程", lastOpenedAt: Date.now() - 6 * 3600_000 },
  { directory: "guidePreview://canvas-4", name: "品牌画册多模态生成", lastOpenedAt: Date.now() - 24 * 3600_000 },
];
const previewCollabWorkspaces: WorkspaceSummary[] = [
  {
    workspaceId: "guidePreview-local",
    name: "产品设计协作空间",
    mode: "local",
    localDirectory: "~/Workspaces/design-collab",
    role: "owner",
    r2Enabled: false,
    offlineCacheReady: true,
    pendingKbCount: 0,
    docCount: 12,
    todoOpenCount: 6,
    surveyCount: 2,
    updatedAt: Date.now() - 18 * 60_000,
  },
  {
    workspaceId: "guidePreview-cloud",
    name: "Q4 品牌发布云空间",
    mode: "online",
    workerOrigin: "https://work.example.workers.dev",
    role: "admin",
    r2Enabled: true,
    offlineCacheReady: true,
    pendingKbCount: 0,
    docCount: 24,
    todoOpenCount: 9,
    surveyCount: 4,
    updatedAt: Date.now() - 95 * 60_000,
  },
  {
    workspaceId: "guidePreview-kb",
    name: "团队运维知识库",
    mode: "online",
    workerOrigin: "https://kb.example.workers.dev",
    role: "editor",
    r2Enabled: true,
    offlineCacheReady: true,
    pendingKbCount: 3,
    docCount: 18,
    todoOpenCount: 4,
    surveyCount: 1,
    updatedAt: Date.now() - 5 * 3600_000,
  },
];
const displayHomeView = computed<HomeView>(() => (isGuidePreview.value && !sortedProjects.value.length ? "grid" : homeView.value));
const displayCollabWorkspaces = computed(() =>
  collabWorkspaces.value.length ? collabWorkspaces.value : isGuidePreview.value ? previewCollabWorkspaces : [],
);

function selectRailItem(id: string, origin: HTMLElement) {
  if (id !== "assets") return;
  drawDialogFrom(origin);
  assetsVisible.value = true;
}

onMounted(() => {
  // 接力页面或远端连接显示主机登记的项目。
  if (isCloudRelay || isRemoteConnection) void workspaceStore.loadRelayProjects().catch(err => showProjectError(err, "无法读取电脑上的项目"));
  if (showCollab.value) void refreshCollabList();
});

watch(showCollab, visible => {
  if (visible) {
    if (!collabWorkspaces.value.length && !collabLoading.value) void refreshCollabList();
  } else {
    setupVisible.value = false;
  }
});
watch(showCanvas, visible => {
  if (!visible) assetsVisible.value = false;
});

onUnmounted(() => {
  pageLifetime.abort();
  if (router.currentRoute.value.path !== "/workbench") workspaceStore.projectLoading = false;
});
watch([creating, opening], ([creating, opening]) => {
  if (creating || opening) {
    workspaceStore.projectLoading = true;
  } else if (router.currentRoute.value.path !== "/workbench") {
    workspaceStore.projectLoading = false;
  }
}, { flush: "sync" });

const sortedProjects = computed(() => [...projectList.value].sort((left, right) => right.lastOpenedAt - left.lastOpenedAt));
const displayProjects = computed(() => (sortedProjects.value.length ? sortedProjects.value : isGuidePreview.value ? previewCanvasProjects : []));

// 项目右键菜单：幻灯片与排列共用，操作与卡片右上角按钮一致。
type DropdownMenuHandle = { handleOpen: () => void; handleClose: () => void };
const projectMenu = ref<DropdownMenuHandle>();
const projectMenuAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const projectMenuTarget = shallowRef<WorkbenchProject>();
async function openProjectMenu(event: MouseEvent, project: WorkbenchProject) {
  projectMenu.value?.handleClose();
  projectMenuTarget.value = project;
  const rect = new DOMRect(event.clientX, event.clientY, 0, 0);
  projectMenuAnchor.value = { getBoundingClientRect: () => rect };
  await nextTick();
  projectMenu.value?.handleOpen();
}
function handleProjectCommand(command: unknown) {
  const project = projectMenuTarget.value;
  if (!project) return;
  if (command === "open") void openProject(project);
  else if (command === "rename") void renameProject(project);
  else if (command === "remove") removeProject(project);
}

async function enterWorkbench() {
  if (pageLifetime.signal.aborted) return;
  await router.push("/workbench");
}

async function enterCollabWorkspace(workspaceId?: string) {
  if (pageLifetime.signal.aborted) return;
  const target = workspaceId?.trim();
  await router.push(target ? `/workspace/${encodeURIComponent(target)}` : "/workspace");
}

defineExpose({ enterCollabWorkspace });

async function openProject(project: WorkbenchProject) {
  if (creating.value || opening.value || !requireLogin()) return;
  opening.value = true;
  try {
    const directory = project.directory;
    let opened: Awaited<ReturnType<typeof workspaceStore.openProject>>;
    try { opened = await workspaceStore.openProject(directory); }
    catch (err) {
      if (!axios.isAxiosError(err) || err.response?.status !== 404) throw err;
      const reselect = await confirmDialog.confirm(`项目“${project.name}”的文件夹不存在，是否重新选择文件夹？`, "工作目录不存在", {
        confirmButtonText: "重新选择", cancelButtonText: "取消", type: "warning",
      }).then(() => true, () => false);
      if (!reselect) return;
      const directory = await relocationPicker.value?.chooseDirectory();
      if (!directory) return;
      opened = await workspaceStore.openProject(directory, project.directory);
    }
    // 同一项目同一时间只在一个客户端编辑：其他端正在使用时由用户决定是否接管。
    if (!await acquireLease(opened.project.directory)) {
      workspaceStore.setEditing(false);
      return;
    }
    await enterWorkbench();
  } catch (err) {
    workspaceStore.setEditing(false);
    toast.error(axios.isAxiosError<{ message?: string }>(err)
      ? err.response?.data.message || "无法打开项目，请重试"
      : err instanceof Error ? err.message : "无法打开项目，请重试");
  } finally { opening.value = false; }
}

function showProjectError(err: unknown, fallback: string) {
  toast.error(axios.isAxiosError<{ message?: string }>(err)
    ? err.response?.data.message || fallback
    : err instanceof Error ? err.message : fallback);
}

async function renameProject(project: WorkbenchProject) {
  const result = await confirmDialog.prompt("请输入项目名称", "重命名项目", {
    inputValue: project.name, confirmButtonText: "保存", cancelButtonText: "取消",
    inputValidator: value => !!value?.trim() || "项目名称不能为空",
  }).catch(() => null);
  if (!result) return;
  workspaceStore.renameProject(project.directory, result.value);
}

function removeProject(project: WorkbenchProject) {
  workspaceStore.removeProject(project.directory);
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
    if (opened.created && empty) await files.writeJson(opened.manifest.canvas, workspaceStore.blankCanvas(), true);
    workspaceStore.project = opened.project;
    workspaceStore.manifest = opened.manifest;
    if (!await acquireLease(opened.project.directory)) {
      workspaceStore.setEditing(false);
      return;
    }
    await enterWorkbench();
  } catch (err) {
    workspaceStore.setEditing(false);
    toast.error(axios.isAxiosError<{ message?: string }>(err)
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
  background: var(--uiBgApp);

  .visuallyHidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }

  // 背景始终是字符潮汐，首次进入也一样，不加光晕。
  .homeBackdrop {
    position: absolute;
    inset: 0;
    z-index: 0;

    .homeTide { z-index: 0; }
  }

  .trackSwitch {
    position: absolute;
    top: calc(var(--uiSpace16) + var(--windowInsetTop));
    left: 50%;
    transform: translateX(-50%);
    z-index: 3;
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace2);
    box-sizing: border-box;
    height: 40px;
    padding: var(--uiSpace4);
    border-radius: var(--uiRadiusFull);
    background: var(--uiMaterialGlass);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);

    @media (prefers-reduced-transparency: reduce) {
      background: var(--uiBgElevated);
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
    }

    .trackButton {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      height: 32px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      white-space: nowrap;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(.active) {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &.active {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
        font-weight: 600;
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
      }
    }

    .trackCount {
      min-width: 18px;
      height: 18px;
      padding: 0 var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-variant-numeric: tabular-nums;
      line-height: 18px;
      text-align: center;
    }
  }

  .homeStage {
    position: absolute;
    inset: calc(var(--uiSpace64) + var(--windowInsetTop)) max(clamp(12px, 3vw, 40px), var(--modeSwitchRailOffset, 0px)) var(--uiSpace64);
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
    box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);

    @media (prefers-reduced-transparency: reduce) {
      background: var(--uiBgElevated);
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
    }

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

  .collabTrack {
    position: relative;
    z-index: 1;
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    overflow-y: auto;
    padding:
      calc(var(--uiSpace64) + var(--uiSpace16) + var(--windowInsetTop))
      clamp(20px, 5vw, 64px)
      calc(var(--uiSpace64) + var(--uiSpace32))
      max(clamp(20px, 5vw, 64px), var(--modeSwitchRailOffset, 0px));

    &.singleTrack {
      padding-top: calc(var(--uiSpace32) + var(--windowInsetTop));
    }
  }

  .collabContainer {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    max-width: 1120px;
    margin: 0 auto;
  }

  .collabTopBar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace16);
  }

  .collabHeading {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    min-width: 0;
  }

  .collabTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-family: var(--uiFontDisplayFamily);
    font-size: var(--uiFontHeading);
    font-weight: 600;
    line-height: var(--uiLineHeading);
    letter-spacing: -0.018em;
    text-wrap: balance;
  }

  .collabSubtitle {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-wrap: pretty;
  }

  .collabActions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    flex-shrink: 0;
  }

  .collabErrorBar {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontBodySm);

    svg {
      flex-shrink: 0;
      color: var(--uiDangerIcon);
    }
  }

  .collabEmptyCard {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace12);
    width: min(640px, 100%);
    margin: var(--uiSpace24) auto 0;
    padding: var(--uiSpace40) var(--uiSpace24);
    box-sizing: border-box;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    text-align: center;
  }

  .emptyIconBox {
    display: grid;
    place-items: center;
    width: 60px;
    height: 60px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiBrand);
  }

  .emptyIcon {
    color: var(--uiBrand);
  }

  .emptyTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    letter-spacing: -0.012em;
    text-wrap: balance;
  }

  .emptyText {
    max-width: 460px;
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-wrap: pretty;
  }

  .emptyButtons {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace8);
  }

  .emptySecondaryRow {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--uiSpace4);
  }

  .collabGrid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: var(--uiSpace16);
  }

  .wsCard {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    cursor: pointer;
    transition:
      transform var(--uiDurationSpringGentle) var(--uiSpringGentle),
      background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      transform: translateY(-6px);

      &::after {
        content: "";
        position: absolute;
        inset: 100% 0 -6px;
      }

      .wsRemoveBtn { opacity: 1; }
    }

    &:active {
      transform: scale(0.985);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);

      .wsRemoveBtn { opacity: 1; }
    }

    &:focus-within .wsRemoveBtn {
      opacity: 1;
    }

    @media (hover: none), (any-pointer: coarse) {
      &:hover { transform: none; }
      .wsRemoveBtn { opacity: 1; }
    }

    @media (prefers-reduced-motion: reduce) {
      transition: none;
      &:hover, &:active { transform: none; }
    }
  }

  .wsCardTop {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
  }

  .wsBadges {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
  }

  .wsBadge,
  .wsRoleBadge,
  .wsWarnBadge,
  .wsPendingBadge {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    height: 22px;
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: 22px;
    white-space: nowrap;
  }

  .wsBadge {
    &.online {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }

    &.local {
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
    }
  }

  .wsRoleBadge {
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
  }

  .wsWarnBadge {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
  }

  .wsPendingBadge {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-variant-numeric: tabular-nums;
  }

  .wsRemoveBtn {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextTertiary);
    opacity: 0;
    cursor: pointer;
    transition:
      opacity var(--uiDurationFast) var(--uiEaseStandard),
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--uiDangerTint);
      color: var(--uiDangerIcon);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }
  }

  .wsIdentity {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    min-width: 0;
  }

  .wsName {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    letter-spacing: -0.012em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wsPath {
    margin: 0;
    overflow: hidden;
    color: var(--uiTextTertiary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wsStats {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace6);
    margin-top: auto;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-variant-numeric: tabular-nums;
    line-height: var(--uiLineLabel);

    .statSep {
      color: var(--uiTextDisabled);
    }
  }

  .spin {
    animation: homeSpin 1s linear infinite;
  }

  @media (max-width: 640px) {
    .trackSwitch {
      left: var(--uiSpace12);
      transform: none;
    }
  }
}

@keyframes homeSpin {
  to { transform: rotate(360deg); }
}

.homeView-enter-active { transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo); }
.homeView-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit); }
.homeView-enter-from, .homeView-leave-to { opacity: 0; }
</style>
