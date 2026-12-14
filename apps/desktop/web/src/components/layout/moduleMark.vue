<template>
  <img :src="logos[module][darkTheme ? 'dark' : 'light']" :width="size" :height="size" alt="" draggable="false" />
</template>

<script setup lang="ts">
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

const { module, size = 18 } = defineProps<{ module: PaneModule; size?: number }>();
const logos = {
  bot: { light: lightBot, dark: darkBot },
  harness: { light: lightHarness, dark: darkHarness },
  news: { light: lightNews, dark: darkNews },
  science: { light: lightScience, dark: darkScience },
  work: { light: lightWork, dark: darkWork },
};
</script>
