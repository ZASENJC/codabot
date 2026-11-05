<template>
  <el-popover v-model:visible="open" trigger="click" placement="top-start" :width="156" :offset="8" :teleported="false" :showArrow="false" popperClass="userMenuPopper" @show="refresh" @hide="flyout = []">
    <template #reference>
      <button type="button" class="userButton" :aria-label="buttonLabel" :title="buttonLabel" aria-haspopup="true" :aria-expanded="open">
        <span v-if="initial" aria-hidden="true">{{ initial }}</span>
        <icon-user v-else :size="20" aria-hidden="true" />
      </button>
    </template>
    <nav class="userMenu" aria-label="用户菜单" @keydown.esc.stop="open = false">
      <component
        :is="entitlement?.rechargeUrl ? 'a' : 'div'"
        v-if="showQuota"
        class="menuRow"
        :class="{ plain: !entitlement?.rechargeUrl }"
        :href="entitlement?.rechargeUrl || undefined"
        :target="entitlement?.rechargeUrl ? '_blank' : undefined"
        :rel="entitlement?.rechargeUrl ? 'noopener noreferrer' : undefined"
        @click="open = false">
        <icon-gauge :size="18" aria-hidden="true" />
        <span class="rowLabel">{{ entitlement?.plan.name || "积分" }}</span>
        <span class="rowValue" :aria-busy="quotaLoading">{{ quotaText }}</span>
        <icon-chevron-right v-if="entitlement?.rechargeUrl" class="rowArrow" :size="16" aria-hidden="true" />
      </component>
      <button v-if="canConnect" type="button" class="menuRow" @click="openConnect">
        <icon-devices :size="18" aria-hidden="true" />
        <span class="rowLabel">互联</span>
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
              <img class="communityQr" :src="qqCommunityQr" width="1284" height="2289" alt="Coda Bot QQ 交流群二维码，群号 1131025199" />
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
      <button type="button" class="menuRow" @click="openSettings()">
        <icon-settings :size="18" aria-hidden="true" />
        <span class="rowLabel">设置</span>
      </button>
      <template v-if="hostCapabilities.desktopAccount || account.signedIn">
        <hr />
        <button v-if="hostCapabilities.desktopAccount" type="button" class="menuRow" @click="openAccount">
          <icon-arrows-exchange v-if="account.signedIn" :size="18" aria-hidden="true" />
          <icon-login v-else :size="18" aria-hidden="true" />
          <span class="rowLabel">{{ account.signedIn ? "切换用户" : "登录" }}</span>
        </button>
        <button v-if="account.signedIn" type="button" class="menuRow" :disabled="signingOut" :aria-busy="signingOut" @click="signOut">
          <icon-logout :size="18" aria-hidden="true" />
          <span class="rowLabel">{{ signingOut ? "正在退出…" : "退出登录" }}</span>
        </button>
      </template>
    </nav>
  </el-popover>
  <settings v-if="settingsMounted" v-model="settingsVisible" coda :panel="settingsPanel" @closed="settingsMounted = false" />
  <!-- 与 Work 首页相同的账号登录弹窗。 -->
  <el-dialog v-if="hostCapabilities.desktopAccount" v-model="accountVisible" class="accountLoginDialog" width="420px" alignCenter appendToBody>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-user /></span>
      <span :id="titleId" :class="titleClass">账号登录</span>
    </template>
    <accountPanel v-if="accountVisible" @authenticated="loadAccount" @openProviders="accountVisible = false" />
  </el-dialog>
  <mobileConnect v-if="hostCapabilities.deviceConnection" v-model="connectVisible" />
  <relayDialog v-else-if="isWeb" v-model="connectVisible" />
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, ref } from "vue";
import { appMode } from "@/lib/appMode";
import { useMenuCommand } from "@/lib/menuCommand";
import { ElMessage } from "element-plus";
import {
  IconArrowsExchange, IconBook, IconBrandQq, IconChevronRight, IconDevices, IconExternalLink, IconFileText, IconGauge,
  IconInfoCircle, IconLogin, IconLogout, IconSettings, IconUser,
} from "@tabler/icons-vue";
import type { SiteEntitlement } from "@coda/identity/types";
import qqCommunityQr from "@/assets/qqCommunity.png";
import settings from "@/components/settings/index.vue";
import accountPanel from "@/components/settings/panels/account.vue";
import { readAccount, readEntitlement, selectedSite, signOutAccount, type DesktopAccount } from "@/lib/cloudClient";
import { hostCapabilities, isWeb } from "@/lib/host";
import { isCloudRelay } from "@/lib/platform";
import { errorMessage } from "./botState";

// Coda 左下角、模式开关上方的用户按钮：首字显示当前账号，弹层从上到下是积分、互联、支持、设置、切换用户、退出登录。
// ACT: 账号资料没有头像字段，只显示名称首字；接口提供头像后在按钮里换成图片。
const mobileConnect = defineAsyncComponent(() => import("@/components/mobileConnect.vue"));
const relayDialog = defineAsyncComponent(() => import("@/pages/home/relayDialog.vue"));
// ACT: 还没有独立的文档站，先指向仓库里的文档目录；有了公开地址后换掉。
const docsUrl = "https://github.com/ZASENJC/codabot/tree/main/docs";

const open = ref(false);
const accountVisible = ref(false);
const account = ref<DesktopAccount>({ enabled: false, signedIn: false });
const entitlement = ref<SiteEntitlement>();
const quotaLoading = ref(false);
const signingOut = ref(false);
const settingsMounted = ref(false);
const settingsVisible = ref(false);
const settingsPanel = ref<string>();
const connectVisible = ref(false);

const displayName = computed(() => account.value.user?.displayName || account.value.user?.username || "");
const initial = computed(() => [...displayName.value.trim()][0]?.toUpperCase() ?? "");
const buttonLabel = computed(() => displayName.value ? `用户：${displayName.value}` : "用户");
const canConnect = hostCapabilities.deviceConnection || isWeb;
const showQuota = computed(() => hostCapabilities.desktopAccount && account.value.signedIn);
// quota 为空表示站点没有提供额度，不是无限额度。
const quotaText = computed(() => {
  if (quotaLoading.value && !entitlement.value) return "读取中…";
  if (!entitlement.value) return "暂时读取不到";
  const { quota } = entitlement.value;
  return quota ? `${quota.remaining} ${quota.unit}` : "站点未提供";
});

let accountRequest = 0;
async function loadAccount() {
  if (isCloudRelay) return;
  const current = ++accountRequest;
  const status = await readAccount(selectedSite()).catch((): DesktopAccount => ({ enabled: false, signedIn: false }));
  if (current !== accountRequest) return;
  account.value = status;
  if (!status.signedIn) entitlement.value = undefined;
}
void loadAccount();

// 积分是实时数据，每次打开弹层都重新读取；读取期间先显示上次的结果。
async function refresh() {
  await loadAccount();
  const tenant = account.value.tenant;
  if (!showQuota.value || !tenant) return;
  const current = accountRequest;
  quotaLoading.value = true;
  try {
    const result = await readEntitlement(tenant);
    if (current === accountRequest) entitlement.value = result;
  } catch {
    if (current === accountRequest) entitlement.value = undefined;
  } finally {
    quotaLoading.value = false;
  }
}

function openSettings(panel?: string) {
  open.value = false;
  settingsPanel.value = panel;
  settingsMounted.value = true;
  settingsVisible.value = true;
}
// Coda 页隐藏保留，在 Work 时由 Work 的页面打开设置。
useMenuCommand("settings", () => { if (appMode.value === "bot") openSettings(); });

// 支持与群聊在右侧展开：指针移入即打开，移出稍等再收起，便于斜向移到子菜单；触屏和键盘点击切换。
type Flyout = "support" | "community";
const flyoutLevels: Flyout[] = ["support", "community"];
const flyout = ref<Flyout[]>([]);
const closeTimers = new Map<Flyout, ReturnType<typeof setTimeout>>();
const levelsBefore = (name: Flyout) => flyoutLevels.slice(0, flyoutLevels.indexOf(name));
function hoverOpen(name: Flyout) {
  clearTimeout(closeTimers.get(name));
  flyout.value = [...levelsBefore(name), name];
}
function hoverClose(name: Flyout) {
  clearTimeout(closeTimers.get(name));
  closeTimers.set(name, setTimeout(() => { flyout.value = levelsBefore(name); }, 160));
}
function toggleFlyout(name: Flyout) {
  flyout.value = flyout.value.at(-1) === name ? levelsBefore(name) : [...levelsBefore(name), name];
}
onBeforeUnmount(() => closeTimers.forEach(timer => clearTimeout(timer)));

function openAccount() {
  open.value = false;
  accountVisible.value = true;
}

function openConnect() {
  open.value = false;
  connectVisible.value = true;
}

async function signOut() {
  if (signingOut.value) return;
  signingOut.value = true;
  try {
    const confirmed = await signOutAccount(account.value.tenant ?? selectedSite());
    open.value = false;
    if (!confirmed) ElMessage.warning("本机已退出，云端暂未确认撤销设备授权");
  } catch (error) {
    ElMessage.error(errorMessage(error, "退出登录失败，请重试"));
  } finally {
    signingOut.value = false;
  }
}

window.addEventListener("coda:cloud-site-changed", loadAccount);
window.addEventListener("coda:account-authenticated", loadAccount);
onBeforeUnmount(() => {
  window.removeEventListener("coda:cloud-site-changed", loadAccount);
  window.removeEventListener("coda:account-authenticated", loadAccount);
});
</script>

<style scoped lang="scss">
.userButton {
  position: fixed;
  // 叠在模式开关（44px）正上方。
  left: max(var(--uiSpace16), env(safe-area-inset-left));
  bottom: calc(max(var(--uiSpace16), env(safe-area-inset-bottom)) + 44px + var(--uiSpace8));
  z-index: 2;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 44px;
  height: 44px;
  padding: 0;
  border: none;
  border-radius: var(--uiRadiusFull);
  // 与模式开关同一套无色玻璃底，不另加颜色。
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  backdrop-filter: blur(16px);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontTitle);
  font-weight: 600;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSlow) var(--uiEaseSpring);

  &:hover { background: var(--uiFillDefault); transform: scale(1.08); }
  &:active { transform: scale(0.94); }
  &:focus-visible { outline: 2px solid var(--uiBrand); outline-offset: 2px; }
}

.userMenu {
  display: flex;
  flex-direction: column;
  gap: 2px;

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

    &:hover:not(.plain, :disabled), &.hovered { background: var(--uiFillDefault); }
    &:focus-visible { outline: 2px solid var(--uiBrand); outline-offset: -2px; }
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
    }

    .rowArrow { flex-shrink: 0; color: var(--uiTextTertiary); }
  }

  .submenuHost { position: relative; }

  // 子菜单贴在所在行的右侧，与弹层同样的浮层底。
  .flyout {
    position: absolute;
    top: calc(var(--uiSpace6) * -1);
    left: calc(100% + var(--uiSpace12));
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 136px;
    padding: var(--uiSpace6);
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowMenu);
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

:global(.userMenuPopper.el-popover.el-popper) { padding: var(--uiSpace6); }

@keyframes flyoutIn {
  from { opacity: 0; transform: translateX(-6px); }
}

@media (prefers-reduced-motion: reduce) {
  .userButton { transition: none; }
  .userMenu .flyout { animation: none; }
}
</style>
