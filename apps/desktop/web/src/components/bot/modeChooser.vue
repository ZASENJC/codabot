<template>
  <div class="modeChooser" :class="[focus && `focus${focus}`, picked && `picked${picked}`]" role="dialog" aria-modal="true" aria-label="选择模式">
    <div v-if="isMacWindow" class="dragStrip electrobun-webkit-app-region-drag" aria-hidden="true" />
    <bg class="tide" />
    <button
      type="button"
      class="half botHalf"
      :disabled="Boolean(picked)"
      @pointerenter="focus = 'Bot'"
      @focus="focus = 'Bot'"
      @click="pick('bot')">
      <span class="halfContent">
        <span class="halo" aria-hidden="true" />
        <botAvatar class="heroFace" neutral follow size="var(--heroSize)" />
        <span class="heroText"><strong>Coda</strong><span class="tagline">全天候私人助理</span></span>
      </span>
    </button>
    <button
      type="button"
      class="half harnessHalf"
      :disabled="Boolean(picked)"
      @pointerenter="focus = 'Harness'"
      @focus="focus = 'Harness'"
      @click="pick('harness')">
      <span class="halfContent">
        <span class="heroTile" aria-hidden="true"><icon-layout-grid :size="56" stroke="1.5" /></span>
        <span class="heroText"><strong>Work</strong><span class="tagline">沉浸式个人工作台</span></span>
      </span>
    </button>
  </div>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { ElMessage } from "element-plus";
import { IconLayoutGrid } from "@tabler/icons-vue";
import bg from "@/pages/hello/bg.vue";
import { reducedMotion } from "@/pages/home/dockMotion";
import { chooseMode, type AppMode } from "@/lib/appMode";
import { enterMode } from "@/lib/modeRoute";
import { isMacWindow } from "@/lib/platform";
import botAvatar from "./botAvatar.vue";
import { setModeOrigin } from "./modeMotion";

// 首次进入首页时左右各一半让用户选模式（窄屏上下各一半）；指向哪边，哪边展开，选中后铺满全屏再进入。
const focus = ref<"Bot" | "Harness">();
const picked = ref<"Bot" | "Harness">();
const expandDuration = 620;

// 先铺满，再保存选择并切换（保存成功后分屏即卸载）；保存失败时收回铺满、提示后可以重选。
async function pick(mode: AppMode) {
  if (picked.value) return;
  picked.value = mode === "bot" ? "Bot" : "Harness";
  if (!reducedMotion()) await new Promise(resolve => setTimeout(resolve, expandDuration));
  setModeOrigin("covered");
  try {
    await chooseMode(mode);
  } catch {
    setModeOrigin(undefined);
    picked.value = undefined;
    ElMessage.error("保存模式选择失败，请重试");
    return;
  }
  await enterMode(mode);
}
</script>

<style scoped lang="scss">
// 字符潮汐铺满整屏作两半共用的背景；两半透明并铺满全屏，用 clip-path 切出各自可见的部分；只动 clip-path、transform 与 opacity。
.modeChooser {
  --heroSize: 136px;
  --split: 8vw;
  --expand: cubic-bezier(0.2, 0, 0, 1);
  position: fixed;
  inset: 0;
  z-index: 1500;
  overflow: hidden;
  background: var(--uiBgCanvas);

  .dragStrip {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 1;
    height: var(--windowInsetTop);
  }

  .half {
    position: absolute;
    inset: 0;
    display: block;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    cursor: pointer;
    transition: clip-path 640ms var(--expand);

    &:disabled { cursor: default; }
    &:focus-visible { outline: none; }
  }

  .botHalf { clip-path: inset(0 50% 0 0); }
  .harnessHalf { clip-path: inset(0 0 0 50%); }

  .tide { position: absolute; inset: 0; }

  .halfContent {
    position: absolute;
    top: 0;
    bottom: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace24);
    width: 50%;
    transition: transform 640ms var(--expand), opacity 420ms var(--uiEaseStandard);
    animation: halfEnter 720ms var(--expand) backwards;

    .heroText {
      position: relative;
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: var(--uiSpace8);
      transition: opacity 240ms var(--uiEaseStandard);
    }

    strong {
      font-size: calc(var(--uiFontDisplay) * 1.5);
      font-weight: 650;
      line-height: 1.2;
      letter-spacing: -0.02em;
    }

    .tagline {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontTitle);
      line-height: var(--uiLineTitle);
    }
  }

  .botHalf .halfContent { left: 0; --enterFrom: -6vw; }
  .harnessHalf .halfContent { right: 0; --enterFrom: 6vw; }

  .halo {
    position: absolute;
    top: 50%;
    left: 50%;
    width: 520px;
    height: 520px;
    margin: -300px 0 0 -260px;
    border-radius: 50%;
    background: radial-gradient(circle, var(--uiBrandTintStrong) 0%, transparent 62%);
    opacity: 0.7;
    transition: transform 900ms var(--expand), opacity 600ms var(--uiEaseStandard);
    pointer-events: none;
  }

  .heroFace, .heroTile { position: relative; }

  .heroTile {
    display: flex;
    align-items: center;
    justify-content: center;
    width: var(--heroSize);
    height: var(--heroSize);
    border-radius: var(--uiRadiusLg);
    background: var(--uiMaterialGlass);
    box-shadow: var(--uiShadowFloat);
    backdrop-filter: blur(18px);
    transition: transform 640ms cubic-bezier(0.34, 1.56, 0.64, 1);
  }

  // 指向哪一半：它展开到 62%，内容跟着移到可见区域中央并放大，另一半退暗。
  &.focusBot {
    .botHalf { clip-path: inset(0 38% 0 0); }
    .harnessHalf { clip-path: inset(0 0 0 62%); }
    .botHalf .halfContent { transform: translateX(6vw) scale(1.04); }
    .harnessHalf .halfContent { opacity: 0.45; transform: translateX(6vw) scale(0.94); }
    .halo { transform: scale(1.25); opacity: 1; }
  }

  &.focusHarness {
    .botHalf { clip-path: inset(0 62% 0 0); }
    .harnessHalf { clip-path: inset(0 0 0 38%); }
    .botHalf .halfContent { opacity: 0.45; transform: translateX(-6vw) scale(0.94); }
    .harnessHalf .halfContent { transform: translateX(-6vw) scale(1.04); }
    .heroTile { transform: rotate(-4deg) scale(1.06); }
  }

  // 选中：这一半铺满全屏，名称淡出，只留头像或图标在正中。
  &.pickedBot {
    .botHalf { clip-path: inset(0); }
    .harnessHalf { clip-path: inset(0 0 0 100%); }
    .botHalf .halfContent { transform: translateX(25vw); }
    .halo { transform: scale(1.6); opacity: 0; }
  }

  &.pickedHarness {
    .botHalf { clip-path: inset(0 100% 0 0); }
    .harnessHalf { clip-path: inset(0); }
    .harnessHalf .halfContent { transform: translateX(-25vw); opacity: 0; }
  }

  &.pickedBot, &.pickedHarness {
    .heroText { opacity: 0; }
  }

  // 窄屏：上下各一半。
  @media (max-width: 760px) {
    --heroSize: 104px;

    .botHalf { clip-path: inset(0 0 50% 0); }
    .harnessHalf { clip-path: inset(50% 0 0 0); }

    .halfContent {
      left: 0;
      right: 0;
      width: auto;
      height: 50%;
    }

    .botHalf .halfContent { top: 0; bottom: auto; --enterFrom: 0; }
    .harnessHalf .halfContent { top: auto; bottom: 0; --enterFrom: 0; }

    &.focusBot {
      .botHalf { clip-path: inset(0 0 38% 0); }
      .harnessHalf { clip-path: inset(62% 0 0 0); }
      .botHalf .halfContent { transform: translateY(6vh) scale(1.04); }
      .harnessHalf .halfContent { transform: translateY(6vh) scale(0.94); }
    }

    &.focusHarness {
      .botHalf { clip-path: inset(0 0 62% 0); }
      .harnessHalf { clip-path: inset(38% 0 0 0); }
      .botHalf .halfContent { transform: translateY(-6vh) scale(0.94); }
      .harnessHalf .halfContent { transform: translateY(-6vh) scale(1.04); }
    }

    &.pickedBot {
      .botHalf { clip-path: inset(0); }
      .harnessHalf { clip-path: inset(100% 0 0 0); }
      .botHalf .halfContent { transform: translateY(25vh); }
    }

    &.pickedHarness {
      .botHalf { clip-path: inset(0 0 100% 0); }
      .harnessHalf { clip-path: inset(0); }
      .harnessHalf .halfContent { transform: translateY(-25vh); }
    }
  }
}

@keyframes halfEnter {
  from { opacity: 0; transform: translateX(var(--enterFrom)) scale(0.96); }
}

@media (prefers-reduced-motion: reduce) {
  .modeChooser {
    .half, .halfContent, .halo, .heroText, .heroTile { transition: none; animation: none; }
  }
}
</style>
