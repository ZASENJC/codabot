<template>
  <div class="ui">
    <section v-if="isMobile" class="settingSection" aria-labelledby="mobileScaleTitle">
      <div class="settingHeader">
        <h3 id="mobileScaleTitle">界面缩放</h3>
        <span class="settingValue">{{ mobileScale }}%</span>
      </div>
      <el-slider
        v-model="mobileScale"
        class="settingSlider"
        :min="50"
        :max="100"
        :step="5"
        :marks="{ 50: '50%', 75: '75%（默认）', 100: '100%' }"
        showStops
        aria-label="界面缩放"
        @change="value => typeof value === 'number' && updateUiSettings({ mobileScale: value })" />
    </section>

    <section class="settingSection" aria-labelledby="languageTitle">
      <h3 id="languageTitle"><icon-language :size="18" />语言</h3>
      <languageSelect class="languageCards" />
    </section>

    <section class="settingSection" aria-labelledby="themeTitle">
      <h3 id="themeTitle">
        <icon-sun-moon :size="18" />
        外观模式
      </h3>
      <el-radio-group
        class="themeOptions"
        :modelValue="uiSettings.theme"
        aria-label="外观模式"
        @click="captureThemeClickPoint"
        @change="value => changeTheme(String(value), themeClickPoint)">
        <el-radio v-for="item in themes" :key="item.value" :value="item.value" border>
          <span class="themeLabel">
            <component :is="item.icon" :size="22" />
            <strong>{{ item.label }}</strong>
          </span>
        </el-radio>
      </el-radio-group>
    </section>

    <section class="settingSection" aria-labelledby="fontTitle">
      <div class="settingHeader">
        <h3 id="fontTitle">
          <icon-text-size :size="18" />
          字体大小
        </h3>
        <span class="settingValue">{{ fontScale }}%</span>
      </div>
      <el-slider
        v-model="fontScale"
        class="settingSlider"
        :min="85"
        :max="125"
        :step="5"
        :marks="{ 85: '较小', 100: '默认', 125: '较大' }"
        aria-label="字体大小"
        @change="(value) => typeof value === 'number' && updateUiSettings({ fontScale: value })" />
    </section>

    <section class="settingSection" aria-labelledby="tideTitle">
      <h3 id="tideTitle"><icon-wave-sine :size="18" />字符潮汐</h3>
      <div v-for="field in tideSettingFields" :key="field.id" class="tideField">
        <div class="settingHeader">
          <span class="fieldLabel">{{ field.label }}</span>
          <span class="settingValue">{{ tideDraft[field.id] }}{{ field.unit ? ` ${field.unit}` : "" }}</span>
        </div>
        <el-slider
          v-model="tideDraft[field.id]"
          class="settingSlider"
          :min="field.min"
          :max="field.max"
          :step="field.step"
          :aria-label="field.label"
          @change="value => saveTideField(field.id, value)" />
      </div>
    </section>

    <div class="settingsFooter">
      <el-button :icon="IconRestore" @click="updateTideSettings({ ...defaultTideSettings })">恢复潮汐默认设置</el-button>
      <el-button :icon="IconRestore" @click="updateUiSettings({ ...defaultUiSettings, language: uiSettings.language })">恢复界面默认设置</el-button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, watchEffect } from "vue";
import {
  IconSun,
  IconMoon,
  IconDeviceDesktop,
  IconSunMoon,
  IconRestore,
  IconWaveSine,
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

// ACT: 圆心固定用视口中心，实际点击坐标由 captureThemeClickPoint 在 change 前写入。
let themeClickPoint = { x: innerWidth / 2, y: innerHeight / 2 };
function captureThemeClickPoint(event: MouseEvent) {
  themeClickPoint = { x: event.clientX, y: event.clientY };
}
</script>

<style lang="scss" scoped>
.ui {
  display: flex;
  flex-direction: column;
  gap: 24px;
  padding: 0 4px 8px;

  .settingSection {
    min-width: 0;

    h3 {
      display: flex;
      align-items: center;
      gap: 8px;
      margin: 0 0 12px;
      color: var(--uiTextPrimary);
      font-size: 14px;
      line-height: 20px;
      font-weight: 600;
    }

    .settingHeader {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 12px;

      h3 {
        margin-bottom: 6px;
      }
      .settingValue {
        color: var(--uiTextSecondary);
        font-size: 12px;
        font-variant-numeric: tabular-nums;
      }
    }

    .languageCards { margin-top: 14px; }

    .tideField {
      .fieldLabel {
        color: var(--uiTextPrimary);
        font-size: 13px;
        line-height: 20px;
      }

      .settingSlider {
        margin: 6px 24px 12px;
      }
    }

    .themeOptions {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 10px;
      width: 100%;

      :deep(.el-radio) {
        height: auto;
        margin: 0;
        padding: 14px 12px;
        align-items: flex-start;
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);

        &:hover {
          background: var(--uiFillDefault);
        }

        &.is-checked {
          background: var(--uiBrandTint);
        }
        .el-radio__input {
          margin-top: 4px;
        }
        .el-radio__label {
          min-width: 0;
          padding-left: 8px;
        }
      }

      .themeLabel {
        display: flex;
        flex-direction: column;
        gap: 6px;
        white-space: normal;

        strong {
          font-size: 13px;
          font-weight: 500;
          color: var(--uiTextPrimary);
        }
      }
    }

    .settingSlider {
      width: calc(100% - 48px);
      margin: 10px 24px 20px;

      :deep(.el-slider__stop) {
        background-color: var(--uiTextSecondary);
      }
    }
  }

  .settingsFooter {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;

    .el-button + .el-button {
      margin-left: 0;
    }
  }

  @media (max-width: 700px) {
    .settingSection .themeOptions {
      grid-template-columns: 1fr;
      .themeLabel {
        flex-direction: row;
        align-items: center;
        flex-wrap: wrap;
      }
    }
  }
}
</style>
