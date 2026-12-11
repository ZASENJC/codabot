<template>
  <div class="general">
    <div class="settingSubTitle">功能显示</div>
    <div class="settingRow">
      <div class="settingRowText">
        <span id="workCanvasVisibleTitle" class="settingRowTitle">显示画布</span>
        <span class="settingRowDesc">{{ onlyCanvasEnabled ? "画布与协作空间至少保留一项显示。" : "在 Coda for Work 中显示画布工程与画布工作台。" }}</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="generalSettings.workCanvasVisible"
          :loading="switchingCanvas"
          :disabled="onlyCanvasEnabled || switchingCollab"
          aria-labelledby="workCanvasVisibleTitle"
          @change="toggleCanvasVisible" />
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="workCollabVisibleTitle" class="settingRowTitle">显示协作空间</span>
        <span class="settingRowDesc">{{ onlyCollabEnabled ? "画布与协作空间至少保留一项显示。" : "在 Coda for Work 中显示团队协作空间（待办、文档、知识库与调研）。" }}</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="generalSettings.workCollabVisible"
          :loading="switchingCollab"
          :disabled="onlyCollabEnabled || switchingCanvas"
          aria-labelledby="workCollabVisibleTitle"
          @change="toggleCollabVisible" />
      </div>
    </div>

    <template v-if="generalSettings.workCollabVisible && canManageNotionPlugin">
      <div class="settingSubTitle">协作空间插件</div>
      <div class="settingRow">
        <div class="settingRowText">
          <span id="workNotionPluginTitle" class="settingRowTitle">Notion 导入插件</span>
          <span class="settingRowDesc">开启后可在协作空间通过 Notion API 直连或 Markdown &amp; CSV 导出包一键导入文档、知识库与 TODO（与插件市场开关同步）。</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch
            :modelValue="notionPluginEnabled"
            :loading="notionPluginBusy"
            :disabled="notionPluginLoading || !notionPluginAvailable"
            aria-labelledby="workNotionPluginTitle"
            @change="toggleNotionPlugin" />
        </div>
      </div>
    </template>

    <template v-if="generalSettings.workCanvasVisible">
      <div class="settingSubTitle">画布与连线</div>
      <div class="settingRow">
        <div class="settingRowText">
          <span id="canvasEdgeColorTitle" class="settingRowTitle">节点连线高亮颜色</span>
          <span class="settingRowDesc">选中或悬停节点时连线的高亮方式。</span>
        </div>
        <div class="settingRowControl">
          <selectBox
            class="edgeColorSelect"
            :modelValue="generalSettings.canvasEdgeColorMode"
            aria-label="节点连线颜色模式"
            @change="value => updateGeneralSettings({ canvasEdgeColorMode: value as 'none' | 'theme' | 'custom' })">
            <selectOption label="不使用高亮颜色" value="none" />
            <selectOption label="跟随主题色" value="theme" />
            <selectOption label="自选颜色" value="custom" />
          </selectBox>
          <label
            v-if="generalSettings.canvasEdgeColorMode === 'custom'"
            class="colorPickerSwatch"
            :title="edgeColor">
            <span class="colorPickerDot" :style="{ backgroundColor: edgeColor }" aria-hidden="true" />
            <input
              class="colorPickerInput"
              type="color"
              :value="edgeColor"
              aria-label="节点连线自选颜色"
              @input="onEdgeColorChange"
              @change="onEdgeColorChange" />
          </label>
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <span id="canvasEdgeAnimationTitle" class="settingRowTitle">节点连线动画</span>
          <span class="settingRowDesc">运行时以虚线流动展示节点数据流向。</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch
            :modelValue="generalSettings.canvasEdgeAnimationEnabled"
            aria-labelledby="canvasEdgeAnimationTitle"
            @change="value => updateGeneralSettings({ canvasEdgeAnimationEnabled: value })" />
        </div>
      </div>

      <section class="workFoldSection" :class="{ collapsed: !expanded.nodeMenu }" aria-label="节点菜单管理">
        <button
          type="button"
          class="workFoldToggle"
          :aria-expanded="expanded.nodeMenu"
          :aria-controls="`${sectionId}-nodeMenu`"
          @click="toggleSection('nodeMenu')">
          <span class="workFoldText">
            <span class="workFoldTitle">节点菜单管理</span>
            <span class="workFoldDesc">自定义添加节点菜单的顺序、分组与显隐</span>
          </span>
          <icon-chevron-down class="workFoldChevron" :size="16" aria-hidden="true" />
        </button>
        <div :id="`${sectionId}-nodeMenu`" class="workFoldBody" :inert="!expanded.nodeMenu">
          <div class="workFoldInner">
            <nodeMenuSettings v-if="mountedSections.nodeMenu" hideTitle />
          </div>
        </div>
      </section>

    </template>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, onBeforeUnmount, onMounted, reactive, ref, useId } from "vue";
import { IconChevronDown } from "@tabler/icons-vue";
import { generalSettings, updateGeneralSettings } from "@/stores/settings";
import { hostCapabilities } from "@/lib/host";
import { setWorkCanvasVisible, setWorkCollabVisible } from "@/lib/modeRoute";
import { isRemoteConnection } from "@/lib/platform";
import { toast } from "@/components/ui/toast";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import nodeMenuSettings from "./nodeMenuSettings.vue";

type FoldSectionKey = "nodeMenu";
const sectionId = useId();
const expanded = reactive<Record<FoldSectionKey, boolean>>({ nodeMenu: false });
const mountedSections = reactive<Record<FoldSectionKey, boolean>>({ nodeMenu: false });

function toggleSection(key: FoldSectionKey) {
  const next = !expanded[key];
  if (next) mountedSections[key] = true;
  expanded[key] = next;
}

const switchingCanvas = ref(false);
const switchingCollab = ref(false);
const onlyCanvasEnabled = computed(() => generalSettings.value.workCanvasVisible && !generalSettings.value.workCollabVisible);
const onlyCollabEnabled = computed(() => generalSettings.value.workCollabVisible && !generalSettings.value.workCanvasVisible);

const requestHeaders = { "x-coda-workspace": "1" };
const canManageNotionPlugin = computed(() => hostCapabilities.pluginManage && !isRemoteConnection);
const notionPluginAvailable = ref(false);
const notionPluginEnabled = ref(false);
const notionPluginLoading = ref(false);
const notionPluginBusy = ref(false);

async function loadNotionPluginState() {
  if (!canManageNotionPlugin.value) return;
  notionPluginLoading.value = true;
  try {
    const { data } = await axios.get<{
      code?: number;
      data?: { canManage?: boolean; tools?: Array<{ name?: string; enabled?: boolean; installed?: boolean }> };
    }>("/api/tools/get", {
      headers: { ...requestHeaders, "Cache-Control": "no-cache" },
    });
    const entry = data?.code === 200 && Array.isArray(data.data?.tools)
      ? data.data.tools.find(item => item?.name === "notionImport")
      : undefined;
    notionPluginAvailable.value = Boolean(entry && entry.installed !== false && data?.data?.canManage === true);
    notionPluginEnabled.value = Boolean(entry && entry.installed !== false && entry.enabled !== false);
  } catch {
    notionPluginAvailable.value = false;
  } finally {
    notionPluginLoading.value = false;
  }
}

async function toggleNotionPlugin(value: boolean) {
  if (notionPluginBusy.value || !notionPluginAvailable.value) return;
  notionPluginBusy.value = true;
  try {
    const { data } = await axios.put<{ code?: number; message?: string }>(
      "/api/tools/setEnabled",
      { name: "notionImport", enabled: value },
      { headers: requestHeaders },
    );
    if (data?.code !== 200) throw new Error(data?.message || "更新 Notion 导入插件状态失败");
    notionPluginEnabled.value = value;
    window.dispatchEvent(new CustomEvent("coda:plugin-installed", { detail: { type: "tool", name: "notionImport" } }));
    toast.success(value ? "Notion 导入插件已启用" : "Notion 导入插件已停用");
  } catch (err) {
    toast.error(axios.isAxiosError(err) ? err.response?.data?.message || "更新 Notion 导入插件状态失败" : err instanceof Error ? err.message : "更新 Notion 导入插件状态失败");
  } finally {
    notionPluginBusy.value = false;
  }
}

function onPluginChanged(event: Event) {
  const detail = (event as CustomEvent<{ type?: string; name?: string }>).detail;
  if (!detail?.type || (detail.type === "tool" && (!detail.name || detail.name === "notionImport"))) {
    void loadNotionPluginState();
  }
}

onMounted(() => {
  window.addEventListener("coda:plugin-installed", onPluginChanged);
  void loadNotionPluginState();
});

onBeforeUnmount(() => {
  window.removeEventListener("coda:plugin-installed", onPluginChanged);
});

async function toggleCanvasVisible(value: boolean) {
  if (switchingCanvas.value || switchingCollab.value) return;
  switchingCanvas.value = true;
  try {
    await setWorkCanvasVisible(value);
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "保存画布显示开关失败，请重试");
  } finally {
    switchingCanvas.value = false;
  }
}

async function toggleCollabVisible(value: boolean) {
  if (switchingCanvas.value || switchingCollab.value) return;
  switchingCollab.value = true;
  try {
    await setWorkCollabVisible(value);
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "保存协作空间显示开关失败，请重试");
  } finally {
    switchingCollab.value = false;
  }
}

const defaultEdgeColor = "#2F8ADC";

function normalizeHexColor(value: string | undefined): string {
  const trimmed = value?.trim() ?? "";
  return /^#[\da-f]{6}$/i.test(trimmed) ? trimmed.toLowerCase() : defaultEdgeColor.toLowerCase();
}

const edgeColor = computed(() => normalizeHexColor(generalSettings.value.canvasEdgeColor));

function onEdgeColorChange(event: Event) {
  const input = event.target as HTMLInputElement;
  const next = normalizeHexColor(input.value);
  if (next !== generalSettings.value.canvasEdgeColor.toLowerCase()) {
    updateGeneralSettings({ canvasEdgeColor: next });
  }
}
</script>

<style lang="scss" scoped>
.general {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .edgeColorSelect {
    width: 152px;
  }

  .colorPickerSwatch {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 32px;
    height: 32px;
    padding: var(--uiSpace4);
    box-sizing: border-box;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillStrong);
    }

    &:has(:focus-visible) {
      background: var(--uiInputFocusBg);
      box-shadow: none;
    }

    .colorPickerDot {
      display: block;
      width: 100%;
      height: 100%;
      border-radius: var(--uiRadiusSm);
      box-shadow: inset 0 0 0 1px var(--uiBorderDefault);
    }

    .colorPickerInput {
      position: absolute;
      inset: 0;
      width: 100%;
      height: 100%;
      margin: 0;
      padding: 0;
      border: 0;
      opacity: 0;
      cursor: pointer;

      &:focus-visible {
        outline: none;
      }
    }

    @media (max-width: 640px), (pointer: coarse) {
      &::before {
        position: absolute;
        top: 50%;
        left: 50%;
        width: max(100%, 44px);
        height: max(100%, 44px);
        transform: translate(-50%, -50%);
        content: "";
      }
    }

    @media (prefers-reduced-motion: reduce) {
      transition: none;
    }
  }

  .workFoldSection {
    min-width: 0;
    margin-top: var(--uiSpace16);
    border-top: 1px solid var(--uiBorderSubtle);

    & + .workFoldSection {
      margin-top: 0;
    }

    .workFoldToggle {
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);
      box-sizing: border-box;
      width: calc(100% + var(--uiSpace16));
      min-height: 54px;
      margin-inline: calc(var(--uiSpace8) * -1);
      padding: var(--uiSpace10) var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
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

      .workFoldText {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: 2px;
        min-width: 0;
      }

      .workFoldTitle {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 600;
        line-height: var(--uiLineBodySm);
      }

      .workFoldDesc {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
      }

      .workFoldChevron {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
        transition: transform var(--uiDurationBase) var(--uiEaseStandard);
      }
    }

    .workFoldBody {
      display: grid;
      grid-template-rows: 1fr;
      transition: grid-template-rows var(--uiDurationSlow) var(--uiEaseOutExpo);
    }

    .workFoldInner {
      min-width: 0;
      min-height: 0;
      overflow-x: visible;
      overflow-y: clip;
      padding-bottom: var(--uiSpace16);
      transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
    }

    &.collapsed {
      .workFoldChevron {
        transform: rotate(-90deg);
      }

      .workFoldBody {
        grid-template-rows: 0fr;
      }

      .workFoldInner {
        opacity: 0;
        padding-bottom: 0;
      }
    }
  }
}
</style>
