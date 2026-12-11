<template>
  <button
    v-if="hasDesktopUpdate"
    type="button"
    class="updateButton floatButton"
    :aria-label="updateButtonTitle"
    :title="updateButtonTitle"
    aria-haspopup="dialog"
    :aria-busy="updatingDesktop"
    @click="openUpdateDialog">
    <icon-cloud-download :size="20" aria-hidden="true" />
  </button>
  <popoverPanel v-model:visible="open" trigger="click" placement="top-start" :width="156" :offset="8" :popperStyle="{ padding: 'var(--uiSpace6)' }" popperClass="userMenuPopper" panelLabel="用户菜单" @show="onMenuShow" @hide="onMenuHide">
    <template #reference>
      <button ref="userTriggerRef" type="button" class="userButton floatButton" :aria-label="buttonLabel" :title="buttonLabel">
        <img v-if="showCustomAvatar" class="userAvatarImg" :src="avatarUrl!" alt="" @error="clearBrokenAccountAvatar(avatarUrl)" />
        <span v-else-if="initial" aria-hidden="true">{{ initial }}</span>
        <icon-user v-else :size="20" aria-hidden="true" />
      </button>
    </template>
    <nav ref="menuElement" class="userMenu" :class="{ keyboardNav }" aria-label="用户菜单" @keydown="onMenuKeydown" @pointermove="onMenuPointerMove">
      <component
        :is="entitlement?.rechargeUrl ? 'a' : 'div'"
        v-if="showQuota"
        class="menuRow"
        :class="{ plain: !entitlement?.rechargeUrl }"
        :href="entitlement?.rechargeUrl || undefined"
        :target="entitlement?.rechargeUrl ? '_blank' : undefined"
        :rel="entitlement?.rechargeUrl ? 'noopener noreferrer' : undefined"
        :title="quotaTitle"
        :aria-label="quotaTitle"
        @click="open = false">
        <icon-gauge :size="18" aria-hidden="true" />
        <span class="rowLabel">{{ userName || "积分" }}</span>
        <span class="rowValue" :class="{ quotaWindow: quotaNumber }" :aria-busy="quotaLoading">
          <span v-if="quotaNumber" class="quotaText">{{ quotaNumber }}</span>
          <template v-else>{{ quotaText }}</template>
        </span>
        <icon-chevron-right v-if="entitlement?.rechargeUrl" class="rowArrow" :size="16" aria-hidden="true" />
      </component>
      <button v-if="canConnect" type="button" class="menuRow" :title="hostCapabilities.deviceConnection ? mobileConnectionLabel : undefined" @click="openConnect">
        <icon-devices :size="18" aria-hidden="true" />
        <span class="rowLabel">{{ isWeb ? "接力" : "互联" }}</span>
        <span v-if="connected" class="rowDot connected" aria-label="已连接" />
      </button>
      <div class="submenuHost" @pointerenter="hoverOpen('support')" @pointerleave="hoverClose('support')">
        <button type="button" class="menuRow" :class="{ hovered: flyout.includes('support') }" aria-haspopup="true" :aria-expanded="flyout.includes('support')" @click="toggleFlyout('support')">
          <icon-book :size="18" aria-hidden="true" />
          <span class="rowLabel">支持</span>
          <icon-chevron-right class="rowArrow" :size="16" aria-hidden="true" />
        </button>
        <div v-if="flyout.includes('support')" class="flyout" role="group" aria-label="支持">
          <div class="submenuHost" @pointerenter="hoverOpen('community')" @pointerleave="hoverClose('community')">
            <button type="button" class="menuRow" :class="{ hovered: flyout.includes('community') }" aria-haspopup="true" :aria-expanded="flyout.includes('community')" @click="toggleFlyout('community')">
              <icon-brand-qq :size="18" aria-hidden="true" />
              <span class="rowLabel">群聊</span>
              <icon-chevron-right class="rowArrow" :size="16" aria-hidden="true" />
            </button>
            <div v-if="flyout.includes('community')" class="flyout qrFlyout">
              <img class="communityQr" :src="qqCommunityQr" width="597" height="685" alt="Coda Bot QQ 交流群二维码，群号 1131025199" />
            </div>
          </div>
          <a class="menuRow" :href="docsUrl" target="_blank" rel="noopener noreferrer" @click="open = false">
            <icon-file-text :size="18" aria-hidden="true" />
            <span class="rowLabel">文档</span>
            <icon-external-link class="rowArrow" :size="16" aria-hidden="true" />
          </a>
          <button type="button" class="menuRow" @click="openSettings('about')">
            <icon-info-circle :size="18" aria-hidden="true" />
            <span class="rowLabel">关于</span>
          </button>
        </div>
      </div>
      <button type="button" class="menuRow" @click="openFeedbackDialog">
        <icon-message-report :size="18" aria-hidden="true" />
        <span class="rowLabel">反馈</span>
      </button>
      <button type="button" class="menuRow" @click="openSettings()">
        <icon-settings :size="18" aria-hidden="true" />
        <span class="rowLabel">设置</span>
      </button>
      <template v-if="hasAccountEntry || isCloudRelay">
        <hr />
        <a v-if="isCloudRelay" class="menuRow" href="/api/cloud/relay/exit">
          <icon-logout :size="18" aria-hidden="true" />
          <span class="rowLabel">断开接力</span>
        </a>
        <button v-if="isWeb" type="button" class="menuRow" @click="openAccount">
          <icon-user :size="18" aria-hidden="true" />
          <span class="rowLabel">账号</span>
        </button>
        <button v-if="hostCapabilities.desktopAccount" type="button" class="menuRow" @click="openAccount">
          <icon-arrows-exchange v-if="account.signedIn" :size="18" aria-hidden="true" />
          <icon-login v-else :size="18" aria-hidden="true" />
          <span class="rowLabel">{{ account.signedIn ? "切换用户" : "登录" }}</span>
        </button>
        <button v-if="hostCapabilities.desktopAccount && account.signedIn" type="button" class="menuRow" :disabled="signingOut" :aria-busy="signingOut" @click="signOut">
          <icon-logout :size="18" aria-hidden="true" />
          <span class="rowLabel">{{ signingOut ? "正在退出…" : "退出登录" }}</span>
        </button>
      </template>
    </nav>
  </popoverPanel>
  <!-- Coda 上按需挂载；Work 首页常驻，登录提示等全局事件要能打开它。挂到工作台时由宿主提供 settings 实例。 -->
  <settings v-if="!externalSettings && (settingsMounted || !coda)" v-model="settingsVisible" :coda="coda" :panel="settingsPanel" @closed="settingsMounted = false; settingsPanel = undefined" />
  <modalDialog v-if="hasAccountEntry" v-model="accountVisible" class="accountLoginDialog" width="420px" alignCenter>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-user /></span>
      <span :id="titleId" :class="titleClass">{{ isWeb ? "账号" : "账号登录" }}</span>
    </template>
    <webAccount v-if="accountVisible && isWeb" />
    <accountPanel v-else-if="accountVisible" offlineEntry @authenticated="loadAccount" @openProviders="openProviders" />
  </modalDialog>
  <mobileConnect v-if="hostCapabilities.deviceConnection" v-model="connectVisible" />
  <relayDialog v-else-if="isWeb" v-model="connectVisible" />
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, ref, watch } from "vue";
import axios from "axios";
import { appMode } from "@/lib/appMode";
import { useMenuCommand } from "@/lib/menuCommand";
import {
  IconArrowsExchange, IconBook, IconBrandQq, IconChevronRight, IconCloudDownload, IconDevices, IconExternalLink, IconFileText, IconGauge,
  IconInfoCircle, IconLogin, IconLogout, IconMessageReport, IconSettings, IconUser,
} from "@tabler/icons-vue";
import { openFeedback } from "@/lib/feedback";
import type { SiteEntitlement } from "@coda/identity/types";
import qqCommunityQr from "@/assets/qqCommunity.png";
import modalDialog from "@/components/ui/modalDialog.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import { toast } from "@/components/ui/toast";
import settings from "@/components/settings/index.vue";
import accountPanel from "@/components/settings/panels/account.vue";
import webAccount from "@/components/webAccount.vue";
import { isStaleAccountError, peekDesktopAccount, readAccount, readEntitlement, selectedSite, signOutAccount, type DesktopAccount } from "@/lib/cloudClient";
import { hostCapabilities, isWeb } from "@/lib/host";
import { requireLogin } from "@/lib/webSession";
import { deviceHubEnabled, mobileConnection, mobileConnectionLabel } from "@/lib/mobile";
import { isCloudRelay } from "@/lib/platform";
import { touchInput } from "@/lib/viewport";
import {
  desktopUpdateAction,
  desktopUpdateSnapshot,
  hasDesktopUpdate,
  openDesktopUpdateDialog,
} from "@/stores/desktopUpdate";
import { clearBrokenAccountAvatar, useAccountAvatar } from "@/lib/accountAvatar";
import { errorMessage } from "./botState";

// Coda 与 Work 首页左下角恒定锚定的用户按钮：优先展示自定义头像，否则显示名称首字；弹层从上到下是积分、互联、支持、反馈、设置、账号（接力中为断开接力）。
// coda：挂在 Coda 页上。Coda 页隐藏保留，两边的菜单不能同时响应全局命令。
// externalSettings：工作台等宿主已经挂了 settings 实例时打开，本组件点击“设置”改为发 openSettings 事件，不渲染第二份设置。
// rail：分屏时挂在导航轨那一列的那一份（App.vue），只响应点击；⌘, 仍由各模块页自己的菜单 / 设置按原规则响应，避免重复打开。
const { coda = false, externalSettings = false, rail = false } = defineProps<{ coda?: boolean; externalSettings?: boolean; rail?: boolean }>();
const emit = defineEmits<{ openSettings: [panel?: string] }>();
const mobileConnect = defineAsyncComponent(() => import("@/components/mobileConnect.vue"));
const relayDialog = defineAsyncComponent(() => import("@/components/relayDialog.vue"));
// ACT: 还没有独立的文档站，先指向仓库里的文档目录；有了公开地址后换掉。
const docsUrl = "https://github.com/ZASENJC/codabot/tree/HEAD/docs";

const userTriggerRef = ref<HTMLElement>();
const open = ref(false);
const menuElement = ref<HTMLElement>();
const keyboardNav = ref(false);
const accountVisible = ref(false);
const account = ref<DesktopAccount>(peekDesktopAccount() ?? { enabled: false, signedIn: false });
const entitlement = ref<SiteEntitlement>();
const quotaLoading = ref(false);
const signingOut = ref(false);
const settingsMounted = ref(false);
const settingsVisible = ref(false);
const settingsPanel = ref<string>();
const connectVisible = ref(false);
const updatingDesktop = computed(() =>
  desktopUpdateAction.value === "download" || desktopUpdateAction.value === "apply" || !!desktopUpdateSnapshot.value?.updating
);
const updateButtonTitle = computed(() =>
  desktopUpdateSnapshot.value?.latestVersion ? `有新版本可用（v${desktopUpdateSnapshot.value.latestVersion}）` : "有新版本可用"
);

// 按钮与积分行都显示账号 ID 名称（username）；plan.name 可能是站点用户分组，不作为名称。
const avatarUrl = useAccountAvatar();
const showCustomAvatar = computed(() => account.value.signedIn && Boolean(avatarUrl.value));
const userName = computed(() => account.value.user?.username || account.value.user?.displayName || "");
const initial = computed(() => [...userName.value.trim()][0]?.toUpperCase() ?? "");
const buttonLabel = computed(() => userName.value ? `用户：${userName.value}` : "用户");
const canConnect = hostCapabilities.deviceConnection || isWeb;
const connected = computed(() => hostCapabilities.deviceConnection && (deviceHubEnabled.value || mobileConnection.value.online === true));
const hasAccountEntry = hostCapabilities.desktopAccount || isWeb;
const canLoadQuota = computed(() => (hostCapabilities.desktopAccount || isCloudRelay || isWeb) && account.value.signedIn);
const showQuota = computed(() => canLoadQuota.value && Boolean(entitlement.value?.quota || entitlement.value?.rechargeUrl));
// quota 为空表示站点没有提供额度，不是无限额度。
const quotaText = computed(() => {
  if (quotaLoading.value && !entitlement.value) return "读取中…";
  if (!entitlement.value) return "暂时读取不到";
  const { quota } = entitlement.value;
  return quota ? `${quota.remaining} ${quota.unit}` : "站点未提供";
});
// 余额只保留一位小数（截断，不进位），窗口宽度放得下三位整数加一位小数，更长时在窗口里来回滑动。
const quotaNumber = computed(() => {
  const remaining = entitlement.value?.quota?.remaining;
  if (!remaining) return "";
  const [whole, fraction = ""] = remaining.split(".");
  return `${whole}.${fraction[0] ?? "0"}`;
});
const quotaTitle = computed(() => [userName.value, quotaText.value].filter(Boolean).join("，"));

let accountRequest = 0;
async function loadAccount() {
  const current = ++accountRequest;
  const snapshot = peekDesktopAccount();
  if (!snapshot) {
    account.value = { enabled: hostCapabilities.desktopAccount || isWeb, signedIn: false };
    entitlement.value = undefined;
  }
  try {
    const status = await readAccount(selectedSite());
    if (current !== accountRequest) return;
    account.value = status;
    if (!status.signedIn) entitlement.value = undefined;
  } catch (error) {
    if (isStaleAccountError(error)) return;
    if (current !== accountRequest) return;
    if (axios.isAxiosError(error) && error.response?.status === 401) {
      account.value = { enabled: true, signedIn: false };
      entitlement.value = undefined;
      return;
    }
    const latestSnapshot = peekDesktopAccount();
    if (latestSnapshot) {
      account.value = latestSnapshot;
    }
  }
}
void loadAccount();

// 积分是实时数据，每次打开弹层都重新读取；读取期间先显示上次的结果。
async function refresh() {
  if (!entitlement.value) quotaLoading.value = true;
  try {
    await loadAccount();
    const tenant = account.value.tenant;
    if (!canLoadQuota.value || !tenant) return;
    const current = accountRequest;
    quotaLoading.value = true;
    try {
      const result = await readEntitlement(tenant);
      if (current === accountRequest) entitlement.value = result ?? undefined;
    } catch {
      if (current === accountRequest) entitlement.value = undefined;
    }
  } finally {
    quotaLoading.value = false;
  }
}

function onMenuShow() {
  keyboardNav.value = false;
  void refresh();
}

function onMenuHide() {
  flyout.value = [];
  keyboardNav.value = false;
}

function onMenuKeydown(event: KeyboardEvent) {
  if (["Tab", "ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
    keyboardNav.value = true;
  }
}

function onMenuPointerMove(event: PointerEvent) {
  if (event.pointerType === "touch") return;
  if (keyboardNav.value) keyboardNav.value = false;
  const active = document.activeElement;
  if (active instanceof HTMLElement && menuElement.value?.contains(active) && active.matches(":focus-visible")) {
    active.blur();
  }
}

function openUpdateDialog() {
  open.value = false;
  openDesktopUpdateDialog({ check: true });
}

function openSettings(panel?: string) {
  open.value = false;
  if (externalSettings) {
    emit("openSettings", panel);
    return;
  }
  settingsPanel.value = panel;
  settingsMounted.value = true;
  settingsVisible.value = true;
}
useMenuCommand("settings", () => {
  // 宿主外层自带 settings 实例时由外层按当前激活路由响应，避免保活后台层误触或重复打开。
  if (externalSettings || rail) return;
  if (coda ? appMode.value !== "bot" : appMode.value === "bot") return;
  if (userTriggerRef.value?.closest("[inert]")) return;
  openSettings();
});
watch(appMode, () => { open.value = false; });
function openFeedbackDialog() {
  open.value = false;
  openFeedback();
}
function openProviders() {
  accountVisible.value = false;
  openSettings();
}

// 支持与群聊在右侧展开：指针移入即打开，移出稍等再收起，便于斜向移到子菜单；触屏和键盘点击切换。
type Flyout = "support" | "community";
const flyoutLevels: Flyout[] = ["support", "community"];
const flyout = ref<Flyout[]>([]);
const closeTimers = new Map<Flyout, ReturnType<typeof setTimeout>>();
const levelsBefore = (name: Flyout) => flyoutLevels.slice(0, flyoutLevels.indexOf(name));
function hoverOpen(name: Flyout) {
  if (touchInput.value) return;
  clearTimeout(closeTimers.get(name));
  flyout.value = [...levelsBefore(name), name];
}
function hoverClose(name: Flyout) {
  if (touchInput.value) return;
  clearTimeout(closeTimers.get(name));
  closeTimers.set(name, setTimeout(() => { flyout.value = levelsBefore(name); }, 160));
}
function toggleFlyout(name: Flyout) {
  flyout.value = flyout.value.at(-1) === name ? levelsBefore(name) : [...levelsBefore(name), name];
}
onBeforeUnmount(() => closeTimers.forEach(timer => clearTimeout(timer)));

function openAccount() {
  open.value = false;
  if (requireLogin()) accountVisible.value = true;
}

function openConnect() {
  open.value = false;
  if (requireLogin()) connectVisible.value = true;
}
defineExpose({ openConnect });

async function signOut() {
  if (signingOut.value) return;
  signingOut.value = true;
  try {
    const confirmed = await signOutAccount(account.value.tenant ?? selectedSite());
    open.value = false;
    if (!confirmed) toast.warning("本机已退出，云端暂未确认撤销设备授权");
  } catch (error) {
    toast.error(errorMessage(error, "退出登录失败，请重试"));
  } finally {
    signingOut.value = false;
  }
}

function clearInvalidatedAccount() {
  accountRequest += 1;
  account.value = { enabled: hostCapabilities.desktopAccount || isWeb, signedIn: false };
  entitlement.value = undefined;
}

function applyReplacedAccount() {
  const latest = peekDesktopAccount();
  if (!latest) return;
  accountRequest += 1;
  account.value = latest;
  entitlement.value = undefined;
}

window.addEventListener("coda:cloud-site-changed", loadAccount);
window.addEventListener("coda:account-authenticated", loadAccount);
window.addEventListener("coda:account-scope-changed", loadAccount);
window.addEventListener("coda:account-replaced", applyReplacedAccount);
window.addEventListener("coda:account-invalidated", clearInvalidatedAccount);
onBeforeUnmount(() => {
  window.removeEventListener("coda:cloud-site-changed", loadAccount);
  window.removeEventListener("coda:account-authenticated", loadAccount);
  window.removeEventListener("coda:account-scope-changed", loadAccount);
  window.removeEventListener("coda:account-replaced", applyReplacedAccount);
  window.removeEventListener("coda:account-invalidated", clearInvalidatedAccount);
});
</script>

<style scoped lang="scss">
.updateButton {
  position: fixed;
  left: max(var(--uiSpace16), env(safe-area-inset-left));
  bottom: calc(max(var(--uiSpace16), env(safe-area-inset-bottom)) + 44px + var(--uiSpace8));
  z-index: 2;
  color: var(--uiBrand);
}

.userButton {
  position: fixed;
  // 恒定锚定在左下角；作为 Popover 定位锚点保持固定尺寸，避免关闭重算时浮窗位移与模糊重绘卡顿。
  left: max(var(--uiSpace16), env(safe-area-inset-left));
  bottom: max(var(--uiSpace16), env(safe-area-inset-bottom));
  z-index: 2;
  padding: 0;
  overflow: hidden;
  font: inherit;
  font-size: var(--uiFontTitle);
  font-weight: 600;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  .userAvatarImg {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    border-radius: inherit;
  }

  &:hover:not(:disabled),
  &:active:not(:disabled) {
    transform: none;
  }
}

.userMenu {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  hr {
    width: calc(100% - var(--uiSpace16));
    margin: var(--uiSpace4) auto;
    border: none;
    border-top: 1px solid var(--uiBorderSubtle);
  }

  .menuRow {
    display: flex;
    align-items: center;
    flex-shrink: 0;
    gap: var(--uiSpace8);
    box-sizing: border-box;
    width: 100%;
    min-height: 40px;
    padding: 0 var(--uiSpace8);
    border: none;
    border-radius: var(--uiRadiusMd);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBody);
    text-align: left;
    text-decoration: none;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    > svg:first-child { flex-shrink: 0; color: var(--uiTextSecondary); }

    &:focus-visible { outline: none; background: var(--uiFillDefault); }
    &:disabled { opacity: 0.5; cursor: default; }
    &.plain { cursor: default; }
    &.back { color: var(--uiTextSecondary); }

    .rowLabel {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .rowValue {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      font-variant-numeric: tabular-nums;

      // 等宽数字下 5ch 正好放下“000.0”；更长的数字向左滑到末尾再滑回，放得下时位移为 0、不动。
      &.quotaWindow {
        width: 5ch;
        overflow: hidden;
        container-type: inline-size;
        white-space: nowrap;

        // 右对齐放在数字自身：放得下时靠右，超宽时从开头显示，滑动才看得到全部。
        .quotaText {
          display: inline-block;
          min-width: 100%;
          text-align: right;
          animation: quotaSlide 6s var(--uiEaseStandard) infinite alternate;
        }
      }
    }

    .rowArrow { flex-shrink: 0; color: var(--uiTextTertiary); }

    .rowDot {
      flex-shrink: 0;
      width: 7px;
      height: 7px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiDangerIcon);

      &.connected { background: var(--uiSuccessIcon); }
    }
  }

  // 单激活高亮互斥（规范 §11.3、D53）：鼠标与键盘不产生双高亮，同级切换悬停时取消子菜单触发行残留高亮。
  &:not(.keyboardNav) {
    .menuRow:hover:not(.plain, :disabled),
    .menuRow.hovered {
      background: var(--uiFillDefault);

      .rowArrow { color: var(--uiTextSecondary); }
    }

    &:has(> .menuRow:hover:not(.plain, :disabled)) > .submenuHost > .menuRow.hovered:not(:hover),
    .flyout:has(> .menuRow:hover:not(.plain, :disabled)) > .submenuHost > .menuRow.hovered:not(:hover) {
      background: transparent;

      .rowArrow { color: var(--uiTextTertiary); }
    }

    .menuRow:active:not(.plain, :disabled) {
      background: var(--uiFillStrong);
    }
  }

  &.keyboardNav {
    .menuRow:focus-visible .rowArrow { color: var(--uiTextSecondary); }
  }

  .submenuHost { position: relative; }

  // 子菜单贴在所在行的右侧，与弹层同样的浮层底。
  .flyout {
    position: absolute;
    top: calc(var(--uiSpace6) * -1);
    left: calc(100% + var(--uiSpace12));
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    width: 136px;
    padding: var(--uiSpace6);
    border-radius: var(--uiRadiusLg);
    background: var(--uiGlassMenu);
    box-shadow: var(--uiShadowFloat);
    animation: flyoutIn var(--uiDurationBase) var(--uiEaseStandard);

    // 补上与所在行之间的空隙，指针移过去时不收起。
    &::before {
      content: "";
      position: absolute;
      top: 0;
      bottom: 0;
      left: calc(var(--uiSpace12) * -1);
      width: var(--uiSpace12);
    }

    // 弹层贴着屏幕底部，较高的二维码与所在行底边对齐、向上展开。
    &.qrFlyout {
      top: auto;
      bottom: calc(var(--uiSpace6) * -1);
      width: 150px;
    }
  }

  .communityQr {
    display: block;
    width: 100%;
    height: auto;
    border-radius: var(--uiRadiusMd);
  }
}

@media (max-width: 640px), (hover: none) and (pointer: coarse) {
  :global(.popoverSurface.userMenuPopper) {
    width: min(280px, calc(100vw - 24px)) !important;
    max-height: calc(var(--appHeight) - 124px);
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .userMenu {
    .menuRow { min-height: 44px; }
    .flyout, .flyout.qrFlyout {
      position: static;
      width: 100%;
      margin-top: var(--uiSpace4);
      background: var(--uiFillSubtle);
      box-shadow: none;
      animation: none;
      &::before { display: none; }
    }
    .communityQr { max-height: min(360px, calc(var(--appHeight) * 0.45)); object-fit: contain; }
  }
}

@keyframes flyoutIn {
  from { opacity: 0; transform: translateX(-6px); }
}

// 两端各停一会儿；100cqw 是窗口宽，100% 是数字自身宽。
@keyframes quotaSlide {
  0%, 20% { transform: translateX(0); }
  80%, 100% { transform: translateX(min(0px, calc(100cqw - 100%))); }
}

@media (prefers-reduced-motion: reduce) {
  .updateButton, .userButton { transition: none; }
  .userMenu .flyout, .userMenu .menuRow .quotaWindow .quotaText { animation: none; }
}
</style>
