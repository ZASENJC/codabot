<template>
  <!-- 引导窗直接叠在真实界面上：每一页切到对应的模式，高亮真实界面里讲到的那一块，其余地方铺遮罩；整层拦住点击，下层同时设为 inert。 -->
  <div
    ref="root"
    class="setupGuide"
    role="dialog"
    aria-modal="true"
    aria-label="Coda 设置引导"
    tabindex="-1"
    @keydown="onKeydown">
    <div v-if="hasInsetTitlebar" ref="dragStrip" class="dragStrip electrobun-webkit-app-region-drag" aria-hidden="true" />
    <div class="scrim" :class="{ shown: !spot }" aria-hidden="true" />
    <transition name="spotFade">
      <div v-if="spot" :key="current.id" class="spotlight" :style="spotStyle" aria-hidden="true" />
    </transition>
    <div class="cardRegion" :data-side="region.side" :style="regionStyle">
      <transition name="cardRise" appear>
        <section class="guideCard" aria-labelledby="setupGuideTitle">
          <guideHero class="hero" :step="current.id" :compact="compact" />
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
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from "vue";
import { toast } from "@/components/ui/toast";
import { IconShieldCheck } from "@tabler/icons-vue";
import router from "@/router";
import { appMode, isModuleAvailable, type AppMode } from "@/lib/appMode";
import { enterMode } from "@/lib/modeRoute";
import { hasInsetTitlebar } from "@/lib/platform";
import { finishSetupGuide } from "@/lib/setupGuide";
import { setModeOrigin } from "@/components/bot/modeMotion";
import guideFlow from "./guideFlow.vue";
import guideHero from "./guideHero.vue";
import guidePermission from "./guidePermission.vue";
import { useGuideSpotlight } from "./guideSpotlight";
import guideWorkbench from "./guideWorkbench.vue";
import { guideSteps } from "./guideSteps";

// 设置引导：桌面客户端首次启动时外壳先在屏幕上显示启动字标（apps/desktop/shell 的 showLaunchSplash），页面就绪后淡出，露出这里的引导窗。
// 引导窗依次介绍 Coda 与 Work、Coda 的对话能力、卡牌与群聊、Work 工作台（可一键下载启用）与电脑权限；每页切到对应模式并高亮真实界面里的那一块。
// 看完、跳过或按 Esc 后回到进入引导时的模式，之后不再出现。
const root = ref<HTMLDivElement>();
const dragStrip = ref<HTMLDivElement>();
const nextButton = ref<HTMLButtonElement>();
const index = ref(0);
const direction = ref<"forward" | "backward">("forward");
const finishing = ref(false);
const current = computed(() => guideSteps[index.value]);
const last = computed(() => index.value === guideSteps.length - 1);
const { spot, region, compact, spotPadding } = useGuideSpotlight(() => current.value.spotlight, () => dragStrip.value?.offsetHeight ?? 0);
const regionStyle = computed(() => ({
  width: `${region.value.width}px`,
  height: `${region.value.height}px`,
  transform: `translate(${region.value.left}px, ${region.value.top}px)`,
}));
const spotStyle = computed(() => spot.value && {
  width: `${spot.value.width}px`,
  height: `${spot.value.height}px`,
  transform: `translate(${spot.value.left}px, ${spot.value.top}px)`,
  borderRadius: `max(calc(${spot.value.radius} + ${spotPadding}px), var(--uiRadiusMd))`,
});

// 进入引导时的模式，看完后回到这里。模式切换与主人点左侧一级入口按钮相同：从按钮处圆形揭开或收拢。
// 切换排队执行：快速翻页或导航途中跳过时，每次都等上一次导航完成、appMode 更新后再判断，最后停在最后一次要的模式。
let startMode: AppMode | undefined;
let modeQueue = Promise.resolve();
// "start" 表示回到进入引导时的模式，在队列里轮到时才取值。
function showMode(mode: AppMode | "start" | undefined) {
  const run = modeQueue.then(async () => {
    await router.isReady();
    startMode ??= appMode.value;
    const wanted = mode === "start" ? startMode : mode;
    const target = wanted && wanted !== "bot" && !isModuleAvailable(wanted) ? "bot" : wanted;
    if (!target || target === appMode.value) return;
    const switcher = document.querySelector(".modeSwitch");
    setModeOrigin(switcher && switcher.getBoundingClientRect().width > 0 ? switcher : undefined);
    await enterMode(target);
  });
  modeQueue = run.catch(() => {});
  return run;
}
// 在 Work 这一页下载完工作台时，下面随即换成 Work。
watch([() => current.value.mode, () => isModuleAvailable("work")], ([mode]) => void showMode(mode).catch(() => {}), { immediate: true });

onMounted(() => void nextTick(() => nextButton.value?.focus()));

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
  await showMode("start").catch(() => {});
  try {
    await finishSetupGuide();
  } catch {
    toast.warning("引导的完成记录保存失败，下次启动时可能再次出现。");
  }
}

function onKeydown(event: KeyboardEvent) {
  // 带修饰键的组合留给系统与应用快捷键。
  if (event.altKey || event.ctrlKey || event.metaKey) return;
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
// 压住两种模式与模式开关，留在 Element Plus 的提示与对话框之下。整层透明，下面就是真实界面。
.setupGuide {
  position: fixed;
  inset: 0;
  z-index: var(--uiZModeOverlay);
  isolation: isolate;
  // clip 而非 hidden：hidden 的容器仍可被聚焦与点击滚动。
  overflow: clip;
  outline: none;

  .dragStrip {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 3;
    height: var(--windowInsetTop);
  }

  // 没有高亮目标（或目标还没出现）时整层铺遮罩；有目标时遮罩由高亮框的外阴影铺出，两者交叉淡入淡出。
  // 整层遮罩比高亮时淡一半，让下面切过去的 Work 首页等真实界面看得清。
  .scrim {
    position: absolute;
    inset: 0;
    background: color-mix(in oklch, var(--uiScrim) 55%, transparent);
    opacity: 0;
    transition: opacity var(--uiDurationSlow) var(--uiEaseStandard);

    &.shown { opacity: 1; }
  }

  // 高亮框：外阴影铺满其余区域作遮罩，框内透出真实界面；品牌色细环与光晕缓慢呼吸，指出讲到的是哪一块。
  .spotlight {
    position: absolute;
    top: 0;
    left: 0;
    z-index: 1;
    box-shadow: 0 0 0 200vmax var(--uiScrim);
    pointer-events: none;

    &::after {
      content: "";
      position: absolute;
      inset: 0;
      border-radius: inherit;
      box-shadow:
        0 0 0 2px color-mix(in oklch, var(--uiBrand) 64%, transparent),
        0 0 28px 4px color-mix(in oklch, var(--uiBrand) 30%, transparent);
      animation: spotBreath 1.8s var(--uiEaseInOut) infinite alternate;
    }
  }

  // 引导窗放在高亮目标右侧（左侧窄轨目标）或上方/下方空间更大的一侧，换页时整块平移过去。
  .cardRegion {
    position: absolute;
    top: 0;
    left: 0;
    z-index: 2;
    // 单格网格铺满区域，引导窗的 max-height: 100% 才能按区域高度收住。
    display: grid;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    place-items: center;
    box-sizing: border-box;
    padding: 0 var(--uiSpace24);
    transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);

    &[data-side="right"] {
      padding: 0 var(--uiSpace24) 0 0;
    }
  }

  .guideCard {
    position: relative;
    display: flex;
    flex-direction: column;
    width: min(620px, 100%);
    max-height: min(100%, 720px);
    overflow: clip;
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowDialog);
  }

  .hero { flex-shrink: 0; }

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
    background: color-mix(in oklch, var(--uiBgFixedWhite) 16%, color-mix(in oklch, var(--uiOnNodeSolid) 24%, transparent));
    -webkit-backdrop-filter: blur(18px) saturate(170%);
    backdrop-filter: blur(18px) saturate(170%);
    color: var(--uiBgFixedWhite);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled), &:focus-visible { outline: none; background: color-mix(in oklch, var(--uiBgFixedWhite) 24%, color-mix(in oklch, var(--uiOnNodeSolid) 24%, transparent)); }
    &:disabled { cursor: default; opacity: 0.6; }
  }

  .guideBody {
    flex: 1 1 auto;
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
    border-radius: var(--uiRadiusMd);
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
    flex-shrink: 0;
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

    &:hover { background: var(--uiFillStrong); }
    &:focus-visible { background: var(--uiBrandTintStrong); }
  }

  // 常规高频主操作走墨色双轨（D44），油墨红专留给工作台「下载并启用」。
  .nextButton {
    grid-column: 3;
    justify-self: end;
    background: var(--uiInkFill);
    color: var(--uiTextOnInk);

    &:hover:not(:disabled) { background: var(--uiInkFillHover); }
    &:active:not(:disabled), &:focus-visible { background: var(--uiInkFillPressed); }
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
    .cardRegion {
      padding: 0 var(--uiSpace12);

      &[data-side="right"] {
        padding: 0 var(--uiSpace12) 0 0;
      }
    }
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

.spotFade-enter-active, .spotFade-leave-active { transition: opacity var(--uiDurationSlow) var(--uiEaseStandard); }
.spotFade-enter-from, .spotFade-leave-to { opacity: 0; }

// 翻页：新页沿翻页方向滑入，旧页快速淡出。
.forward-enter-active, .backward-enter-active { transition: opacity 320ms var(--uiEaseOutExpo), transform 480ms var(--uiEaseOutExpo); }
.forward-leave-active, .backward-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationFast) var(--uiEaseExit); }
.forward-enter-from { opacity: 0; transform: translateX(28px); }
.forward-leave-to { opacity: 0; transform: translateX(-12px); }
.backward-enter-from { opacity: 0; transform: translateX(-28px); }
.backward-leave-to { opacity: 0; transform: translateX(12px); }

@keyframes spotBreath {
  from { opacity: 0.55; }
  to { opacity: 1; }
}

@keyframes itemIn {
  from { opacity: 0; transform: translateY(10px); }
}

@media (prefers-reduced-transparency: reduce) {
  .setupGuide .skipButton {
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
    background: color-mix(in oklch, var(--uiBgFixedWhite) 16%, var(--uiOnNodeSolid));
  }
}

@media (prefers-reduced-motion: reduce) {
  .setupGuide {
    .cardRegion, .scrim { transition: none; }
    .spotlight::after, .exampleBox li, .featureItem { animation: none; }
  }

  .cardRise-enter-active, .spotFade-enter-active, .spotFade-leave-active, .forward-enter-active, .backward-enter-active, .forward-leave-active, .backward-leave-active { transition: none; }
}
</style>
