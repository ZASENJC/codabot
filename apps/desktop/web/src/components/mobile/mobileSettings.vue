<template>
  <section class="mobileSettings" aria-label="设置">
    <header class="mobileHeader">
      <button v-if="panel" class="mobileIconButton" type="button" aria-label="返回设置" @click="emit('back')"><icon-chevron-left :size="26" /></button>
      <button v-else class="mobileIconButton" type="button" aria-label="收起设置" @click="emit('close')"><icon-chevron-down :size="26" /></button>
      <h1>{{ titles[panel ?? ""] ?? "设置" }}</h1>
      <span class="headerSpacer" />
    </header>
    <div class="settingsBody">
      <div class="settingsScroll" :class="{ isCovered: !!panel }" :inert="!!panel">
        <div v-if="hostCapabilities.desktopAccount" class="mobileGroup">
          <button type="button" class="mobileRow accountRow" @click="emit('openPanel', 'account')">
            <span class="accountAvatar">
              <img v-if="account.signedIn && avatarUrl" class="accountAvatarImg" :src="avatarUrl" alt="" @error="clearBrokenAccountAvatar(avatarUrl)" />
              <template v-else>{{ initial }}</template>
            </span>
            <span class="rowText">
              <strong>{{ account.user?.displayName || account.user?.username || "登录账号" }}</strong>
              <small v-if="account.user?.email">{{ account.user.email }}</small>
              <small v-else-if="!account.signedIn">已登录默认使用账号接力（仅限站点模型）；未登录可配对连接并使用自定义模型</small>
            </span>
            <icon-chevron-right :size="20" />
          </button>
          <button v-if="account.signedIn" type="button" class="mobileRow" @click="emit('openPanel', 'account')"><span class="rowText">{{ quota ? "用量与账户" : "账号详情" }}</span><span v-if="quota" class="rowValue">{{ quota }}</span><icon-chevron-right :size="20" /></button>
        </div>
        <div v-else class="mobileGroup">
          <button type="button" class="mobileRow accountRow" @click="emit('connect')">
            <span class="accountAvatar">
              <img v-if="account.signedIn && avatarUrl" class="accountAvatarImg" :src="avatarUrl" alt="" @error="clearBrokenAccountAvatar(avatarUrl)" />
              <template v-else>{{ initial }}</template>
            </span>
            <span class="rowText">
              <strong>{{ account.user?.displayName || account.user?.username || "电脑端未登录账号" }}</strong>
              <small>{{ account.signedIn ? `${account.user?.email ? `${account.user.email} · ` : ""}已同步电脑端登录状态` : "当前使用所连接电脑的模型配置" }}</small>
            </span>
            <icon-chevron-right :size="20" />
          </button>
          <div v-if="account.signedIn && quota" class="mobileRow"><span class="rowText">用量与账户</span><span class="rowValue">{{ quota }}</span></div>
        </div>
        <h2>连接与模型</h2>
        <div class="mobileGroup">
          <button type="button" class="mobileRow" @click="emit('connect')"><icon-device-desktop :size="22" /><span class="rowText"><strong>连接电脑</strong><small>{{ connectionDescription }}</small></span><icon-chevron-right :size="20" /></button>
          <button v-if="hostCapabilities.desktopAccount" type="button" class="mobileRow" @click="emit('openPanel', 'providers')">
            <icon-server :size="22" />
            <span class="rowText">
              <strong>模型供应商</strong>
              <small>{{ mobileConnection.mode === "remote" && mobileConnection.kind === "relay" ? "当前账号接力中，仅允许使用账号站点模型" : "本机独立运行或配对连接时可使用自定义供应商模型" }}</small>
            </span>
            <icon-chevron-right :size="20" />
          </button>
        </div>
        <h2>Coda</h2>
        <div class="mobileGroup">
          <button type="button" class="mobileRow" @click="emit('openPanel', 'permissions')"><icon-shield-check :size="22" /><span class="rowText">权限</span><span class="rowValue">{{ permissionModeLabels[mode].label }}</span><icon-chevron-right :size="20" /></button>
          <button type="button" class="mobileRow" @click="emit('openPanel', 'personalization')"><icon-mood-smile :size="22" /><span class="rowText">个性化</span><icon-chevron-right :size="20" /></button>
          <button v-if="mobileConnection.mode === 'remote' && mobileConnection.kind === 'relay'" type="button" class="mobileRow" @click="emit('openPanel', 'memory')"><icon-brain :size="22" /><span class="rowText">记忆</span><icon-chevron-right :size="20" /></button>
        </div>
        <h2>通用</h2>
        <div class="mobileGroup">
          <button type="button" class="mobileRow" @click="emit('openPanel', 'appearance')"><icon-palette :size="22" /><span class="rowText">外观</span><span class="rowValue">{{ themes.find(theme => theme.value === uiSettings.theme)?.label }}</span><icon-chevron-right :size="20" /></button>
        </div>
        <h2>支持</h2>
        <div class="mobileGroup">
          <button type="button" class="mobileRow" @click="openFeedback()"><icon-message-report :size="22" /><span class="rowText">反馈问题</span><icon-chevron-right :size="20" /></button>
          <button type="button" class="mobileRow" :aria-busy="mobileUpdateChecking" @click="openMobileUpdate(true)">
            <icon-refresh :size="22" /><span class="rowText">检查更新</span>
            <span class="rowValue" :class="{ hasUpdate: mobileUpdate?.available }">{{ mobileUpdate?.available ? `新版本 v${mobileUpdate.version}` : `v${mobileUpdate?.current ?? appVersion}` }}</span>
            <icon-chevron-right :size="20" />
          </button>
          <button type="button" class="mobileRow" @click="emit('openPanel', 'about')"><icon-info-circle :size="22" /><span class="rowText">关于 Coda</span><icon-chevron-right :size="20" /></button>
        </div>
        <p v-if="failure" class="mobileError" role="alert">{{ failure }}</p>
      </div>
      <transition name="mobilePageSlide">
        <div v-if="panel" class="settingsScroll settingsSubPage" :class="{ isFlush: panel === 'about' }">
          <accountPanel
            v-if="panel === 'account'"
            offlineEntry
            showUsageActivity
            :visible="panel === 'account'"
            @authenticated="loadAccount"
            @openProviders="emit('openPanel', 'providers')" />
          <providersPanel v-else-if="panel === 'providers'" />
          <personalizationPanel v-else-if="panel === 'personalization'" visible />
          <memoryConfigPanel v-else-if="panel === 'memory'" visible />
          <div v-else-if="panel === 'permissions'" class="mobileGroup" role="radiogroup" aria-label="权限">
            <button v-for="value in permissionModes" :key="value" type="button" class="mobileRow" role="radio" :aria-checked="mode === value" :disabled="saving" :aria-busy="saving" @click="setPermission(value)">
              <span class="rowText"><strong>{{ permissionModeLabels[value].label }}</strong><small>{{ permissionModeLabels[value].description }}</small></span><icon-check v-if="mode === value" :size="20" />
            </button>
          </div>
          <div v-else-if="panel === 'appearance'" class="mobileGroup" role="radiogroup" aria-label="外观">
            <button v-for="theme in themes" :key="theme.value" class="mobileRow" type="button" role="radio" :aria-checked="uiSettings.theme === theme.value" @click="updateUiSettings({ theme: theme.value })"><span class="rowText">{{ theme.label }}</span><icon-check v-if="uiSettings.theme === theme.value" :size="20" /></button>
          </div>
          <mobileAbout v-else-if="panel === 'about'" />
        </div>
      </transition>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref } from "vue";
import { IconBrain, IconCheck, IconChevronDown, IconChevronLeft, IconChevronRight, IconDeviceDesktop, IconInfoCircle, IconMessageReport, IconMoodSmile, IconPalette, IconRefresh, IconServer, IconShieldCheck } from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";
import { parsePermissionMode, permissionModeLabels, permissionModes, type PermissionMode } from "@coda/bot";
import { readAccount, readEntitlement, type DesktopAccount } from "@/lib/cloudClient";
import { openFeedback } from "@/lib/feedback";
import { hostCapabilities } from "@/lib/host";
import { clearBrokenAccountAvatar, useAccountAvatar } from "@/lib/accountAvatar";
import { fetchAccountDevices, mobileConnection, type AccountRelayDevice } from "@/lib/mobile";
import { mobileUpdate, mobileUpdateChecking, openMobileUpdate } from "@/lib/mobileUpdate";
import { saveSettings, settings, uiSettings, updateUiSettings } from "@/stores/settings";

defineProps<{ panel?: string }>();
const emit = defineEmits<{ back: []; close: []; openPanel: [panel: string]; connect: [] }>();
const accountPanel = defineAsyncComponent(() => import("@/components/settings/panels/account.vue"));
const providersPanel = defineAsyncComponent(() => import("@/components/settings/panels/providers.vue"));
const personalizationPanel = defineAsyncComponent(() => import("@/components/settings/panels/personalization.vue"));
const memoryConfigPanel = defineAsyncComponent(() => import("@/components/settings/panels/memory/config.vue"));
const mobileAbout = defineAsyncComponent(() => import("./mobileAbout.vue"));
const titles: Record<string, string> = { account: "账号", providers: "模型供应商", personalization: "个性化", memory: "记忆", appearance: "外观", permissions: "权限", about: "关于 Coda" };
const themes = [{ value: "light", label: "浅色" }, { value: "dark", label: "深色" }, { value: "system", label: "跟随系统" }];
const appVersion = String(import.meta.env.appVersion ?? "");
const account = ref<DesktopAccount>({ enabled: true, signedIn: false });
const avatarUrl = useAccountAvatar();
const accountDevices = ref<AccountRelayDevice[]>([]);
const quota = ref("");
const failure = ref("");
const saving = ref(false);
let generation = 0;
const initial = computed(() => [...(account.value.user?.displayName || account.value.user?.username || "C")][0]);
const mode = computed(() => parsePermissionMode(settings.value.botPermissionMode));
const onlineDevices = computed(() => accountDevices.value.filter(item => item.online));
const connectionDescription = computed(() => {
  const connection = mobileConnection.value;
  if (connection.mode !== "remote") {
    if (connection.pairedConnection) {
      return `已保存配对「${connection.pairedConnection.name}」· 默认优先走配对（允许自定义模型 + 账号模型）`;
    }
    const primary = onlineDevices.value.find(item => item.primary);
    if (primary) return `已识别同账号主工作区「${primary.name}」· 点击接力同步（仅限账号模型）`;
    if (onlineDevices.value.length) return `已识别同账号电脑「${onlineDevices.value[0]!.name}」· 点击接力连接（仅限账号模型）`;
    if (account.value.signedIn) return "未连接 · 已登录默认走接力（仅限站点模型），亦可配置内/公网配对";
    return "未连接 · 无登录态可配置内/公网配对连接 + 使用自定义模型";
  }
  const statusText = connection.online
    ? connection.kind === "relay"
      ? connection.transport === "lan" ? "同账号内网接力直连（仅限站点模型）" : "同账号云端接力中继（仅限站点模型）"
      : `${connection.pairedConnection?.isPublic ? "公网配对直连" : "内网配对直连"}（允许自定义 + 账号模型）`
    : "离线";
  return `${connection.name || "电脑"} · ${statusText}`;
});
async function loadAccount() {
  const current = ++generation;
  try {
    const [result, devicesResult] = await Promise.all([
      readAccount(),
      fetchAccountDevices().catch(() => ({ signedIn: false, tenant: null, devices: [] as AccountRelayDevice[] })),
    ]);
    if (current !== generation) return;
    account.value = result;
    accountDevices.value = devicesResult.devices;
    failure.value = "";
    if (result.signedIn && result.tenant) {
      const entitlement = await readEntitlement(result.tenant);
      if (current === generation) quota.value = entitlement?.quota ? `${entitlement.quota.remaining} ${entitlement.quota.unit}` : "";
    } else {
      quota.value = "";
    }
  } catch (error) {
    if (current === generation) failure.value = error instanceof Error ? error.message : "读取账号失败";
  }
}
async function setPermission(value: PermissionMode) {
  if (saving.value || value === mode.value) return;
  saving.value = true;
  try { await saveSettings(() => ({ botPermissionMode: value })); }
  catch { toast.error("保存权限失败，请重试"); }
  finally { saving.value = false; }
}
onMounted(() => { void loadAccount(); window.addEventListener("coda:account-authenticated", loadAccount); });
onBeforeUnmount(() => { generation++; window.removeEventListener("coda:account-authenticated", loadAccount); });
</script>

<style scoped lang="scss">
.mobileSettings {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--uiBgCanvas);
  .settingsBody {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
  .settingsScroll {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    padding: var(--uiSpace24) var(--uiSpace16) max(var(--uiSpace24), env(safe-area-inset-bottom));
    overscroll-behavior: contain;
    scrollbar-width: none;
    &::-webkit-scrollbar { display: none; }
    background: var(--uiBgCanvas);
    transform: translate3d(0, 0, 0);
    backface-visibility: hidden;
    transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);

    &.isCovered { transform: translate3d(-24%, 0, 0); }
    h2 { margin: var(--uiSpace24) var(--uiSpace16) var(--uiSpace8); color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); font-weight: 500; }
  }
  .settingsSubPage {
    z-index: 1;

    // 「关于」自己铺满背景字符画，不要外层留白。
    &.isFlush { padding: 0; }

    &.mobilePageSlide-enter-active,
    &.mobilePageSlide-leave-active {
      box-shadow: var(--uiShadowModal);
      transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo), opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
    }

    &.mobilePageSlide-leave-active { pointer-events: none; }

    &.mobilePageSlide-enter-from,
    &.mobilePageSlide-leave-to {
      opacity: 0;
      transform: translate3d(100%, 0, 0);
    }
  }
  .accountRow { min-height: 88px; }
  .rowValue.hasUpdate { color: var(--uiBrand); font-weight: 500; }
  .accountAvatar {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 44px;
    height: 44px;
    overflow: hidden;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandFill);
    color: var(--uiTextOnBrand);
    font-size: var(--uiFontHeading);

    .accountAvatarImg {
      display: block;
      width: 100%;
      height: 100%;
      object-fit: cover;
    }
  }
}
</style>
