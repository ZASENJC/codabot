<template>
  <div class="home" :inert="creating || opening || workspaceStore.projectLoadingVisible">
    <div class="homeBackdrop" aria-hidden="true">
      <bg class="homeTide" />
    </div>
    <h1 class="visuallyHidden">Coda Bot</h1>
    <div class="homeStage">
      <projectCarousel :projects="recentProjects" :disabled="creating || opening || relocationPicker?.selecting" :busy="creating || relocationPicker?.selecting" @open="openProject" @create="createProject()" @rename="renameProject" @remove="removeProject" @menu="openProjectMenu" />
    </div>
    <homeDock :items="dockItems" @select="selectDockItem" />
    <el-dialog v-model="projectsVisible" class="homeSectionDialog" :title="translate('项目')" width="600px" alignCenter appendToBody>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="brand"><icon-folder aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">{{ translate("项目") }}</span>
      </template>
      <section class="projectList" aria-label="项目">
        <div class="projectItems">
          <el-card class="projectCard" shadow="never" :bodyStyle="{ padding: '0', height: '100%' }">
            <button class="projectLaunch" type="button" :disabled="creating || opening || relocationPicker?.selecting" :aria-busy="creating || relocationPicker?.selecting" title="选择空文件夹新建，或打开已有项目" @click="createProject()">
              <span class="launchIcon">
                <icon-loader-2 v-if="creating || relocationPicker?.selecting" class="isLoading" :size="24" aria-hidden="true" />
                <icon-plus v-else :size="24" aria-hidden="true" />
              </span>
              <span class="launchText">
                <span class="launchTitle">新建项目</span>
                <span class="launchDescription">或打开已有项目</span>
              </span>
            </button>
          </el-card>
          <el-card v-for="project in sortedProjects" :key="project.directory" class="projectCard" shadow="never" :bodyStyle="{ padding: '0', height: '100%' }">
            <button class="projectEntry" type="button" :disabled="creating || opening" :title="project.directory" :aria-label="`打开项目 ${project.name}`" @click="openProject(project)" @contextmenu.prevent.stop="openProjectMenu($event, project)">
              <projectCover :directory="project.directory" />
              <span class="projectInfo">
                <span class="projectName" :title="project.name">{{ project.name }}</span>
                <span class="projectTime">最近打开 {{ new Date(project.lastOpenedAt).toLocaleString(locale, { hour12: false }) }}</span>
              </span>
            </button>
            <div class="projectActions">
              <el-button circle :icon="IconEdit" :disabled="creating || opening" :aria-label="`重命名项目 ${project.name}`" title="重命名" @click="renameProject(project)" />
              <el-button circle plain type="danger" :icon="IconTrash" :disabled="creating || opening" :aria-label="`移除项目 ${project.name}`" title="从列表移除，不删除文件" @click="removeProject(project)" />
            </div>
          </el-card>
        </div>
      </section>
    </el-dialog>
    <el-dialog v-if="exploreEnabled" v-model="exploreVisible" class="homeSectionDialog" :title="translate('探索')" width="600px" alignCenter appendToBody>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="brand"><icon-compass aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">{{ translate("探索") }}</span>
      </template>
      <div ref="exploreScroll" class="exploreScroll"><explore :scrollElement="exploreScroll" /></div>
    </el-dialog>
    <assetLibraryDialog v-model="assetsVisible" />
    <harnessPicker v-model="harnessPickerVisible" @select="openHarness" />
    <settings v-model="settingsVisible" />
    <el-dialog v-model="accountDialogVisible" class="accountLoginDialog" :title="isWeb ? '账号' : '账号登录'" width="420px" alignCenter appendToBody>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="brand"><icon-user aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">{{ isWeb ? "账号" : "账号登录" }}</span>
      </template>
      <webAccount v-if="accountDialogVisible && isWeb" />
      <accountPanel v-else-if="accountDialogVisible" @authenticated="onAccountDialogAuthenticated" @openProviders="onAccountDialogOpenProviders" />
    </el-dialog>
    <mobileConnect v-model="mobileConnectVisible" />
    <workspacePicker ref="relocationPicker" hideTrigger />
    <relayDialog v-if="isWeb" v-model="relayVisible" />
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
import { locale, translate } from "@coda/i18n/vue";
import axios from "axios";
import { storeToRefs } from "pinia";
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from "vue";
import type { ElDropdown } from "element-plus";
import { useRouter } from "vue-router";
import { ElMessage, ElMessageBox } from "element-plus";
import {
  IconQrcode, IconDeviceDesktop, IconCompass,
  IconPlus, IconLoader2, IconFolder, IconEdit,
  IconTrash, IconUser, IconFolderOpen, IconCloud, IconLogout,
  IconLibraryPhoto, IconBox, IconSettings,
} from "@tabler/icons-vue";
import { useWorkspaceStore, type Project } from "@/stores/workspace";
import { hasDesktopUpdate } from "@/stores/desktopUpdate";
import { deviceHubEnabled, mobileConnection, mobileConnectionLabel } from "@/lib/mobile";
import { hostCapabilities, isWeb } from "@/lib/host";
import { forgetLocalDirectory, localDirectorySupported } from "@/lib/localDirectory";
import { isCloudRelay } from "@/lib/platform";
import { acquireLease } from "@/lib/projectLease";
import relayDialog from "./relayDialog.vue";
import webAccount from "@/components/webAccount.vue";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { readAccount, selectedSite, type DesktopAccount } from "@/lib/cloudClient";
import { blankCanvas } from "@/lib/projectManifest";
import settings from "@/components/settings/index.vue";
import { useMenuCommand } from "@/lib/menuCommand";
import accountPanel from "@/components/settings/panels/account.vue";
import assetLibraryDialog from "./assetLibraryDialog.vue";
import { exploreEnabled } from "./explore/api";
import projectCover from "./projectCover.vue";
import workspacePicker from "./workspacePicker.vue";
import homeDock, { type DockItem } from "./homeDock.vue";
import projectCarousel from "./projectCarousel.vue";
import harnessPicker from "@/components/harnessPicker.vue";
import { isCodaWorkModule, type LocalHarness } from "@/lib/codaWork";
import { drawDialogFrom, expandIntoPage } from "./dockMotion";
import bg from "@/pages/hello/bg.vue";

type HostModule = {
  id: string;
  label: string;
  enabled: boolean;
};

const settingsVisible = ref(false);
useMenuCommand("settings", () => { settingsVisible.value = true; });
const relayVisible = ref(false);
const accountDialogVisible = ref(false);
const accountInfo = ref<DesktopAccount>({ enabled: false, signedIn: false });
const accountButtonText = computed(() =>
  accountInfo.value.signedIn ? (accountInfo.value.user?.displayName || accountInfo.value.user?.username || "已登录") : "账号登录",
);
const accountButtonLabel = computed(() =>
  accountInfo.value.signedIn ? `已登录账号：${accountButtonText.value}` : "账号登录",
);
const assetsVisible = ref(false);
const mobileConnectVisible = ref(false);
const canUseModules = hostCapabilities.modules;
const moduleHeaders = { "x-coda-workspace": "1" };
const moduleList = ref<HostModule[]>([]);
const enabledModules = computed(() => moduleList.value.filter(item => item.enabled));
let moduleRequestId = 0;
// 首页默认只显示潮汐与 Dock；项目和探索从 Dock 以大对话框打开。
const projectsVisible = ref(false);
const exploreVisible = ref(false);
const exploreScroll = ref<HTMLElement>();
const dockItems = computed<DockItem[]>(() => [
  { id: "projects", label: translate("项目"), icon: IconFolder, dialog: true, active: projectsVisible.value },
  // 探索的模板克隆在服务端目录中进行，浏览器本地文件夹暂不支持。
  ...(exploreEnabled && !isWeb ? [{ id: "explore", label: translate("探索"), icon: IconCompass, dialog: true, active: exploreVisible.value }] : []),
  ...(hostCapabilities.assetLibrary ? [{ id: "assets", label: "素材库", icon: IconLibraryPhoto, dialog: true, active: assetsVisible.value }] : []),
  ...(canUseModules ? enabledModules.value.map(item => ({ id: `module:${item.id}`, label: item.label, icon: IconBox })) : []),
  ...(hostCapabilities.deviceConnection
    ? [{ id: "device", label: mobileConnectionLabel.value, icon: deviceHubEnabled.value || mobileConnection.value.mode === "remote" ? IconDeviceDesktop : IconQrcode, dialog: true, dot: deviceHubEnabled.value || mobileConnection.value.online === true ? "connected" as const : undefined, separator: true }]
    : []),
  // 接力：线上 Web 打开或关闭自己的电脑并进入；接力页面里改为断开。桌面端在设置的“设备互联”里设置默认开启。
  ...(isCloudRelay ? [{ id: "relayExit", label: "断开接力，回到线上 Web", icon: IconLogout }]
    : isWeb ? [{ id: "relay", label: "接力：打开我的电脑上的项目", icon: IconCloud, dialog: true, active: relayVisible.value }] : []),
  { id: "settings", label: hasDesktopUpdate.value ? "设置，有新版本可用" : "设置", icon: IconSettings, dialog: true, dot: hasDesktopUpdate.value ? "update" as const : undefined },
  ...(isCloudRelay ? [] : [{ id: "account", label: accountButtonLabel.value, icon: IconUser, dialog: true, dot: accountInfo.value.signedIn ? "connected" as const : undefined }]),
]);
const explore = defineAsyncComponent(() => import("./explore/index.vue"));
const mobileConnect = defineAsyncComponent(() => import("@/components/mobileConnect.vue"));
const router = useRouter();
const pageLifetime = new AbortController();
const creating = ref(false);
const opening = ref(false);
const relocationPicker = ref<InstanceType<typeof workspacePicker>>();
const workspaceStore = useWorkspaceStore();
const { projectList } = storeToRefs(workspaceStore);

let homeAccountRequestId = 0;
async function refreshHomeAccount() {
  const requestId = ++homeAccountRequestId;
  const status = await readAccount(selectedSite()).catch((): DesktopAccount => ({ enabled: false, signedIn: false }));
  if (requestId === homeAccountRequestId && !pageLifetime.signal.aborted) {
    accountInfo.value = status;
  }
}

function onAccountDialogAuthenticated() {
  void refreshHomeAccount();
}

function onAccountDialogOpenProviders() {
  accountDialogVisible.value = false;
  settingsVisible.value = true;
}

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
  if (!canUseModules || !id || pageLifetime.signal.aborted) return;
  await router.push(`/module/${encodeURIComponent(id)}`);
}

// Coda Bot Work 先选择本地 harness，再从同一入口按钮展开进入所选 harness 的模块。
const harnessPickerVisible = ref(false);
let harnessOrigin: HTMLElement | undefined;
function openHarness(harness: LocalHarness) {
  void expandIntoPage(harnessOrigin?.isConnected ? harnessOrigin : undefined, () => openModule(harness.module));
}

function selectDockItem(id: string, origin: HTMLElement) {
  if (id.startsWith("module:") && isCodaWorkModule(id.slice(7))) {
    harnessOrigin = origin;
    drawDialogFrom(origin);
    harnessPickerVisible.value = true;
    return;
  }
  if (id.startsWith("module:")) return void expandIntoPage(origin, () => openModule(id.slice(7)));
  if (id === "relayExit") return void (window.location.href = "/api/cloud/relay/exit");
  const dialogs: Record<string, typeof assetsVisible> = { relay: relayVisible, projects: projectsVisible, explore: exploreVisible, assets: assetsVisible, device: mobileConnectVisible, settings: settingsVisible, account: accountDialogVisible };
  if (!dialogs[id]) return;
  drawDialogFrom(origin);
  dialogs[id].value = true;
}

onMounted(() => {
  void refreshHomeAccount();
  void loadModules();
  // 接力页面显示桌面登记的本机项目；不能选择本地文件夹的浏览器（如手机）直接打开接力。
  if (isCloudRelay) void workspaceStore.loadRelayProjects().catch(err => showProjectError(err, "无法读取电脑上的项目"));
  if (isWeb && !localDirectorySupported) relayVisible.value = true;
  window.addEventListener("coda:cloud-site-changed", refreshHomeAccount);
  window.addEventListener("coda:account-authenticated", refreshHomeAccount);
  window.addEventListener("coda:modules-updated", refreshHomeModules);
  window.addEventListener("coda:plugin-installed", refreshHomeModules);
});

onUnmounted(() => {
  pageLifetime.abort();
  if (router.currentRoute.value.path !== "/workspace") workspaceStore.projectLoading = false;
  window.removeEventListener("coda:cloud-site-changed", refreshHomeAccount);
  window.removeEventListener("coda:account-authenticated", refreshHomeAccount);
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
// 首页走马灯展示最近项目，行右侧的「+」按钮用于新建项目；重命名和移除在「项目」对话框中。
const recentProjects = computed(() => sortedProjects.value.slice(0, 12));

// 项目右键菜单：走马灯与项目列表共用，操作与卡片右上角按钮一致。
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
  if (creating.value || opening.value) return;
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

async function createProject() {
  if (creating.value || opening.value) return;
  const path = await relocationPicker.value?.chooseDirectory();
  if (!path || creating.value || opening.value || pageLifetime.signal.aborted) return;
  creating.value = true;
  try {
    const { directory, empty } = await useWorkspaceFiles(path).list();
    const files = useWorkspaceFiles(directory);
    // 新工程只分配本地 UUID 与清单；来源由清单决定，普通新建不联网、不绑定站点、不创建云端记录。
    const opened = await workspaceStore.addProject(directory);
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
  height: 100dvh;
  overflow: hidden;
  color: var(--uiTextPrimary);
  background: var(--uiBgCanvas);

  .visuallyHidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }

  // 默认背景为字符潮汐，首页不显示 logo。
  .homeBackdrop {
    position: absolute;
    inset: 0;
    z-index: 0;

    .homeTide { z-index: 0; }
  }

  .homeStage {
    position: absolute;
    inset: 72px clamp(12px, 3vw, 40px) calc(100px + env(safe-area-inset-bottom));
    z-index: 1;
    display: grid;
    place-items: center;
  }
}
// 项目与探索对话框挂载到 body，样式放在顶层；探索内容区保留滚动元素供虚拟列表测量。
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
.projectList {
  padding: 4px;

  .projectItems {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 160px), 1fr));
    grid-auto-rows: 1fr;
    gap: 12px;

    .projectCard {
      position: relative;
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowNode);
      overflow: hidden;

      .projectLaunch, .projectEntry {
        width: 100%;
        height: 100%;
        min-height: 176px;
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: transparent;
        color: inherit;
        font: inherit;
        cursor: pointer;

        &:focus-visible { outline: 0; background: var(--uiFillSubtle); }
        &:disabled { cursor: wait; opacity: 0.6; }
      }

      .projectLaunch {
        display: flex;
        flex-direction: column;
        align-items: center;
        justify-content: center;
        gap: 12px;
        padding: 20px;
        text-align: center;

        &:hover:not(:disabled) {
          background: var(--uiFillSubtle);
        }

        .launchIcon {
          display: grid;
          place-items: center;
          width: 36px;
          height: 36px;
          border-radius: 50%;
          background: var(--uiBrandFill);
          color: #ffffff;

          .isLoading { animation: launchSpin 1.5s linear infinite; }

          @media (prefers-reduced-motion: reduce) {
            .isLoading { animation: none; }
          }
        }

        .launchText {
          display: flex;
          flex-direction: column;
          gap: 4px;

          .launchTitle { font-size: 15px; font-weight: 600; line-height: 22px; }
          .launchDescription { color: var(--uiTextSecondary); font-size: 12px; line-height: 18px; }
        }
      }

      .projectEntry {
        display: flex;
        flex-direction: column;
        padding: 0;
        text-align: start;

        .projectInfo {
          display: flex;
          flex-direction: column;
          justify-content: center;
          gap: 4px;
          width: 100%;
          height: 56px;
          min-width: 0;
          margin-top: auto;
          padding: 0 14px;
          box-sizing: border-box;
          border-top: 0;
          background: transparent;

          .projectName {
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
            font-size: 14px;
            font-weight: 600;
            line-height: 20px;
          }

          .projectTime { font-size: 12px; line-height: 16px; color: var(--uiTextSecondary); }
        }
      }

      .projectActions {
        position: absolute;
        top: 10px;
        right: 10px;
        display: flex;
        gap: 4px;
        opacity: 0;
        pointer-events: none;
        transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

        .el-button {
          width: 28px;
          height: 28px;
          margin: 0;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiMaterialGlass);
          backdrop-filter: blur(8px);
          box-shadow: var(--uiShadowNode);
        }
      }

      &:hover .projectActions, &:focus-within .projectActions { opacity: 1; pointer-events: auto; }

      @media (hover: none), (any-pointer: coarse) {
        .projectActions { opacity: 1; pointer-events: auto; }
      }

      @media (prefers-reduced-motion: reduce) {
        .projectActions { transition: none; }
      }
    }
  }
}
:global(.el-dropdown-menu__item.dangerAction) { color: var(--uiDangerText); }
@keyframes launchSpin {
  to { transform: rotate(360deg); }
}

</style>
