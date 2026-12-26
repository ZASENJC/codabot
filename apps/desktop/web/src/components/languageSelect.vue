<template>
  <div ref="panel" class="languagePanel" role="radiogroup" :aria-label="translate('语言')" @keydown="navigateLanguages">
    <button
      class="systemCard"
      type="button"
      role="radio"
      :aria-checked="uiSettings.language === 'system'"
      :tabindex="uiSettings.language === 'system' ? 0 : -1"
      :title="isLinux ? (systemLanguageName ? `${translate('跟随系统')} · ${systemLanguageName}` : translate('跟随系统')) : undefined"
      data-language="system"
      @click="changeLanguage('system')">
      <span class="systemIcon"><icon-device-desktop :size="22" aria-hidden="true" /></span>
      <span class="systemText"><strong>{{ translate('跟随系统') }}</strong><small dir="auto">{{ systemLanguageName }}</small></span>
      <span class="selectionMark" aria-hidden="true"><icon-check v-if="uiSettings.language === 'system'" :size="12" stroke="3" /></span>
    </button>
    <div class="languageGrid">
      <button
        v-for="language in supportedLocales"
        :key="language.code"
        class="languageCard"
        type="button"
        role="radio"
        :aria-checked="uiSettings.language === language.code"
        :tabindex="uiSettings.language === language.code ? 0 : -1"
        :data-language="language.code"
        @click="changeLanguage(language.code)">
        <span class="cardTop">
          <svg class="languageFlag" viewBox="0 0 32 24" aria-hidden="true"><use :href="`${languageFlags}#${flagIds[language.code]}`" /></svg>
          <span class="selectionMark" aria-hidden="true"><icon-check v-if="uiSettings.language === language.code" :size="12" stroke="3" /></span>
        </span>
        <span class="languageName" :lang="language.code" dir="auto">{{ language.name }}</span>
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref } from "vue";
import { IconCheck, IconDeviceDesktop } from "@tabler/icons-vue";
import { detectLocale, supportedLocales, type Locale } from "@coda/i18n";
import { locale, translate } from "@coda/i18n/vue";
import { uiSettings, updateUiSettings } from "@/stores/settings";
import { isLinux } from "@/lib/platform";
import languageFlags from "@/assets/languageFlags.svg?url";

const panel = ref<HTMLDivElement>();
const flagIds: Record<Locale, string> = {
  "zh-CN": "cn", "zh-TW": "cn", en: "us", ja: "jp", ko: "kr", ru: "ru",
};
const systemLanguageName = computed(() => supportedLocales.find(language => language.code === (uiSettings.value.language === "system" ? locale.value : detectLocale(navigator.languages)))?.name);

function changeLanguage(language: Locale | "system") {
  if (uiSettings.value.language !== language) updateUiSettings({ language });
}
function navigateLanguages(event: KeyboardEvent) {
  const direction = ["ArrowRight", "ArrowDown"].includes(event.key) ? 1 : ["ArrowLeft", "ArrowUp"].includes(event.key) ? -1 : 0;
  if (!direction && !["Home", "End"].includes(event.key)) return;
  const buttons = [...(panel.value?.querySelectorAll<HTMLButtonElement>('[role="radio"]') ?? [])];
  const current = buttons.findIndex(button => button === event.target);
  if (current < 0) return;
  event.preventDefault();
  const index = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1 : (current + direction + buttons.length) % buttons.length;
  const button = buttons[index];
  updateUiSettings({ language: button.dataset.language as Locale | "system" });
  void nextTick(() => button.focus());
}
</script>

<style scoped lang="scss">
.languageFlag {
  display: block;
  flex-shrink: 0;
  box-sizing: border-box;
  width: 24px;
  height: 18px;
  overflow: hidden;
  border: 1px solid var(--uiBorderSubtle);
  border-radius: 4px;
  background: var(--uiBgSurface);
}

.languagePanel {
  display: grid;
  gap: var(--uiSpace8);
  min-width: 0;
  container-type: inline-size;

  .systemCard,
  .languageCard {
    min-width: 0;
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
    box-shadow: none;
    color: var(--uiTextPrimary);
    font: inherit;
    text-align: start;
    cursor: pointer;
    -webkit-user-select: none;
    user-select: none;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard);

    .selectionMark {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 16px;
      height: 16px;
      border: 1px solid var(--uiBorderDefault);
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgElevated);
      color: var(--uiOnAccent);
    }
    &:hover {
      background: color-mix(in oklch, var(--uiBrandTint) 40%, var(--uiBgElevated));
    }
    &[aria-checked="true"] {
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      .selectionMark { border-color: var(--uiAccent); background: var(--uiAccent); }
    }
    &:focus-visible {
      outline: none;
      background: var(--uiFillDefault);
    }
    &[aria-checked="true"]:focus-visible {
      background: var(--uiFocusPlate);
    }
  }
  .systemCard {
    display: flex;
    align-items: center;
    gap: var(--uiSpace10);
    width: 100%;
    padding: var(--uiSpace8) var(--uiSpace10);

    .systemIcon { display: grid; place-items: center; flex-shrink: 0; width: 30px; height: 30px; border-radius: var(--uiRadiusSm); background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
    .systemText {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;
      overflow-wrap: anywhere;
      strong { font-size: var(--uiFontBodySm); font-weight: 500; line-height: var(--uiLineBodySm); }
      small { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); line-height: var(--uiLineLabel); }
    }
  }

  // Linux 下在多列语言卡片网格（设置 → 界面）中横跨两列，避免「跟随系统 简体中文」因单列宽度不足被截断。
  html[data-linux="1"] &.languageCards .systemCard {
    grid-column: span 2;

    .systemText small {
      flex-shrink: 0;
    }
  }
  .languageGrid {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    gap: var(--uiSpace8);

    .languageCard {
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      gap: var(--uiSpace6);
      min-height: 60px;
      padding: var(--uiSpace8);

      .cardTop { display: flex; align-items: center; justify-content: space-between; gap: var(--uiSpace8); }
      .languageName { font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); font-weight: 500; text-align: start; overflow-wrap: anywhere; }
    }
  }
  @container (max-width: 460px) {
    .languageGrid { grid-template-columns: repeat(4, minmax(0, 1fr)); }
  }
  @container (max-width: 360px) {
    .languageGrid { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  }
  @container (max-width: 275px) {
    .languageGrid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  }
}

@media (prefers-reduced-motion: reduce) {
  .languagePanel .systemCard,
  .languagePanel .languageCard { transition: none; }
}
</style>
