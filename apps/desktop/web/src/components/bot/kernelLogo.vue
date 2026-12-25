<template>
  <span class="kernelLogo" :class="{ composite: kernel === 'codexCoda' }" :style="{ width: size + 'px', height: size + 'px' }" aria-hidden="true">
    <img v-if="kernel === 'codacli'" class="logoImg" :src="codaLogo" alt="" draggable="false" />
    <img v-else-if="kernel === 'agy'" class="logoImg" :src="antigravityLogo" alt="" draggable="false" />
    <template v-else>
      <img class="logoImg" :class="{ invert: darkTheme }" :src="codexLogo" alt="" draggable="false" />
      <img v-if="kernel === 'codexCoda'" class="codaBadge" :src="codaLogo" alt="" draggable="false" />
    </template>
  </span>
</template>

<script setup lang="ts">
import type { BotKernel } from "@coda/contracts/agent/types";
import { darkTheme } from "@/stores/settings";
import antigravityLogo from "@/assets/kernelLogos/antigravityLogo.svg";
import codaLogo from "@/assets/kernelLogos/codaLogo.svg";
import codexLogo from "@/assets/kernelLogos/codexLogo.svg";

withDefaults(defineProps<{ kernel: BotKernel; size?: number }>(), { size: 16 });
</script>

<style scoped lang="scss">
.kernelLogo {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;

  .logoImg {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;

    &.invert {
      filter: invert(1);
    }
  }

  .codaBadge {
    position: absolute;
    right: -2px;
    bottom: -2px;
    width: 58%;
    height: 58%;
    padding: 1px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    box-shadow: 0 0 0 1px var(--uiBorderSubtle);
    object-fit: contain;
  }
}
</style>
