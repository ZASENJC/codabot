<template>
  <div class="guideHero" :class="{ compact }" aria-hidden="true">
    <div v-for="item in skyIds" :key="item" class="sky" :class="[item, { active: item === step }]" />
    <div ref="tideHost" class="heroTide" />
    <transition name="scene">
      <div v-if="step === 'overview'" key="overview" class="scene overview">
        <span class="orb planet" />
        <span class="orb bubble first" />
        <span class="orb bubble second" />
        <span class="orb bubble third" />
      </div>
      <div v-else-if="step === 'bot'" key="bot" class="scene bot">
        <div class="chatCard glass">
          <p class="userBubble">把这份产品文案配成 4 张海报</p>
          <p class="toolLine"><icon-circle-check :size="16" />生成了 4 张图片</p>
          <span class="thumbs">
            <span v-for="tone in thumbTones" :key="tone" class="thumb" :style="{ '--tone': `var(--uiNode${tone}Mid)` }" />
          </span>
        </div>
      </div>
      <div v-else-if="step === 'cards'" key="cards" class="scene cards">
        <span
          v-for="(tone, index) in deckTones"
          :key="tone"
          class="deckCard glass"
          :style="{ '--tone': `var(--uiNode${tone}Mid)`, '--slot': index - 2, '--lift': Math.abs(index - 2) }">
          <span class="cardFace" />
          <span class="cardLine" />
          <span class="cardLine short" />
        </span>
      </div>
      <div v-else-if="step === 'work'" key="work" class="scene work">
        <svg class="links" viewBox="0 0 100 100" preserveAspectRatio="none">
          <path d="M27 38 C 38 38, 38 62, 49 62" />
          <path d="M51 62 C 62 62, 62 38, 73 38" />
        </svg>
        <span v-for="node in workNodes" :key="node.label" class="graphNode glass" :style="{ left: node.left, top: node.top }">
          <component :is="node.icon" :size="16" />{{ node.label }}
        </span>
        <span class="agentPill glass"><icon-sparkles :size="14" />Agent 已连好 3 个节点</span>
      </div>
      <div v-else key="permission" class="scene permission">
        <span class="shieldTile"><icon-shield-check :size="26" /></span>
        <div class="requestPill glass">
          <icon-terminal-2 class="requestIcon" :size="22" />
          <span class="requestText"><strong>需要你允许</strong><span>删除「下载 / 旧素材」中的 12 个文件</span></span>
          <span class="requestActions"><span>拒绝</span><span class="allow">允许</span></span>
        </div>
      </div>
    </transition>
  </div>
</template>

<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { IconCircleCheck, IconFileText, IconMovie, IconPhoto, IconShieldCheck, IconSparkles, IconTerminal2 } from "@tabler/icons-vue";
import GlyphTide, { type GlyphTideHandle } from "@/pages/hello/glyphTide.js";
import type { GuideStepId } from "./guideSteps";

// 引导窗顶部的场景：深色天幕 + 白色字符潮汐作底（替代参考图中的风景插画），每页换一种天幕色调与一块示意的玻璃小卡片。
// 只是插画，不承载交互，整体对读屏隐藏；下沿用椭圆遮罩淡入窗体底色。
// compact：引导窗所在区域偏矮时场景降到 112 高，示意卡片按比例缩小。
defineProps<{ step: GuideStepId; compact?: boolean }>();

const skyIds: GuideStepId[] = ["overview", "bot", "cards", "work", "permission"];
const thumbTones = [0, 7, 10, 4];
const deckTones = [9, 0, 5, 11, 7];
const workNodes = [
  { label: "文本", icon: IconFileText, left: "18%", top: "38%" },
  { label: "图片", icon: IconPhoto, left: "50%", top: "62%" },
  { label: "视频", icon: IconMovie, left: "82%", top: "38%" },
];

const tideHost = ref<HTMLDivElement>();
let tide: GlyphTideHandle | undefined;

onMounted(() => {
  if (!tideHost.value) return;
  tide = GlyphTide.mount(tideHost.value, { cell: 7, size: 9, rest: 0.02, peak: 0.6, windSpeed: 42, gustSize: 240, flick: 0.8, budget: 0, maxDpr: 2, fps: 30 });
});

onUnmounted(() => tide?.destroy());
</script>

<style scoped lang="scss">
// 天幕只用语义色与节点色调出（与 --uiOnNodeSolid 深底混合），深浅色主题下都是夜色；切页时各层只做 opacity 交叉淡入。
.guideHero {
  position: relative;
  isolation: isolate;
  overflow: clip;
  background: var(--uiOnNodeSolid);
  height: 200px;
  mask-image: radial-gradient(ellipse 125% 100% at 50% 0%, black 72%, transparent 100%);

  &.compact {
    height: 112px;

    .scene { scale: 0.56; }
  }

  .sky {
    position: absolute;
    inset: 0;
    opacity: 0;
    transition: opacity 720ms var(--uiEaseStandard);
    background:
      radial-gradient(90% 70% at 50% 115%, color-mix(in oklab, var(--skyLow) 70%, transparent), transparent 70%),
      radial-gradient(60% 80% at 88% -10%, color-mix(in oklab, var(--skyHigh) 60%, transparent), transparent 72%),
      linear-gradient(180deg, color-mix(in oklab, var(--skyHigh) 26%, var(--uiOnNodeSolid)), var(--uiOnNodeSolid) 78%);

    &.active { opacity: 1; }
    &.overview { --skyHigh: var(--uiNode8Mid); --skyLow: var(--uiBrand); }
    &.bot { --skyHigh: var(--uiBrand); --skyLow: var(--uiNode1Mid); }
    &.cards { --skyHigh: var(--uiNode10Mid); --skyLow: var(--uiNode11Mid); }
    &.work { --skyHigh: var(--uiInfoIcon); --skyLow: var(--uiNode6Mid); }
    &.permission { --skyHigh: var(--uiNode4Mid); --skyLow: var(--uiSuccessIcon); }
  }

  .heroTide {
    position: absolute;
    inset: 0;
    --tide-glow: var(--uiBgFixedWhite);
    color: var(--uiBgFixedWhite);
    font-family: var(--uiFontMono);
    opacity: 0.22;
    mask-image: linear-gradient(180deg, black 20%, transparent 85%);
  }

  .scene {
    position: absolute;
    inset: 0;
    color: var(--uiBgFixedWhite);
  }

  // 玻璃小卡片：参考图中浮在场景上的半透明控件。
  .glass {
    background: color-mix(in srgb, var(--uiBgFixedWhite) 14%, transparent);
    -webkit-backdrop-filter: blur(18px) saturate(170%);
    backdrop-filter: blur(18px) saturate(170%);
    box-shadow: inset 0 1px 0 color-mix(in srgb, var(--uiBgFixedWhite) 24%, transparent), var(--uiShadowFloat);
  }

  .overview {
    .orb {
      position: absolute;
      border-radius: var(--uiRadiusFull);
      background:
        radial-gradient(circle at 32% 26%, color-mix(in srgb, var(--uiBgFixedWhite) 60%, transparent), transparent 20%),
        radial-gradient(circle at 70% 78%, color-mix(in srgb, var(--uiBrand) 40%, transparent), transparent 56%),
        radial-gradient(circle at 50% 50%, transparent 60%, color-mix(in srgb, var(--uiBgFixedWhite) 30%, transparent) 69%, transparent 71%);
      box-shadow:
        inset -14px -20px 40px color-mix(in srgb, var(--uiInfoIcon) 34%, transparent),
        inset 8px 10px 26px color-mix(in srgb, var(--uiBgFixedWhite) 22%, transparent);
    }

    .planet { top: 18%; left: 8%; width: 420px; height: 420px; animation: drift 9s var(--uiEaseInOut) infinite alternate; }
    .bubble { width: 34px; height: 34px; animation: drift 6s var(--uiEaseInOut) infinite alternate; }
    .first { top: 52%; right: 18%; width: 46px; height: 46px; }
    .second { top: 26%; right: 9%; animation-delay: -2s; }
    .third { top: 64%; left: 30%; width: 22px; height: 22px; animation-delay: -4s; }
  }

  .bot .chatCard {
    position: absolute;
    top: 50%;
    left: 50%;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    width: min(340px, 76%);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusLg);
    transform: translate(-50%, -54%);

    .userBubble {
      align-self: flex-end;
      margin: 0;
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: color-mix(in srgb, var(--uiBgFixedWhite) 22%, transparent);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }

    .toolLine {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      margin: 0;
      color: color-mix(in srgb, var(--uiBgFixedWhite) 78%, transparent);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }

    .thumbs { display: grid; grid-template-columns: repeat(4, 1fr); gap: var(--uiSpace6); }

    .thumb {
      aspect-ratio: 1;
      border-radius: var(--uiRadiusSm);
      background:
        radial-gradient(circle at 70% 26%, color-mix(in srgb, var(--uiBgFixedWhite) 60%, transparent), transparent 24%),
        linear-gradient(160deg, var(--tone), color-mix(in oklab, var(--tone) 40%, var(--uiOnNodeSolid)));
    }
  }

  .cards .deckCard {
    position: absolute;
    top: 44%;
    left: 50%;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    width: 92px;
    height: 128px;
    margin: -64px 0 0 -46px;
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    transform: translateX(calc(var(--slot) * 64px)) translateY(calc(var(--lift) * 10px - 8px)) rotate(calc(var(--slot) * 8deg));
    background: color-mix(in srgb, var(--tone) 34%, color-mix(in srgb, var(--uiBgFixedWhite) 10%, transparent));
    z-index: calc(2 - var(--lift));

    .cardFace { width: 34px; height: 34px; border-radius: var(--uiRadiusFull); background: var(--tone); box-shadow: inset 0 0 0 3px color-mix(in srgb, var(--uiBgFixedWhite) 55%, transparent); }
    .cardLine { height: 6px; border-radius: var(--uiRadiusFull); background: color-mix(in srgb, var(--uiBgFixedWhite) 55%, transparent); }
    .short { width: 60%; opacity: 0.6; }
  }

  .work {
    .links {
      position: absolute;
      inset: 0;
      width: 100%;
      height: 100%;
      overflow: visible;

      path {
        fill: none;
        stroke: color-mix(in srgb, var(--uiBgFixedWhite) 70%, transparent);
        stroke-width: 1.5;
        stroke-dasharray: 5 5;
        vector-effect: non-scaling-stroke;
        animation: flow 1.2s linear infinite;
      }
    }

    .graphNode {
      position: absolute;
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);
      transform: translate(-50%, -50%);
    }

    .agentPill {
      position: absolute;
      top: 14%;
      left: 50%;
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      padding: var(--uiSpace4) var(--uiSpace12);
      border-radius: var(--uiRadiusFull);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      transform: translateX(-50%);
    }
  }

  .permission {
    .shieldTile {
      position: absolute;
      top: 14%;
      left: 50%;
      display: grid;
      place-items: center;
      width: 56px;
      height: 56px;
      margin-left: -28px;
      border-radius: var(--uiRadiusLg);
      background: var(--uiBrandFill);
      box-shadow: var(--uiShadowFloat);
    }

    .requestPill {
      position: absolute;
      top: 46%;
      left: 50%;
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);
      width: min(420px, 86%);
      padding: var(--uiSpace12) var(--uiSpace16);
      border-radius: var(--uiRadiusFull);
      transform: translateX(-50%);
    }

    .requestIcon { flex-shrink: 0; }

    .requestText {
      display: flex;
      flex: 1;
      flex-direction: column;
      min-width: 0;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      strong { font-size: var(--uiFontBodySm); font-weight: 600; line-height: var(--uiLineBodySm); }
      span { overflow: hidden; color: color-mix(in srgb, var(--uiBgFixedWhite) 72%, transparent); text-overflow: ellipsis; white-space: nowrap; }
    }

    .requestActions {
      display: flex;
      flex-shrink: 0;
      gap: var(--uiSpace6);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      span { padding: var(--uiSpace4) var(--uiSpace12); border-radius: var(--uiRadiusFull); background: color-mix(in srgb, var(--uiBgFixedWhite) 16%, transparent); }
      .allow { background: var(--uiBgFixedWhite); color: var(--uiOnNodeSolid); font-weight: 500; }
    }
  }
}

// 换页：新场景从下方弹入，旧场景直接淡出；两者同时进行。
.scene-enter-active { transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo), transform var(--uiDurationSpring) var(--uiEaseSpring); }
.scene-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit); }
.scene-enter-from { opacity: 0; transform: translateY(18px) scale(0.96); }
.scene-leave-to { opacity: 0; }

@keyframes drift {
  to { transform: translateY(-10px); }
}

@keyframes flow {
  to { stroke-dashoffset: -20; }
}

// 减弱透明度时玻璃卡片改为实色（规范 §7 材质回退）。
@media (prefers-reduced-transparency: reduce) {
  .guideHero .glass {
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
    background: color-mix(in srgb, var(--uiBgFixedWhite) 16%, var(--uiOnNodeSolid));
  }
}

@media (prefers-reduced-motion: reduce) {
  .guideHero {
    .sky, .orb, .links path { transition: none; animation: none; }
  }
}
</style>
