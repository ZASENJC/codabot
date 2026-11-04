<template>
  <div ref="panel" class="languagePanel" role="radiogroup" :aria-label="translate('语言')" @keydown="navigateLanguages">
    <button
      class="systemCard"
      type="button"
      role="radio"
      :aria-checked="uiSettings.language === 'system'"
      :tabindex="uiSettings.language === 'system' ? 0 : -1"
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
  width: 24px;
  height: 18px;
  overflow: hidden;
  border-radius: 4px;
  background: #fff;
  box-shadow: 0 0 0 1px rgb(0 0 0 / 7%);
}

.languagePanel {
  display: grid;
  gap: 8px;
  min-width: 0;
  container-type: inline-size;

  .systemCard,
  .languageCard {
    min-width: 0;
    border: 1px solid var(--el-border-color-lighter);
    border-radius: 10px;
    background: var(--el-bg-color-overlay);
    color: var(--el-text-color-primary);
    font: inherit;
    text-align: start;
    cursor: pointer;
    transition: border-color 0.18s, background-color 0.18s, box-shadow 0.18s;

    .selectionMark {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 16px;
      height: 16px;
      border: 1px solid var(--el-border-color);
      border-radius: 50%;
      background: var(--el-bg-color-overlay);
      color: var(--el-color-white);
    }
    &:hover { border-color: var(--el-color-primary-light-5); background: var(--el-fill-color-extra-light); }
    &[aria-checked="true"] {
      border-color: var(--el-color-primary);
      background: var(--el-color-primary-light-9);
      box-shadow: inset 0 0 0 1px var(--el-color-primary-light-8);
      .selectionMark { border-color: var(--el-color-primary); background: var(--el-color-primary); }
    }
    &:focus-visible { outline: 2px solid var(--el-color-primary); outline-offset: 2px; }
  }
  .systemCard {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 8px 10px;

    .systemIcon { display: grid; place-items: center; flex-shrink: 0; width: 30px; height: 30px; border-radius: 8px; background: var(--el-fill-color-light); color: var(--el-text-color-regular); }
    .systemText {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: 2px;
      min-width: 0;
      overflow-wrap: anywhere;
      strong { font-size: 13px; font-weight: 500; line-height: 1.45; }
      small { color: var(--el-text-color-secondary); font-size: 12px; line-height: 1.4; }
    }
  }
  .languageGrid {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    gap: 8px;

    .languageCard {
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      gap: 6px;
      min-height: 60px;
      padding: 8px;

      .cardTop { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
      .languageName { font-size: 13px; line-height: 1.45; font-weight: 500; text-align: start; overflow-wrap: anywhere; }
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
