<template>
  <el-dialog v-model="visible" title="设置" width="min(960px, calc(100vw - 32px))" alignCenter appendToBody>
    <div class="settings">
      <aside class="sidebar" aria-label="设置分类">
        <template v-for="item in settingsPanels" :key="item.id">
          <h3 v-if="item.groupLabel" class="settingsGroupLabel">{{ item.groupLabel }}</h3>
          <button
            class="settingsItem"
            type="button"
            :aria-label="item.id === 'about' && hasDesktopUpdate ? `${item.label}，有新版本可用` : item.label"
            :aria-pressed="activePanel.id === item.id"
            @click="activePanel = item">
            <el-badge class="panelIcon" isDot :hidden="item.id !== 'about' || !hasDesktopUpdate">
              <component :is="item.icon" :size="18" aria-hidden="true" />
            </el-badge>
            <span>{{ item.label }}</span>
          </button>
        </template>
      </aside>
      <section class="content" :aria-label="activePanel.label" tabindex="0">
        <h2 class="panelTitle">{{ activePanel.label }}</h2>
        <div class="panelContent">
          <transition name="el-fade-in" mode="out-in">
            <keep-alive include="personalization">
              <component
                :is="activePanel.component"
                v-bind="
                  ['pluginMarket', 'modules', 'personalization', 'deviceLink'].includes(activePanel.id) ? { visible } : {}
                " />
            </keep-alive>
          </transition>
        </div>
      </section>
    </div>
  </el-dialog>
</template>

<script setup lang="ts">
import { defineAsyncComponent, onBeforeUnmount, onMounted, shallowRef } from "vue";
import { hasDesktopUpdate } from "@/stores/desktopUpdate";
import { hostCapabilities } from "@/lib/host";
import { appMode } from "@/lib/appMode";
import {
  IconPalette,
  IconSettings,
  IconPackages,
  IconPuzzle,
  IconInfoCircle,
  IconCode,
  IconShieldLock,
  IconPlugConnected,
  IconUserCog,
  IconDevices,
  IconUserCircle,
  IconServerCog,
} from "@tabler/icons-vue";

const settingsPanels = [
  { id: "ui", label: "界面设置", icon: IconPalette, component: defineAsyncComponent(() => import("./panels/ui.vue")) },
  { id: "general", label: "常规配置", icon: IconSettings, component: defineAsyncComponent(() => import("./panels/general/index.vue")) },
  ...(hostCapabilities.desktopAccount
    ? [
        { id: "account", label: "账号", icon: IconUserCircle, component: defineAsyncComponent(() => import("./panels/account.vue")) },
        { id: "providers", label: "供应商管理", icon: IconServerCog, component: defineAsyncComponent(() => import("./panels/providers.vue")) },
      ]
    : []),
  ...(hostCapabilities.pluginManage
    ? [{
        id: "pluginMarket",
        label: "插件管理",
        icon: IconPackages,
        groupLabel: "插件模块",
        component: defineAsyncComponent(() => import("./panels/pluginMarket/index.vue")),
      }]
    : []),
  ...(hostCapabilities.modules
    ? [{ id: "modules", label: "独立模块", icon: IconPuzzle, component: defineAsyncComponent(() => import("./panels/modules.vue")) }]
    : []),
  ...(hostCapabilities.mcp
    ? [{ id: "mcp", label: "MCP", icon: IconPlugConnected, groupLabel: "通讯", component: defineAsyncComponent(() => import("./panels/mcp/index.vue")) }]
    : []),
  ...(hostCapabilities.deviceLink
    ? [{ id: "deviceLink", label: "设备互联", icon: IconDevices, component: defineAsyncComponent(() => import("./panels/deviceLink.vue")) }]
    : []),
  {
    id: "personalization",
    label: "个性化",
    icon: IconUserCog,
    groupLabel: "其他",
    component: defineAsyncComponent(() => import("./panels/personalization.vue")),
  },
  { id: "privacy", label: "隐私", icon: IconShieldLock, component: defineAsyncComponent(() => import("./panels/privacy.vue")) },
  ...(hostCapabilities.developer
    ? [{ id: "developer", label: "开发者选项", icon: IconCode, component: defineAsyncComponent(() => import("./panels/developer/index.vue")) }]
    : []),
  { id: "about", label: "关于", icon: IconInfoCircle, component: defineAsyncComponent(() => import("./panels/about.vue")) },
];
// panel：打开时显示的面板；coda：挂在 Coda 页上。Work 的工作台可能留在后台，两边的设置不能同时响应全局事件。
const { panel: initialPanel, coda = false } = defineProps<{ panel?: string; coda?: boolean }>();
const activePanel = shallowRef(settingsPanels.find(item => item.id === initialPanel) ?? settingsPanels[0]!);
const visible = defineModel<boolean>({ default: false });

function showPanel(id: string) {
  const panel = settingsPanels.find(item => item.id === id);
  if (!panel || coda !== (appMode.value === "bot")) return;
  activePanel.value = panel;
  visible.value = true;
}
function onAccountLogin() { showPanel("account"); }
function onOpenProviders() { showPanel("providers"); }
onMounted(() => {
  window.addEventListener("coda:account-login", onAccountLogin);
  window.addEventListener("coda:open-providers", onOpenProviders);
});
onBeforeUnmount(() => {
  window.removeEventListener("coda:account-login", onAccountLogin);
  window.removeEventListener("coda:open-providers", onOpenProviders);
});
</script>

<style lang="scss" scoped>
.settings {
  display: grid;
  grid-template-columns: 168px minmax(0, 1fr);
  height: min(680px, calc(100dvh - 140px));
  overflow: hidden;

  .sidebar {
    min-height: 0;
    overflow-y: auto;
    padding: 2px;

    .settingsGroupLabel {
      margin: 14px 12px 6px;
      color: var(--uiTextSecondary);
      font-size: 12px;
      font-weight: 400;
      line-height: 1.5;
    }

    .settingsItem {
      display: flex;
      align-items: center;
      gap: 10px;
      width: 100%;
      height: 36px;
      padding: 0 12px;
      margin-bottom: 4px;
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: 13px;
      text-align: start;
      cursor: pointer;

      .panelIcon {
        display: inline-flex;
        flex-shrink: 0;
      }

      > span {
        min-width: 0;
        overflow-wrap: anywhere;
      }

      &:hover {
        background: var(--uiFillDefault);
      }

      &[aria-pressed="true"] {
        background: var(--uiBrandTint);
        color: var(--uiBrand);
        font-weight: 500;
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiFillDefault);
      }
    }
  }

  .content {
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 0 20px;
    overflow: hidden;

    .panelTitle {
      flex-shrink: 0;
      margin: 0 0 20px;
      font-size: 18px;
      font-weight: 600;
      line-height: 26px;
      letter-spacing: -0.01em;
    }

    .panelContent {
      flex: 1;
      min-height: 0;
      overflow-x: hidden;
      overflow-y: auto;
      overscroll-behavior: contain;
      padding-left: 5px;
      padding-right: 5px;
      padding-bottom: 50px;

      > :deep(.el-fade-in-enter-active),
      > :deep(.el-fade-in-leave-active) {
        transition-duration: 100ms;
      }
    }
  }

  @media (max-width: 700px) {
    grid-template-columns: 44px minmax(0, 1fr);

    .sidebar {
      .settingsGroupLabel {
        margin: 12px 0 6px;
        text-align: center;
      }

      .settingsItem {
        justify-content: center;
        padding: 0;
        span {
          display: none;
        }
      }
    }

    .content {
      padding: 0 8px 0 16px;
    }
  }
}
</style>
