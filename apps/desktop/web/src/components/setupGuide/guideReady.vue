<template>
  <div class="guideReady">
    <!-- 区段 1：账号登录指引与离线供应商接入 -->
    <div class="readyGrid">
      <section v-if="hostCapabilities.desktopAccount" class="readyItem">
        <div class="itemHead">
          <span class="itemIcon"><icon-user-circle :size="20" aria-hidden="true" /></span>
          <div class="itemTitleGroup">
            <strong>登录 Coda 账号</strong>
            <span v-if="account.signedIn" class="statusTag okTag">
              <icon-circle-check-filled :size="13" aria-hidden="true" />
              <span>已登录 {{ account.user?.username || "当前账号" }}</span>
            </span>
            <span v-else class="statusTag">推荐 · 开箱即用</span>
          </div>
        </div>
        <p class="itemDesc">OIDC 一键登录，启用云端模型路由与跨设备接力。</p>
        <div class="itemActions">
          <actionButton
            :variant="account.signedIn ? 'secondary' : 'ink'"
            size="medium"
            compactTouch
            @click="accountVisible = true">
            <icon-login v-if="!account.signedIn" :size="16" aria-hidden="true" />
            <span>{{ account.signedIn ? "管理账号" : "前往登录" }}</span>
          </actionButton>
        </div>
      </section>

      <section class="readyItem">
        <div class="itemHead">
          <span class="itemIcon"><icon-server-2 :size="20" aria-hidden="true" /></span>
          <div class="itemTitleGroup">
            <strong>接入自有模型供应商</strong>
            <span v-if="providerCount > 0" class="statusTag okTag">
              <icon-circle-check-filled :size="13" aria-hidden="true" />
              <span>已配置 {{ providerCount }} 个</span>
            </span>
            <span v-else class="statusTag">可选 · 离线钥匙串</span>
          </div>
        </div>
        <p class="itemDesc">配置 OpenAI、Anthropic、Ollama 等接口，Key 存本机钥匙串。</p>
        <div class="itemActions">
          <actionButton variant="secondary" size="medium" compactTouch @click="providersVisible = true">
            <icon-server-2 :size="16" aria-hidden="true" />
            <span>配置供应商</span>
          </actionButton>
        </div>
      </section>
    </div>

    <!-- 区段 2：开源点 Star 与交流群跳转 -->
    <div class="communityBar">
      <div class="communityText">
        <strong>加入社区，追踪更新</strong>
        <span>欢迎点 Star 或进群交流建议</span>
      </div>
      <div class="communityActions">
        <actionButton
          variant="secondary"
          size="medium"
          compactTouch
          :href="githubRepoUrl"
          target="_blank"
          rel="noopener noreferrer"
          @click.prevent="openExternalLink(githubRepoUrl, 'GitHub 仓库地址')">
          <icon-brand-github :size="16" aria-hidden="true" />
          <span>GitHub 点 Star</span>
          <icon-star :size="14" class="starIcon" aria-hidden="true" />
        </actionButton>

        <popoverPanel trigger="click" placement="top" title="QQ 扫码加入交流群" :width="264">
          <template #reference>
            <actionButton variant="secondary" size="medium" compactTouch>
              <icon-brand-qq :size="16" aria-hidden="true" />
              <span>QQ 交流群</span>
              <icon-qrcode :size="14" aria-hidden="true" />
            </actionButton>
          </template>
          <div class="qrPopoverBody">
            <img
              class="communityQrImg"
              :src="qqCommunityQr"
              width="597"
              height="685"
              alt="Coda Bot QQ 交流群二维码，群号 1131025199" />
            <div class="qrMeta">
              <span>群号：1131025199</span>
              <actionButton
                variant="ink"
                size="small"
                compactTouch
                :href="qqGroupUrl"
                target="_blank"
                rel="noopener noreferrer"
                @click.prevent="openExternalLink(qqGroupUrl, 'QQ 交流群链接')">
                <span>直接加群</span>
                <icon-external-link :size="13" aria-hidden="true" />
              </actionButton>
            </div>
          </div>
        </popoverPanel>
      </div>
    </div>

    <!-- 就地登录弹窗（复用设置内真实账号面板） -->
    <modalDialog v-if="hostCapabilities.desktopAccount" v-model="accountVisible" class="accountLoginDialog" width="440px" alignCenter>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="brand"><icon-user-circle aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">登录 Coda 账号</span>
      </template>
      <accountPanel v-if="accountVisible" offlineEntry @authenticated="onAuthenticated" @openProviders="switchToProviders" />
    </modalDialog>

    <!-- 就地供应商配置弹窗（复用设置内真实供应商面板） -->
    <modalDialog v-model="providersVisible" class="workDialog" width="660px" alignCenter>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-server-2 aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">自定义模型供应商</span>
      </template>
      <providersPanel v-if="providersVisible" />
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { defineAsyncComponent, onBeforeUnmount, onMounted, ref } from "vue";
import {
  IconBrandGithub,
  IconBrandQq,
  IconCircleCheckFilled,
  IconExternalLink,
  IconLogin,
  IconQrcode,
  IconServer2,
  IconStar,
  IconUserCircle,
} from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import { toast } from "@/components/ui/toast";
import qqCommunityQr from "@/assets/qqCommunity.png";
import { writeClipboardText } from "@/lib/clipboard";
import { peekDesktopAccount, readAccount, selectedSite, type DesktopAccount } from "@/lib/cloudClient";
import { hostCapabilities } from "@/lib/host";
import { isLinuxWindow } from "@/lib/platform";

const accountPanel = defineAsyncComponent(() => import("@/components/settings/panels/account.vue"));
const providersPanel = defineAsyncComponent(() => import("@/components/settings/panels/providers.vue"));

const githubRepoUrl = "https://github.com/ZASENJC/codabot";
const qqGroupUrl = "https://qm.qq.com/q/HK5GbsHDaK";

async function openExternalLink(url: string, label: string) {
  const opened = window.open(url, "_blank");
  if (opened) {
    opened.opener = null;
    return;
  }
  if ("__TAURI_INTERNALS__" in window) return;
  try {
    await (isLinuxWindow ? writeClipboardText(url) : navigator.clipboard?.writeText(url));
    toast.info(`已复制${label}，请在浏览器中粘贴打开`);
  } catch {
    toast.info(`请在浏览器中打开：${url}`);
  }
}

const accountVisible = ref(false);
const providersVisible = ref(false);
const account = ref<DesktopAccount>(peekDesktopAccount() ?? { enabled: false, signedIn: false });
const providerCount = ref(0);

async function refreshAccount() {
  if (!hostCapabilities.desktopAccount) return;
  try {
    account.value = await readAccount(selectedSite());
  } catch {
    const latest = peekDesktopAccount();
    if (latest) account.value = latest;
  }
}

async function refreshProviders() {
  try {
    const res = await fetch(clientApi.desktopProvidersList.path, {
      method: "GET",
      headers: {
        "Content-Type": "application/json",
        "x-coda-desktop": "1",
        "x-coda-workspace": "1",
      },
    });
    const json = await res.json().catch(() => null);
    if (res.ok && json?.code === 200 && Array.isArray(json.data)) {
      providerCount.value = json.data.length;
    }
  } catch { /* 静默保留上次计数 */ }
}

function onAuthenticated() {
  accountVisible.value = false;
  void refreshAccount();
}

function switchToProviders() {
  accountVisible.value = false;
  providersVisible.value = true;
}

function handleAccountChanged() {
  void refreshAccount();
}

function handleProvidersUpdated() {
  void refreshProviders();
}

onMounted(() => {
  void refreshAccount();
  void refreshProviders();
  window.addEventListener("coda:account-authenticated", handleAccountChanged);
  window.addEventListener("coda:providers-updated", handleProvidersUpdated);
});

onBeforeUnmount(() => {
  window.removeEventListener("coda:account-authenticated", handleAccountChanged);
  window.removeEventListener("coda:providers-updated", handleProvidersUpdated);
});
</script>

<style scoped lang="scss">
.guideReady {
  display: flex;
  flex-direction: column;
  width: 100%;
  min-width: 0;

  .readyGrid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: var(--uiSpace16);
  }

  .readyItem {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    min-width: 0;
    padding: var(--uiSpace20);
    border-radius: var(--uiRadiusMd);
    background: color-mix(in oklch, var(--uiBgSurface) 68%, transparent);
    box-shadow: none;

    .itemHead {
      display: flex;
      align-items: center;
      gap: var(--uiSpace10);
      -webkit-user-select: none;
      user-select: none;
    }

    .itemIcon {
      display: grid;
      flex-shrink: 0;
      place-items: center;
      width: 34px;
      height: 34px;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);
      box-shadow: none;
      color: var(--uiTextPrimary);
    }

    .itemTitleGroup {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;

      strong {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBody);
        font-weight: 600;
        line-height: var(--uiLineBody);
      }
    }

    .statusTag {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      &.okTag {
        color: var(--uiSuccessText);
        svg { color: var(--uiSuccessIcon); }
      }
    }

    .itemDesc {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: 1.65;
    }

    .itemActions {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      margin-top: auto;
      padding-top: var(--uiSpace8);
    }
  }

  .communityBar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12) var(--uiSpace20);
    margin-top: var(--uiSpace24);
    padding: 0;

    .communityText {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      min-width: 0;

      strong {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 600;
        line-height: var(--uiLineBodySm);
        -webkit-user-select: none;
        user-select: none;
      }

      span {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: 1.6;
      }
    }

    .communityActions {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);
    }

    .starIcon {
      color: var(--uiBrand);
    }
  }
}

.qrPopoverBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);

  .communityQrImg {
    display: block;
    width: 100%;
    height: auto;
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgFixedWhite);
  }

  .qrMeta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}
</style>
