<template>
  <botAvatar v-if="module === 'bot'" neutral :size="size" />
  <workMark v-else-if="module === 'work'" :size="size" />
  <harnessMark v-else-if="module === 'harness'" :size="size" />
  <scienceMark v-else-if="module === 'science'" :size="size" />
  <newsMark v-else :size="size" />
</template>

<script setup lang="ts">
import type { PaneModule } from "@/lib/moduleLayout";
import botAvatar from "@/components/bot/botAvatar.vue";
import harnessMark from "@/components/bot/harnessMark.vue";
import newsMark from "@/components/bot/newsMark.vue";
import scienceMark from "@/components/bot/scienceMark.vue";
import workMark from "@/components/bot/workMark.vue";

// 一级入口模块的标志（与导航轨入口同一套），供拖动胶囊与分区把手使用。
const { module, size = 18 } = defineProps<{ module: PaneModule; size?: number }>();
</script>
