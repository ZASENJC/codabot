<template>
  <img :src="logos[module][darkTheme ? 'dark' : 'light']" :style="{ width: length, height: length }" class="moduleLogo" alt="" draggable="false" />
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { PaneModule } from "@/lib/moduleLayout";
import { darkTheme } from "@/stores/settings";
import lightBot from "@/assets/moduleLogos/light/codaBot.svg";
import lightHarness from "@/assets/moduleLogos/light/codaHarness.svg";
import lightNews from "@/assets/moduleLogos/light/codaNews.svg";
import lightScience from "@/assets/moduleLogos/light/codaScience.svg";
import lightWork from "@/assets/moduleLogos/light/codaWork.svg";
import darkBot from "@/assets/moduleLogos/dark/codaBot.svg";
import darkHarness from "@/assets/moduleLogos/dark/codaHarness.svg";
import darkNews from "@/assets/moduleLogos/dark/codaNews.svg";
import darkScience from "@/assets/moduleLogos/dark/codaScience.svg";
import darkWork from "@/assets/moduleLogos/dark/codaWork.svg";

// 各模块 Logo 的唯一来源：一级入口、分屏、引导页与各模块页内标志共用；size 可以是像素数，也可以是 CSS 长度（例如随断点变化的变量）。
const { module, size = 18 } = defineProps<{ module: PaneModule; size?: number | string }>();
const length = computed(() => (typeof size === "number" ? `${size}px` : size));
const logos = {
  bot: { light: lightBot, dark: darkBot },
  harness: { light: lightHarness, dark: darkHarness },
  news: { light: lightNews, dark: darkNews },
  science: { light: lightScience, dark: darkScience },
  work: { light: lightWork, dark: darkWork },
};
</script>

<style scoped lang="scss">
.moduleLogo {
  display: inline-block;
  flex-shrink: 0;
}
</style>
