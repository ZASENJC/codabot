<template>
  <div
    ref="root"
    class="setupGuide"
    :class="phase"
    role="dialog"
    aria-modal="true"
    aria-label="Coda 设置引导"
    tabindex="-1"
    @keydown="onKeydown"
    @pointerdown="phase === 'splash' && openGuide()">
    <div v-if="hasInsetTitlebar" class="dragStrip electrobun-webkit-app-region-drag" aria-hidden="true" />
    <bg class="tide" />
    <div class="aura" aria-hidden="true"><span class="glow warm" /><span class="glow cool" /><span class="glow deep" /></div>
    <div class="mist" aria-hidden="true" />
    <p class="wordmark artBrand" aria-hidden="true">
      <span v-for="(letter, letterIndex) in wordmark" :key="letterIndex" class="letter" :style="{ '--index': letterIndex }">{{ letter }}</span><span class="letter period" :style="{ '--index': wordmark.length }">.</span>
    </p>
    <transition name="cardRise">
      <section v-if="phase === 'guide'" class="guideCard" aria-labelledby="setupGuideTitle">
        <guideHero class="hero" :step="current.id" />
        <button type="button" class="skipButton" :disabled="finishing" @click="finish">跳过</button>
        <div class="guideBody">
          <transition :name="direction" mode="out-in" @afterLeave="keepFocus">
            <div :key="current.id" class="page" :data-tone="current.tone">
              <header class="pageHead">
                <span class="eyebrow">{{ current.eyebrow }}</span>
                <h1 id="setupGuideTitle" class="pageTitle">{{ current.title }}<span class="period" aria-hidden="true">。</span></h1>
                <p class="pageLead">{{ current.lead }}</p>
              </header>
              <guideFlow v-if="current.id === 'overview'" />
              <div v-if="current.examples" class="exampleBox">
                <span id="setupGuideExamples" class="exampleTitle">试着对 Coda 说：</span>
                <ul aria-labelledby="setupGuideExamples">
                  <li v-for="(item, itemIndex) in current.examples" :key="item.text" :style="{ '--order': itemIndex }">
                    <component :is="item.icon" :size="18" aria-hidden="true" /><span>{{ item.text }}</span>
                  </li>
                </ul>
              </div>
              <ul v-if="current.features" class="featureList">
                <li v-for="(item, itemIndex) in current.features" :key="item.text" class="featureItem" :style="{ '--order': itemIndex }">
                  <span class="featureIcon"><component :is="item.icon" :size="22" aria-hidden="true" /></span>
                  <span class="featureText"><strong>{{ item.title }}</strong><span>{{ item.text }}</span></span>
                </li>
              </ul>
              <guideWorkbench v-if="current.id === 'work'" />
              <guidePermission v-if="current.id === 'permission'" />
              <p v-if="current.note" class="guideNote"><icon-shield-check :size="18" aria-hidden="true" /><span>{{ current.note }}</span></p>
            </div>
          </transition>
        </div>
        <footer class="guideFooter">
          <button v-if="index > 0" type="button" class="footerButton backButton" @click="go(index - 1)">返回</button>
          <div class="dots">
            <button
              v-for="(item, dotIndex) in guideSteps"
              :key="item.id"
              type="button"
              class="dot"
              :class="{ active: dotIndex === index }"
              :aria-label="`第 ${dotIndex + 1} 步：${item.title}`"
              :aria-current="dotIndex === index ? 'step' : undefined"
              @click="go(dotIndex)" />
          </div>
          <button ref="nextButton" type="button" class="footerButton nextButton" :disabled="finishing" @click="next">{{ last ? "开始使用" : "继续" }}</button>
        </footer>
        <p class="visuallyHidden" aria-live="polite">第 {{ index + 1 }} 步，共 {{ guideSteps.length }} 步</p>
      </section>
    </transition>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { ElMessage } from "element-plus";
import { IconShieldCheck } from "@tabler/icons-vue";
import bg from "@/pages/hello/bg.vue";
import { reducedMotion } from "@/pages/home/dockMotion";
import { hasInsetTitlebar } from "@/lib/platform";
import { finishSetupGuide } from "@/lib/setupGuide";
import guideFlow from "./guideFlow.vue";
import guideHero from "./guideHero.vue";
import guidePermission from "./guidePermission.vue";
import guideWorkbench from "./guideWorkbench.vue";
import { guideSteps } from "./guideSteps";

// 设置引导：先是启动字标页（字符潮汐起雾后浮出「Coda.」字样，不显示标志），约 2.4 秒或任意点击、按键后进入引导窗。
// 引导窗依次介绍 Coda 与 Work、Coda 的对话能力、卡牌与群聊、Work 工作台（可一键下载启用）与电脑权限；看完、跳过或按 Esc 后不再出现。
const wordmark = "Coda";
const splashDuration = 2400;
const reducedSplashDuration = 900;

const root = ref<HTMLDivElement>();
const nextButton = ref<HTMLButtonElement>();
const phase = ref<"splash" | "guide">("splash");
const index = ref(0);
const direction = ref<"forward" | "backward">("forward");
const finishing = ref(false);
const current = computed(() => guideSteps[index.value]);
const last = computed(() => index.value === guideSteps.length - 1);
let splashTimer: ReturnType<typeof setTimeout> | undefined;

onMounted(() => {
  root.value?.focus();
  splashTimer = setTimeout(openGuide, reducedMotion() ? reducedSplashDuration : splashDuration);
});

onBeforeUnmount(() => clearTimeout(splashTimer));

async function openGuide() {
  if (phase.value !== "splash") return;
  clearTimeout(splashTimer);
  phase.value = "guide";
  await nextTick();
  nextButton.value?.focus();
}

function go(target: number) {
  if (target < 0 || target >= guideSteps.length || target === index.value) return;
  direction.value = target > index.value ? "forward" : "backward";
  index.value = target;
  // 回到第一步时返回键随即消失；旧页里的控件（如下载按钮）要等离场动画结束才移除，那时由 afterLeave 再检查一次。
  void nextTick(keepFocus);
}

// 焦点随旧元素一起丢失时交给继续键，保证 Esc 与方向键仍落在引导窗内。
function keepFocus() {
  if (!root.value?.contains(document.activeElement) || document.activeElement === root.value) nextButton.value?.focus();
}

function next() {
  if (last.value) void finish();
  else go(index.value + 1);
}

async function finish() {
  if (finishing.value) return;
  finishing.value = true;
  try {
    await finishSetupGuide();
  } catch {
    ElMessage.warning("引导的完成记录保存失败，下次启动时可能再次出现。");
  }
}

function onKeydown(event: KeyboardEvent) {
  // 带修饰键的组合留给系统与应用快捷键。
  if (event.altKey || event.ctrlKey || event.metaKey) return;
  if (phase.value === "splash") {
    void openGuide();
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    void finish();
    return;
  }
  // 单选按钮自己用方向键切换，其余位置左右方向键翻页。
  if (event.target instanceof HTMLInputElement || event.shiftKey) return;
  if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
  event.preventDefault();
  go(index.value + (event.key === "ArrowRight" ? 1 : -1));
}
</script>

<style scoped lang="scss">
// 与首次分屏选模式同层（1500）：压住两种模式与模式开关，留在 Element Plus 的提示与对话框之下。
.setupGuide {
  position: fixed;
  inset: 0;
  z-index: 1500;
  isolation: isolate;
  // 单格网格铺满内容区，引导窗的 height: min(760px, 100%) 才能按窗口高度收住，矮窗口里只滚正文。
  display: grid;
  grid-template: minmax(0, 1fr) / minmax(0, 1fr);
  place-items: center;
  padding: calc(var(--windowInsetTop) + var(--uiSpace16)) var(--uiSpace24) var(--uiSpace24);
  // clip 而非 hidden：hidden 的容器仍可被聚焦与点击滚动，伸出视口的光晕会让整层上移。
  overflow: clip;
  background: var(--uiBgCanvas);
  outline: none;

  .dragStrip {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 2;
    height: var(--windowInsetTop);
  }

  // 参考图首屏“磨砂玻璃后面有景”：字符潮汐垫底，几团品牌色与冷色光晕缓慢漂移，再盖一层磨砂雾，中间留一团更亮的光。
  .aura {
    position: absolute;
    inset: 0;
    overflow: clip;
    opacity: 0;
    animation: mistIn 1800ms 120ms var(--uiEaseOutExpo) forwards;

    .glow {
      position: absolute;
      width: 80vmax;
      height: 80vmax;
      border-radius: var(--uiRadiusFull);
      background: radial-gradient(circle, color-mix(in srgb, var(--glowTone) 34%, transparent), transparent 64%);
      animation: auraDrift 16s var(--uiEaseInOut) infinite alternate;
    }

    .warm { --glowTone: var(--uiBrand); bottom: -46vmax; left: -30vmax; }
    .cool { --glowTone: var(--uiNode6Mid); top: -48vmax; right: -28vmax; animation-delay: -6s; }
    .deep { --glowTone: var(--uiNode9Mid); right: -40vmax; bottom: -52vmax; width: 70vmax; height: 70vmax; animation-delay: -11s; }
  }

  .mist {
    position: absolute;
    inset: 0;
    background:
      radial-gradient(46% 42% at 50% 50%, color-mix(in srgb, var(--uiBgElevated) 78%, transparent), transparent 76%),
      color-mix(in srgb, var(--uiBgCanvas) 44%, transparent);
    -webkit-backdrop-filter: blur(14px) saturate(130%);
    backdrop-filter: blur(14px) saturate(130%);
    opacity: 0;
    animation: mistIn 1400ms 240ms var(--uiEaseOutExpo) forwards;
  }

  // 只有句点用品牌色（与官网大标题一致）。
  .wordmark {
    position: absolute;
    top: 50%;
    left: 50%;
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: calc(var(--uiFontDisplay) * 3);
    font-weight: 600;
    line-height: 1;
    letter-spacing: -0.045em;
    white-space: nowrap;
    pointer-events: none;
    transform: translate(-50%, -50%);
    transition: opacity 420ms var(--uiEaseExit), transform 620ms var(--uiEaseOutExpo);

    .letter {
      display: inline-block;
      animation: letterIn 900ms calc(420ms + var(--index) * 70ms) var(--uiEaseOutExpo) backwards;
    }

    .period {
      color: var(--uiBrand);
      animation: periodIn var(--uiDurationSpring) calc(520ms + var(--index) * 70ms) var(--uiEaseSpring) backwards;
    }
  }

  &.guide .wordmark {
    opacity: 0;
    transform: translate(-50%, calc(-50% - 28px)) scale(0.96);
  }

  .guideCard {
    position: relative;
    z-index: 1;
    display: grid;
    grid-template-rows: auto minmax(0, 1fr) auto;
    width: min(620px, 100%);
    height: min(760px, 100%);
    overflow: clip;
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowDialog);
  }

  .hero { height: clamp(150px, 30vh, 244px); }

  .skipButton {
    position: absolute;
    top: var(--uiSpace16);
    right: var(--uiSpace16);
    z-index: 2;
    height: 32px;
    padding: 0 var(--uiSpace16);
    border: none;
    border-radius: var(--uiRadiusFull);
    // 白色玻璃下垫一层暗色，天幕偏亮（如第 2 页的品牌色）时小号白字仍有足够对比度。
    background: color-mix(in srgb, var(--uiBgFixedWhite) 16%, color-mix(in srgb, var(--uiOnNodeSolid) 24%, transparent));
    -webkit-backdrop-filter: blur(18px) saturate(170%);
    backdrop-filter: blur(18px) saturate(170%);
    color: var(--uiBgFixedWhite);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled), &:focus-visible { outline: none; background: color-mix(in srgb, var(--uiBgFixedWhite) 24%, color-mix(in srgb, var(--uiOnNodeSolid) 24%, transparent)); }
    &:disabled { cursor: default; opacity: 0.6; }
  }

  .guideBody {
    min-height: 0;
    padding: 0 var(--uiSpace40) var(--uiSpace8);
    overflow-x: hidden;
    overflow-y: auto;
  }

  .page {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace20);
    padding-top: var(--uiSpace4);
    --toneTint: var(--uiBrandTint);
    --toneText: var(--uiBrandText);

    &[data-tone="info"] { --toneTint: var(--uiInfoTint); --toneText: var(--uiInfoText); }
    &[data-tone="success"] { --toneTint: var(--uiSuccessTint); --toneText: var(--uiSuccessText); }
  }

  .pageHead {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
  }

  .eyebrow {
    color: var(--toneText);
    font-size: var(--uiFontLabel);
    font-weight: 600;
    line-height: var(--uiLineLabel);
    letter-spacing: 0.02em;
  }

  .pageTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: calc(var(--uiFontDisplay) * 1.3);
    font-weight: 600;
    line-height: 1.2;
    letter-spacing: -0.02em;

    .period { color: var(--uiBrand); }
  }

  .pageLead {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontTitle);
    line-height: 1.65;
  }

  .exampleBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16) var(--uiSpace20);
    border-radius: var(--uiRadiusLg);
    background: var(--uiFillSubtle);

    .exampleTitle {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitleSm);
      font-weight: 600;
      line-height: var(--uiLineTitleSm);
    }

    ul {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);
      margin: 0;
      padding: 0;
      list-style: none;
    }

    li {
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);
      animation: itemIn 560ms calc(120ms + var(--order) * 45ms) var(--uiEaseOutExpo) backwards;

      svg { flex-shrink: 0; color: var(--toneText); }
    }
  }

  .featureList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .featureItem {
    display: flex;
    align-items: center;
    gap: var(--uiSpace16);
    animation: itemIn 560ms calc(120ms + var(--order) * 45ms) var(--uiEaseOutExpo) backwards;

    .featureIcon {
      display: grid;
      flex-shrink: 0;
      place-items: center;
      width: 48px;
      height: 48px;
      border-radius: var(--uiRadiusMd);
      background: var(--toneTint);
      color: var(--toneText);
    }

    .featureText {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;

      strong { color: var(--uiTextPrimary); font-size: var(--uiFontTitleSm); font-weight: 600; line-height: var(--uiLineTitleSm); }
      span { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); }
    }
  }

  .guideNote {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    margin: 0;
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    svg { flex-shrink: 0; color: var(--uiTextTertiary); }
  }

  .guideFooter {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    padding: var(--uiSpace16) var(--uiSpace32) var(--uiSpace24);
  }

  .footerButton {
    min-width: 120px;
    height: 48px;
    padding: 0 var(--uiSpace24);
    border: none;
    border-radius: var(--uiRadiusFull);
    font: inherit;
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:active:not(:disabled) { transform: scale(0.97); }
    &:focus-visible { outline: none; }
    &:disabled { cursor: default; opacity: 0.6; }
  }

  .backButton {
    grid-column: 1;
    justify-self: start;
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);

    &:hover, &:focus-visible { background: var(--uiFillStrong); }
  }

  // 继续键是参考图里的深色胶囊：用正文主色作底，与 Work 标记同一种实心中性色块，不占用品牌色。
  .nextButton {
    grid-column: 3;
    justify-self: end;
    background: var(--uiTextPrimary);
    color: var(--uiBgElevated);

    &:hover:not(:disabled), &:focus-visible { background: color-mix(in srgb, var(--uiTextPrimary) 84%, var(--uiBgElevated)); }
  }

  .dots {
    grid-column: 2;
    display: flex;
    align-items: center;
  }

  .dot {
    display: grid;
    place-items: center;
    min-width: 16px;
    height: 24px;
    padding: 0 var(--uiSpace2);
    border: none;
    background: transparent;
    cursor: pointer;

    &::before {
      content: "";
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTickIdle);
      transition: width var(--uiDurationSlow) var(--uiEaseOutExpo), background-color var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:hover::before, &:focus-visible::before { background: var(--uiTextTertiary); }
    &:focus-visible { outline: none; }
    &.active::before { width: 22px; background: var(--uiTickActive); }
  }

  .visuallyHidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  @media (max-width: 560px) {
    padding-right: var(--uiSpace12);
    padding-left: var(--uiSpace12);

    .guideBody { padding: 0 var(--uiSpace24) var(--uiSpace8); }
    .pageTitle { font-size: calc(var(--uiFontDisplay) * 1.05); }
    .guideFooter { padding: var(--uiSpace12) var(--uiSpace20) var(--uiSpace20); }
    .footerButton { min-width: 96px; }
  }
}

.cardRise-enter-active {
  transition: opacity 520ms var(--uiEaseOutExpo) 120ms, transform 760ms var(--uiEaseOutExpo) 120ms;
}

.cardRise-enter-from {
  opacity: 0;
  transform: translateY(28px) scale(0.96);
}

// 翻页：新页沿翻页方向滑入，旧页快速淡出。
.forward-enter-active, .backward-enter-active { transition: opacity 320ms var(--uiEaseOutExpo), transform 480ms var(--uiEaseOutExpo); }
.forward-leave-active, .backward-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationFast) var(--uiEaseExit); }
.forward-enter-from { opacity: 0; transform: translateX(28px); }
.forward-leave-to { opacity: 0; transform: translateX(-12px); }
.backward-enter-from { opacity: 0; transform: translateX(-28px); }
.backward-leave-to { opacity: 0; transform: translateX(12px); }

@keyframes mistIn {
  to { opacity: 1; }
}

@keyframes auraDrift {
  to { transform: translate(6vmax, -4vmax) scale(1.08); }
}

@keyframes letterIn {
  from { opacity: 0; transform: translateY(0.28em) scale(0.94); }
}

@keyframes periodIn {
  from { opacity: 0; transform: scale(0.2); }
}

@keyframes itemIn {
  from { opacity: 0; transform: translateY(10px); }
}

@media (prefers-reduced-transparency: reduce) {
  .setupGuide {
    .mist {
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
      background: var(--uiBgCanvas);
    }

    .skipButton {
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
      background: color-mix(in srgb, var(--uiBgFixedWhite) 16%, var(--uiOnNodeSolid));
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .setupGuide {
    .aura, .mist { animation: none; opacity: 1; }
    .aura .glow { animation: none; }
    .wordmark, .wordmark .letter, .exampleBox li, .featureItem { transition: none; animation: none; }
  }

  .cardRise-enter-active, .forward-enter-active, .backward-enter-active, .forward-leave-active, .backward-leave-active { transition: none; }
}
</style>
