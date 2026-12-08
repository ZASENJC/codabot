<template>
  <div ref="root" class="modules">
    <p v-if="isRemoteConnection" class="moduleHint" role="status">当前连接到远程电脑，请在电脑本机管理模块。</p>
    <template v-else>
      <div v-for="entry in moduleEntries" :key="entry.id" class="settingRow moduleCard" :data-module-id="entry.id">
        <div class="settingRowText">
          <span :id="`moduleTitle-${entry.id}`" class="settingRowTitle">{{ entry.displayName }}</span>
          <span class="settingRowDesc">{{ entry.description }}</span>
          <span v-if="entry.error && !entry.downloading" class="settingRowDesc moduleError" role="alert">{{ entry.error }}</span>
        </div>
        <div class="settingRowControl">
          <template v-if="entry.installed">
            <span v-if="entry.downloadable && entry.version" class="settingTag">v{{ entry.version }}</span>
            <actionButton
              v-if="entry.hasSettings"
              variant="secondary"
              size="medium"
              compactTouch
              :disabled="entry.busy"
              :aria-label="`设置 ${entry.displayName}`"
              @click="openModuleSettings(entry)">
              <icon-settings :size="16" aria-hidden="true" />
              <span>设置</span>
            </actionButton>
            <toggleSwitch
              :modelValue="entry.enabled"
              :loading="entry.switching"
              :disabled="entry.busy"
              :aria-labelledby="`moduleTitle-${entry.id}`"
              @change="value => toggleModule(entry, value)" />
            <actionButton
              v-if="entry.downloadable"
              variant="danger"
              size="medium"
              iconOnly
              compactTouch
              :loading="entry.removing"
              :disabled="entry.busy"
              :aria-label="`删除 ${entry.displayName}`"
              @click="removeInstalledModule(entry)">
              <icon-trash :size="16" aria-hidden="true" />
            </actionButton>
          </template>
          <actionButton
            v-else
            variant="brand"
            size="medium"
            compactTouch
            :loading="entry.downloading"
            :disabled="entry.busy"
            @click="startDownload(entry)">
            <icon-download v-if="!entry.downloading" :size="16" aria-hidden="true" />
            <span>{{ entry.downloading ? "正在下载" : entry.error ? "重新下载" : "下载" }}</span>
          </actionButton>
        </div>
      </div>
    </template>
    <moduleSettingsDialog
      v-model="settingsDialogVisible"
      :moduleId="activeSettingsModule?.id"
      :displayName="activeSettingsModule?.displayName" />
  </div>
</template>

<script setup lang="ts">
import { IconDownload, IconSettings, IconTrash } from "@tabler/icons-vue";
import { computed, nextTick, reactive, ref, watch } from "vue";
import { productModuleList, type ProductModuleId } from "@coda/contracts/productModules";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { playGlowBloom } from "@/components/ui/glowBloom";
import { harnessEnabled, harnessInstalled, newsEnabled, newsInstalled, scienceEnabled, scienceInstalled, workbenchEnabled } from "@/lib/appMode";
import { hostCapabilities, isWeb } from "@/lib/host";
import { downloadHarness, harnessDisabled, harnessDownloadable, harnessState, refreshHarnessState } from "@/lib/harnessState";
import type { ModuleBundleState } from "@/lib/moduleBundleState";
import { removeHarness, removeScience, removeWorkbench, setHarnessEnabled, setNewsEnabled, setScienceEnabled, setWorkbenchEnabled } from "@/lib/modeRoute";
import { deleteNews, downloadNews, newsDisabled, newsDownloadable, newsState, refreshNewsState } from "@/lib/newsState";
import { isMobile, isRemoteConnection } from "@/lib/platform";
import { downloadScience, refreshScienceState, scienceDisabled, scienceDownloadable, scienceState } from "@/lib/scienceState";
import { downloadWorkbench, refreshWorkbenchState, workbenchDownloadable, workbenchInstalled, workbenchState } from "@/lib/workbenchState";
import moduleSettingsDialog, { hasModuleSettings, type ManagedModuleId } from "./moduleSettingsDialog.vue";

type ModuleEntry = {
  id: ManagedModuleId;
  displayName: string;
  description: string;
  installed: boolean;
  downloadable: boolean;
  hasSettings: boolean;
  enabled: boolean;
  version?: string;
  downloading: boolean;
  error?: string;
  switching: boolean;
  removing: boolean;
  busy: boolean;
};

const props = defineProps<{ visible: boolean }>();

const switching = reactive<Record<ManagedModuleId, boolean>>({ work: false, harness: false, science: false, news: false });
const removing = reactive<Record<ManagedModuleId, boolean>>({ work: false, harness: false, science: false, news: false });
const settingsDialogVisible = ref(false);
const activeSettingsModule = ref<{ id: ManagedModuleId; displayName: string }>();

function openModuleSettings(entry: ModuleEntry) {
  if (entry.busy || !entry.hasSettings) return;
  activeSettingsModule.value = { id: entry.id, displayName: entry.displayName };
  settingsDialogVisible.value = true;
}

const moduleActions: Record<ManagedModuleId, {
  download(): Promise<unknown>;
  setEnabled(enabled: boolean): Promise<boolean>;
  remove(): Promise<boolean>;
  disablePrompt?: { title: string; message: string };
  removePrompt: { title: string; message: string };
  errorPrefix: string;
}> = {
  work: {
    download: downloadWorkbench,
    setEnabled: setWorkbenchEnabled,
    remove: removeWorkbench,
    disablePrompt: {
      title: "关闭 Coda for Work",
      message: "关闭后 Work 首页与工作台都会隐藏，界面只保留 Coda；Coda 仍可在后台操作工作台。工程文件与会话保留，可随时在这里重新开启。",
    },
    removePrompt: {
      title: "删除 Coda for Work",
      message: "删除后 Work 首页、工作台与素材库界面都会移除，界面只保留 Coda，Coda 也不再操作工作台。工程文件与会话保留，可随时在这里重新下载。",
    },
    errorPrefix: "工作台",
  },
  harness: {
    download: downloadHarness,
    setEnabled: setHarnessEnabled,
    remove: removeHarness,
    removePrompt: {
      title: "删除 Coda Harness",
      message: "删除后 Harness 入口与工作区顶部的 Harness 切换都会移除，工程文件与会话保留，可随时在这里重新下载。",
    },
    errorPrefix: "Harness",
  },
  science: {
    download: downloadScience,
    setEnabled: setScienceEnabled,
    remove: removeScience,
    disablePrompt: {
      title: "关闭 Coda for Science",
      message: "关闭后 Science 入口与论文工作区页面都会隐藏；Coda Bot 中的科研检索与已设置的每日文献早报仍可运行。本地论文目录与设置保留，可随时在这里重新开启。",
    },
    removePrompt: {
      title: "删除 Coda for Science",
      message: "删除后 Science 入口、论文工作区界面与 Coda Bot 中的科研工具组都会停用；本地论文文件夹、文献、笔记与绘图留痕均保留，可随时在这里重新下载。",
    },
    errorPrefix: "Science",
  },
  news: {
    download: downloadNews,
    setEnabled: setNewsEnabled,
    remove: async () => {
      await deleteNews();
      return true;
    },
    disablePrompt: {
      title: "关闭 Coda News",
      message: "关闭后将隐藏 /news 一级入口与全局右侧伴随抽屉（⌘⇧N / Ctrl+Shift+N）；本地订阅源、已读收藏与缓存保留，可随时在这里重新开启。",
    },
    removePrompt: {
      title: "删除 Coda News",
      message: "删除后将停用 Coda News 模块；本地订阅源、已读收藏与缓存保留。",
    },
    errorPrefix: "News",
  },
};

function moduleDescription(id: ProductModuleId) {
  if (id === "work") {
    return workbenchInstalled.value
      ? "Work 首页、画布工作台、文件面板、协作空间与素材库。关闭后界面隐藏 Work 入口，Coda 仍可在后台操作工作台；删除后 Coda 也不再操作。工程与会话保留。"
      : "Work 首页、画布工作台、文件面板、协作空间与素材库，下载后使用；未下载时界面不展示 Work。";
  }
  if (id === "harness") {
    if (!harnessInstalled.value) return "面向开发者的编程 Agent（/harness），下载后使用；未下载时界面不展示 Harness。";
    return harnessDownloadable
      ? "面向开发者的编程 Agent（/harness）。关闭后界面隐藏 Harness 入口与工作区顶部的 Harness 切换，工程与会话保留；删除后可随时重新下载。"
      : "面向开发者的编程 Agent（/harness）已随应用提供。关闭后界面隐藏 Harness 入口与工作区顶部的 Harness 切换，工程与会话保留。";
  }
  if (id === "science") {
    if (!scienceInstalled.value) return "面向科研工作者的强对话与论文独立工作区（/science），下载后使用；未下载时界面不展示 Science 与科研工具组。";
    return scienceDownloadable
      ? "面向科研工作者的异构多模型圆桌、本地文献知识库与科研绘图留痕（/science）。关闭后隐藏界面但保留文献推送，删除后停用科研工具组；本地论文目录保留，可随时重新下载。"
      : "面向科研工作者的异构多模型圆桌、本地文献知识库与科研绘图留痕（/science）已随应用提供。关闭后隐藏界面入口，论文工作区与文献推送保留。";
  }
  if (id === "news") {
    return "面向开发者的 AI 与科技早晚报、实时快讯与伴读工作台（/news，快捷键 ⌘⇧N / Ctrl+Shift+N）已随应用提供。关闭后隐藏入口与全局右侧抽屉，本地订阅源与收藏保留。";
  }
  return "";
}

const moduleStatusReaders: Record<ManagedModuleId, () => {
  state: ModuleBundleState | undefined;
  installed: boolean;
  downloadable: boolean;
  enabled: boolean;
}> = {
  work: () => ({ state: workbenchState.value, installed: workbenchInstalled.value, downloadable: workbenchDownloadable, enabled: workbenchEnabled.value }),
  harness: () => ({ state: harnessState.value, installed: harnessInstalled.value, downloadable: harnessDownloadable, enabled: harnessEnabled.value }),
  science: () => ({ state: scienceState.value, installed: scienceInstalled.value, downloadable: scienceDownloadable, enabled: scienceEnabled.value }),
  news: () => ({ state: newsState.value, installed: newsInstalled.value, downloadable: newsDownloadable, enabled: newsEnabled.value }),
};

const moduleEntries = computed<ModuleEntry[]>(() => productModuleList
  .filter((item): item is typeof item & { id: ManagedModuleId } => {
    if (item.id === "work") return true;
    if (item.id === "harness") return !isMobile && !isWeb && !harnessDisabled && hostCapabilities.agent;
    if (item.id === "science") return !isMobile && !isWeb && !scienceDisabled && hostCapabilities.agent;
    if (item.id === "news") return !isMobile && !isWeb && !newsDisabled && hostCapabilities.agent;
    return false;
  })
  .map(item => {
    const id = item.id;
    const status = moduleStatusReaders[id]();
    const downloading = Boolean(status.state?.downloading);
    return {
      id,
      displayName: item.displayName,
      description: moduleDescription(id),
      installed: status.installed,
      downloadable: status.downloadable,
      hasSettings: hasModuleSettings(id),
      enabled: status.enabled,
      version: status.state?.version,
      downloading,
      error: status.state?.error,
      switching: switching[id],
      removing: removing[id],
      busy: switching[id] || removing[id] || downloading,
    };
  }));

// 下载在服务端后台进行，页面轮询状态；结束时成功给出提示，失败原因显示在对应模块行。
async function startDownload(entry: ModuleEntry) {
  try {
    await moduleActions[entry.id].download();
  } catch (err) {
    const prefix = moduleActions[entry.id].errorPrefix;
    toast.error(err instanceof Error ? err.message : `下载${prefix}失败，请重试`);
  }
}

// §9.4 G3 绽放：模块首次下载完成（随即可用）时，从该行的开关处放射一次淡蓝光。
const root = ref<HTMLElement>();
function bloomModule(id: ProductModuleId) {
  void nextTick(() => {
    const row = root.value?.querySelector<HTMLElement>(`[data-module-id="${id}"]`);
    playGlowBloom(row, row?.querySelector(".settingRowControl"));
  });
}

watch(() => workbenchState.value?.downloading, (downloading, previous) => {
  if (!previous || downloading || !workbenchInstalled.value) return;
  toast.success("Coda for Work 已下载");
  bloomModule("work");
});
watch(() => harnessState.value?.downloading, (downloading, previous) => {
  if (!previous || downloading || !harnessInstalled.value) return;
  toast.success("Coda Harness 已下载");
  bloomModule("harness");
});
watch(() => scienceState.value?.downloading, (downloading, previous) => {
  if (!previous || downloading || !scienceInstalled.value) return;
  toast.success("Coda for Science 已下载");
  bloomModule("science");
});

async function removeInstalledModule(entry: ModuleEntry) {
  if (entry.busy) return;
  const actions = moduleActions[entry.id];
  const confirmed = await confirmDialog.confirm(actions.removePrompt.message, actions.removePrompt.title, {
    confirmButtonText: "删除", cancelButtonText: "取消", type: "warning",
  }).then(() => true, () => false);
  if (!confirmed) return;
  removing[entry.id] = true;
  try {
    await actions.remove();
    if (activeSettingsModule.value?.id === entry.id) {
      settingsDialogVisible.value = false;
      activeSettingsModule.value = undefined;
    }
  } catch (err) {
    toast.error(err instanceof Error ? err.message : `删除${actions.errorPrefix}失败，请重试`);
  } finally {
    removing[entry.id] = false;
  }
}

async function toggleModule(entry: ModuleEntry, enabled: boolean) {
  if (switching[entry.id]) return;
  const actions = moduleActions[entry.id];
  if (!enabled && actions.disablePrompt) {
    const confirmed = await confirmDialog.confirm(actions.disablePrompt.message, actions.disablePrompt.title, {
      confirmButtonText: "关闭", cancelButtonText: "取消", type: "warning",
    }).then(() => true, () => false);
    if (!confirmed) return;
  }
  switching[entry.id] = true;
  try {
    await actions.setEnabled(enabled);
  } catch (err) {
    toast.error(err instanceof Error ? err.message : `保存 ${entry.displayName} 开关失败，请重试`);
  } finally {
    switching[entry.id] = false;
  }
}

watch(() => props.visible, visible => {
  if (!visible || isRemoteConnection) return;
  void refreshWorkbenchState().catch(() => {});
  void refreshHarnessState().catch(() => {});
  void refreshScienceState().catch(() => {});
  void refreshNewsState().catch(() => {});
}, { immediate: true });
</script>

<style lang="scss" scoped>
.modules {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .moduleCard {
    padding: var(--uiSpace12) 0;
  }

  .moduleError {
    color: var(--uiDangerText);
  }

  .moduleHint {
    margin: var(--uiSpace12) 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-align: center;
  }
}
</style>
