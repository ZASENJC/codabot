<template>
  <div ref="stageRef" class="authStage">
    <header class="stageNav">
      <a class="stageCapsule stageBrand" :href="siteUrl" aria-label="Coda Bot 官网">
        <img :src="logoMarkUrl" width="24" height="24" alt="" />
        <span>Coda Bot</span>
      </a>
      <nav class="stageCapsule stageLinks" aria-label="站点链接">
        <a :href="siteUrl">官网</a>
        <a :href="webUrl">线上 Web</a>
      </nav>
    </header>

    <main class="stageMain">
      <section class="stageCard" :aria-labelledby="titleId">
        <header class="stageHead">
          <h1 :id="titleId">{{ title }}<em>。</em></h1>
          <p v-if="lead" class="stageLead">{{ lead }}</p>
        </header>
        <slot />
      </section>
    </main>

    <footer class="stageFooter">
      <span>© 2026 Coda Bot</span>
      <a :href="siteUrl">codabot.app</a>
      <a :href="`${siteUrl}thirdPartyNotices.txt`">第三方声明</a>
    </footer>
  </div>
</template>

<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import GlyphTide, { type GlyphTideHandle } from "./glyphTide.js";
import logoMarkUrl from "./logoMark.svg";

// 登录、注册与授权页共用的官网风格外框：顶部胶囊导航、背后铺官网首屏同款字符潮汐，卡片区域保持安静。
defineProps<{ title: string; lead?: string; titleId: string }>();

const siteUrl = "https://codabot.app/";
const webUrl = "https://web.codabot.app/";
const stageRef = ref<HTMLElement>();
let tide: GlyphTideHandle | null = null;

onMounted(() => {
  if (!stageRef.value) return;
  const glyphSize = 6.5;
  // 与官网首屏同一组参数（apps/site/src/scripts/main.ts）；没有 WebGL2 或开启减弱动效时由组件自行降级。
  tide = GlyphTide.mount(stageRef.value, {
    rest: 0, windSpeed: 112, gustSize: 120, peak: 0.32, flick: 1, friction: 1, ripple: 1,
    cell: glyphSize, size: (glyphSize * 9) / 6.5, budget: 8, fps: 0, calm: ".stageCard",
  });
});

onUnmounted(() => {
  tide?.destroy();
  tide = null;
});
</script>

<style lang="scss" scoped>
.authStage {
  position: relative;
  display: grid;
  grid-template-rows: auto 1fr auto;
  min-height: 100dvh;
  overflow: hidden;
  background: var(--uiBgCanvas);
  /* 字符潮汐从容器读取颜色、字体与辉光色；内容各自声明颜色和字体。 */
  color: var(--uiTextDisabled);
  font-family: var(--uiFontMono);
  --tide-glow: var(--uiInfoIcon);

  > :not(canvas) {
    position: relative;
    z-index: 1;
    color: var(--uiTextPrimary);
    font-family: var(--uiFontSans);
  }
}

.stageNav {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
}

/* 官网的独立胶囊（designSystem.md §11.2） */
.stageCapsule {
  display: flex;
  align-items: center;
  gap: var(--uiSpace2);
  height: 40px;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  backdrop-filter: blur(20px) saturate(180%);
}

.stageBrand {
  gap: var(--uiSpace8);
  padding-inline-end: var(--uiSpace16);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
  text-decoration: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  img {
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgFixedWhite);
  }

  &:hover { text-decoration: none; }
  &:focus-visible { background: var(--uiBrandTintStrong); border-radius: var(--uiRadiusFull); }
}

.stageLinks a {
  display: flex;
  align-items: center;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border-radius: var(--uiRadiusFull);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  text-decoration: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); text-decoration: none; }
  &:focus-visible { background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); border-radius: var(--uiRadiusFull); }
}

.stageMain {
  display: grid;
  place-items: center;
  padding: var(--uiSpace24) var(--uiSpace16) var(--uiSpace48);
}

.stageCard {
  width: min(100%, 440px);
  padding: var(--uiSpace40) var(--uiSpace32) var(--uiSpace32);
  border-radius: var(--uiRadiusLg);
  background: var(--uiBgElevated);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace24);
}

.stageHead {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  h1 {
    font-family: var(--uiFontDisplayFamily);
    font-size: var(--uiFontDisplay);
    font-weight: 600;
    line-height: var(--uiLineDisplay);
    letter-spacing: -0.028em;
    text-wrap: balance;
  }

  /* 句号是标题里唯一的品牌色（designSystem.md §2.3 大字展示）。 */
  em {
    color: var(--uiBrand);
    font-style: normal;
  }
}

.stageLead {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBody);
  line-height: var(--uiLineBody);
}

.authStage > .stageFooter {
  display: flex;
  justify-content: center;
  gap: var(--uiSpace16);
  padding: var(--uiSpace20) var(--uiSpace16) max(var(--uiSpace20), env(safe-area-inset-bottom));
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  a {
    color: inherit;
    border-radius: var(--uiRadiusSm);

    &:hover { color: var(--uiTextPrimary); }
  }
}

@media (prefers-reduced-transparency: reduce) {
  .stageCapsule {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }
}

@media (prefers-reduced-motion: no-preference) {
  .stageCard { animation: stageRise var(--uiDurationSpringGentle) var(--uiEaseOutExpo) both; }
}

@keyframes stageRise {
  from { opacity: 0; transform: translateY(12px); }
}

@media (max-width: 480px) {
  .stageLinks { display: none; }
  .stageMain { padding: var(--uiSpace8) var(--uiSpace12) var(--uiSpace32); }
  .stageCard { padding: var(--uiSpace32) var(--uiSpace20) var(--uiSpace24); }
}
</style>
