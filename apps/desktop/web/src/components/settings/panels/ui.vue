<template>
  <div class="ui">
    <div id="languageTitle" class="settingSubTitle">语言</div>
    <languageSelect class="languageCards" aria-labelledby="languageTitle" />

    <div id="themeTitle" class="settingSubTitle">外观模式</div>
    <div class="themeOptions" role="radiogroup" aria-labelledby="themeTitle">
      <button
        v-for="item in themes"
        :key="item.value"
        class="themeOption"
        type="button"
        role="radio"
        :aria-checked="uiSettings.theme === item.value"
        @click="selectTheme($event, item.value)">
        <component :is="item.icon" :size="20" aria-hidden="true" />
        <span class="themeName">{{ item.label }}</span>
      </button>
    </div>

    <div v-if="isMobile" class="settingRow">
      <div class="settingRowText">
        <span id="mobileScaleTitle" class="settingRowTitle">横屏界面缩放</span>
      </div>
      <div class="settingRowControl sliderControl">
        <span class="settingTag sliderValue">{{ mobileScale }}%</span>
        <el-slider
          v-model="mobileScale"
          class="compactSlider"
          :min="50"
          :max="100"
          :step="5"
          showStops
          aria-labelledby="mobileScaleTitle"
          @change="value => typeof value === 'number' && updateUiSettings({ mobileScale: value })" />
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="fontTitle" class="settingRowTitle">字体大小</span>
      </div>
      <div class="settingRowControl sliderControl">
        <span class="settingTag sliderValue">{{ fontScale }}%</span>
        <el-slider
          v-model="fontScale"
          class="compactSlider"
          :min="85"
          :max="125"
          :step="5"
          aria-labelledby="fontTitle"
          @change="value => typeof value === 'number' && updateUiSettings({ fontScale: value })" />
      </div>
    </div>

    <div class="sectionFooter">
      <el-button text :icon="IconRestore" @click="updateUiSettings({ ...defaultUiSettings, language: uiSettings.language })">
        恢复界面默认设置
      </el-button>
    </div>

    <div id="tideTitle" class="settingSubTitle">字符潮汐</div>
    <div v-for="field in tideSettingFields" :key="field.id" class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">{{ field.label }}</span>
      </div>
      <div class="settingRowControl sliderControl">
        <span class="settingTag sliderValue">{{ tideDraft[field.id] }}{{ field.unit ? ` ${field.unit}` : "" }}</span>
        <el-slider
          v-model="tideDraft[field.id]"
          class="compactSlider"
          :min="field.min"
          :max="field.max"
          :step="field.step"
          :aria-label="field.label"
          @change="value => saveTideField(field.id, value)" />
      </div>
    </div>

    <div class="sectionFooter">
      <el-button text :icon="IconRestore" @click="updateTideSettings({ ...defaultTideSettings })">
        恢复潮汐默认设置
      </el-button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, watchEffect } from "vue";
import {
  IconSun,
  IconMoon,
  IconDeviceDesktop,
  IconRestore,
} from "@tabler/icons-vue";
import {
  changeTheme,
  defaultTideSettings,
  defaultUiSettings,
  tideSettingFields,
  tideSettings,
  uiSettings,
  updateTideSettings,
  updateUiSettings,
  type TideSettings,
} from "@/stores/settings";
import { isMobile } from "@/lib/platform";
import languageSelect from "@/components/languageSelect.vue";

const mobileScale = ref(uiSettings.value.mobileScale);
const fontScale = ref(uiSettings.value.fontScale);
watchEffect(() => {
  mobileScale.value = uiSettings.value.mobileScale;
  fontScale.value = uiSettings.value.fontScale;
});
const tideDraft = reactive({ ...tideSettings.value });
watchEffect(() => Object.assign(tideDraft, tideSettings.value));

function saveTideField(id: keyof TideSettings, value: unknown) {
  if (typeof value !== "number") return;
  const patch: Partial<TideSettings> = {};
  patch[id] = value;
  updateTideSettings(patch);
}

const themes = [
  { value: "light", label: "浅色", icon: IconSun },
  { value: "dark", label: "深色", icon: IconMoon },
  { value: "system", label: "跟随系统", icon: IconDeviceDesktop },
];

function selectTheme(event: MouseEvent, value: string) {
  const point = event.clientX || event.clientY
    ? { x: event.clientX, y: event.clientY }
    : { x: innerWidth / 2, y: innerHeight / 2 };
  changeTheme(value, point);
}
</script>

<style lang="scss" scoped>
.ui {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .languageCards {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace4);

    :deep(.languageGrid) {
      display: contents;
    }

    :deep(.systemCard),
    :deep(.languageCard) {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      align-content: space-between;
      align-items: center;
      gap: var(--uiSpace8);
      min-height: 64px;
      padding: var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      box-shadow: none;
      color: var(--uiTextPrimary);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover {
        border: 0;
        background: var(--uiFillDefault);
        box-shadow: none;
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTintStrong);
        box-shadow: none;
      }

      &[aria-checked="true"] {
        border: 0;
        background: var(--uiBrandTint);
        box-shadow: none;
        color: var(--uiBrandText);

        .systemIcon,
        .systemText strong,
        .systemText small,
        .languageName,
        .selectionMark {
          border: 0;
          background: transparent;
          color: var(--uiBrandText);
        }
      }

      .selectionMark {
        width: 16px;
        height: 16px;
        border: 0;
        background: transparent;
        color: var(--uiBrandText);
      }
    }

    :deep(.systemCard) {
      .systemIcon {
        justify-self: start;
        width: auto;
        height: auto;
        border-radius: 0;
        background: transparent;
        color: inherit;
      }

      .selectionMark {
        grid-column: 2;
        grid-row: 1;
      }

      .systemText {
        grid-column: 1 / -1;
        grid-row: 2;
        display: flex;
        flex-direction: row;
        flex-wrap: wrap;
        align-items: baseline;
        gap: var(--uiSpace4);

        strong {
          font-size: var(--uiFontBodySm);
          font-weight: 500;
          line-height: var(--uiLineBodySm);
        }

        small {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
        }
      }
    }

    :deep(.languageCard) {
      .cardTop {
        grid-column: 1 / -1;
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
      }

      .languageFlag {
        border-radius: var(--uiRadiusSm);
        box-shadow: none;
      }

      .languageName {
        grid-column: 1 / -1;
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        line-height: var(--uiLineBodySm);
      }
    }
  }

  .themeOptions {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--uiSpace8);
    width: 100%;
    margin-top: var(--uiSpace4);

    .themeOption {
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace6);
      min-width: 0;
      padding: var(--uiSpace12) var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font: inherit;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      .themeName {
        max-width: 100%;
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        line-height: var(--uiLineBodySm);
        text-align: center;
        overflow-wrap: anywhere;
      }

      &:hover {
        background: var(--uiFillDefault);
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTintStrong);
      }

      &[aria-checked="true"] {
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }
    }
  }

  .sliderControl {
    gap: var(--uiSpace12);
    min-width: 0;

    .sliderValue {
      min-width: 56px;
      text-align: right;
      font-variant-numeric: tabular-nums;
    }

    .compactSlider {
      width: 200px;
      margin-inline: var(--uiSpace8);

      :deep(.el-slider__stop) {
        background-color: var(--uiTextTertiary);
      }
    }
  }

  .sectionFooter {
    display: flex;
    justify-content: flex-end;
    margin-top: var(--uiSpace4);
  }

  @media (max-width: 640px) {
    .languageCards {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }

    .sliderControl {
      flex: 1 1 100%;
      justify-content: space-between;

      .sliderValue {
        min-width: 0;
        text-align: left;
      }

      .compactSlider {
        flex: 1;
        width: auto;
        min-width: 120px;
      }
    }
  }
}
</style>
