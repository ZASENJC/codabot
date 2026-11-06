<template>
  <section class="mobileSettings" aria-label="设置">
    <header class="mobileHeader">
      <button class="mobileIconButton" type="button" :aria-label="panel ? '返回设置' : '关闭设置'" @click="emit('back')"><icon-chevron-left v-if="panel" :size="24" /><icon-x v-else :size="24" /></button>
      <h1>{{ titles[panel ?? ""] ?? "设置" }}</h1>
      <span class="headerSpacer" />
    </header>
    <div class="settingsBody">
      <div class="settingsScroll" :inert="!!panel">
        <div v-if="hostCapabilities.desktopAccount" class="mobileGroup">
          <button type="button" class="mobileRow accountRow" @click="emit('openPanel', 'account')">
            <span class="accountAvatar">{{ initial }}</span>
            <span class="rowText"><strong>{{ account.user?.displayName || account.user?.username || "登录" }}</strong><small v-if="account.user?.email">{{ account.user.email }}</small></span>
            <icon-chevron-right :size="20" />
          </button>
          <button v-if="account.signedIn" type="button" class="mobileRow" @click="emit('openPanel', 'account')"><span class="rowText">用量与账户</span><span class="rowValue">{{ quota }}</span><icon-chevron-right :size="20" /></button>
          <button type="button" class="mobileRow" @click="emit('openPanel', 'providers')"><span class="rowText">模型供应商</span><icon-chevron-right :size="20" /></button>
        </div>
        <h2>Coda</h2>
        <div class="mobileGroup">
          <button type="button" class="mobileRow" @click="emit('connect')"><icon-device-desktop :size="22" /><span class="rowText"><strong>连接电脑</strong><small>{{ connectionDescription }}</small></span><icon-chevron-right :size="20" /></button>
          <button type="button" class="mobileRow" @click="emit('openPanel', 'permissions')"><span class="rowText"><strong>权限</strong><small>{{ permissionModeLabels[mode].label }}</small></span><icon-chevron-right :size="20" /></button>
          <button type="button" class="mobileRow" @click="emit('openPanel', 'personalization')"><span class="rowText">个性化</span><icon-chevron-right :size="20" /></button>
        </div>
        <div class="mobileGroup">
          <button type="button" class="mobileRow" @click="emit('openPanel', 'appearance')"><span class="rowText">外观</span><icon-chevron-right :size="20" /></button>
          <button type="button" class="mobileRow" @click="emit('openPanel', 'about')"><span class="rowText">关于 Coda</span><icon-chevron-right :size="20" /></button>
        </div>
        <p v-if="failure" class="mobileError" role="alert">{{ failure }}</p>
      </div>
      <transition name="mobilePageSlide">
        <div v-if="panel" :key="panel" class="settingsScroll settingsSubPage">
          <accountPanel v-if="panel === 'account'" offlineEntry @authenticated="loadAccount" @openProviders="emit('openPanel', 'providers')" />
          <providersPanel v-else-if="panel === 'providers'" />
          <personalizationPanel v-else-if="panel === 'personalization'" visible />
          <div v-else-if="panel === 'permissions'" class="mobileGroup" role="radiogroup" aria-label="权限">
            <button v-for="value in permissionModes" :key="value" type="button" class="mobileRow" role="radio" :aria-checked="mode === value" :disabled="saving" :aria-busy="saving" @click="setPermission(value)">
              <span class="rowText"><strong>{{ permissionModeLabels[value].label }}</strong><small>{{ permissionModeLabels[value].description }}</small></span><icon-check v-if="mode === value" :size="20" />
            </button>
          </div>
          <div v-else-if="panel === 'appearance'" class="mobileGroup" role="radiogroup" aria-label="外观">
            <button v-for="theme in themes" :key="theme.value" class="mobileRow" type="button" role="radio" :aria-checked="uiSettings.theme === theme.value" @click="updateUiSettings({ theme: theme.value })"><span class="rowText">{{ theme.label }}</span><icon-check v-if="uiSettings.theme === theme.value" :size="20" /></button>
          </div>
          <aboutPanel v-else-if="panel === 'about'" />
        </div>
      </transition>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref } from "vue";
import { IconCheck, IconChevronLeft, IconChevronRight, IconDeviceDesktop, IconX } from "@tabler/icons-vue";
import { ElMessage } from "element-plus";
import { parsePermissionMode, permissionModeLabels, permissionModes, type PermissionMode } from "@coda/bot";
import { readAccount, readEntitlement, type DesktopAccount } from "@/lib/cloudClient";
import { hostCapabilities } from "@/lib/host";
import { mobileConnection } from "@/lib/mobile";
import { saveSettings, settings, uiSettings, updateUiSettings } from "@/stores/settings";

defineProps<{ panel?: string }>();
const emit = defineEmits<{ back: []; openPanel: [panel: string]; connect: [] }>();
const accountPanel = defineAsyncComponent(() => import("@/components/settings/panels/account.vue"));
const providersPanel = defineAsyncComponent(() => import("@/components/settings/panels/providers.vue"));
const personalizationPanel = defineAsyncComponent(() => import("@/components/settings/panels/personalization.vue"));
const aboutPanel = defineAsyncComponent(() => import("@/components/settings/panels/about.vue"));
const titles: Record<string, string> = { account: "账号", providers: "模型供应商", personalization: "个性化", appearance: "外观", permissions: "权限", about: "关于 Coda" };
const themes = [{ value: "light", label: "浅色" }, { value: "dark", label: "深色" }, { value: "system", label: "跟随系统" }];
const account = ref<DesktopAccount>({ enabled: true, signedIn: false });
const quota = ref("");
const failure = ref("");
const saving = ref(false);
let generation = 0;
const initial = computed(() => [...(account.value.user?.displayName || account.value.user?.username || "C")][0]);
const mode = computed(() => parsePermissionMode(settings.value.botPermissionMode));
const connectionDescription = computed(() => {
  const connection = mobileConnection.value;
  if (connection.mode !== "remote") return "未连接 · 当前使用本机账号或供应商模型对话";
  return `${connection.name || "电脑"} · ${connection.online ? "已直连电脑后端" : "离线"}`;
});
async function loadAccount() {
  if (!hostCapabilities.desktopAccount) return;
  const current = ++generation;
  try {
    const result = await readAccount();
    if (current !== generation) return;
    account.value = result;
    failure.value = "";
    if (result.signedIn && result.tenant) {
      const entitlement = await readEntitlement(result.tenant);
      if (current === generation) quota.value = entitlement.quota ? `${entitlement.quota.remaining} ${entitlement.quota.unit}` : "未提供";
    }
  } catch (error) {
    if (current === generation) failure.value = error instanceof Error ? error.message : "读取账号失败";
  }
}
async function setPermission(value: PermissionMode) {
  if (saving.value || value === mode.value) return;
  saving.value = true;
  try { await saveSettings(() => ({ botPermissionMode: value })); }
  catch { ElMessage.error("保存权限失败，请重试"); }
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
    background: var(--uiBgCanvas);
    h2 { margin: var(--uiSpace24) var(--uiSpace16) var(--uiSpace8); color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); font-weight: 500; }
  }
  .settingsSubPage {
    z-index: 1;
    box-shadow: var(--uiShadowDialog);
  }
  .accountRow { min-height: 88px; }
  .accountAvatar { display: grid; place-items: center; flex-shrink: 0; width: 44px; height: 44px; border-radius: var(--uiRadiusFull); background: var(--uiBrandFill); color: var(--uiTextOnBrand); font-size: var(--uiFontHeading); }
}
</style>
