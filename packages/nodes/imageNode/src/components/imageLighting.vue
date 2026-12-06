<template>
  <teleport :to="target ?? 'body'" :disabled="!target">
    <section v-show="!!target" class="lightingPanel nodrag nopan nowheel" aria-label="图片打光" @pointerdown.stop @mousedown.stop @dblclick.stop @wheel.stop @keydown.stop>
      <header class="panelHeader">
        <div><icon-sun :size="18" /><strong>打光</strong><span>调整光线，保留画面</span></div>
        <el-button :icon="IconX" text :disabled="generating" aria-label="关闭打光" @click="emit('close')" />
      </header>
      <div class="lightingWorkspace">
        <div class="stageColumn">
          <imageLightingStage
            v-if="target"
            v-model:azimuth="settings.azimuth"
            v-model:elevation="settings.elevation"
            v-model:rimAzimuth="settings.rimAzimuth"
            v-model:rimElevation="settings.rimElevation"
            :src="src"
            :brightness="settings.brightness"
            :lightColor="settings.lightColor"
            :rimLight="settings.rimLight"
            :rimBrightness="settings.rimBrightness"
            :rimColor="settings.rimColor"
            :activeLight="activeLight"
            :disabled="busy"
            @selectLight="selectLight"
            @aspectRatio="sourceRatio = $event" />
          <div class="directionButtons" role="group" :aria-label="`${activeLightLabel}方向`">
            <button v-for="direction in directions" :key="direction.label" type="button" :disabled="busy" :aria-pressed="activeAzimuth === direction.azimuth && activeElevation === direction.elevation" @click="setDirection(direction)">{{ direction.label }}</button>
          </div>
        </div>
        <div class="parameterColumn">
          <div class="lightSelector" role="group" aria-label="编辑光源">
            <button type="button" :aria-pressed="activeLight === 'key'" :disabled="busy" @click="selectLight('key')">主光源</button>
            <button type="button" :aria-pressed="activeLight === 'rim'" :disabled="busy" @click="selectLight('rim')">轮廓光源</button>
          </div>
          <label class="rangeControl"><span>水平角 <b>{{ Math.round(activeAzimuth) }}°</b></span><input v-model.number="activeAzimuth" type="range" min="-180" max="180" :disabled="busy" :aria-label="`${activeLightLabel}水平角`" /></label>
          <label class="rangeControl"><span>俯仰角 <b>{{ Math.round(activeElevation) }}°</b></span><input v-model.number="activeElevation" type="range" min="-90" max="90" :disabled="busy" :aria-label="`${activeLightLabel}俯仰角`" /></label>
          <label class="rangeControl"><span>光照强度 <b>{{ activeBrightness }}%</b></span><input v-model.number="activeBrightness" type="range" min="0" max="100" :disabled="busy" :aria-label="`${activeLightLabel}亮度`" /></label>
          <div class="colorControl">
            <span>光线色彩</span>
            <div><input type="color" :value="activeColor" :disabled="busy" :aria-label="`${activeLightLabel}颜色`" @input="activeColor = ($event.target as HTMLInputElement).value" /><el-button text size="small" :disabled="busy || activeColor.toLowerCase() === '#ffffff'" @click="activeColor = '#ffffff'">{{ activeColor.toLowerCase() === '#ffffff' ? '白光' : '还原' }}</el-button></div>
          </div>
          <div class="switchControl"><span>启用轮廓光</span><el-switch v-model="settings.rimLight" :disabled="busy" aria-label="轮廓光" /></div>
        </div>
      </div>
      <div class="presetSection">
        <span class="sectionLabel">光影预设</span>
        <div class="presetGrid" role="group" aria-label="光影预设">
          <button v-for="preset in lightingPresets" :key="preset.id" type="button" :class="{ active: settings.preset === preset.id }" :disabled="busy" :aria-pressed="settings.preset === preset.id" @click="selectPreset(preset)">{{ preset.label }}</button>
        </div>
      </div>
      <div class="smartSection">
        <div class="switchControl"><span>智能模式</span><el-switch v-model="settings.smartMode" :disabled="busy" aria-label="智能模式" /></div>
        <el-input v-if="settings.smartMode" v-model="settings.smartDesc" type="textarea" :autosize="{ minRows: 2, maxRows: 5 }" :disabled="busy" placeholder="描述你想要的光影、氛围或局部细节…" aria-label="智能打光描述" />
      </div>
      <imageVariationGenerator v-model:generating="generating" :settings="settings" :source="source" :aspectRatio="sourceRatio" :prompt="buildLightingPrompt(settings)" :disabled="disabled" label="打光" @generated="emit('close')" />
    </section>
  </teleport>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useNode } from "@vue-flow/core";
import { ElButton, ElInput, ElSwitch } from "element-plus";
import { IconSun, IconX } from "@tabler/icons-vue";
import type { NodeMediaValue } from "@coda/nodes-scaffold/runtime";
import { buildLightingPrompt, lightingPresets, readLightingSettings, type LightingSettings } from "../imageLighting";
import imageLightingStage from "./imageLightingStage.vue";
import imageVariationGenerator from "./imageVariationGenerator.vue";

const props = defineProps<{ src: string; source?: NodeMediaValue; target?: HTMLElement; disabled?: boolean }>();
const emit = defineEmits<{ close: [] }>();
const { node } = useNode();
node.data.lighting = readLightingSettings(node.data.lighting);
const settings = computed(() => node.data.lighting as LightingSettings);
const activeLight = ref<"key" | "rim">("key");
const activeLightLabel = computed(() => activeLight.value === "key" ? "主光" : "轮廓光");
const activeAzimuth = computed({ get: () => activeLight.value === "key" ? settings.value.azimuth : settings.value.rimAzimuth, set: value => { settings.value[activeLight.value === "key" ? "azimuth" : "rimAzimuth"] = value; } });
const activeElevation = computed({ get: () => activeLight.value === "key" ? settings.value.elevation : settings.value.rimElevation, set: value => { settings.value[activeLight.value === "key" ? "elevation" : "rimElevation"] = value; } });
const activeBrightness = computed({ get: () => activeLight.value === "key" ? settings.value.brightness : settings.value.rimBrightness, set: value => { settings.value[activeLight.value === "key" ? "brightness" : "rimBrightness"] = value; } });
const activeColor = computed({ get: () => activeLight.value === "key" ? settings.value.lightColor : settings.value.rimColor, set: value => { settings.value[activeLight.value === "key" ? "lightColor" : "rimColor"] = value; } });
const generating = ref(false);
const busy = computed(() => props.disabled || generating.value);
const sourceRatio = ref(0);
const directions = [
  { label: "前光", azimuth: 0, elevation: 0 }, { label: "左光", azimuth: -90, elevation: 0 },
  { label: "右光", azimuth: 90, elevation: 0 }, { label: "背光", azimuth: -180, elevation: 0 },
  { label: "顶光", azimuth: 0, elevation: 90 }, { label: "底光", azimuth: 0, elevation: -90 },
];

watch(() => settings.value.rimLight, enabled => { if (!enabled) activeLight.value = "key"; });
watch(() => {
  const preset = lightingPresets.find(item => item.id === settings.value.preset);
  return !preset || Object.entries(preset.settings).every(([key, value]) => settings.value[key as keyof LightingSettings] === value);
}, matches => { if (!matches) settings.value.preset = ""; }, { immediate: true });
defineExpose({ generating });

function setDirection(direction: typeof directions[number]) {
  activeAzimuth.value = direction.azimuth;
  activeElevation.value = direction.elevation;
}

function selectLight(value: "key" | "rim") {
  if (busy.value) return;
  if (value === "rim") settings.value.rimLight = true;
  activeLight.value = value;
}

function selectPreset(preset: typeof lightingPresets[number]) {
  if (settings.value.preset === preset.id) { settings.value.preset = ""; return; }
  Object.assign(settings.value, preset.settings, { preset: preset.id });
}
</script>

<style scoped lang="scss">
.lightingPanel {
  box-sizing: border-box;
  padding: var(--uiSpace16);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  color: var(--uiTextPrimary);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
  font-size: var(--uiFontLabel);

  .panelHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: var(--uiSpace16);
    > div { display: flex; align-items: center; gap: var(--uiSpace8); }
    strong { font-size: var(--uiFontTitleSm); }
    span { margin-left: var(--uiSpace4); color: var(--uiTextSecondary); }
    .el-button { width: 26px; height: 26px; padding: 0; border-radius: var(--uiRadiusFull); }
  }
  .lightingWorkspace {
    display: grid;
    grid-template-columns: minmax(0, 1.5fr) minmax(0, 1fr);
    gap: var(--uiSpace16);
    .stageColumn {
      min-width: 0;
      .directionButtons {
        display: flex;
        gap: var(--uiSpace4);
        margin-top: var(--uiSpace8);
        button {
          flex: 1; padding: 5px 0; font-size: var(--uiFontCaption); font-weight: 500;
          border: 0; border-radius: var(--uiRadiusFull); background: var(--uiFillDefault); color: var(--uiTextSecondary); cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);
        }
        button:hover:not(:disabled) { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        button:focus-visible:not(:disabled) { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        button[aria-pressed="true"] { color: var(--uiBrandText); background: var(--uiBrandTint); }
        button:disabled { opacity: 0.4; cursor: not-allowed; }
      }
    }
    .parameterColumn {
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      gap: var(--uiSpace12);
      padding: var(--uiSpace4) var(--uiSpace2);
      .lightSelector {
        display: flex; gap: var(--uiSpace2); padding: var(--uiSpace2); border-radius: var(--uiRadiusFull); background: var(--uiFillDefault);
        button {
          flex: 1; padding: 6px 8px; border: 0; border-radius: var(--uiRadiusFull); color: var(--uiTextSecondary); background: transparent; font: inherit; font-weight: 500; cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);
        }
        button:hover:not(:disabled) { color: var(--uiTextPrimary); }
        button:focus-visible:not(:disabled) { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        button[aria-pressed="true"] { color: var(--uiTextPrimary); background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim), var(--uiShadowNode); }
        button:disabled { opacity: 0.4; cursor: not-allowed; }
      }
      .rangeControl {
        display: grid;
        gap: var(--uiSpace10);
        span { display: flex; justify-content: space-between; }
        b { color: var(--uiTextSecondary); font-weight: 500; font-variant-numeric: tabular-nums; }
        input { width: 100%; margin: 0; accent-color: var(--uiAccent); cursor: pointer; }
      }
      .colorControl {
        display: flex; align-items: center; justify-content: space-between;
        > div { display: flex; align-items: center; gap: var(--uiSpace4); }
        input { width: 28px; height: 28px; padding: 2px; border: 0; border-radius: var(--uiRadiusSm); background: var(--uiFillDefault); cursor: pointer; }
      }
    }
  }
  .switchControl { display: flex; align-items: center; justify-content: space-between; }
  .presetSection {
    margin-top: var(--uiSpace16);
    .sectionLabel { color: var(--uiTextSecondary); }
    .presetGrid {
      display: grid; grid-template-columns: repeat(4, 1fr); gap: var(--uiSpace6); margin-top: var(--uiSpace8);
      button {
        padding: 7px 6px; border: 0; border-radius: var(--uiRadiusFull); color: var(--uiTextPrimary); background: var(--uiFillDefault); cursor: pointer; font: inherit; font-weight: 500;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);
      }
      button:hover:not(:disabled) { background: var(--uiFillStrong); }
      button:focus-visible:not(:disabled) { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
      button.active { color: var(--uiBrandText); background: var(--uiBrandTint); }
      button:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }
  .smartSection {
    margin-top: var(--uiSpace12);
    .el-textarea { margin-top: var(--uiSpace6); }
  }
}
</style>
