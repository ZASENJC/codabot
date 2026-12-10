<template>
  <div class="about">
    <div class="brand">
      <h3 class="brandTitle">{{ appProductName }}</h3>
      <div class="brandMeta">
        <span v-if="currentVersion" class="brandVersion">v{{ currentVersion }}</span>
        <span class="settingTag">{{ currentStageLabel }}</span>
      </div>
    </div>

    <div v-if="isDesktop && !isRemoteConnection" class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">版本更新</div>
        <div v-if="snapshot?.hash" class="settingRowDesc">
          构建标识：<code dir="ltr">{{ snapshot.hash }}</code>
        </div>
      </div>
      <div class="settingRowControl">
        <selectBox :modelValue="updateSource" class="updateSourceSelect" aria-label="更新源" :disabled="working || !!snapshot?.updating || sourceSaving" @change="value => saveUpdateSource(String(value))">
          <template #prefix>
            <icon-brand-github v-if="updateSource === 'github'" :size="14" aria-hidden="true" />
            <icon-world v-else :size="14" aria-hidden="true" />
          </template>
          <selectOption label="自动选择" value="auto" />
          <selectOption label="官方源" value="official" />
          <selectOption label="GitHub" value="github" />
          <selectOption v-if="customUpdateUrl" label="自定义源" value="custom" />
        </selectBox>
        <dotBadge :hidden="!hasDesktopUpdate">
          <actionButton variant="ink" size="medium" :loading="checking" :disabled="sourceSaving" @click="openUpdate">
            {{ snapshot?.installFailure ? "查看更新失败原因" : snapshot?.updating || action === "download" || action === "apply" ? "查看更新进度" : hasDesktopUpdate ? "有新版本" : "检查更新" }}
          </actionButton>
        </dotBadge>
      </div>
      <div v-if="snapshot?.installFailure" class="installFailureNotice" role="alert">
        <strong>上次更新未成功</strong>
        <p>{{ snapshot.installFailure.message }}</p>
        <p>请从 GitHub 最新发布页下载完整安装包重新安装。</p>
        <actionButton v-if="snapshot.installFailure.downloadUrl" variant="secondary" size="medium" :href="snapshot.installFailure.downloadUrl" target="_blank" rel="noopener noreferrer">前往下载页</actionButton>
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
        <popoverPanel trigger="click" placement="top" title="QQ 扫码加入交流群" :width="264">
          <template #reference>
            <actionButton variant="secondary" size="medium">
              <icon-qrcode :size="14" aria-hidden="true" />
              <span>展示二维码</span>
            </actionButton>
          </template>
          <img class="qqCommunityQr" :src="qqCommunityQr" width="597" height="685" alt="Coda Bot QQ 交流群二维码，群号 1131025199" />
        </popoverPanel>
      </div>
    </div>

    <div class="settingBlock">
      <div class="settingSubTitle">字体与开源声明</div>
      <div class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">中文字体 · MiSans</div>
          <div class="settingRowDesc">
            本软件界面中文使用小米官方 MiSans 字体（全球免费商用），遵循《MiSans 字体知识产权许可协议》，保留官方原版字形文件且不作二次修改。
          </div>
        </div>
        <div class="settingRowControl">
          <span class="settingTag">MiSans 许可协议</span>
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">西文与数字字体 · Google Sans / Google Sans Flex</div>
          <div class="settingRowDesc">
            本软件界面西文与数字使用开源字体 Google Sans / Google Sans Flex，依据 SIL Open Font License 1.1 许可协议免费商用与分发。
          </div>
        </div>
        <div class="settingRowControl">
          <span class="settingTag">SIL OFL 1.1</span>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { translate } from "@coda/i18n/vue";

import { computed, onMounted, onBeforeUnmount, ref } from "vue";
import axios from "axios";
import { isDesktop, isRemoteConnection } from "@/lib/platform";
import { appProductName } from "@/lib/appProduct";
import { getVersionStageLabel } from "@/lib/versionStage";
import qqCommunityQr from "@/assets/qqCommunity.png";
import {
  IconBrandGithub,
  IconWorld,
  IconQrcode,
} from "@tabler/icons-vue";
import { saveSettings } from "@/stores/settings";
import actionButton from "@/components/ui/actionButton.vue";
import dotBadge from "@/components/ui/dotBadge.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import {
  desktopUpdateSource as updateSource,
  desktopUpdateCustomUrl as customUpdateUrl,
  desktopUpdateSnapshot as snapshot,
  desktopUpdateAction as action,
  desktopUpdateChecking,
  hasDesktopUpdate,
  openDesktopUpdateDialog,
  runDesktopUpdate,
} from "@/stores/desktopUpdate";

const clientBuild = ref<{ version: string; channel: string }>();
const currentVersion = computed(() => isDesktop && isRemoteConnection
  ? clientBuild.value?.version || "" : snapshot.value?.version || import.meta.env.appVersion);
const currentStageLabel = computed(() => translate(getVersionStageLabel(currentVersion.value, clientBuild.value?.channel || snapshot.value?.channel)));
const sourceSaving = ref(false);
const checking = computed(() => desktopUpdateChecking.value);
const working = computed(() => !!action.value);
const controller = new AbortController();

onMounted(async () => {
  if (!isDesktop) return;
  try {
    if (isRemoteConnection) {
      const { data } = await axios.get<{ data: { version: string; channel: string } }>("/api/desktop/update", { signal: controller.signal, timeout: 10000 });
      clientBuild.value = data.data;
      return;
    }
    await runDesktopUpdate("read", false, true);
  } catch {
    // ACT: 本机版本读取失败不阻塞关于页；远程页面的构建版本不冒充客户端版本。
  }
});
onBeforeUnmount(() => controller.abort());

function openUpdate() {
  if (sourceSaving.value) return;
  openDesktopUpdateDialog({ check: true });
}

async function saveUpdateSource(source: string) {
  if (isRemoteConnection) return;
  if (source === updateSource.value || sourceSaving.value || working.value || snapshot.value?.updating) return;
  if (source !== "auto" && source !== "official" && source !== "github" && (source !== "custom" || !customUpdateUrl.value)) return;
  sourceSaving.value = true;
  try {
    await saveSettings(() => ({ desktopUpdateSource: source }));
  } catch (error) {
    toast.error(getUpdateError(error));
  } finally {
    sourceSaving.value = false;
  }
}

function getUpdateError(error: unknown) {
  return axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : String(error);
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
    padding: var(--uiSpace4) 0 var(--uiSpace16);
    border-bottom: 1px solid var(--uiBorderSubtle);

    .brandTitle {
      margin: 0;
      color: var(--uiTextPrimary);
      font-family: var(--uiFontDisplayFamily);
      font-size: var(--uiFontHeading);
      font-weight: 600;
      line-height: var(--uiLineHeading);
      letter-spacing: -0.018em;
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
        background: var(--uiFocusPlate);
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
</style>
