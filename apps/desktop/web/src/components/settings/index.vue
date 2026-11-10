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
      <!-- 高度变化时外层跟着伸缩；打开过的分类保持挂载，切换时不丢未保存的编辑。 -->
      <div ref="stage" class="tabStage">
        <div ref="stageInner" @transitionrun="partMotionStart" @transitionend="partMotionEnd" @transitioncancel="partMotionEnd">
          <template v-for="tab in settingsTabs" :key="tab.id">
            <div v-if="visitedTabs.has(tab.id)" v-show="activeTab.id === tab.id" ref="tabElements" class="tabContent" :data-tab="tab.id">
              <section
                v-for="part in tab.parts"
                :key="part.id"
                class="settingsPart"
                :class="{ collapsed: tab.parts.length > 1 && partCollapsed(part.id) }"
                :data-part="part.id"
                :data-collapsible="tab.parts.length > 1 || undefined"
                :aria-label="part.label"
                @pointerdown="settlePart(part.id)"
                @focusin="settlePart(part.id)">
                <h2 v-if="tab.parts.length > 1" class="partTitle">
                  <button type="button" class="partToggle" :aria-expanded="!partCollapsed(part.id)" :aria-controls="`${instanceId}-${part.id}`" @click="togglePart(part.id)">
                    <span>{{ part.label }}</span>
                    <icon-chevron-down class="partChevron" :size="16" aria-hidden="true" />
                  </button>
                </h2>
                <div :id="`${instanceId}-${part.id}`" class="partBody" :inert="tab.parts.length > 1 && partCollapsed(part.id)">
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
  </el-dialog>
</template>

<script setup lang="ts">
import { defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef, useId, watch } from "vue";
import type { Component } from "vue";
import { hasDesktopUpdate } from "@/stores/desktopUpdate";
import { hostCapabilities } from "@/lib/host";
import { appMode } from "@/lib/appMode";
import {
  IconAdjustments,
  IconChevronDown,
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
            part("audioTranscription", "音频转写", () => import("./panels/audioTranscription.vue"), true),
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
  ...(hostCapabilities.agent
    ? [{
        id: "personalization",
        label: "个性化",
        icon: IconUserCog,
        parts: [part("personalization", "个性化", () => import("./panels/personalization.vue"), true)],
      }]
    : []),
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

// 刚切分类的一段时间里，新分类的小节可能同时开始展开，外层仍按伸缩处理，免得把分类间的高度差直接跳过去。
const tabSwitchWindow = 600;
let tabSwitchedAt = -Infinity;
function openTab(tab: SettingsTab) {
  if (tab.id !== activeTab.value.id) tabSwitchedAt = performance.now();
  visitedTabs.add(tab.id);
  activeTab.value = tab;
}

// 分类里有多个小节时，每节可折叠：超过三项（.settingRow）的默认折叠。
// 内容读取中（根元素 aria-busy）或尚未渲染时先折叠，免得先展开再收起；主人点过这一节或跳转到这一节后不再自动改变。
const collapseAbove = 3;
// Coda 与 Work 各有一个设置实例，小节的 DOM id 要带实例前缀。
const instanceId = useId();
const partStates = reactive(new Map<string, { collapsed: boolean; settled: boolean }>());
const partCollapsed = (id: string) => partStates.get(id)?.collapsed ?? true;
function settlePart(id: string, collapsed = partCollapsed(id)) {
  partStates.set(id, { collapsed, settled: true });
}
function togglePart(id: string) {
  settlePart(id, !partCollapsed(id));
}
function syncAutoCollapse() {
  stageInner.value?.querySelectorAll<HTMLElement>(".settingsPart[data-collapsible]").forEach(section => {
    const id = section.dataset.part!;
    if (partStates.get(id)?.settled) return;
    const inner = section.querySelector(".partInner");
    const root = inner?.firstElementChild;
    if (!inner || !root || root.getAttribute("aria-busy") === "true") return;
    const collapsed = inner.querySelectorAll(".settingRow").length > collapseAbove;
    if (partStates.get(id)?.collapsed !== collapsed) partStates.set(id, { collapsed, settled: false });
  });
}

// 切换分类、内容增减时外层高度从旧值伸缩到新值。小节折叠自身已有过渡：外层静止时直接跟随，不叠两层动画；
// 外层还在伸缩时（如刚切分类、小节读完展开）每次从当前高度重新伸向新高度，不跳变。
const stage = ref<HTMLElement>();
const stageInner = ref<HTMLElement>();
let stageHeight = 0;
let stageAnimation: Animation | undefined;
let partMotion = 0;
const motionToken = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
function isPartMotion(event: TransitionEvent) {
  return event.propertyName === "grid-template-rows" && (event.target as HTMLElement).classList.contains("partBody");
}
function partMotionStart(event: TransitionEvent) {
  if (isPartMotion(event)) partMotion++;
}
function partMotionEnd(event: TransitionEvent) {
  if (isPartMotion(event)) partMotion = Math.max(0, partMotion - 1);
}
function followStage(next: number) {
  const element = stage.value;
  const previous = stageHeight;
  // 对话框关闭时高度为 0，不记录，重新打开时不从 0 展开。
  if (!element || !next) return;
  stageHeight = next;
  const switching = performance.now() - tabSwitchedAt < tabSwitchWindow;
  if (!previous || (partMotion && !stageAnimation && !switching) || Math.abs(next - previous) < 1) return;
  const duration = parseFloat(motionToken("--uiDurationSlow")) || 0;
  if (!duration) return;
  const from = stageAnimation ? element.offsetHeight : previous;
  stageAnimation?.cancel();
  // 在 ResizeObserver 回调里新建的动画下一帧才生效，先用行内高度钉住起点，这一帧不露出新高度。
  element.style.height = `${from}px`;
  const animation = element.animate([{ height: `${from}px` }, { height: `${next}px` }], { duration, easing: motionToken("--uiEaseOutExpo") });
  stageAnimation = animation;
  animation.onfinish = () => {
    if (stageAnimation !== animation) return;
    stageAnimation = undefined;
    element.style.height = "";
  };
}
const stageObserver = new ResizeObserver(([entry]) => {
  if (entry) followStage(entry.borderBoxSize[0]?.blockSize ?? entry.contentRect.height);
});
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
// 打开设置时预载所有分类的面板：首次切到某个分类时内容同一帧就位，高度不会先缩后涨。
// ACT: __asyncLoader 是 Vue 异步组件的内部加载入口（SSR 水合也用它），加载后新实例同步渲染；Vue 改名时这里退化为不预载，只是首次切换多一段伸缩。
// 预载失败不在这里报：异步组件失败后会清掉请求，真正挂载时重新加载并照常报错。
type AsyncPart = { __asyncLoader?: () => Promise<unknown> };
function preloadParts() {
  settingsTabs.forEach(tab => tab.parts.forEach(item => void (item.component as AsyncPart).__asyncLoader?.().catch(() => {})));
}
watch(visible, value => {
  if (!value) return;
  stageHeight = 0;
  preloadParts();
  if (initialPanel) void reveal(initialPanel);
}, { immediate: true });

// 指向分类里的某一项时，打开该分类、展开并滚到那一项。
async function reveal(id?: string) {
  const tab = findTab(id);
  if (!tab) return;
  openTab(tab);
  // 分类与小节可能同名（如“账号”），要先按小节展开，再判断是否需要滚动。
  const isPart = tab.parts.some(item => item.id === id);
  if (isPart && tab.parts.length > 1) settlePart(id!, false);
  if (!isPart || tab.parts[0]?.id === id) return;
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
// el-dialog 首次打开才渲染正文，ref 在那之后才有值。
watch(stageInner, (element, previous) => {
  if (previous) {
    stageObserver.unobserve(previous);
    contentObserver.disconnect();
  }
  if (!element) return;
  stageObserver.observe(element);
  contentObserver.observe(element, { childList: true, subtree: true, attributes: true, attributeFilter: ["aria-busy"] });
  scheduleSync();
});
onBeforeUnmount(() => {
  window.removeEventListener("coda:account-login", onAccountLogin);
  window.removeEventListener("coda:open-providers", onOpenProviders);
  stageObserver.disconnect();
  contentObserver.disconnect();
  cancelAnimationFrame(syncFrame);
  stageAnimation?.cancel();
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

    // 分类栏与内容之间的 20px 间隙也要盖住，吸顶的小节标题紧贴在它下面。
    &::after {
      content: "";
      position: absolute;
      top: 100%;
      inset-inline: 0;
      height: var(--uiSpace20);
      background: var(--uiBgElevated);
      pointer-events: none;
    }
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

  // 只在纵向裁切：可点击行的悬停底板左右外扩 8px，不能被裁掉；clip 不建滚动容器，分类栏照常吸顶。
  .tabStage {
    min-width: 0;
    overflow-x: visible;
    overflow-y: clip;
  }

  .tabContent {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .settingsPart {
    min-width: 0;
    scroll-margin-top: calc(48px + var(--uiSpace4) * 2 + var(--uiSpace20));

    & + .settingsPart {
      border-top: 1px solid var(--uiBorderDefault);
    }

    // 小节标题吸在分类栏（高 48 + 上下内边距 4）及其下方 20px 间隙之后，滚到小节中段也能随手折叠；只在本小节范围内吸附。
    // 不透明底盖住滚过的内容，左右外扩 8px 与正文内边距对齐。
    .partTitle {
      position: sticky;
      top: calc(48px + var(--uiSpace4) * 2 + var(--uiSpace20));
      z-index: 1;
      margin: 0 calc(var(--uiSpace8) * -1);
      padding-inline: var(--uiSpace8);
      background: var(--uiBgElevated);
      font: inherit;
    }

    // 展开的小节标题下加一条细线，与正文隔开。
    &:not(.collapsed) .partTitle {
      box-shadow: 0 1px 0 var(--uiBorderSubtle);
    }

    // 小节标题整行可点，悬停底板与可点击设置行一样左右外扩 8px。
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
      text-align: start;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-visible {
        outline: 0;
        background: var(--uiFillSubtle);
      }

      // 标题前一条色标：展开时品牌色，折叠时灰，一眼分清小节边界与开合。
      &::before {
        content: "";
        flex-shrink: 0;
        width: 3px;
        height: 14px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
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
      .partToggle::before { background: var(--uiBorderControl); }
      .partChevron { transform: rotate(-90deg); }
      .partBody { grid-template-rows: 0fr; }
      .partInner { opacity: 0; }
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
