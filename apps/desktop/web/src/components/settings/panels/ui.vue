<template>
  <div class="ui">
    <div class="settingBlock">
      <div id="themeTitle" class="settingSubTitle">外观模式</div>
      <div class="themeOptions" role="radiogroup" aria-labelledby="themeTitle">
        <button
          v-for="item in themes"
          :key="item.value"
          class="themeOption"
          type="button"
          role="radio"
          :aria-checked="uiSettings.theme === item.value"
          @click="changeTheme(item.value)">
          <component :is="item.icon" :size="20" aria-hidden="true" />
          <span class="themeName">{{ item.label }}</span>
        </button>
      </div>
    </div>

    <div class="settingBlock">
      <div id="fontFamilyTitle" class="settingSubTitle">界面字体</div>
      <div class="fontOptions" role="radiogroup" aria-labelledby="fontFamilyTitle">
        <button
          v-for="item in uiFontPresets"
          :key="item.value"
          class="fontOption"
          type="button"
          role="radio"
          :aria-checked="uiSettings.fontFamily === item.value"
          @click="selectFontPreset(item.value)">
          <span class="fontName" :style="getSampleStyle(item)">{{ item.label }}</span>
          <span class="fontSample" :style="getSampleStyle(item)" aria-hidden="true">{{ item.sample }}</span>
        </button>
      </div>
      <div v-if="uiSettings.fontFamily === 'custom'" class="customFontBox">
        <div class="customFontRow">
          <textInput
            ref="customFontInputRef"
            v-model="customFontInput"
            class="customFontInput"
            placeholder="输入本机已安装字体名称，如 PingFang SC、LXGW WenKai"
            aria-label="自定义字体名称"
            autocomplete="off"
            clearable
            @keydown.enter.prevent="applyCustomFont"
            @clear="applyCustomFont" />
          <actionButton variant="secondary" size="medium" compactTouch @click="applyCustomFont">应用</actionButton>
        </div>
        <span class="customFontHint">可输入多个字体名并用逗号分隔，未安装时自动回退至默认字体</span>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="fontTitle" class="settingRowTitle">字体大小</span>
      </div>
      <div class="settingRowControl sliderControl">
        <span class="settingTag sliderValue">{{ fontScale }}%</span>
        <rangeSlider
          v-model="fontScale"
          class="compactSlider"
          :min="85"
          :max="125"
          :step="5"
          aria-labelledby="fontTitle"
          @change="value => updateUiSettings({ fontScale: value })" />
      </div>
    </div>

    <div v-if="isMobile" class="settingRow">
      <div class="settingRowText">
        <span id="mobileScaleTitle" class="settingRowTitle">横屏界面缩放</span>
      </div>
      <div class="settingRowControl sliderControl">
        <span class="settingTag sliderValue">{{ mobileScale }}%</span>
        <rangeSlider
          v-model="mobileScale"
          class="compactSlider"
          :min="50"
          :max="100"
          :step="5"
          showStops
          aria-labelledby="mobileScaleTitle"
          @change="value => updateUiSettings({ mobileScale: value })" />
      </div>
    </div>

    <div v-if="hostCapabilities.musicPulse" class="settingRow">
      <div class="settingRowText">
        <span id="musicPulseTitle" class="settingRowTitle">定位条随音乐律动</span>
        <span class="settingRowDesc">本机正在播放声音时，Coda 对话右侧的定位条跟着节奏跳动。只计算节奏数值，不录音、不上传；macOS 需 14.2 及以上，首次开始时系统会请求「系统音频录制」权限。</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="uiSettings.musicPulse"
          aria-labelledby="musicPulseTitle"
          @change="value => updateUiSettings({ musicPulse: value === true })" />
      </div>
    </div>

    <div class="settingBlock">
      <div id="languageTitle" class="settingSubTitle">语言</div>
      <languageSelect class="languageCards" aria-labelledby="languageTitle" />
    </div>

    <div class="sectionFooter">
      <actionButton size="medium" compactTouch @click="updateUiSettings({ ...defaultUiSettings, language: uiSettings.language })">
        <icon-restore :size="16" aria-hidden="true" />
        <span>恢复界面默认设置</span>
      </actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
import { nextTick, ref, watchEffect } from "vue";
import {
  IconSun,
  IconMoon,
  IconDeviceDesktop,
  IconRestore,
} from "@tabler/icons-vue";
import {
  changeTheme,
  defaultUiSettings,
  resolveUiFontStack,
  uiFontPresets,
  uiSettings,
  updateUiSettings,
  type UiFontPreset,
} from "@/stores/settings";
import { isMobile } from "@/lib/platform";
import { hostCapabilities } from "@/lib/host";
import actionButton from "@/components/ui/actionButton.vue";
import rangeSlider from "@/components/ui/rangeSlider.vue";
import textInput from "@/components/ui/textInput.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import languageSelect from "@/components/languageSelect.vue";

const mobileScale = ref(uiSettings.value.mobileScale);
const fontScale = ref(uiSettings.value.fontScale);
const customFontInput = ref(uiSettings.value.customFontFamily);
const customFontInputRef = ref<InstanceType<typeof textInput> | null>(null);
watchEffect(() => {
  mobileScale.value = uiSettings.value.mobileScale;
  fontScale.value = uiSettings.value.fontScale;
  customFontInput.value = uiSettings.value.customFontFamily;
});

const themes = [
  { value: "light", label: "浅色", icon: IconSun },
  { value: "dark", label: "深色", icon: IconMoon },
  { value: "system", label: "跟随系统", icon: IconDeviceDesktop },
];

function getSampleStyle(item: (typeof uiFontPresets)[number]) {
  if (item.value === "custom") {
    const customStack = resolveUiFontStack("custom", customFontInput.value);
    return customStack ? { fontFamily: customStack } : undefined;
  }
  return item.stack ? { fontFamily: item.stack } : undefined;
}

function selectFontPreset(preset: UiFontPreset) {
  updateUiSettings({ fontFamily: preset });
  if (preset === "custom") {
    void nextTick(() => customFontInputRef.value?.focus());
  }
}

function applyCustomFont() {
  updateUiSettings({ fontFamily: "custom", customFontFamily: customFontInput.value.trim() });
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

    :deep(.languageGrid) {
      display: contents;
    }

    :deep(.systemCard),
    :deep(.languageCard) {
      display: flex;
      flex-direction: row;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      min-height: 36px;
      padding: var(--uiSpace6) var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      box-shadow: var(--uiSurfaceRim);
      color: var(--uiTextPrimary);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover {
        border: 0;
        background: var(--uiFillDefault);
        box-shadow: var(--uiSurfaceRim);
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTintStrong);
        box-shadow: var(--uiSurfaceRim);
      }

      &[aria-checked="true"] {
        border: 0;
        background: var(--uiBrandTint);
        box-shadow: var(--uiSurfaceRim);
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
        flex-shrink: 0;
        width: 14px;
        height: 14px;
        margin-left: auto;
        border: 0;
        background: transparent;
        color: var(--uiBrandText);
      }
    }

    :deep(.systemCard) {
      .systemIcon {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        width: 16px;
        height: 16px;
        border-radius: 0;
        background: transparent;
        color: inherit;

        > svg {
          width: 16px;
          height: 16px;
        }
      }

      .systemText {
        display: flex;
        flex: 1 1 0;
        flex-direction: row;
        align-items: baseline;
        gap: var(--uiSpace4);
        min-width: 0;
        overflow: hidden;

        strong {
          flex-shrink: 0;
          font-size: var(--uiFontBodySm);
          font-weight: 500;
          line-height: var(--uiLineBodySm);
          white-space: nowrap;
        }

        small {
          min-width: 0;
          overflow: hidden;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }
    }

    :deep(.languageCard) {
      .cardTop {
        display: contents;
      }

      .languageFlag {
        order: 1;
        width: 18px;
        height: 14px;
        border-radius: 3px;
        box-shadow: none;
      }

      .languageName {
        order: 2;
        flex: 1 1 0;
        min-width: 0;
        overflow: hidden;
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        line-height: var(--uiLineBodySm);
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .selectionMark {
        order: 3;
      }
    }
  }

  .themeOptions {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--uiSpace8);
    width: 100%;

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
      box-shadow: var(--uiSurfaceRim);
      color: var(--uiTextPrimary);
      font: inherit;
      cursor: pointer;
      -webkit-user-select: none;
      user-select: none;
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

  .fontOptions {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--uiSpace8);
    width: 100%;

    .fontOption {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      min-width: 0;
      min-height: 36px;
      padding: var(--uiSpace6) var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      box-shadow: var(--uiSurfaceRim);
      color: var(--uiTextPrimary);
      font: inherit;
      cursor: pointer;
      -webkit-user-select: none;
      user-select: none;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      .fontName {
        min-width: 0;
        overflow: hidden;
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        line-height: var(--uiLineBodySm);
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .fontSample {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        white-space: nowrap;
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

        .fontSample {
          color: var(--uiBrandText);
        }
      }
    }
  }

  .customFontBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .customFontRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;

      .customFontInput {
        flex: 1 1 0;
        min-width: 0;
      }
    }

    .customFontHint {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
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
    }
  }

  .sectionFooter {
    display: flex;
    justify-content: flex-end;
    padding-top: var(--uiSpace12);
    border-top: 1px solid var(--uiBorderSubtle);
  }

  @media (max-width: 640px) {
    .languageCards,
    .fontOptions {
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
