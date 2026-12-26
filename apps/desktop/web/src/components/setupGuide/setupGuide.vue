<template>
  <!-- 新用户引导（设计规范 v2.0 §11.10）：
       全程保持原生毛玻璃悬浮弹窗形态，叠在各模块真实路由页面之上并高光框选对应功能区。 -->
  <div
    ref="root"
    class="setupGuide"
    :class="{ pageHidden }"
    :data-variant="current.windowVariant"
    role="dialog"
    aria-modal="true"
    aria-label="Coda 新用户引导"
    tabindex="-1"
    @keydown="onKeydown">
    <div v-if="hasInsetTitlebar" ref="dragStrip" class="dragStrip electrobun-webkit-app-region-drag" aria-hidden="true" />

    <!-- 遮罩与聚光灯：各模块页使用聚光灯框选真实界面功能区，终页轻暗化真实底面突出浮窗 -->
    <div class="scrim" :class="{ shown: !spot, stageScrim: Boolean(stageScene) }" aria-hidden="true" />
    <transition name="spotFade">
      <div v-if="spot" :key="current.id" class="spotlight" :style="spotStyle" aria-hidden="true" />
    </transition>

    <!-- 原生毛玻璃悬浮引导主窗口（避让聚光灯高光区或居中，绝不铺满全屏） -->
    <div class="windowRegion" :data-side="region.side" :style="regionStyle">
      <section class="guideWindow" :data-variant="current.windowVariant" aria-labelledby="setupGuideTitle">
        <!-- 窗顶极简条：左置栏目眉题 + 右置跳过引导（末页隐藏，不放多余数字序号） -->
        <header class="windowTop">
          <div class="topIdentity">
            <span class="eyebrow">{{ current.eyebrow }}</span>
          </div>

          <div class="topActions">
            <button v-if="!last" type="button" class="skipButton" :disabled="finishing" @click="finish">
              跳过引导
            </button>
          </div>
        </header>

        <!-- 窗体内容区：无过渡黑屏闪烁，按步骤切换非对称排版 -->
        <div class="windowBody">
          <!-- 01 欢迎与模块装配（宽幅非对称双栏毛玻璃浮窗） -->
          <div v-if="current.layout === 'welcomeWindow'" key="welcome" class="bodyWelcome stepPanel">
            <div class="welcomeIntro">
              <h1 id="setupGuideTitle" class="displayTitle">{{ current.title }}<span class="period" aria-hidden="true">。</span></h1>
              <p class="leadText">{{ current.lead }}</p>
              <guideArt variant="family" />
            </div>
            <div class="welcomeModules">
              <div class="modulesHead">
                <span class="modulesLabel">按需装配模块</span>
                <span class="modulesHint">可随时在设置中修改</span>
              </div>
              <guideModules />
            </div>
          </div>

          <!-- 五大模块同级独立页（左文右图 / 镜像右文左图 / 学术手稿双栏） -->
          <div v-else-if="stageScene" :key="stageScene" class="bodyShowcase stepPanel" :data-variant="current.windowVariant">
            <div v-if="current.windowVariant === 'splitLeft'" class="showcaseVisual">
              <guideArt :variant="stageScene" />
            </div>

            <div class="showcaseCopy">
              <div class="productHead">
                <div class="productMarkRow">
                  <moduleMark v-if="stageScene === 'bot'" module="bot" :size="22" />
                  <workMark v-else-if="stageScene === 'workCanvas' || stageScene === 'workCollab'" :size="22" />
                  <harnessMark v-else-if="stageScene === 'harness'" :size="22" />
                  <scienceMark v-else :size="22" />
                  <h1 id="setupGuideTitle" class="panelTitle">{{ current.title }}<span class="period" aria-hidden="true">。</span></h1>
                </div>
                <p class="panelLead">{{ current.lead }}</p>
              </div>

              <ul v-if="current.points" class="pointList">
                <li v-for="item in current.points" :key="item.title" class="pointRow">
                  <span class="pointIcon"><component :is="item.icon" :size="16" aria-hidden="true" /></span>
                  <span class="pointBody">
                    <strong>{{ item.title }}</strong>
                    <span>{{ item.text }}</span>
                  </span>
                </li>
              </ul>
            </div>

            <div v-if="current.windowVariant !== 'splitLeft'" class="showcaseVisual">
              <guideArt :variant="stageScene" />
            </div>
          </div>

          <!-- 电脑权限（双栏毛玻璃浮窗，聚光灯高亮输入框盾牌按钮） -->
          <div v-else-if="current.layout === 'spotlightWindow'" key="permission" class="bodyCompact stepPanel">
            <div class="compactIntro">
              <div class="compactHead">
                <h1 id="setupGuideTitle" class="panelTitle">{{ current.title }}<span class="period" aria-hidden="true">。</span></h1>
                <p class="panelLead">{{ current.lead }}</p>
              </div>
              <guideArt variant="permission" />
              <p v-if="current.note" class="safetyNote">
                <icon-shield-check :size="15" aria-hidden="true" />
                <span>{{ current.note }}</span>
              </p>
            </div>
            <guidePermission />
          </div>

          <!-- 登录指引、供应商、GitHub 点 Star 与 QQ 交流群 -->
          <div v-else key="ready" class="bodyFinale stepPanel">
            <div class="finaleHead">
              <guideArt variant="finale" />
              <h1 id="setupGuideTitle" class="displayTitle">{{ current.title }}<span class="period" aria-hidden="true">。</span></h1>
              <p class="leadText">{{ current.lead }}</p>
            </div>
            <guideReady />
          </div>
        </div>

        <!-- 窗底操作条：返回 · 八步导航节点 · 主按钮「继续 / 进入 Coda」 -->
        <footer class="windowFooter">
          <div class="footerLeft">
            <button v-if="index > 0" type="button" class="dockBack" @click="go(index - 1)">返回</button>
          </div>

          <div class="dockSteps" role="tablist" aria-label="引导步骤">
            <button
              v-for="(item, dotIndex) in guideSteps"
              :key="item.id"
              type="button"
              role="tab"
              class="stepDot"
              :class="{ active: dotIndex === index }"
              :title="item.navLabel"
              :aria-label="`第 ${dotIndex + 1} 步：${item.navLabel}`"
              :aria-selected="dotIndex === index"
              @click="go(dotIndex)" />
          </div>

          <div class="footerRight">
            <button ref="nextButton" type="button" class="dockNext" :disabled="finishing" @click="next">
              {{ last ? "进入 Coda" : "继续" }}
            </button>
          </div>
        </footer>
      </section>
    </div>

    <p class="visuallyHidden" aria-live="polite">第 {{ index + 1 }} 步，共 {{ guideSteps.length }} 步：{{ current.title }}</p>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconShieldCheck } from "@tabler/icons-vue";
import router from "@/router";
import { toast } from "@/components/ui/toast";
import moduleMark from "@/components/layout/moduleMark.vue";
import harnessMark from "@/components/bot/harnessMark.vue";
import scienceMark from "@/components/bot/scienceMark.vue";
import workMark from "@/components/bot/workMark.vue";
import { setModeOrigin } from "@/components/bot/modeMotion";
import {
  appMode,
  harnessRoute,
  isModuleAvailable,
  scienceRoute,
  workRoute,
  type AppMode,
} from "@/lib/appMode";
import { enterMode } from "@/lib/modeRoute";
import { hasInsetTitlebar, isLinux } from "@/lib/platform";
import { finishSetupGuide } from "@/lib/setupGuide";
import guideArt from "./guideArt.vue";
import guideModules from "./guideModules.vue";
import guidePermission from "./guidePermission.vue";
import guideReady from "./guideReady.vue";
import { useGuideSpotlight } from "./guideSpotlight";
import { guideSteps, type GuideStep } from "./guideSteps";

const root = ref<HTMLDivElement>();
const dragStrip = ref<HTMLDivElement>();
const nextButton = ref<HTMLButtonElement>();
const index = ref(0);
const finishing = ref(false);
const pageHidden = ref(isLinux && typeof document !== "undefined" && document.visibilityState !== "visible");

function syncPageHidden() {
  pageHidden.value = document.visibilityState !== "visible";
}

const current = computed(() => guideSteps[index.value]!);
const last = computed(() => index.value === guideSteps.length - 1);
const stageScene = computed(() =>
  current.value.layout === "showcaseWindow"
    ? (current.value.id as "bot" | "workCanvas" | "workCollab" | "harness" | "science")
    : undefined,
);

const { spot, region, spotPadding } = useGuideSpotlight(
  () => current.value.spotlight,
  () => dragStrip.value?.offsetHeight ?? 0,
);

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

let startMode: AppMode | undefined;
let modeQueue = Promise.resolve();
function syncRealRoute(step: GuideStep | undefined, restoreStart = false) {
  const run = modeQueue.then(async () => {
    await router.isReady();
    startMode ??= appMode.value;
    const wanted = restoreStart ? startMode : step?.mode;
    const target = wanted && wanted !== "bot" && !isModuleAvailable(wanted) ? "bot" : wanted;
    if (!target) return;
    if (target !== appMode.value) {
      const switcher = document.querySelector(".modeSwitch");
      setModeOrigin(switcher && switcher.getBoundingClientRect().width > 0 ? switcher : undefined);
    }
    if (restoreStart) {
      await enterMode(target);
      return;
    }
    if (target === "work") {
      const targetPath = step?.workTrack === "collab" ? "/workspace" : "/workbench";
      const query = router.currentRoute.value.query;
      if (router.currentRoute.value.path !== targetPath || query.guidePreview !== "1") {
        await router.push({ path: targetPath, query: { guidePreview: "1" } });
      }
      return;
    }
    if (target === "harness") {
      if (router.currentRoute.value.path !== "/harness" || router.currentRoute.value.query.guidePreview !== "1") {
        await router.push({ path: "/harness", query: { guidePreview: "1" } });
      }
      return;
    }
    if (target === "science") {
      if (router.currentRoute.value.path !== "/science" || router.currentRoute.value.query.guidePreview !== "1") {
        await router.push({ path: "/science", query: { guidePreview: "1" } });
      }
      return;
    }
    if (target !== appMode.value) {
      await enterMode(target);
    }
  });
  modeQueue = run.catch(() => {});
  return run;
}

watch(current, step => {
  void syncRealRoute(step).catch(() => {});
}, { immediate: true });

watch(index, () => void nextTick(keepFocus));

onMounted(() => {
  if (isLinux) document.addEventListener("visibilitychange", syncPageHidden);
  void nextTick(() => nextButton.value?.focus());
});

onBeforeUnmount(() => {
  if (isLinux) document.removeEventListener("visibilitychange", syncPageHidden);
});

function hasNestedOverlay() {
  return Boolean(document.querySelector('.modalDialogOverlay, .popoverSurface, [role="alertdialog"]'));
}

function go(target: number) {
  if (target < 0 || target >= guideSteps.length || target === index.value) return;
  index.value = target;
}

function keepFocus() {
  if (hasNestedOverlay()) return;
  if (!root.value?.contains(document.activeElement) || document.activeElement === root.value) {
    nextButton.value?.focus();
  }
}

function next() {
  if (last.value) void finish();
  else go(index.value + 1);
}

async function finish() {
  if (finishing.value) return;
  finishing.value = true;
  if (workRoute.value?.query.guidePreview || workRoute.value?.query.track) workRoute.value = undefined;
  if (harnessRoute.value?.query.guidePreview) harnessRoute.value = undefined;
  if (scienceRoute.value?.query.guidePreview) scienceRoute.value = undefined;
  await syncRealRoute(undefined, true).catch(() => {});
  try {
    await finishSetupGuide();
  } catch {
    toast.warning("引导的完成记录保存失败，下次启动时可能再次出现。");
  }
}

function onKeydown(event: KeyboardEvent) {
  if (hasNestedOverlay() || event.altKey || event.ctrlKey || event.metaKey) return;
  if (event.key === "Escape") {
    event.preventDefault();
    void finish();
    return;
  }
  if (event.target instanceof HTMLInputElement || event.shiftKey) return;
  if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
  event.preventDefault();
  go(index.value + (event.key === "ArrowRight" ? 1 : -1));
}
</script>

<style scoped lang="scss">
.setupGuide {
  position: fixed;
  inset: 0;
  z-index: var(--uiZModeOverlay);
  isolation: isolate;
  overflow: clip;
  outline: none;
  background: transparent;

  .dragStrip {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 6;
    height: var(--windowInsetTop, 0px);
  }

  .scrim {
    position: absolute;
    inset: 0;
    z-index: 1;
    background: color-mix(in oklch, var(--uiScrim) 58%, transparent);
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--uiDurationSlow) var(--uiEaseStandard);

    &.shown {
      opacity: 1;
    }

    &.stageScrim {
      background: color-mix(in oklch, var(--uiScrim) 36%, transparent);
    }
  }

  .spotlight {
    position: absolute;
    top: 0;
    left: 0;
    z-index: 2;
    box-shadow: 0 0 0 200vmax var(--uiScrim);
    pointer-events: none;

    &::after {
      content: "";
      position: absolute;
      inset: 0;
      border-radius: inherit;
      box-shadow:
        0 0 0 2px color-mix(in oklch, var(--uiBrand) 68%, transparent),
        0 0 24px 4px color-mix(in oklch, var(--uiBrand) 32%, transparent);
      animation: spotBreath 1.8s var(--uiEaseInOut) infinite alternate;
    }
  }

  .windowRegion {
    position: absolute;
    top: 0;
    left: 0;
    z-index: 3;
    display: grid;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    place-items: center;
    box-sizing: border-box;
    pointer-events: none;

    &[data-side="above"] {
      align-items: end;
      padding-bottom: var(--uiSpace4);
    }

    &[data-side="below"] {
      align-items: start;
      padding-top: var(--uiSpace4);
    }
  }

  // 原生毛玻璃悬浮窗（对齐 .modeSwitch / 应用背景半透材质）
  .guideWindow {
    --winW: 740px;
    pointer-events: auto;
    display: flex;
    flex-direction: column;
    width: min(var(--winW), 100%);
    max-height: 100%;
    overflow: hidden;
    border-radius: var(--uiRadiusLg);
    background: var(--uiMaterialGlass);
    -webkit-backdrop-filter: blur(28px) saturate(180%);
    backdrop-filter: blur(28px) saturate(180%);
    box-shadow: var(--uiShadowModal);
    transition: width var(--uiDurationBase) var(--uiEaseOutExpo);

    @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
      background: var(--uiBgElevated);
    }

    &[data-variant="wideSplit"] { --winW: 880px; }
    &[data-variant="splitRight"] { --winW: 780px; }
    &[data-variant="splitLeft"] { --winW: 780px; }
    &[data-variant="editorial"] { --winW: 800px; }
    &[data-variant="compact"] { --winW: 820px; }
    &[data-variant="finale"] { --winW: 740px; }
  }

  // 窗顶栏：无额外细线分隔，以克制留白区隔内容
  .windowTop {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace16);
    flex-shrink: 0;
    min-height: 44px;
    padding: var(--uiSpace20) var(--uiSpace32) var(--uiSpace10);
    -webkit-user-select: none;
    user-select: none;

    .topIdentity {
      display: inline-flex;
      align-items: center;
      min-width: 0;
    }

    .eyebrow {
      font-family: var(--uiFontMono);
      font-size: 11px;
      font-weight: 600;
      letter-spacing: 0.08em;
      line-height: 16px;
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
      color: var(--uiBrandText);
    }

    .topActions {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace12);
      flex-shrink: 0;
    }

    .skipButton {
      height: 28px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontLabel);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &:disabled { opacity: 0.6; cursor: default; }
    }
  }

  // 窗体内容区
  .windowBody {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace20) var(--uiSpace32) var(--uiSpace24);
    scrollbar-width: none;

    &::-webkit-scrollbar { display: none; }
  }

  .stepPanel {
    animation: stepReveal var(--uiDurationFast) var(--uiEaseOutExpo);
  }

  // 共用排版字梯
  .displayTitle,
  .panelTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-family: var(--uiFontDisplayFamily);
    font-weight: 600;
    letter-spacing: -0.025em;
    text-wrap: balance;

    .period { color: var(--uiBrand); }
  }

  .displayTitle {
    font-size: clamp(22px, 2.5vw, 28px);
    line-height: 1.28;
  }

  .panelTitle {
    font-size: 21px;
    line-height: 1.32;
  }

  .leadText,
  .panelLead {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: 1.75;
  }

  // 01 欢迎与模块双栏
  .bodyWelcome {
    display: grid;
    grid-template-columns: minmax(0, 1.02fr) minmax(0, 1fr);
    align-items: center;
    gap: var(--uiSpace32);

    .welcomeIntro {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace20);
    }

    .welcomeModules {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);

      .modulesHead {
        display: flex;
        align-items: baseline;
        justify-content: space-between;
        gap: var(--uiSpace8);
        padding: 0 var(--uiSpace4);
        -webkit-user-select: none;
        user-select: none;
      }

      .modulesLabel {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontLabel);
        font-weight: 600;
      }

      .modulesHint {
        color: var(--uiTextTertiary);
        font-size: 11px;
      }
    }
  }

  // 五大模块独立页
  .bodyShowcase {
    display: grid;
    grid-template-columns: minmax(0, 1.04fr) minmax(0, 0.96fr);
    align-items: center;
    gap: var(--uiSpace32);

    &[data-variant="splitLeft"] {
      grid-template-columns: minmax(0, 0.96fr) minmax(0, 1.04fr);
    }

    &[data-variant="editorial"] {
      .panelTitle {
        font-family: var(--uiFontSerif);
        letter-spacing: -0.015em;
      }
    }

    .showcaseCopy {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace24);
    }

    .productHead {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);

      .productMarkRow {
        display: flex;
        align-items: center;
        gap: var(--uiSpace10);
      }
    }

    .pointList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace20);
      margin: 0;
      padding: 0;
      list-style: none;
    }

    .pointRow {
      display: grid;
      grid-template-columns: auto minmax(0, 1fr);
      gap: var(--uiSpace12);

      .pointIcon {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 28px;
        height: 28px;
        margin-top: 2px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }

      .pointBody {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);

        strong {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 600;
          line-height: 1.45;
        }

        span {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
          line-height: 1.65;
        }
      }
    }
  }

  // 权限双栏设定窗
  .bodyCompact {
    display: grid;
    grid-template-columns: minmax(0, 0.94fr) minmax(0, 1.06fr);
    align-items: center;
    gap: var(--uiSpace32);

    .compactIntro {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace16);
      min-width: 0;
    }

    .compactHead {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace10);
    }

    .safetyNote {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace8);
      margin: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: 1.6;

      svg { flex-shrink: 0; margin-top: 2px; color: var(--uiSuccessIcon); }
    }
  }

  // 终页登录、供应商与社区
  .bodyFinale {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace24);

    .finaleHead {
      display: flex;
      flex-direction: column;
      align-items: flex-start;
      gap: var(--uiSpace10);
    }
  }

  // 窗底操作条
  .windowFooter {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    gap: var(--uiSpace12);
    flex-shrink: 0;
    padding: var(--uiSpace16) var(--uiSpace32) var(--uiSpace24);
    -webkit-user-select: none;
    user-select: none;

    .footerLeft { justify-self: start; }
    .footerRight { justify-self: end; }
  }

  .dockBack,
  .dockNext {
    min-width: 72px;
    height: 32px;
    padding: 0 var(--uiSpace16);
    border: 0;
    border-radius: var(--uiRadiusFull);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:active:not(:disabled) { transform: scale(0.97); }
    &:focus-visible { outline: none; }
  }

  .dockBack {
    background: transparent;
    color: var(--uiTextSecondary);

    &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:focus-visible { background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
  }

  .dockNext {
    background: var(--uiInkFill);
    color: var(--uiTextOnInk);
    font-weight: 600;

    &:hover:not(:disabled) { background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk)); }
    &:active:not(:disabled), &:focus-visible { background: var(--uiInkFillPressed); }
    &:disabled { opacity: 0.6; cursor: default; }
  }

  .dockSteps {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);

    .stepDot {
      width: 7px;
      height: 7px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      cursor: pointer;
      transition: width var(--uiDurationFast) var(--uiEaseOutExpo), background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover {
        background: var(--uiTextTertiary);
      }

      &.active {
        width: 22px;
        background: var(--uiAccent);
      }

      // 点太小，叠 16% 焦点底板看不出来，键盘焦点直接把点换成品牌填充色（D15 无外环）。
      &:focus-visible {
        outline: none;
        background: var(--uiBrandFill);
      }
    }
  }

  .visuallyHidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  @media (max-width: 780px) {
    .bodyWelcome,
    .bodyShowcase,
    .bodyCompact {
      grid-template-columns: minmax(0, 1fr);
    }

    .windowTop {
      flex-wrap: wrap;
      padding: var(--uiSpace12) var(--uiSpace16) var(--uiSpace8);
    }

    .windowBody {
      padding: var(--uiSpace12) var(--uiSpace16);
    }

    .windowFooter {
      padding: var(--uiSpace10) var(--uiSpace16) var(--uiSpace12);
    }
  }
}

.spotFade-enter-active,
.spotFade-leave-active {
  transition: opacity var(--uiDurationSlow) var(--uiEaseStandard);
}

.spotFade-enter-from,
.spotFade-leave-to {
  opacity: 0;
}

@keyframes stepReveal {
  from {
    opacity: 0.4;
    transform: translateY(3px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}

@keyframes spotBreath {
  from { opacity: 0.72; }
  to { opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .stepPanel { animation: none; }
  .spotlight::after { animation: none; }
}

html[data-linux="1"] .setupGuide {
  &.pageHidden .spotlight::after {
    animation-play-state: paused;
  }

  .windowRegion {
    padding-inline: var(--uiSpace16);

    &[data-side="right"] {
      padding-left: 0;
      padding-right: var(--uiSpace16);
    }
  }

  .guideWindow {
    box-sizing: border-box;
    width: min(var(--winW), 100%, calc(100vw - 32px));
    max-width: calc(100vw - 32px);
    min-width: 0;
    min-height: 0;
    max-height: min(100%, calc(100dvh - var(--windowInsetTop, 0px) - 32px));
  }

  .windowBody {
    flex: 1 1 auto;
    min-width: 0;
    overflow-x: hidden;
    overscroll-behavior: contain;
    padding: var(--uiSpace20) var(--uiSpace32) var(--uiSpace32);
    container: guideBody / inline-size;
  }

  .stepPanel,
  .bodyWelcome > *,
  .bodyShowcase > *,
  .bodyCompact > *,
  .bodyFinale > * {
    min-width: 0;
  }

  @container guideBody (max-width: 620px) {
    .bodyWelcome,
    .bodyShowcase,
    .bodyShowcase[data-variant="splitLeft"],
    .bodyCompact {
      grid-template-columns: minmax(0, 1fr);
      gap: var(--uiSpace20);
    }
  }

  @media (max-width: 780px) {
    .windowBody {
      padding: var(--uiSpace12) var(--uiSpace16) var(--uiSpace24);
    }
  }
}
</style>
