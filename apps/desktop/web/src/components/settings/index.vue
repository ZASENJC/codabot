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
          <button
            v-for="tab in settingsTabs"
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
        </nav>
      </aside>
      <div class="settingsMain">
        <header class="contentHeader">
          <h2 class="contentTitle">{{ activeTab.label }}</h2>
          <button type="button" class="closeButton" aria-label="关闭设置" @click="visible = false">
            <icon-x :size="16" aria-hidden="true" />
          </button>
        </header>
        <!-- 打开过的分类保持挂载，切换时不丢未保存的编辑。 -->
        <div ref="stage" class="tabStage">
          <div ref="stageInner" class="tabStageInner">
            <template v-for="tab in settingsTabs" :key="tab.id">
              <div v-if="visitedTabs.has(tab.id)" v-show="activeTab.id === tab.id" ref="tabElements" class="tabContent" :data-tab="tab.id">
                <section
                  v-for="(part, partIndex) in tab.parts"
                  :key="part.id"
                  class="settingsPart"
                  :class="{ collapsed: tab.parts.length > 1 && partCollapsed(part.id, partIndex) }"
                  :data-part="part.id"
                  :data-part-index="partIndex"
                  :data-default-collapsed="part.defaultCollapsed ? 'true' : undefined"
                  :data-collapsible="tab.parts.length > 1 || undefined"
                  :aria-label="part.label"
                  @pointerdown="settlePart(part.id, partIndex)"
                  @focusin="settlePart(part.id, partIndex)">
                  <h3 v-if="tab.parts.length > 1" class="partTitle">
                    <button type="button" class="partToggle" :aria-expanded="!partCollapsed(part.id, partIndex)" :aria-controls="`${instanceId}-${part.id}`" @click="togglePart(part.id, partIndex)">
                      <span>{{ part.label }}</span>
                      <icon-chevron-down class="partChevron" :size="16" aria-hidden="true" />
                    </button>
                  </h3>
                  <div :id="`${instanceId}-${part.id}`" class="partBody" :inert="tab.parts.length > 1 && partCollapsed(part.id, partIndex)">
                    <div class="partInner">
                      <component :is="part.component" v-bind="part.needsVisible ? { visible: visible && activeTab.id === tab.id } : {}" />
                    </div>
                  </div>
                </section>
              </div>
            </template>
          </div>
        </div>
      </div>
    </div>
  </modalDialog>
</template>

<script setup lang="ts">
import { defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef, useId, watch } from "vue";
import type { Component } from "vue";
import { hasDesktopUpdate } from "@/stores/desktopUpdate";
import { appProduct } from "@/lib/appProduct";
import { hostCapabilities, isWeb } from "@/lib/host";
import { appMode } from "@/lib/appMode";
import dotBadge from "@/components/ui/dotBadge.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import {
  IconAdjustments,
  IconApps,
  IconBlocks,
  IconChevronDown,
  IconInfoCircle,
  IconPlugConnected,
  IconPuzzle,
  IconUserCog,
  IconUserCircle,
  IconX,
} from "@tabler/icons-vue";

type SettingsPart = { id: string; label: string; component: Component; needsVisible?: boolean; defaultCollapsed?: boolean };
type SettingsTab = { id: string; label: string; icon: Component; parts: SettingsPart[] };

const part = (id: string, label: string, load: () => Promise<{ default: Component }>, needsVisible = false, defaultCollapsed = false): SettingsPart =>
  ({ id, label, component: defineAsyncComponent(load), needsVisible, defaultCollapsed });

// 独立 App 或远程连接无「模块」栏时，仍在原位置保留对应模块设置入口；桌面 Coda Bot 统一在「模块」弹窗配置。
const showWorkInGeneral = !isWeb && !hostCapabilities.modules && (appProduct === "bot" || appProduct === "work");
const showOcrInExtensions = !hostCapabilities.modules && (appProduct === "bot" || appProduct === "science");

// 分类按「基础与个人 → 模块与拓展 → 关于」拆分为八项（规范 §11.3 D53 桌面双栏工作窗）：模块、插件与个性化各自独立成栏。
const settingsTabs: SettingsTab[] = [
  {
    id: "general",
    label: "通用",
    icon: IconAdjustments,
    parts: [
      part("ui", "界面", () => import("./panels/ui.vue")),
      ...(showWorkInGeneral ? [part("canvas", "Coda for Work", () => import("./panels/general/index.vue"))] : []),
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
  ...(hostCapabilities.agent
    ? [{
        id: "personalization",
        label: "个性化",
        icon: IconUserCog,
        parts: [part("personalization", "个性化", () => import("./panels/personalization.vue"), true)],
      }]
    : []),
  ...(hostCapabilities.modules
    ? [{
        id: "modules",
        label: "模块",
        icon: IconBlocks,
        parts: [part("modules", "模块", () => import("./panels/modules.vue"), true)],
      }]
    : []),
  ...(hostCapabilities.pluginManage
    ? [{
        id: "plugins",
        label: "插件",
        icon: IconPuzzle,
        parts: [part("pluginMarket", "插件", () => import("./panels/pluginMarket/index.vue"), true)],
      }]
    : []),
  ...(hostCapabilities.pluginManage
    ? [{
        id: "extensions",
        label: "扩展",
        icon: IconApps,
        parts: [
          part("ffmpeg", "FFmpeg", () => import("./panels/pluginMarket/ffmpeg.vue"), true),
          part("audioTranscription", "音频转写", () => import("./panels/audioTranscription.vue"), true),
          ...(showOcrInExtensions ? [part("ocr", "OCR", () => import("./panels/ocr.vue"), true)] : []),
        ],
      }]
    : []),
  {
    id: "connect",
    label: "连接",
    icon: IconPlugConnected,
    parts: [
      ...(hostCapabilities.deviceLink ? [part("deviceLink", "设备互联", () => import("./panels/deviceLink.vue"), true)] : []),
      ...(hostCapabilities.mcp || hostCapabilities.pluginManage ? [part("mcp", "MCP", () => import("./panels/mcp/index.vue"), true)] : []),
    ],
  },
  {
    id: "about",
    label: "关于",
    icon: IconInfoCircle,
    parts: [
      part("about", "关于", () => import("./panels/about.vue")),
      ...(hostCapabilities.developer ? [part("developer", "开发者选项", () => import("./panels/developer/index.vue"), false, true)] : []),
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

const stage = ref<HTMLElement>();
const stageInner = ref<HTMLElement>();

function openTab(tab: SettingsTab) {
  const changed = tab.id !== activeTab.value.id;
  visitedTabs.add(tab.id);
  activeTab.value = tab;
  if (changed && stage.value) stage.value.scrollTop = 0;
}

// 分类里有多个小节时，首节默认展开（避免切入分类只看到全部折叠的标题），后续长小节超过三项（.settingRow）才默认折叠。
// 次级小节读取中（根元素 aria-busy）或尚未渲染时先保持折叠，免得先展开再收起；主人点过这一节或跳转到这一节后不再自动改变。
const collapseAbove = 3;
// Coda 与 Work 各有一个设置实例，小节的 DOM id 要带实例前缀。
const instanceId = useId();
const partStates = reactive(new Map<string, { collapsed: boolean; settled: boolean }>());
const partCollapsed = (id: string, index = 1) => partStates.get(id)?.collapsed ?? index > 0;
function settlePart(id: string, index = 1, collapsed = partCollapsed(id, index)) {
  partStates.set(id, { collapsed, settled: true });
}
function togglePart(id: string, index = 1) {
  settlePart(id, index, !partCollapsed(id, index));
}
function syncAutoCollapse() {
  stageInner.value?.querySelectorAll<HTMLElement>(".settingsPart[data-collapsible]").forEach(section => {
    const id = section.dataset.part!;
    if (partStates.get(id)?.settled) return;
    if (section.dataset.defaultCollapsed === "true") {
      if (partStates.get(id)?.collapsed !== true) partStates.set(id, { collapsed: true, settled: false });
      return;
    }
    const isPrimaryPart = section.dataset.partIndex === "0";
    if (isPrimaryPart) {
      if (partStates.get(id)?.collapsed !== false) partStates.set(id, { collapsed: false, settled: false });
      return;
    }
    const inner = section.querySelector(".partInner");
    const root = inner?.firstElementChild;
    if (!inner || !root || root.getAttribute("aria-busy") === "true") return;
    const collapsed = inner.querySelectorAll(".settingRow").length > collapseAbove;
    if (partStates.get(id)?.collapsed !== collapsed) partStates.set(id, { collapsed, settled: false });
  });
}

// 推迟到下一帧再数：面板常在挂载后才置 aria-busy 开始读取，同步数会先按“读取前”的项数展开、读完又收起。
let syncFrame = 0;
function scheduleSync() {
  if (syncFrame) return;
  syncFrame = requestAnimationFrame(() => {
    syncFrame = 0;
    syncAutoCollapse();
  });
}
const contentObserver = new MutationObserver(scheduleSync);
// 打开设置时预载所有分类的面板：首次切到某个分类时内容同一帧就位。
// ACT: __asyncLoader 是 Vue 异步组件的内部加载入口（SSR 水合也用它），加载后新实例同步渲染；Vue 改名时这里退化为不预载。
// 预载失败不在这里报：异步组件失败后会清掉请求，真正挂载时重新加载并照常报错。
type AsyncPart = { __asyncLoader?: () => Promise<unknown> };
function preloadParts() {
  settingsTabs.forEach(tab => tab.parts.forEach(item => void (item.component as AsyncPart).__asyncLoader?.().catch(() => {})));
}
watch(visible, value => {
  if (!value) return;
  preloadParts();
  if (initialPanel) void reveal(initialPanel);
}, { immediate: true });

// 指向分类里的某一项时，打开该分类、展开并滚到那一项。
async function reveal(id?: string) {
  const tab = findTab(id);
  if (!tab) return;
  openTab(tab);
  // 分类与小节可能同名（如“账号”），要先按小节展开，再判断是否需要滚动。
  const partIndex = tab.parts.findIndex(item => item.id === id);
  if (partIndex >= 0 && tab.parts.length > 1) settlePart(id!, partIndex, false);
  if (partIndex <= 0) return;
  await nextTick();
  tabElements.value.find(item => item.dataset.tab === tab.id)
    ?.querySelector(`[data-part="${id}"]`)?.scrollIntoView({ block: "start", behavior: "smooth" });
}

watch(() => initialPanel, id => { void reveal(id); }, { immediate: true });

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
// modalDialog 首次打开才渲染正文，ref 在那之后才有值。
watch(stageInner, (element, previous) => {
  if (previous) contentObserver.disconnect();
  if (!element) return;
  contentObserver.observe(element, { childList: true, subtree: true, attributes: true, attributeFilter: ["aria-busy"] });
  scheduleSync();
});
onBeforeUnmount(() => {
  window.removeEventListener("coda:account-login", onAccountLogin);
  window.removeEventListener("coda:open-providers", onOpenProviders);
  contentObserver.disconnect();
  cancelAnimationFrame(syncFrame);
});
</script>

<style lang="scss" scoped>
.settings {
  display: grid;
  grid-template-columns: 188px minmax(0, 1fr);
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
    gap: var(--uiSpace2);
    min-width: 0;
    min-height: 0;
    padding: var(--uiSpace16) var(--uiSpace8);
    border-right: 1px solid var(--uiBorderSubtle);
    background: var(--uiFillSubtle);
    overflow-y: auto;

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
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;

      // 单激活互斥（§12）：鼠标悬停其他项时，清除残留键盘焦点底板，避免双高亮。
      &:has(.settingsTab:hover) .settingsTab:focus-visible:not(:hover):not([aria-pressed="true"]) {
        background: transparent;
        color: var(--uiTextSecondary);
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

    // 标题栏与下方内容之间无分隔细线，统一留白 16px（§5、D43）。
    .contentHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      flex-shrink: 0;
      gap: var(--uiSpace12);
      padding: var(--uiSpace16) var(--uiSpace24);
      background: var(--uiBgElevated);

      .contentTitle {
        margin: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontTitle);
        font-weight: 600;
        line-height: var(--uiLineTitle);
        letter-spacing: -0.012em;
      }
    }

    .tabStage {
      flex: 1;
      min-width: 0;
      min-height: 0;
      padding: 0 var(--uiSpace24) var(--uiSpace24);
      overflow-y: auto;
      overflow-x: hidden;
    }

    .tabStageInner,
    .tabContent {
      display: flex;
      flex-direction: column;
      min-width: 0;
    }

    .settingsPart {
      min-width: 0;
      scroll-margin-top: 0;

      & + .settingsPart {
        border-top: 1px solid var(--uiBorderSubtle);
      }

      // 小节标题吸顶于滚动区顶部，无左侧竖条、无底部投影细线（§11.7、D43）。
      .partTitle {
        position: sticky;
        top: 0;
        z-index: 1;
        margin: 0 calc(var(--uiSpace8) * -1);
        padding-inline: var(--uiSpace8);
        background: var(--uiBgElevated);
        font: inherit;
      }

      .partToggle {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        box-sizing: border-box;
        width: calc(100% + var(--uiSpace16));
        min-height: 52px;
        margin-inline: calc(var(--uiSpace8) * -1);
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: transparent;
        color: var(--uiTextPrimary);
        font: inherit;
        font-size: var(--uiFontTitleSm);
        font-weight: 600;
        line-height: var(--uiLineTitleSm);
        letter-spacing: -0.006em;
        text-align: start;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillSubtle);
        }

        &:focus-visible {
          outline: 0;
          background: var(--uiFillDefault);
        }

        > span {
          flex: 1;
          min-width: 0;
        }

        .partChevron {
          flex-shrink: 0;
          color: var(--uiTextTertiary);
          transition: transform var(--uiDurationBase) var(--uiEaseStandard);
        }
      }

      // 折叠用 0fr ↔ 1fr 让高度随内容伸缩，内容同时淡出淡入。
      .partBody {
        display: grid;
        grid-template-rows: 1fr;
        transition: grid-template-rows var(--uiDurationSlow) var(--uiEaseOutExpo);
      }

      .partInner {
        min-width: 0;
        min-height: 0;
        overflow-x: visible;
        overflow-y: clip;
        transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
      }

      // 底部留白放在面板根上：放在 partInner 自身会让 0fr 收不到 0。
      &[data-collapsible] .partInner > :deep(*) {
        padding-bottom: var(--uiSpace20);
      }

      &.collapsed {
        .partChevron { transform: rotate(-90deg); }
        .partBody { grid-template-rows: 0fr; }
        .partInner { opacity: 0; }
      }
    }
  }

  @media (max-width: 640px) {
    display: flex;
    flex-direction: column;

    .settingsSidebar {
      flex-shrink: 0;
      gap: 0;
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
        display: none;
      }

      .tabStage {
        padding: 0 var(--uiSpace16) var(--uiSpace24);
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
