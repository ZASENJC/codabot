<template>
  <section class="homeHero" aria-label="新建项目">
    <div class="hero">
      <span class="heroFrame" data-rise><workMark class="heroMark" size="var(--heroSize)" /></span>
      <div v-if="relayOnly" class="nameForm relayOnlyForm">
        <p class="relayHint">当前浏览器不支持打开本地文件夹，请连接已登录的电脑使用接力</p>
        <actionButton variant="primary" size="medium" compactTouch class="connectButton" @click="emit('connect')">连接电脑</actionButton>
      </div>
      <form v-else class="nameForm" @submit.prevent="emit('create', name.trim())">
        <div class="nameField">
          <input
            ref="nameInput"
            v-model="name"
            maxlength="60"
            enterkeyhint="go"
            aria-label="项目名称，不填时使用工作区文件夹名称"
            placeholder="输入名称，并选择工作区"
            :disabled="busy" />
          <button type="submit" class="pickButton" :disabled="busy" :aria-busy="busy" aria-label="选择工作区" title="选择工作区（必选）">
            <icon-loader-2 v-if="busy" class="spin" :size="18" aria-hidden="true" />
            <icon-plus v-else :size="18" stroke="2.2" aria-hidden="true" />
          </button>
        </div>
        <div v-if="isWeb" class="webRelayAction">
          <button type="button" class="webRelayLink" :disabled="busy" @click="emit('connect')">连接已登录的电脑使用接力</button>
        </div>
      </form>
    </div>
  </section>
</template>

<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import { IconLoader2, IconPlus } from "@tabler/icons-vue";
import { modeChosen } from "@/lib/appMode";
import { isWeb } from "@/lib/host";
import { localDirectorySupported } from "@/lib/localDirectory";
import actionButton from "@/components/ui/actionButton.vue";
import workMark from "@/components/bot/workMark.vue";

// 还没有项目时的首页，与 Coda 新建页同一版式：正中是标记和名称框。工作区必选：加号和回车都先选工作区，选好即创建；名称留空时用工作区文件夹名称。
defineProps<{ busy?: boolean }>();
const emit = defineEmits<{ create: [name: string]; connect: [] }>();
const name = ref("");
const nameInput = ref<HTMLInputElement>();
const relayOnly = isWeb && !localDirectorySupported;

// 选模式的分屏盖在上面时无法聚焦，选好后再让焦点落到名称框；不支持本地目录时打开接力弹窗，不自动聚焦免得弹出软键盘。
watch(modeChosen, async chosen => {
  if (!chosen || relayOnly) return;
  await nextTick();
  nameInput.value?.focus({ preventScroll: true });
}, { immediate: true });
</script>

<style scoped lang="scss">
.homeHero {
  --heroSize: 116px;
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  // 与 Coda 新建页的视觉重心一致：Coda 下方有卡牌栏，这里等量上移。
  padding-bottom: var(--uiSpace64);

  @media (max-width: 760px) { --heroSize: 90px; }

  .hero {
    position: relative;
    display: flex;
    justify-content: center;
  }

  .heroFrame {
    position: relative;
    display: flex;
    padding: var(--uiSpace12);

    .heroMark { animation: markPop 420ms var(--uiEaseSpring); }
  }

  .nameForm {
    position: absolute;
    top: calc(100% + var(--uiSpace16));
    left: 50%;
    width: min(440px, 86vw);
    transform: translateX(-50%);

    &.relayOnlyForm {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: var(--uiSpace12);
      text-align: center;

      .relayHint {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBody);
        line-height: var(--uiLineBody);
      }

      .connectButton.actionButton {
        min-width: 140px;
        height: 44px;
        padding: 0 var(--uiSpace24);
        border-radius: var(--uiRadiusFull);
        font-size: var(--uiFontBody);
        line-height: var(--uiLineBody);
      }
    }
  }

  .nameField {
    position: relative;
    width: 100%;

    input {
      box-sizing: border-box;
      width: 100%;
      height: 52px;
      padding: 0 56px;
      border: none;
      border-radius: var(--uiRadiusFull);
      outline: none;
      background: var(--uiFillDefault);
      caret-color: var(--uiBrand);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontTitle);
      text-align: center;
      transition: background-color var(--uiDurationBase) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &::placeholder { color: var(--uiTextTertiary); }
      &:hover:not(:focus, :disabled) { background: var(--uiFillStrong); }
      &:focus { background: var(--uiBgElevated); box-shadow: var(--uiShadowNode); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }

  .pickButton {
    position: absolute;
    top: var(--uiSpace8);
    right: var(--uiSpace8);
    display: flex;
    align-items: center;
    justify-content: center;
    width: 36px;
    height: 36px;
    padding: 0;
    border: none;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandFill);
    color: #FFFFFF;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) { background: var(--uiBrandFillHover); }
    &:active:not(:disabled), &:focus-visible { outline: none; background: var(--uiBrandFillPressed); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }

    .spin { animation: heroSpin 0.9s linear infinite; }
  }

  .webRelayAction {
    display: flex;
    justify-content: center;
    margin-top: var(--uiSpace12);

    .webRelayLink {
      padding: var(--uiSpace4) var(--uiSpace12);
      border: none;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      cursor: pointer;
      transition: color var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }
      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
        color: var(--uiTextPrimary);
      }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .heroFrame .heroMark, .pickButton .spin { animation: none; }
  }
}

@keyframes markPop {
  from { transform: scale(0.7); }
}

@keyframes heroSpin {
  to { transform: rotate(360deg); }
}
</style>
