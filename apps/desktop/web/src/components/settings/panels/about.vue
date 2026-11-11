<template>
  <div class="about">
    <div class="brand">
      <h3 class="brandTitle">Coda Bot</h3>
      <div class="brandMeta">
        <span v-if="currentVersion" class="brandVersion">v{{ currentVersion }}</span>
        <span class="settingTag">{{ currentStageLabel }}</span>
      </div>
    </div>

    <div v-if="isMobile || (isDesktop && !isRemoteConnection)" class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">版本更新</div>
        <div v-if="!isMobile && snapshot?.hash" class="settingRowDesc">
          构建标识：<code dir="ltr">{{ snapshot.hash }}</code>
        </div>
      </div>
      <div class="settingRowControl">
        <el-button v-if="isMobile" type="primary" :loading="mobileUpdateChecking" :aria-busy="mobileUpdateChecking" @click="openMobileUpdate(true)">检查更新</el-button>
        <template v-else>
          <el-select :modelValue="updateSource" class="updateSourceSelect" aria-label="更新源" :disabled="working || sourceSaving" @change="saveUpdateSource">
            <template #prefix>
              <icon-brand-github v-if="updateSource === 'github'" :size="14" aria-hidden="true" />
              <icon-world v-else :size="14" aria-hidden="true" />
            </template>
            <el-option label="自动选择" value="auto" />
            <el-option label="官方源" value="official" />
            <el-option label="GitHub" value="github" />
            <el-option v-if="customUpdateUrl" label="自定义源" value="custom" />
          </el-select>
          <el-badge isDot :hidden="!hasDesktopUpdate">
            <el-button type="primary" :loading="checking" :disabled="sourceSaving" @click="openUpdate">
              {{ snapshot?.installFailure ? "查看更新失败原因" : snapshot?.updateReady ? "更新已就绪" : snapshot?.updating || action === "download" ? "查看更新进度" : "检查更新" }}
            </el-button>
          </el-badge>
        </template>
      </div>
      <div v-if="!isMobile && snapshot?.installFailure" class="installFailureNotice" role="alert">
        <strong>上次更新未成功</strong>
        <p>{{ snapshot.installFailure.message }}</p>
        <p>请从 GitHub 最新发布页下载完整安装包重新安装。</p>
        <el-button v-if="snapshot.installFailure.downloadUrl" tag="a" :href="snapshot.installFailure.downloadUrl" target="_blank" rel="noopener noreferrer">前往下载页</el-button>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">QQ交流群</div>
        <div class="settingRowDesc">
          群号：<a class="qqCommunityLink" href="https://qm.qq.com/q/HK5GbsHDaK" target="_blank" rel="noopener noreferrer">1131025199</a>
        </div>
      </div>
      <div class="settingRowControl">
        <el-popover trigger="click" placement="top" title="QQ 扫码加入交流群" :width="264">
          <template #reference>
            <el-button :icon="IconQrcode">展示二维码</el-button>
          </template>
          <img class="qqCommunityQr" :src="qqCommunityQr" width="597" height="685" alt="Coda Bot QQ 交流群二维码，群号 1131025199" />
        </el-popover>
      </div>
    </div>

    <el-dialog v-model="resultVisible" width="420px" alignCenter appendToBody>
      <template #header="{ titleId, titleClass }">
        <span
          class="dialogBadge"
          :data-tone="updateError || snapshot?.installFailure ? 'warning' : !working && !snapshot?.updateAvailable ? 'success' : 'info'">
          <icon-refresh v-if="working" class="loadingIcon" aria-hidden="true" />
          <icon-alert-circle v-else-if="updateError || snapshot?.installFailure" aria-hidden="true" />
          <icon-arrow-up-circle v-else-if="snapshot?.updateAvailable" aria-hidden="true" />
          <icon-circle-check v-else aria-hidden="true" />
        </span>
        <span :id="titleId" :class="titleClass">{{ resultTitle }}</span>
        <span class="dialogSubtitle">版本更新</span>
      </template>
      <div class="updateResult" aria-live="polite" :aria-busy="working">
        <p class="dialogMessage">{{ resultMessage }}</p>
        <div
          v-if="!updateError && !snapshot?.installFailure && (action === 'download' || updateProgress || (snapshot?.updateReady && !updateInProgress))"
          class="updateProgress">
          <div v-if="updateInProgress" class="progressHeader">
            <span>{{ updateProgress?.phase === "preparing" ? "正在解压并校验更新包" : "下载进度" }}</span>
            <span v-if="updateProgress && (updateProgress.received > 0 || updateProgress.total)">
              {{ formatBytes(updateProgress.received) }}<template v-if="updateProgress.total"> / {{ formatBytes(updateProgress.total) }}</template>
            </span>
          </div>
          <el-progress
            v-if="updateProgress?.total || (!updateInProgress && snapshot?.updateReady)"
            :percentage="updatePercentage"
            :status="!updateInProgress && snapshot?.updateReady ? 'success' : undefined" />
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
      </div>
      <template #footer>
        <el-button @click="resultVisible = false">关闭</el-button>
        <el-button v-if="updateError && !snapshot?.installFailure && !updateInProgress" tag="a" :href="downloadPageUrl" target="_blank" rel="noopener noreferrer">前往下载页</el-button>
        <el-button v-if="snapshot?.installFailure?.downloadUrl" tag="a" type="primary" :href="snapshot.installFailure.downloadUrl" target="_blank" rel="noopener noreferrer">前往下载页</el-button>
        <el-button v-else-if="snapshot?.updating && !working" type="primary" @click="runUpdate('read')">重新读取状态</el-button>
        <el-button
          v-else-if="snapshot?.canUpdate && snapshot.updateAvailable"
          :type="snapshot.updateReady ? 'danger' : 'primary'"
          :loading="working"
          @click="runUpdate(snapshot.updateReady ? 'apply' : 'download')">
          {{ snapshot.updateReady ? "重启并更新" : "下载更新" }}
        </el-button>
        <el-button
          v-else-if="snapshot?.updateAvailable"
          tag="a"
          type="primary"
          :href="downloadPageUrl"
          target="_blank"
          rel="noopener noreferrer"
          @click="resultVisible = false">
          下载新版安装包
        </el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { translate, t } from "@coda/i18n/vue";

import { computed, onMounted, onBeforeUnmount, ref } from "vue";
import axios from "axios";
import { ElMessage } from "element-plus";
import { isMobile, isDesktop, isRemoteConnection } from "@/lib/platform";
import { getVersionStageLabel } from "@/lib/versionStage";
import qqCommunityQr from "@/assets/qqCommunity.png";
import {
  IconRefresh,
  IconBrandGithub,
  IconAlertCircle,
  IconArrowUpCircle,
  IconCircleCheck,
  IconArrowRight,
  IconWorld,
  IconQrcode,
} from "@tabler/icons-vue";
import { saveSettings } from "@/stores/settings";
import { mobileUpdateChecking, openMobileUpdate } from "@/lib/mobileUpdate";
import {
  desktopUpdateSource as updateSource,
  desktopUpdateCustomUrl as customUpdateUrl,
  desktopUpdateSnapshot as snapshot,
  desktopUpdateError as updateError,
  desktopUpdateAction as action,
  desktopUpdateChecking,
  hasDesktopUpdate,
  runDesktopUpdate,
} from "@/stores/desktopUpdate";

const downloadPageUrl = computed(() => snapshot.value?.installFailure?.downloadUrl || snapshot.value?.downloadUrl || "https://codabot.app/#download");
const clientBuild = ref<{ version: string; channel: string }>();
const currentVersion = computed(() => isDesktop && isRemoteConnection
  ? clientBuild.value?.version || "" : snapshot.value?.version || import.meta.env.appVersion);
const currentStageLabel = computed(() => translate(getVersionStageLabel(currentVersion.value, clientBuild.value?.channel || snapshot.value?.channel)));
const latestStageLabel = computed(() => translate(getVersionStageLabel(snapshot.value?.latestVersion, snapshot.value?.channel)));
const sourceSaving = ref(false);
const checking = computed(() => desktopUpdateChecking.value);
const working = computed(() => !!action.value);
const updateInProgress = computed(() => working.value || !!snapshot.value?.updating);
const updateProgress = computed(() => snapshot.value?.updateProgress);
const updatePercentage = computed(() => !updateInProgress.value && snapshot.value?.updateReady ? 100
  : updateProgress.value?.total ? Math.min(100, Math.floor(updateProgress.value.received / updateProgress.value.total * 100)) : 0);
const resultVisible = ref(false);
const controller = new AbortController();
const resultTitle = computed(() => {
  if (snapshot.value?.installFailure) return translate("上次更新未成功");
  if (updateError.value) return translate("更新未完成");
  if (checking.value) return translate("正在检查更新");
  if (action.value === "read") return translate("正在读取更新状态");
  if (action.value === "apply") return translate("正在重启并更新");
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
  if (working.value) return translate("正在下载并校验更新包，可以关闭此弹窗继续使用。");
  if (snapshot.value?.updateReady) return translate("点击“重启并更新”安装新版本，请先完成正在进行的任务。");
  if (!snapshot.value?.updateAvailable) return t`当前已是最新版本 v${currentVersion.value}` + ` · ${currentStageLabel.value}`;
  return snapshot.value.canUpdate ? translate("有新的版本可用，下载完成后可重启更新。") : translate("当前客户端不支持应用内更新，请下载安装包。");
});

onMounted(async () => {
  if (!isDesktop) return;
  try {
    if (isRemoteConnection) {
      const { data } = await axios.get<{ data: { version: string; channel: string } }>("/api/desktop/update", { signal: controller.signal, timeout: 10000 });
      clientBuild.value = data.data;
      return;
    }
    await runDesktopUpdate("read");
  } catch {
    // ACT: 本机版本读取失败不阻塞关于页；远程页面的构建版本不冒充客户端版本。
  }
});
onBeforeUnmount(() => controller.abort());

function openUpdate() {
  resultVisible.value = true;
  if (working.value || snapshot.value?.updateReady || snapshot.value?.installFailure) return;
  void runUpdate("check");
}

async function saveUpdateSource(source: string) {
  if (isRemoteConnection) return;
  if (source === updateSource.value || sourceSaving.value || working.value) return;
  if (source !== "auto" && source !== "official" && source !== "github" && (source !== "custom" || !customUpdateUrl.value)) return;
  sourceSaving.value = true;
  try {
    await saveSettings(() => ({ desktopUpdateSource: source }));
  } catch (error) {
    ElMessage.error(getUpdateError(error));
  } finally {
    sourceSaving.value = false;
  }
}

function getUpdateError(error: unknown) {
  return axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : String(error);
}

function formatBytes(bytes: number) {
  return bytes >= 1024 * 1024 ? `${(bytes / 1024 / 1024).toFixed(1)} MB` : `${(bytes / 1024).toFixed(1)} KB`;
}

async function runUpdate(nextAction: "read" | "check" | "download" | "apply") {
  if (working.value || sourceSaving.value) return;
  updateError.value = "";
  if (!isDesktop) {
    updateError.value = "请在桌面客户端中检查更新。";
    return;
  }
  try {
    await runDesktopUpdate(nextAction);
    if (snapshot.value?.channel === "dev") updateError.value = translate("此源码开发构建不提供更新检查，请使用桌面安装包。") + ` · ${currentStageLabel.value}`;
  } catch {
    // 错误与交接状态由全局 Store 保留，关闭面板不取消更新观察。
  }
}
</script>

<style lang="scss" scoped>
.about {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .brand {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    padding: 0 0 var(--uiSpace12);
    border-bottom: 1px solid var(--uiBorderSubtle);

    .brandTitle {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontHeading);
      font-weight: 600;
      line-height: var(--uiLineHeading);
    }

    .brandMeta {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: var(--uiSpace8);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      .brandVersion {
        font-variant-numeric: tabular-nums;
      }
    }
  }

  .updateSourceSelect {
    width: 132px;
  }

  .settingRowText {
    .qqCommunityLink {
      padding-inline: var(--uiSpace2);
      border-radius: var(--uiRadiusSm);
      color: var(--uiBrandText);
      font-variant-numeric: tabular-nums;
      text-decoration: none;

      &:hover {
        text-decoration: underline;
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTintStrong);
        text-decoration: underline;
      }
    }
  }

  .settingRowControl {
    a {
      text-decoration: none;
    }
  }

  .installFailureNotice {
    flex-basis: 100%;
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    strong {
      display: block;
      font-weight: 600;
    }

    p {
      margin: var(--uiSpace8) 0;
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }

    a {
      text-decoration: none;
    }
  }
}

.qqCommunityQr {
  display: block;
  width: 100%;
  height: auto;
  aspect-ratio: 597 / 685;
  border-radius: var(--uiRadiusSm);
}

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
