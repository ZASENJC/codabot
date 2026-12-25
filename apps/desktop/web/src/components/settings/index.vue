<template>
  <modalDialog v-model="visible" class="settingsDialog" width="860px" alignCenter :showClose="false" aria-label="设置">
    <div class="settings">
      <aside class="settingsSidebar">
        <div class="sidebarHeader">
          <h1 class="sidebarTitle">设置</h1>
          <button type="button" class="closeButton mobileOnly" aria-label="关闭设置" @click="visible = false">
            <icon-x :size="16" aria-hidden="true" />
          </button>
        </div>
        <nav class="settingsNav" aria-label="设置分类">
          <div class="navGroup">
            <button
              v-for="tab in primaryTabs"
              :key="tab.id"
              class="settingsTab"
              type="button"
              :aria-pressed="activeTab.id === tab.id"
              @click="openTab(tab)">
              <span class="tabIcon"><component :is="tab.icon" :size="16" aria-hidden="true" /></span>
              <span class="tabLabel">{{ tab.label }}</span>
            </button>
          </div>

          <div v-if="capabilityTabs.length" class="navGroup navGroupCapabilities">
            <div class="navGroupLabel" aria-hidden="true">能力与扩展</div>
            <button
              v-for="tab in capabilityTabs"
              :key="tab.id"
              class="settingsTab"
              type="button"
              :aria-pressed="activeTab.id === tab.id"
              @click="openTab(tab)">
              <span class="tabIcon"><component :is="tab.icon" :size="16" aria-hidden="true" /></span>
              <span class="tabLabel">{{ tab.label }}</span>
            </button>
          </div>

          <div v-if="bottomTabs.length" class="navGroup navGroupBottom">
            <button
              v-for="tab in bottomTabs"
              :key="tab.id"
              class="settingsTab"
              type="button"
              :aria-label="tab.id === 'about' && hasDesktopUpdate ? `${tab.label}，有新版本可用` : tab.label"
              :aria-pressed="activeTab.id === tab.id"
              @click="openTab(tab)">
              <dotBadge class="tabIcon" :hidden="tab.id !== 'about' || !hasDesktopUpdate">
                <component :is="tab.icon" :size="16" aria-hidden="true" />
              </dotBadge>
              <span class="tabLabel">{{ tab.label }}</span>
            </button>
          </div>
        </nav>
      </aside>

      <div class="settingsMain">
        <header class="contentHeader" :class="{ singleHeader: activeTab.parts.length <= 1 }">
          <div v-if="activeTab.parts.length > 1" class="partTabs" role="tablist" :aria-label="`${activeTab.label}子分类`">
            <button
              v-for="part in activeTab.parts"
              :key="part.id"
              type="button"
              role="tab"
              class="partTab"
              :aria-selected="activePartId(activeTab) === part.id"
              @click="selectPart(activeTab, part.id)">
              {{ part.label }}
            </button>
          </div>
          <button type="button" class="closeButton" aria-label="关闭设置" @click="visible = false">
            <icon-x :size="16" aria-hidden="true" />
          </button>
        </header>

        <!-- 打开过的子面板保持挂载，切换时不丢未保存的编辑。 -->
        <div ref="stage" class="tabStage">
          <div class="tabStageInner">
            <template v-for="tab in settingsTabs" :key="tab.id">
              <template v-for="part in tab.parts" :key="`${tab.id}:${part.id}`">
                <div
                  v-if="visitedParts.has(partKey(tab.id, part.id))"
                  v-show="activeTab.id === tab.id && activePartId(tab) === part.id"
                  class="tabContent"
                  :data-tab="tab.id"
                  :data-part="part.id">
                  <component
                    :is="part.component"
                    v-bind="{
                      ...part.props,
                      ...(part.needsVisible ? { visible: visible && activeTab.id === tab.id && activePartId(tab) === part.id } : {}),
                    }" />
                </div>
              </template>
            </template>
          </div>
        </div>
      </div>
    </div>
  </modalDialog>
</template>

<script setup lang="ts">
import { defineAsyncComponent, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import type { Component } from "vue";
import { hasDesktopUpdate } from "@/stores/desktopUpdate";
import { appProduct } from "@/lib/appProduct";
import { hostCapabilities, isWeb } from "@/lib/host";
import { appMode } from "@/lib/appMode";
import { hasInsetTitlebar, isDesktop, isMobile, isRemoteConnection } from "@/lib/platform";
import { takeSettingsReveal } from "@/lib/settingsReveal";
import dotBadge from "@/components/ui/dotBadge.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import {
  IconAdjustments,
  IconBlocks,
  IconBrain,
  IconInfoCircle,
  IconPlugConnected,
  IconPuzzle,
  IconServer2,
  IconUserCircle,
  IconUserCog,
  IconX,
} from "@tabler/icons-vue";

type SettingsGroup = "primary" | "capabilities" | "bottom";
type SettingsPart = {
  id: string;
  label: string;
  component: Component;
  needsVisible?: boolean;
  props?: Record<string, unknown>;
};
type SettingsTab = { id: string; group: SettingsGroup; label: string; icon: Component; parts: SettingsPart[] };

const part = (
  id: string,
  label: string,
  load: () => Promise<{ default: Component }>,
  needsVisible = false,
  props?: Record<string, unknown>,
): SettingsPart => ({ id, label, component: defineAsyncComponent(load), needsVisible, props });

// 独立 App 或远程连接无「模块」栏时，仍在原位置保留对应模块设置入口；桌面 Coda Bot 统一在「模块」弹窗配置。
const showWorkInGeneral = !isWeb && !hostCapabilities.modules && (appProduct === "bot" || appProduct === "work");
// 设备屏幕仅支持 macOS 与 Windows 本机。
const showDeviceScreen = appProduct === "bot" && hasInsetTitlebar && !isRemoteConnection;
// 本机内核（Codex、Antigravity、DeepSeek Harness）只能在装有 Harness 的电脑本机管理。
const showKernels = isDesktop && !isRemoteConnection && (appProduct === "bot" || appProduct === "harness");
const showOcrInTools = hostCapabilities.ocr && !hostCapabilities.modules && (appProduct === "bot" || appProduct === "science");

// 左侧按三组排列（高频主区 / 能力与扩展 / 底部沉底关于）；右侧去重复大标题，多子项使用顶部极简下划线 Tab。
const settingsTabs: SettingsTab[] = ([
  {
    id: "general",
    group: "primary",
    label: "通用",
    icon: IconAdjustments,
    parts: [
      part("ui", "界面", () => import("./panels/ui.vue")),
      ...(!isWeb && isDesktop && !isRemoteConnection ? [part("startup", "启动", () => import("./panels/startup.vue"), true)] : []),
      ...(isMobile ? [] : [part("notifications", "通知与声音", () => import("./panels/notifications.vue"))]),
      ...(isMobile ? [] : [part("shortcuts", "快捷键", () => import("./panels/shortcuts.vue"))]),
      ...(showWorkInGeneral ? [part("canvas", "Coda for Work", () => import("./panels/general/index.vue"))] : []),
      part("privacy", "隐私", () => import("./panels/privacy.vue")),
    ],
  },
  ...(hostCapabilities.desktopAccount
    ? [
        {
          id: "account",
          group: "primary",
          label: "账号",
          icon: IconUserCircle,
          parts: [part("account", "账号", () => import("./panels/account.vue"), true, { showUsageActivity: true })],
        },
        {
          id: "providers",
          group: "primary",
          label: "模型供应商",
          icon: IconServer2,
          parts: [part("providers", "模型供应商", () => import("./panels/providers.vue"))],
        },
      ]
    : []),
  ...(hostCapabilities.agent
    ? [
        {
          id: "personalization",
          group: "primary",
          label: "个性化",
          icon: IconUserCog,
          parts: [part("personalization", "个性化", () => import("./panels/personalization.vue"), true)],
        },
        {
          id: "memory",
          group: "primary",
          label: "记忆",
          icon: IconBrain,
          parts: [
            part("config", "配置与调度", () => import("./panels/memory/config.vue"), true),
            part("explorer", "记忆库总览", () => import("./panels/memory/explorer.vue"), true),
          ],
        },
      ]
    : []),
  ...(hostCapabilities.modules
    ? [{
        id: "modules",
        group: "capabilities",
        label: "模块",
        icon: IconBlocks,
        parts: [part("modules", "模块", () => import("./panels/modules.vue"), true)],
      }]
    : []),
  ...(hostCapabilities.pluginManage || hostCapabilities.mcp
    ? [{
        id: "pluginsMcp",
        group: "capabilities",
        label: hostCapabilities.pluginManage ? "插件与 MCP" : "MCP",
        icon: IconPuzzle,
        parts: [
          ...(hostCapabilities.pluginManage ? [part("pluginMarket", "插件市场", () => import("./panels/pluginMarket/index.vue"), true)] : []),
          ...(hostCapabilities.mcp || hostCapabilities.pluginManage ? [part("mcp", "MCP 服务", () => import("./panels/mcp/index.vue"), true)] : []),
        ],
      }]
    : []),
  {
    id: "deviceTools",
    group: "capabilities",
    label: "设备与工具",
    icon: IconPlugConnected,
    parts: [
      ...(hostCapabilities.deviceLink ? [part("deviceLink", "设备互联", () => import("./panels/deviceLink.vue"), true)] : []),
      ...(showKernels ? [part("kernels", "本机内核", () => import("./panels/kernels.vue"), true)] : []),
      ...(showDeviceScreen ? [part("deviceScreen", "设备屏幕", () => import("./panels/deviceScreen.vue"), true)] : []),
      ...(hostCapabilities.pluginManage ? [part("ffmpeg", "FFmpeg", () => import("./panels/pluginMarket/ffmpeg.vue"), true)] : []),
      ...(hostCapabilities.pluginManage ? [part("audioTranscription", "音频转写", () => import("./panels/audioTranscription.vue"), true)] : []),
      ...(showOcrInTools ? [part("ocr", "OCR", () => import("./panels/ocr.vue"), true)] : []),
    ],
  },
  {
    id: "about",
    group: "bottom",
    label: "关于",
    icon: IconInfoCircle,
    parts: [
      part("about", "版本与声明", () => import("./panels/about.vue")),
      ...(hostCapabilities.developer ? [part("developer", "开发者选项", () => import("./panels/developer/index.vue"))] : []),
    ],
  },
] as SettingsTab[]).filter(tab => tab.parts.length);

const primaryTabs = settingsTabs.filter(tab => tab.group === "primary");
const capabilityTabs = settingsTabs.filter(tab => tab.group === "capabilities");
const bottomTabs = settingsTabs.filter(tab => tab.group === "bottom");

// 兼容旧版分类 ID 跳转。
const legacyPanelAliases: Record<string, string> = {
  plugins: "pluginMarket",
  extensions: "ffmpeg",
  connect: "deviceLink",
};

// panel：打开时显示的分类或其中某一项；coda：挂在 Coda 页上。Work 的工作台可能留在后台，两边的设置不能同时响应全局事件。
const { panel: initialPanel, coda = false } = defineProps<{ panel?: string; coda?: boolean }>();
const visible = defineModel<boolean>({ default: false });

function normalizeTargetId(id?: string) {
  return id ? (legacyPanelAliases[id] ?? id) : undefined;
}

function findTab(id?: string) {
  const target = normalizeTargetId(id);
  return target ? settingsTabs.find(tab => tab.id === target || tab.parts.some(item => item.id === target)) : undefined;
}

const partKey = (tabId: string, partId: string) => `${tabId}:${partId}`;
const activeTab = shallowRef(findTab(initialPanel) ?? settingsTabs[0]!);
const activeParts = reactive<Record<string, string>>(
  Object.fromEntries(settingsTabs.map(tab => [tab.id, tab.parts[0]!.id])),
);
const activePartId = (tab: SettingsTab) => activeParts[tab.id] ?? tab.parts[0]!.id;
const visitedParts = reactive(new Set([partKey(activeTab.value.id, activePartId(activeTab.value))]));

const stage = ref<HTMLElement>();

function openTab(tab: SettingsTab) {
  const changed = tab.id !== activeTab.value.id;
  activeTab.value = tab;
  visitedParts.add(partKey(tab.id, activePartId(tab)));
  if (changed && stage.value) stage.value.scrollTop = 0;
}

function selectPart(tab: SettingsTab, partId: string) {
  const changed = activePartId(tab) !== partId;
  activeParts[tab.id] = partId;
  visitedParts.add(partKey(tab.id, partId));
  if (changed && stage.value) stage.value.scrollTop = 0;
}

// 打开设置时预载所有分类的面板：首次切到某个分类或子 Tab 时内容同一帧就位。
type AsyncPart = { __asyncLoader?: () => Promise<unknown> };
function preloadParts() {
  settingsTabs.forEach(tab => tab.parts.forEach(item => void (item.component as AsyncPart).__asyncLoader?.().catch(() => {})));
}

function reveal(id?: string) {
  const target = normalizeTargetId(id);
  const tab = findTab(target);
  if (!tab) return;
  const matchedPart = tab.parts.find(item => item.id === target);
  if (matchedPart) activeParts[tab.id] = matchedPart.id;
  openTab(tab);
}

watch(visible, value => {
  if (!value) return;
  preloadParts();
  if (initialPanel) reveal(initialPanel);
  // 「查看快捷键」等经 settings 命令打开时要切到的分类，见 lib/settingsReveal.ts。
  const requested = takeSettingsReveal();
  if (requested) reveal(requested);
}, { immediate: true });

watch(() => initialPanel, id => { reveal(id); }, { immediate: true });

function showPanel(id: string) {
  if (coda !== (appMode.value === "bot")) return;
  visible.value = true;
  reveal(id);
}
function onAccountLogin() { showPanel("account"); }
function onOpenProviders() { showPanel("providers"); }
// 已打开的设置弹窗就地切换（如「查看快捷键」），见 lib/settingsReveal.ts。
function onReveal(event: WindowEventMap["coda:settings-reveal"]) {
  if (!visible.value || !findTab(event.detail)) return;
  event.preventDefault();
  reveal(event.detail);
}
onMounted(() => {
  window.addEventListener("coda:account-login", onAccountLogin);
  window.addEventListener("coda:open-providers", onOpenProviders);
  window.addEventListener("coda:settings-reveal", onReveal);
});
onBeforeUnmount(() => {
  window.removeEventListener("coda:account-login", onAccountLogin);
  window.removeEventListener("coda:open-providers", onOpenProviders);
  window.removeEventListener("coda:settings-reveal", onReveal);
});
</script>

<style lang="scss" scoped>
.settings {
  display: grid;
  grid-template-columns: 196px minmax(0, 1fr);
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;

  .closeButton {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    touch-action: manipulation;
    transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), color var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: 0;
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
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

  .settingsSidebar {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    padding: var(--uiSpace16) var(--uiSpace8) var(--uiSpace12);
    border-right: 1px solid var(--uiBorderSubtle);
    background: var(--uiFillSubtle);
    overflow-y: auto;
    -webkit-user-select: none;
    user-select: none;

    .sidebarHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 0 var(--uiSpace12) var(--uiSpace12);
    }

    .sidebarTitle {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitle);
      font-weight: 600;
      line-height: var(--uiLineTitle);
      letter-spacing: -0.012em;
    }

    .mobileOnly {
      display: none;
    }

    .settingsNav {
      display: flex;
      flex: 1 1 auto;
      flex-direction: column;
      min-width: 0;
      min-height: 0;

      // 单激活互斥（§12）：鼠标悬停其他项时，清除残留键盘焦点底板，避免双高亮。
      &:has(.settingsTab:hover) .settingsTab:focus-visible:not(:hover):not([aria-pressed="true"]) {
        background: transparent;
        color: var(--uiTextSecondary);
      }

      .navGroup {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace2);
        min-width: 0;
      }

      .navGroupCapabilities {
        margin-top: var(--uiSpace12);
      }

      .navGroupLabel {
        padding: var(--uiSpace4) var(--uiSpace12) var(--uiSpace4);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        line-height: var(--uiLineCaption);
        letter-spacing: 0.03em;
      }

      .navGroupBottom {
        margin-top: auto;
        padding-top: var(--uiSpace12);
        border-top: 1px solid var(--uiBorderSubtle);
      }

      .settingsTab {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        width: 100%;
        min-width: 0;
        height: 34px;
        padding: 0 var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        font: inherit;
        font-size: var(--uiFontBodySm);
        font-weight: 400;
        line-height: var(--uiLineBodySm);
        text-align: start;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        .tabIcon {
          display: inline-flex;
          flex-shrink: 0;
        }

        .tabLabel {
          min-width: 0;
          overflow: hidden;
          white-space: nowrap;
          text-overflow: ellipsis;
        }

        &:hover:not([aria-pressed="true"]) {
          background: var(--uiFillSubtle);
          color: var(--uiTextPrimary);
        }

        // 选中只切底板与字重，严禁左侧竖条（§11.3 D53）。
        &[aria-pressed="true"] {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          font-weight: 600;
        }

        &:focus-visible {
          outline: 0;
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
        }
      }
    }
  }

  .settingsMain {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--uiBgElevated);
    overflow: hidden;

    // 右侧不重复左侧菜单名；多子项时顶部直接展示极简下划线 Tab，单页时仅轻量右上角关闭按钮。
    .contentHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      flex-shrink: 0;
      gap: var(--uiSpace12);
      min-height: 48px;
      padding: var(--uiSpace10) var(--uiSpace16) 0 var(--uiSpace24);
      border-bottom: 1px solid var(--uiBorderSubtle);
      background: var(--uiBgElevated);
      -webkit-user-select: none;
      user-select: none;

      &.singleHeader {
        justify-content: flex-end;
        min-height: 42px;
        padding: var(--uiSpace12) var(--uiSpace16) 0 var(--uiSpace24);
        border-bottom: 0;
      }

      .partTabs {
        display: flex;
        align-items: center;
        gap: var(--uiSpace20);
        min-width: 0;
        margin-bottom: -1px;
        overflow-x: auto;
        scrollbar-width: none;

        &::-webkit-scrollbar {
          display: none;
        }
      }

      .partTab {
        position: relative;
        flex: 0 0 auto;
        height: 36px;
        padding: 0 var(--uiSpace2);
        border: 0;
        background: transparent;
        color: var(--uiTextSecondary);
        font: inherit;
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        line-height: var(--uiLineBodySm);
        white-space: nowrap;
        cursor: pointer;
        transition: color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: 0;
          color: var(--uiTextPrimary);
        }

        &[aria-selected="true"] {
          color: var(--uiTextPrimary);

          &::after {
            content: "";
            position: absolute;
            right: 0;
            bottom: 0;
            left: 0;
            height: 2px;
            border-radius: 2px;
            background: var(--uiBrand);
          }
        }
      }
    }

    .tabStage {
      flex: 1;
      min-width: 0;
      min-height: 0;
      padding: var(--uiSpace8) var(--uiSpace24) var(--uiSpace24);
      overflow-y: auto;
      overflow-x: hidden;
    }

    .tabStageInner,
    .tabContent {
      display: flex;
      flex-direction: column;
      min-width: 0;
    }
  }

  @media (max-width: 640px) {
    display: flex;
    flex-direction: column;

    .settingsSidebar {
      flex-shrink: 0;
      padding: 0;
      border-right: 0;
      background: transparent;
      overflow: visible;

      .sidebarHeader {
        padding: 0 var(--uiSpace16) var(--uiSpace4);
      }

      .mobileOnly {
        display: inline-flex;
      }

      .settingsNav {
        flex-direction: row;
        flex-wrap: nowrap;
        gap: var(--uiSpace4);
        padding: var(--uiSpace8) var(--uiSpace16);
        overflow-x: auto;
        -webkit-overflow-scrolling: touch;

        .navGroup,
        .navGroupCapabilities,
        .navGroupBottom {
          display: contents;
          margin: 0;
          padding: 0;
          border: 0;
        }

        .navGroupLabel {
          display: none;
        }

        .settingsTab {
          flex: 0 0 auto;
          width: auto;
          height: 40px;
          padding: 0 var(--uiSpace12);
          white-space: nowrap;
        }
      }
    }

    .settingsMain {
      flex: 1;
      min-height: 0;

      .contentHeader {
        padding: 0 var(--uiSpace16);

        &.singleHeader {
          display: none;
        }

        .closeButton {
          display: none;
        }
      }

      .tabStage {
        padding: var(--uiSpace8) var(--uiSpace16) var(--uiSpace24);
      }
    }
  }
}
</style>

<style lang="scss">
// 设置里的内容区照常可滚动，但不显示任何滚动条。
.settingsDialog.modalDialogPanel {
  &,
  * {
    scrollbar-width: none;
  }

  *::-webkit-scrollbar,
  &::-webkit-scrollbar {
    display: none;
  }
}
</style>
