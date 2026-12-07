<template>
  <modalDialog v-model="visible" width="420px" alignCenter>
    <template #header="{ titleId, titleClass }">
      <span
        class="dialogBadge"
        :data-tone="updateError || snapshot?.installFailure ? 'warning' : !working && !snapshot?.updateAvailable ? 'success' : 'info'">
        <icon-refresh v-if="working || downloading" class="loadingIcon" aria-hidden="true" />
        <icon-alert-circle v-else-if="updateError || snapshot?.installFailure" aria-hidden="true" />
        <icon-arrow-up-circle v-else-if="snapshot?.updateAvailable" aria-hidden="true" />
        <icon-circle-check v-else aria-hidden="true" />
      </span>
      <span :id="titleId" :class="titleClass">{{ resultTitle }}</span>
      <span class="dialogSubtitle">版本更新</span>
    </template>
    <div class="updateResult" aria-live="polite" :aria-busy="working || downloading">
      <p class="dialogMessage">{{ resultMessage }}</p>
      <div
        v-if="!updateError && !snapshot?.installFailure && (action === 'download' || updateProgress || (snapshot?.updateReady && !updateInProgress))"
        class="updateProgress">
        <div v-if="updateInProgress" class="progressHeader">
          <span>{{ progressLabel }}</span>
          <span v-if="updateProgress && (updateProgress.received > 0 || updateProgress.total)">
            {{ formatBytes(updateProgress.received) }}<template v-if="updateProgress.total"> / {{ formatBytes(updateProgress.total) }}</template>
          </span>
        </div>
        <progressBar
          v-if="updateProgress?.total || (!updateInProgress && snapshot?.updateReady)"
          :percentage="updatePercentage"
          :status="!updateInProgress && snapshot?.updateReady ? 'success' : undefined"
          aria-label="更新进度" />
      </div>
      <div v-if="!checking && !updateError && snapshot?.updateAvailable" class="releaseInfo">
        <div class="versionComparison">
          <div class="versionItem">
            <span>当前版本</span>
            <strong>v{{ currentVersion }}</strong>
            <span class="settingTag">{{ currentStageLabel }}</span>
          </div>
          <icon-arrow-right class="versionArrow" :size="18" aria-hidden="true" />
          <div class="versionItem latestVersion">
            <span>最新版本</span>
            <strong>v{{ snapshot.latestVersion }}</strong>
            <span class="settingTag">{{ latestStageLabel }}</span>
          </div>
        </div>
        <div v-if="snapshot.latestHash" class="releaseMeta">
          <code :title="snapshot.latestHash">{{ snapshot.latestHash }}</code>
        </div>
      </div>
      <section v-if="!checking && !updateError && snapshot?.updateAvailable && snapshot.releaseNotes" class="releaseNotes" aria-label="更新内容">
        <messageMarkdown :content="snapshot.releaseNotes" />
      </section>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="visible = false">{{ readyToRestart ? "稍后" : "关闭" }}</actionButton>
      <actionButton v-if="updateError && !snapshot?.installFailure && !updateInProgress" variant="secondary" size="medium" compactTouch :href="downloadPageUrl" target="_blank" rel="noopener noreferrer">前往下载页</actionButton>
      <actionButton v-if="snapshot?.installFailure?.downloadUrl" variant="brand" size="medium" compactTouch :href="snapshot.installFailure.downloadUrl" target="_blank" rel="noopener noreferrer">前往下载页</actionButton>
      <actionButton v-else-if="snapshot?.updating && !working && !downloading" variant="ink" size="medium" compactTouch @click="triggerUpdateAction('read')">重新读取状态</actionButton>
      <actionButton
        v-else-if="snapshot?.canUpdate && snapshot.updateAvailable && !downloading"
        :variant="snapshot.updateReady ? 'danger' : 'brand'"
        size="medium"
        compactTouch
        :loading="working"
        :disabled="readyToRestart && busy"
        @click="triggerUpdateAction(snapshot.updateReady ? 'apply' : 'download')">
        <icon-refresh v-if="snapshot.updateReady && !working" :size="16" aria-hidden="true" />
        {{ snapshot.updateReady ? "重启并更新" : "下载更新" }}
      </actionButton>
      <actionButton
        v-else-if="snapshot?.updateAvailable"
        variant="brand"
        size="medium"
        compactTouch
        :href="downloadPageUrl"
        target="_blank"
        rel="noopener noreferrer"
        @click="visible = false">
        下载新版安装包
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { translate, t } from "@coda/i18n/vue";
import { computed, defineAsyncComponent } from "vue";
import {
  IconAlertCircle,
  IconArrowRight,
  IconArrowUpCircle,
  IconCircleCheck,
  IconRefresh,
} from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import progressBar from "@/components/ui/progressBar.vue";
import { isStandaloneApp } from "@/lib/appProduct";
import { getVersionStageLabel } from "@/lib/versionStage";
import {
  desktopUpdateAction as action,
  desktopUpdateChecking,
  desktopUpdateError as updateError,
  desktopUpdateSnapshot as snapshot,
  triggerDesktopUpdateAction,
} from "@/stores/desktopUpdate";

const visible = defineModel<boolean>({ default: false });
// Coda 正在回复时先不重启：重启会停止进行中的回复。
const { busy = false } = defineProps<{ busy?: boolean }>();
const messageMarkdown = defineAsyncComponent(() => import("@/components/messageMarkdown.vue"));

const downloadPageUrl = computed(() => snapshot.value?.installFailure?.downloadUrl || snapshot.value?.downloadUrl || "https://codabot.app/#download");
const currentVersion = computed(() => snapshot.value?.version || import.meta.env.appVersion);
const currentStageLabel = computed(() => translate(getVersionStageLabel(currentVersion.value, snapshot.value?.channel)));
const latestStageLabel = computed(() => translate(getVersionStageLabel(snapshot.value?.latestVersion, snapshot.value?.channel)));
const checking = computed(() => desktopUpdateChecking.value);
const working = computed(() => !!action.value);
const updateInProgress = computed(() => working.value || !!snapshot.value?.updating);
const updateProgress = computed(() => snapshot.value?.updateProgress);
const progressLabel = computed(() => {
  const phase = updateProgress.value?.phase;
  return phase === "preparing" ? "正在解压并校验更新包" : phase === "modules" ? "正在下载模块更新" : "下载进度";
});
// 前台点击下载或后台静默下载进行中（后者只有快照里的下载进度）。
const downloading = computed(() => action.value === "download" || (!!snapshot.value?.updating && !!updateProgress.value));
const readyToRestart = computed(() => !working.value && !updateError.value && !snapshot.value?.installFailure
  && !snapshot.value?.updating && !!snapshot.value?.canUpdate && !!snapshot.value?.updateReady);
const updatePercentage = computed(() => !updateInProgress.value && snapshot.value?.updateReady ? 100
  : updateProgress.value?.total ? Math.min(100, Math.floor((updateProgress.value.received / updateProgress.value.total) * 100)) : 0);

const resultTitle = computed(() => {
  if (snapshot.value?.installFailure) return translate("上次更新未成功");
  if (updateError.value) return translate("更新未完成");
  if (checking.value) return translate("正在检查更新");
  if (action.value === "read") return translate("正在读取更新状态");
  if (action.value === "apply") return translate("正在重启并更新");
  if (downloading.value) return translate("正在下载更新");
  if (working.value) return translate("正在准备更新");
  if (snapshot.value?.updateReady) return translate("更新已准备完成");
  return snapshot.value?.updateAvailable ? translate("发现新版本") : translate("暂无更新");
});

const resultMessage = computed(() => {
  if (snapshot.value?.installFailure) return snapshot.value.installFailure.message;
  if (updateError.value) return updateError.value;
  if (checking.value) return translate("正在获取最新版本信息…");
  if (action.value === "read") return translate("正在确认客户端的更新状态，请稍候…");
  if (action.value === "apply") return translate("客户端即将关闭，更新完成后会自动重新打开。");
  if (working.value || downloading.value) return translate("正在下载并校验更新包，可以关闭此弹窗继续使用。");
  if (snapshot.value?.updateReady) {
    const message = isStandaloneApp
      ? translate("重启后即可使用新版本，你的对话记录、工程和设置都会原样保留。暂不重启的话，完全退出后再次打开应用时通常会自动完成更新。")
      : translate("重启后即可使用新版本，你的 Coda、对话记录、工程和设置都会原样保留。暂不重启的话，完全退出后再次打开应用时通常会自动完成更新。");
    return busy ? `${message}\n${translate("Coda 正在回复，等回复结束后再重启。")}` : message;
  }
  if (!snapshot.value?.updateAvailable) return t`当前已是最新版本 v${currentVersion.value}` + ` · ${currentStageLabel.value}`;
  return snapshot.value.canUpdate ? translate("有新的版本可用，下载完成后可重启更新。") : translate("当前客户端不支持应用内更新，请下载安装包。");
});

function formatBytes(bytes: number): string {
  return bytes >= 1024 * 1024 ? `${(bytes / 1024 / 1024).toFixed(1)} MB` : `${(bytes / 1024).toFixed(1)} KB`;
}

function triggerUpdateAction(nextAction: "read" | "check" | "download" | "apply") {
  void triggerDesktopUpdateAction(nextAction);
}
</script>

<style lang="scss" scoped>
.loadingIcon {
  animation: spin 1.2s linear infinite;
}

.updateResult {
  .dialogMessage {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .updateProgress {
    margin-top: var(--uiSpace16);

    .progressHeader {
      display: flex;
      justify-content: space-between;
      flex-wrap: wrap;
      gap: var(--uiSpace8);
      margin-bottom: var(--uiSpace8);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
    }
  }

  .releaseInfo {
    margin-top: var(--uiSpace16);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .versionComparison {
      display: flex;
      align-items: center;
      gap: var(--uiSpace16);

      .versionItem {
        display: flex;
        flex: 1;
        flex-direction: column;
        align-items: flex-start;
        gap: var(--uiSpace8);
        min-width: 0;

        span {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
        }

        strong {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontTitle);
          font-weight: 600;
          line-height: var(--uiLineTitle);
          font-variant-numeric: tabular-nums;
          overflow-wrap: anywhere;
        }

        &.latestVersion strong {
          color: var(--uiBrandText);
        }
      }

      .versionArrow {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
      }
    }

    .releaseMeta {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: var(--uiSpace8);
      margin-top: var(--uiSpace12);
      padding-top: var(--uiSpace12);
      border-top: 1px solid var(--uiBorderSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);

      code {
        overflow-wrap: anywhere;
      }
    }
  }

  // 与 updateBox 一致：不另设内层滚动容器，由 modalDialogBody 统一单滚动条滚动。
  .releaseNotes {
    margin-top: var(--uiSpace12);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    font-size: var(--uiFontBodySm);
    overflow-wrap: anywhere;

    :deep(.messageMarkdown) {
      h1, h2, h3, h4 {
        font-size: var(--uiFontBody);
        line-height: 1.6;
      }

      a {
        overflow-wrap: anywhere;
      }

      img {
        max-width: 100%;
      }
    }
  }
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .loadingIcon {
    animation: none;
  }
}
</style>
