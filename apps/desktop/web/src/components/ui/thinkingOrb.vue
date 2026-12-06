<template>
  <span class="thinkingOrb" aria-hidden="true">
    <span ref="halo" class="orbHalo" />
    <span class="orbCore" />
  </span>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { startGlowBreath } from "./glowBreath";

// 设计规范 §9.4 思考光点：8px Coda Blue 实心点 + 32px 光云，与 G2 光云同一呼吸（5s、随机抖动、吸气放大到 1.06）。
// 取代 v2.0 的 6px 微脉冲；旁边的「正在思考」文字由使用方自己加扫光。
const halo = ref<HTMLElement>();
let stopBreath: (() => void) | undefined;

onMounted(() => {
  if (halo.value) stopBreath = startGlowBreath(halo.value, "orb");
});

onBeforeUnmount(() => {
  stopBreath?.();
});
</script>

<style scoped lang="scss">
.thinkingOrb {
  position: relative;
  display: inline-block;
  flex: none;
  width: 14px;
  height: 14px;
  pointer-events: none;
}

.orbHalo {
  position: absolute;
  inset: -9px;
  border-radius: var(--uiRadiusFull);
  background: radial-gradient(closest-side, var(--uiGlowCore), var(--uiGlowMid) 45%, var(--uiGlowSoft) 72%, transparent);
  transform: scale(1.06);
}

.orbCore {
  position: absolute;
  inset: 3px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrand);
}

@media (prefers-reduced-transparency: reduce) {
  .orbHalo {
    display: none;
  }
}

@media (forced-colors: active) {
  .orbHalo {
    display: none;
  }

  .orbCore {
    background: CanvasText;
  }
}
</style>
