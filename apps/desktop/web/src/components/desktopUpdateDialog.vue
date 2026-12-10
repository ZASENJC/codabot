<template>
  <modalDialog v-model="visible" width="420px" alignCenter>
    <template #header="{ titleId, titleClass }">
      <button
        v-if="showRefreshButton"
        type="button"
        class="dialogRefreshButton"
        :disabled="refreshDisabled"
        :aria-label="checking ? '正在检查更新' : '刷新版本信息'"
        :title="checking ? '正在检查更新' : '刷新版本信息'"
        @click="triggerUpdateAction('check')">
        <icon-refresh :size="16" :class="{ loadingIcon: checking }" aria-hidden="true" />
      </button>
      <span class="dialogBadge" :data-tone="badgeTone">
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
      <div v-if="hasCheckFailureWithReady" class="checkFailureNotice" role="alert">
        <span>检查最新版本失败：{{ updateError }}</span>
      </div>
      <div v-if="showReleaseInfo && snapshot" class="releaseInfo">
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
      <section v-if="showReleaseInfo && snapshot?.releaseNotes" class="releaseNotes" aria-label="更新内容">
        <messageMarkdown :content="snapshot.releaseNotes" />
      </section>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="visible = false">{{ readyToRestart ? "稍后" : "关闭" }}</actionButton>
      <actionButton
        v-if="updateError && !snapshot?.installFailure && !updateInProgress && !hasCheckFailureWithReady"
        variant="secondary"
        size="medium"
        compactTouch
        :href="downloadPageUrl"
        target="_blank"
        rel="noopener noreferrer">
        前往下载页
      </actionButton>
      <actionButton v-if="snapshot?.installFailure?.downloadUrl" variant="brand" size="medium" compactTouch :href="snapshot.installFailure.downloadUrl" target="_blank" rel="noopener noreferrer">前往下载页</actionButton>
      <div
        v-else-if="downloading"
        class="downloadProgressButton"
        :class="{ indeterminate: !hasKnownProgress }"
        role="progressbar"
        aria-valuemin="0"
        aria-valuemax="100"
        :aria-valuenow="hasKnownProgress ? updatePercentage : undefined"
        :aria-valuetext="downloadProgressText"
        aria-label="更新下载进度">
        <span v-if="!hasKnownProgress" class="progressIndeterminateBar" aria-hidden="true" />
        <span class="progressLabelBase"><span>{{ downloadProgressText }}</span></span>
        <span
          v-if="hasKnownProgress"
          class="progressFillLayer"
          :style="{ clipPath: `inset(0 ${100 - updatePercentage}% 0 0)` }"
          aria-hidden="true">
          <span class="progressLabelFilled"><span>{{ downloadProgressText }}</span></span>
        </span>
      </div>
      <template v-else-if="checking || action === 'read'" />
      <actionButton v-else-if="action === 'apply'" variant="danger" size="medium" compactTouch loading>正在重启并更新</actionButton>
      <actionButton v-else-if="snapshot?.updating && !working" variant="ink" size="medium" compactTouch @click="triggerUpdateAction('read')">重新读取状态</actionButton>
      <actionButton
        v-else-if="snapshot?.canUpdate && snapshot.updateAvailable && (!updateError || snapshot.updateReady)"
        :variant="snapshot.updateReady ? 'danger' : 'brand'"
        size="medium"
        compactTouch
        :loading="working"
        :disabled="snapshot.updateReady && busy"
        @click="triggerUpdateAction(snapshot.updateReady ? 'apply' : 'download')">
        <icon-refresh v-if="snapshot.updateReady && !working" :size="16" aria-hidden="true" />
        {{ snapshot.updateReady ? "重启并更新" : "下载更新" }}
      </actionButton>
      <actionButton
        v-else-if="snapshot?.updateAvailable && !snapshot.canUpdate && !updateError"
        variant="brand"
        size="medium"
        compactTouch
        :href="downloadPageUrl"
        target="_blank"
        rel="noopener noreferrer"
        @click="visible = false">
        下载新版安装包
      </actionButton>
      <actionButton v-else-if="updateError && !updateInProgress && snapshot?.channel !== 'dev'" variant="ink" size="medium" compactTouch @click="triggerUpdateAction('check')">重新检查</actionButton>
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
import { isStandaloneApp } from "@/lib/appProduct";
import { isDesktop, isRemoteConnection } from "@/lib/platform";
import { getVersionStageLabel } from "@/lib/versionStage";
import {
  desktopUpdateAction as action,
  desktopUpdateChecking,
  desktopUpdateError as updateError,
  desktopUpdateErrorSource as updateErrorSource,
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
// 前台点击下载，或后台/重载恢复观察下载且未出错超时时展示下载进度条。
const downloading = computed(() => action.value === "download"
  || (!updateError.value && !!snapshot.value?.updating && !!updateProgress.value));
const showRefreshButton = computed(() => isDesktop && !isRemoteConnection && snapshot.value?.channel !== "dev" && !snapshot.value?.installFailure);
const refreshDisabled = computed(() => updateInProgress.value);
// 离线或远端不可达导致“检查最新版”失败，但本地仍保留已校验的待重启包：保留安装能力并展示检查失败提示。
const hasCheckFailureWithReady = computed(() => !!updateError.value && updateErrorSource.value === "check"
  && !snapshot.value?.installFailure && !working.value && !downloading.value && !snapshot.value?.updating
  && !!snapshot.value?.canUpdate && !!snapshot.value?.updateReady);
const readyToRestart = computed(() => !working.value && !snapshot.value?.installFailure
  && !snapshot.value?.updating && !!snapshot.value?.canUpdate && !!snapshot.value?.updateReady
  && (!updateError.value || hasCheckFailureWithReady.value));
const showReleaseInfo = computed(() => !checking.value && !snapshot.value?.installFailure
  && !!snapshot.value?.updateAvailable && (!updateError.value || hasCheckFailureWithReady.value));
const hasKnownProgress = computed(() => updateProgress.value?.phase !== "preparing"
  && !!updateProgress.value?.total && updateProgress.value.total > 0);
const updatePercentage = computed(() => hasKnownProgress.value && updateProgress.value?.total
  ? Math.min(100, Math.floor((updateProgress.value.received / updateProgress.value.total) * 100)) : 0);
const badgeTone = computed(() => {
  if (working.value || downloading.value) return "info";
  if (updateError.value || snapshot.value?.installFailure) return "warning";
  return snapshot.value?.updateAvailable ? "info" : "success";
});
const downloadProgressText = computed(() => {
  const progress = updateProgress.value;
  if (progress?.phase === "preparing") return translate("正在解压并校验更新包…");
  if (progress?.phase === "modules") {
    return hasKnownProgress.value
      ? `${translate("正在下载模块更新")} ${updatePercentage.value}%`
      : translate("正在下载模块更新…");
  }
  if (hasKnownProgress.value && progress?.total) {
    return `${translate("正在下载更新")} ${updatePercentage.value}% · ${formatBytes(progress.received)} / ${formatBytes(progress.total)}`;
  }
  if (progress && progress.received > 0) {
    return `${translate("正在下载更新")} · ${formatBytes(progress.received)}`;
  }
  return translate("正在下载更新…");
});

const resultTitle = computed(() => {
  if (snapshot.value?.installFailure) return translate("上次更新未成功");
  if (checking.value) return translate("正在检查更新");
  if (action.value === "apply") return translate("正在重启并更新");
  if (downloading.value) return translate("正在下载更新");
  if (action.value === "read") return translate("正在读取更新状态");
  if (working.value) return translate("正在准备更新");
  if (hasCheckFailureWithReady.value) return translate("更新已准备完成");
  if (updateError.value) return translate("更新未完成");
  if (snapshot.value?.updateReady) return translate("更新已准备完成");
  return snapshot.value?.updateAvailable ? translate("发现新版本") : translate("暂无更新");
});

const resultMessage = computed(() => {
  if (snapshot.value?.installFailure) return snapshot.value.installFailure.message;
  if (checking.value) return translate("正在获取最新版本信息…");
  if (action.value === "apply") return translate("客户端即将关闭，更新完成后会自动重新打开。");
  if (working.value || downloading.value) {
    return action.value === "read" && !downloading.value
      ? translate("正在确认客户端的更新状态，请稍候…")
      : translate("正在下载并校验更新包，可以关闭此弹窗继续使用。");
  }
  if (updateError.value && !hasCheckFailureWithReady.value) return updateError.value;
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
@use "./ui/interaction" as *;

.dialogRefreshButton {
  position: absolute;
  top: 18px;
  left: 18px;
  display: grid;
  place-items: center;
  width: var(--uiControlSm);
  height: var(--uiControlSm);
  padding: 0;
  border: none;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;
  touch-action: manipulation;
  transition: color var(--uiDurationFast) var(--uiEaseStandard);

  @include stateLayer;

  &:hover:not(:disabled),
  &:focus-visible {
    outline: none;
    color: var(--uiTextPrimary);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  @media (max-width: 640px), (hover: none) and (pointer: coarse) {
    &::before {
      content: "";
      position: absolute;
      top: 50%;
      left: 50%;
      width: 44px;
      height: 44px;
      transform: translate(-50%, -50%);
    }
  }
}

.loadingIcon {
  animation: spin 1.2s linear infinite;
}

.downloadProgressButton {
  position: relative;
  width: 100%;
  height: var(--uiControlLg);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandContainer);
  overflow: hidden;
  font-size: var(--uiFontBody);
  font-weight: 500;
  line-height: var(--uiLineBody);
  font-variant-numeric: tabular-nums;
  -webkit-user-select: none;
  user-select: none;

  .progressIndeterminateBar {
    position: absolute;
    inset: 0 auto 0 0;
    z-index: 0;
    width: 36%;
    border-radius: inherit;
    background: color-mix(in srgb, var(--uiBrand) 22%, transparent);
    animation: downloadProgressSlide var(--uiDurationPulse) var(--uiEaseInOut) infinite;
  }

  .progressLabelBase,
  .progressLabelFilled {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    padding: 0 var(--uiSpace16);
    box-sizing: border-box;

    > span {
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  .progressLabelBase {
    position: relative;
    z-index: 1;
    color: var(--uiOnBrandContainer);
  }

  .progressFillLayer {
    position: absolute;
    inset: 0;
    z-index: 2;
    border-radius: inherit;
    background: var(--uiBrandFill);
    transition: clip-path var(--uiDurationSpringGentle) var(--uiSpringGentle);
  }

  .progressLabelFilled {
    color: var(--uiTextOnBrand);
  }
}

.updateResult {
  .dialogMessage {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .checkFailureNotice {
    margin-top: var(--uiSpace12);
    padding: var(--uiSpace10) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    overflow-wrap: anywhere;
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

@keyframes downloadProgressSlide {
  0% {
    transform: translateX(-100%);
  }

  100% {
    transform: translateX(278%);
  }
}

@media (prefers-reduced-motion: reduce) {
  .dialogRefreshButton {
    transition: none;
  }

  .loadingIcon {
    animation: none;
  }

  .downloadProgressButton {
    .progressIndeterminateBar {
      left: 32%;
      animation: none;
    }

    .progressFillLayer {
      transition: none;
    }
  }
}
</style>
