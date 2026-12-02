<template>
  <div class="general">
    <div class="settingRow">
      <div class="settingRowText">
        <span id="workCanvasVisibleTitle" class="settingRowTitle">显示画布</span>
        <span class="settingRowDesc">{{ onlyCanvasEnabled ? "画布与协作空间至少保留一项显示。" : "在 Coda for Work 中显示画布工程、素材库与画布工作台。" }}</span>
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

    <template v-if="generalSettings.workCanvasVisible">
      <div class="settingRow">
        <div class="settingRowText">
          <span id="canvasCompositingTitle" class="settingRowTitle">工作台合成优化</span>
          <span class="settingRowDesc">可能增加显存占用并导致模糊。</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch
            :modelValue="generalSettings.canvasCompositingEnabled"
            aria-labelledby="canvasCompositingTitle"
            @change="value => updateGeneralSettings({ canvasCompositingEnabled: value })" />
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <span id="canvasEdgeAnimationTitle" class="settingRowTitle">节点连线动画</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch
            :modelValue="generalSettings.canvasEdgeAnimationEnabled"
            aria-labelledby="canvasEdgeAnimationTitle"
            @change="value => updateGeneralSettings({ canvasEdgeAnimationEnabled: value })" />
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <span id="canvasEdgeColorTitle" class="settingRowTitle">节点连线高亮颜色</span>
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

      <nodeMenuSettings />
      <canvasShortcuts />
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { generalSettings, updateGeneralSettings } from "@/stores/settings";
import { setWorkCanvasVisible, setWorkCollabVisible } from "@/lib/modeRoute";
import { toast } from "@/components/ui/toast";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import canvasShortcuts from "./canvasShortcuts.vue";
import nodeMenuSettings from "./nodeMenuSettings.vue";

const switchingCanvas = ref(false);
const switchingCollab = ref(false);
const onlyCanvasEnabled = computed(() => generalSettings.value.workCanvasVisible && !generalSettings.value.workCollabVisible);
const onlyCollabEnabled = computed(() => generalSettings.value.workCollabVisible && !generalSettings.value.workCanvasVisible);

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

const defaultEdgeColor = "#C03E35";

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
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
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
}
</style>
