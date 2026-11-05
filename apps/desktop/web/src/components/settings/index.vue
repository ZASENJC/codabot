<template>
  <el-dialog v-model="visible" class="settingsDialog" width="600px" alignCenter appendToBody>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge"><icon-settings aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">设置</span>
    </template>
    <div class="settings">
      <nav class="settingsNav" aria-label="设置分类" :style="{ '--tabCount': settingsTabs.length }">
        <button
          v-for="tab in settingsTabs"
          :key="tab.id"
          class="settingsTab"
          type="button"
          :aria-label="tab.id === 'about' && hasDesktopUpdate ? `${tab.label}，有新版本可用` : tab.label"
          :aria-pressed="activeTab.id === tab.id"
          @click="openTab(tab)">
          <el-badge class="tabIcon" isDot :hidden="tab.id !== 'about' || !hasDesktopUpdate">
            <component :is="tab.icon" :size="18" aria-hidden="true" />
          </el-badge>
          <span>{{ tab.label }}</span>
        </button>
      </nav>
      <!-- 打开过的分类保持挂载，切换时不丢未保存的编辑。 -->
      <template v-for="tab in settingsTabs" :key="tab.id">
        <div v-if="visitedTabs.has(tab.id)" v-show="activeTab.id === tab.id" ref="tabElements" class="tabContent" :data-tab="tab.id">
          <section
            v-for="part in tab.parts"
            :key="part.id"
            class="settingsPart"
            :data-part="part.id"
            :aria-label="part.label">
            <h2 v-if="tab.parts.length > 1" class="partTitle">{{ part.label }}</h2>
            <component :is="part.component" v-bind="part.needsVisible ? { visible: visible && activeTab.id === tab.id } : {}" />
          </section>
        </div>
      </template>
    </div>
  </el-dialog>
</template>

<script setup lang="ts">
import { defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import type { Component } from "vue";
import { hasDesktopUpdate } from "@/stores/desktopUpdate";
import { hostCapabilities } from "@/lib/host";
import { appMode } from "@/lib/appMode";
import {
  IconAdjustments,
  IconSettings,
  IconPuzzle,
  IconInfoCircle,
  IconPlugConnected,
  IconUserCog,
  IconUserCircle,
} from "@tabler/icons-vue";

type SettingsPart = { id: string; label: string; component: Component; needsVisible?: boolean };
type SettingsTab = { id: string; label: string; icon: Component; parts: SettingsPart[] };

const part = (id: string, label: string, load: () => Promise<{ default: Component }>, needsVisible = false): SettingsPart =>
  ({ id, label, component: defineAsyncComponent(load), needsVisible });

// 分类合并为六个（规范 §11.3 工作窗）：零散的小面板并入同一分类，分类内按小标题依次排开。
const settingsTabs: SettingsTab[] = [
  {
    id: "general",
    label: "通用",
    icon: IconAdjustments,
    parts: [
      part("ui", "界面", () => import("./panels/ui.vue")),
      part("canvas", "工作台", () => import("./panels/general/index.vue")),
      part("privacy", "隐私", () => import("./panels/privacy.vue")),
    ],
  },
  ...(hostCapabilities.desktopAccount
    ? [{
        id: "account",
        label: "账号",
        icon: IconUserCircle,
        parts: [
          part("account", "账号", () => import("./panels/account.vue")),
          part("providers", "供应商", () => import("./panels/providers.vue")),
        ],
      }]
    : []),
  {
    id: "extensions",
    label: "扩展",
    icon: IconPuzzle,
    parts: [
      ...(hostCapabilities.pluginManage
        ? [
            part("pluginMarket", "插件", () => import("./panels/pluginMarket/index.vue"), true),
            part("mcpServers", "MCP 服务", () => import("./panels/pluginMarket/mcpServers.vue"), true),
            part("ffmpeg", "FFmpeg", () => import("./panels/pluginMarket/ffmpeg.vue"), true),
          ]
        : []),
      ...(hostCapabilities.modules ? [part("modules", "独立模块", () => import("./panels/modules.vue"), true)] : []),
    ],
  },
  {
    id: "connect",
    label: "连接",
    icon: IconPlugConnected,
    parts: [
      ...(hostCapabilities.deviceLink ? [part("deviceLink", "设备互联", () => import("./panels/deviceLink.vue"), true)] : []),
      ...(hostCapabilities.mcp ? [part("mcp", "MCP", () => import("./panels/mcp/index.vue"))] : []),
    ],
  },
  {
    id: "personalization",
    label: "个性化",
    icon: IconUserCog,
    parts: [part("personalization", "个性化", () => import("./panels/personalization.vue"), true)],
  },
  {
    id: "about",
    label: "关于",
    icon: IconInfoCircle,
    parts: [
      part("about", "关于", () => import("./panels/about.vue")),
      ...(hostCapabilities.developer ? [part("developer", "开发者选项", () => import("./panels/developer/index.vue"))] : []),
    ],
  },
].filter(tab => tab.parts.length);

// panel：打开时显示的分类或其中某一项；coda：挂在 Coda 页上。Work 的工作台可能留在后台，两边的设置不能同时响应全局事件。
const { panel: initialPanel, coda = false } = defineProps<{ panel?: string; coda?: boolean }>();
const visible = defineModel<boolean>({ default: false });
const tabElements = ref<HTMLElement[]>([]);

function findTab(id?: string) {
  return id ? settingsTabs.find(tab => tab.id === id || tab.parts.some(item => item.id === id)) : undefined;
}
const activeTab = shallowRef(findTab(initialPanel) ?? settingsTabs[0]!);
const visitedTabs = reactive(new Set([activeTab.value.id]));

function openTab(tab: SettingsTab) {
  visitedTabs.add(tab.id);
  activeTab.value = tab;
}

// 指向分类里的某一项时，打开该分类并滚到那一项。
async function reveal(id?: string) {
  const tab = findTab(id);
  if (!tab) return;
  openTab(tab);
  if (!id || id === tab.id || tab.parts[0]?.id === id) return;
  await nextTick();
  tabElements.value.find(item => item.dataset.tab === tab.id)
    ?.querySelector(`[data-part="${id}"]`)?.scrollIntoView({ block: "start", behavior: "smooth" });
}

watch(() => initialPanel, id => { void reveal(id); });

function showPanel(id: string) {
  if (coda !== (appMode.value === "bot")) return;
  visible.value = true;
  void reveal(id);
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
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace20);
  min-width: 0;

  // 一行等宽分类，图标在上、名称在下，任何宽度都不横向滚动。
  .settingsNav {
    position: sticky;
    top: 0;
    z-index: 2;
    display: grid;
    grid-template-columns: repeat(var(--tabCount), minmax(0, 1fr));
    gap: var(--uiSpace2);
    padding: var(--uiSpace4);
    border-radius: var(--uiRadiusMd);
    // 吸顶时盖住下面滚过的内容，所以 fillSubtle 叠在不透明的 bgElevated 上。
    background: linear-gradient(var(--uiFillSubtle), var(--uiFillSubtle)), var(--uiBgElevated);

    .settingsTab {
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace2);
      min-width: 0;
      height: 48px;
      padding: 0 var(--uiSpace4);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      > span {
        max-width: 100%;
        overflow: hidden;
        white-space: nowrap;
        text-overflow: ellipsis;
      }

      .tabIcon {
        display: inline-flex;
        flex-shrink: 0;
      }

      &:hover {
        color: var(--uiTextPrimary);
      }

      // 选中只换底板，不加阴影（D31）。
      &[aria-pressed="true"],
      &:focus-visible {
        outline: 0;
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &[aria-pressed="true"] {
        font-weight: 500;
      }
    }
  }

  .tabContent {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .settingsPart {
    min-width: 0;
    scroll-margin-top: 72px;

    & + .settingsPart {
      margin-top: var(--uiSpace20);
      padding-top: var(--uiSpace20);
      border-top: 1px solid var(--uiBorderDefault);
    }

    .partTitle {
      margin: 0 0 var(--uiSpace12);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitleSm);
      font-weight: 600;
      line-height: var(--uiLineTitleSm);
    }
  }
}
</style>

<style lang="scss">
.settingsDialog.el-dialog {
  // 正文左右各借 8px 内边距：可点击行的悬停底板（左右外扩 8px）与滑块端点圆钮落在内边距里，不算横向溢出。
  .el-dialog__body {
    margin-inline: calc(var(--uiSpace8) * -1);
    padding-inline: var(--uiSpace8);
  }

  // 折叠面板（如 FFmpeg 高级设置）不铺底板，标题行按设置行排。
  .el-collapse {
    --el-collapse-border-color: transparent;
    --el-collapse-header-bg-color: transparent;
    --el-collapse-content-bg-color: transparent;
    --el-collapse-header-height: 48px;
    --el-collapse-header-font-size: var(--uiFontBodySm);
    --el-collapse-header-text-color: var(--uiTextPrimary);
    border-block: 0;

    .el-collapse-item__header {
      border-top: 1px solid var(--uiBorderSubtle);
      font-weight: 500;
    }

    .el-collapse-item__wrap { border-bottom: 0; }
    .el-collapse-item__content { padding-bottom: 0; }
  }

  // 滑块圆钮宽 36、以轨道端点为中心，轨道两端各让出 10px，与上面的 8px 合起来容纳半个圆钮。
  .el-slider__runway {
    margin-inline: 10px;
  }
}

// 设置里的内容区照常可滚动，但不显示任何滚动条。
.settingsDialog.el-dialog {
  &,
  * {
    scrollbar-width: none;
  }

  *::-webkit-scrollbar,
  &::-webkit-scrollbar {
    display: none;
  }

  .el-scrollbar__bar {
    display: none;
  }
}
</style>
