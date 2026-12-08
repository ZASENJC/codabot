<template>
  <div class="guideModules" role="list" aria-label="Coda 模块装配与开关">
    <!-- 核心主体：Coda Bot 始终开启 -->
    <div class="moduleRow coreRow" role="listitem">
      <span class="moduleMark"><botAvatar neutral :size="24" /></span>
      <div class="moduleInfo">
        <div class="moduleTitleLine">
          <strong>Coda Bot</strong>
          <span class="statusMeta">核心主体</span>
        </div>
        <span class="moduleDesc">对话执行、多模态创作与多卡群聊</span>
      </div>
      <span class="coreBadge">始终开启</span>
    </div>

    <!-- 三大可选模块：支持下载 / 删除与开启 / 关闭 -->
    <div
      v-for="entry in moduleEntries"
      :key="entry.id"
      class="moduleRow"
      :class="{ disabled: entry.installed && !entry.enabled }"
      role="listitem">
      <span class="moduleMark">
        <workMark v-if="entry.id === 'work'" :size="24" />
        <harnessMark v-else-if="entry.id === 'harness'" :size="24" />
        <scienceMark v-else :size="24" />
      </span>

      <div class="moduleInfo">
        <div class="moduleTitleLine">
          <strong :id="`guideMod-${entry.id}`">{{ entry.displayName }}</strong>
          <span class="statusMeta">{{ entry.statusText }}</span>
        </div>
        <span class="moduleDesc">{{ entry.summary }}</span>
        <span v-if="entry.error && !entry.downloading" class="moduleError" role="alert">{{ entry.error }}</span>
      </div>

      <div class="moduleControls">
        <template v-if="entry.installed">
          <toggleSwitch
            :modelValue="entry.enabled"
            :loading="entry.switching"
            :disabled="entry.busy"
            :aria-labelledby="`guideMod-${entry.id}`"
            @change="value => toggleModule(entry, value)" />
          <actionButton
            variant="danger"
            size="small"
            iconOnly
            compactTouch
            :loading="entry.removing"
            :disabled="entry.busy || !entry.downloadable"
            :title="entry.downloadable ? `删除 ${entry.displayName}` : '当前开发构建随应用内置，可在左侧切换开关；正式版支持按需删除与下载'"
            :aria-label="`删除 ${entry.displayName}`"
            @click="removeModule(entry)">
            <icon-trash v-if="!entry.removing" :size="15" aria-hidden="true" />
          </actionButton>
        </template>

        <actionButton
          v-else
          variant="brand"
          size="small"
          compactTouch
          :loading="entry.downloading"
          :disabled="entry.busy"
          :aria-describedby="`guideMod-${entry.id}`"
          @click="startDownload(entry)">
          <icon-download v-if="!entry.downloading" :size="15" aria-hidden="true" />
          <span>{{ entry.downloading ? "正在下载" : entry.error ? "重新下载" : "下载" }}</span>
        </actionButton>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, watch } from "vue";
import { IconDownload, IconTrash } from "@tabler/icons-vue";
import { productModuleList, type ProductModuleId } from "@coda/contracts/productModules";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import botAvatar from "@/components/bot/botAvatar.vue";
import harnessMark from "@/components/bot/harnessMark.vue";
import scienceMark from "@/components/bot/scienceMark.vue";
import workMark from "@/components/bot/workMark.vue";
import {
  harnessEnabled,
  harnessInstalled,
  scienceEnabled,
  scienceInstalled,
  workbenchEnabled,
} from "@/lib/appMode";
import { hostCapabilities, isWeb } from "@/lib/host";
import { downloadHarness, harnessDisabled, harnessDownloadable, harnessState, refreshHarnessState } from "@/lib/harnessState";
import {
  removeHarness,
  removeScience,
  removeWorkbench,
  setHarnessEnabled,
  setScienceEnabled,
  setWorkbenchEnabled,
} from "@/lib/modeRoute";
import { isMobile, isRemoteConnection } from "@/lib/platform";
import { downloadScience, refreshScienceState, scienceDisabled, scienceDownloadable, scienceState } from "@/lib/scienceState";
import { downloadWorkbench, refreshWorkbenchState, workbenchDownloadable, workbenchInstalled, workbenchState } from "@/lib/workbenchState";

type GuideModuleId = Exclude<ProductModuleId, "news">;

// 首屏模块装配列表：复用与「设置 → 模块」同一套下载、删除与开关链路。
const switching = reactive<Record<GuideModuleId, boolean>>({ work: false, harness: false, science: false });
const removing = reactive<Record<GuideModuleId, boolean>>({ work: false, harness: false, science: false });

const moduleSummaries: Record<GuideModuleId, string> = {
  work: "节点画布工作台、TODO 看板与协作空间",
  harness: "编程 Agent、行级 Diff 审阅与终端流",
  science: "三栏论文区、OCR 审校与多模型圆桌",
};

const moduleActions: Record<GuideModuleId, {
  download(): Promise<unknown>;
  setEnabled(enabled: boolean): Promise<boolean>;
  remove(): Promise<boolean>;
  removePrompt: { title: string; message: string };
  errorPrefix: string;
}> = {
  work: {
    download: downloadWorkbench,
    setEnabled: setWorkbenchEnabled,
    remove: removeWorkbench,
    removePrompt: {
      title: "删除 Coda for Work",
      message: "删除后 Work 界面与素材库将移除，工程与会话保留，之后随时可在「设置 → 模块」重新下载。",
    },
    errorPrefix: "工作台",
  },
  harness: {
    download: downloadHarness,
    setEnabled: setHarnessEnabled,
    remove: removeHarness,
    removePrompt: {
      title: "删除 Coda Harness",
      message: "删除后 Harness 入口将移除，工程与会话保留，之后随时可在「设置 → 模块」重新下载。",
    },
    errorPrefix: "Harness",
  },
  science: {
    download: downloadScience,
    setEnabled: setScienceEnabled,
    remove: removeScience,
    removePrompt: {
      title: "删除 Coda for Science",
      message: "删除后 Science 工作区与科研工具组将停用，本地论文目录保留，之后随时可在「设置 → 模块」重新下载。",
    },
    errorPrefix: "Science",
  },
};

type ModuleEntry = {
  id: GuideModuleId;
  displayName: string;
  summary: string;
  installed: boolean;
  downloadable: boolean;
  enabled: boolean;
  downloading: boolean;
  switching: boolean;
  removing: boolean;
  busy: boolean;
  statusText: string;
  error?: string;
};

const moduleEntries = computed<ModuleEntry[]>(() => productModuleList
  .filter((item): item is typeof item & { id: GuideModuleId } => {
    if (item.id === "news") return false;
    if (item.id === "work") return true;
    if (item.id === "harness") return !isMobile && !isWeb && !harnessDisabled && hostCapabilities.agent;
    return !isMobile && !isWeb && !scienceDisabled && hostCapabilities.agent;
  })
  .map(item => {
    const id = item.id;
    const state = id === "work" ? workbenchState.value : id === "harness" ? harnessState.value : scienceState.value;
    const installed = id === "work" ? workbenchInstalled.value : id === "harness" ? harnessInstalled.value : scienceInstalled.value;
    const downloadable = id === "work" ? workbenchDownloadable : id === "harness" ? harnessDownloadable : scienceDownloadable;
    const enabled = id === "work" ? workbenchEnabled.value : id === "harness" ? harnessEnabled.value : scienceEnabled.value;
    const downloading = Boolean(state?.downloading);
    const statusText = downloading
      ? "下载中"
      : !installed
        ? "未下载"
        : enabled
          ? (downloadable ? "已开启" : "内置 · 开启")
          : (downloadable ? "已关闭" : "内置 · 关闭");
    return {
      id,
      displayName: item.displayName,
      summary: moduleSummaries[id],
      installed,
      downloadable,
      enabled,
      downloading,
      switching: switching[id],
      removing: removing[id],
      busy: switching[id] || removing[id] || downloading,
      statusText,
      error: downloading ? undefined : state?.error,
    };
  }));

async function startDownload(entry: ModuleEntry) {
  if (entry.busy) return;
  try {
    await moduleActions[entry.id].download();
  } catch (err) {
    toast.error(err instanceof Error ? err.message : `下载${moduleActions[entry.id].errorPrefix}失败，请重试`);
  }
}

async function toggleModule(entry: ModuleEntry, enabled: boolean) {
  if (switching[entry.id]) return;
  switching[entry.id] = true;
  try {
    await moduleActions[entry.id].setEnabled(enabled);
  } catch (err) {
    toast.error(err instanceof Error ? err.message : `切换 ${entry.displayName} 失败，请重试`);
  } finally {
    switching[entry.id] = false;
  }
}

async function removeModule(entry: ModuleEntry) {
  if (entry.busy || !entry.downloadable) return;
  const actions = moduleActions[entry.id];
  const confirmed = await confirmDialog.confirm(actions.removePrompt.message, actions.removePrompt.title, {
    confirmButtonText: "删除",
    cancelButtonText: "取消",
    type: "warning",
  }).then(() => true, () => false);
  if (!confirmed) return;
  removing[entry.id] = true;
  try {
    await actions.remove();
  } catch (err) {
    toast.error(err instanceof Error ? err.message : `删除${actions.errorPrefix}失败，请重试`);
  } finally {
    removing[entry.id] = false;
  }
}

watch(() => workbenchState.value?.downloading, (downloading, previous) => {
  if (previous && !downloading && workbenchInstalled.value) toast.success("Coda for Work 已下载");
});
watch(() => harnessState.value?.downloading, (downloading, previous) => {
  if (previous && !downloading && harnessInstalled.value) toast.success("Coda Harness 已下载");
});
watch(() => scienceState.value?.downloading, (downloading, previous) => {
  if (previous && !downloading && scienceInstalled.value) toast.success("Coda for Science 已下载");
});

onMounted(() => {
  if (isRemoteConnection) return;
  void refreshWorkbenchState().catch(() => {});
  void refreshHarnessState().catch(() => {});
  void refreshScienceState().catch(() => {});
});
</script>

<style scoped lang="scss">
// 采用无边界细卡列表（无多余细线），通过轻微底板与间距建立清晰分组。
.guideModules {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;
  -webkit-user-select: none;
  user-select: none;

  .moduleRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    min-width: 0;
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

    &.disabled {
      .moduleMark,
      .moduleInfo {
        opacity: 0.56;
      }
    }

    .moduleMark {
      display: grid;
      flex-shrink: 0;
      place-items: center;
      width: 36px;
      height: 36px;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);
      box-shadow: none;
    }

    .moduleInfo {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: var(--uiSpace4);
      min-width: 0;

      .moduleTitleLine {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: var(--uiSpace8);
      }

      strong {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 600;
        line-height: var(--uiLineBodySm);
      }

      .statusMeta {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }

      .moduleDesc {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: 1.55;
      }

      .moduleError {
        color: var(--uiDangerText);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }
    }

    .coreBadge {
      flex-shrink: 0;
      padding: var(--uiSpace4) var(--uiSpace10);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      line-height: var(--uiLineCaption);
    }

    .moduleControls {
      display: flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace8);
    }
  }
}
</style>
