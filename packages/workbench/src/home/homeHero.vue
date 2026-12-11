<template>
  <section class="homeHero" aria-label="新建项目">
    <div class="hero">
      <span class="heroFrame" data-rise><workMark class="heroMark" size="var(--heroSize)" /></span>
      <form class="nameForm" @submit.prevent="emit('create', name.trim())">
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
            <component :is="spinnerIcon" v-if="busy" class="spin" :size="18" />
            <icon-plus v-else :size="18" stroke="2.2" aria-hidden="true" />
          </button>
        </div>
      </form>
    </div>
  </section>
</template>

<script setup lang="ts">
import { nextTick, onMounted, ref } from "vue";
import { IconPlus } from "@tabler/icons-vue";
import { useHost } from "../host";

const { components: { spinnerIcon, workMark } } = useHost();

// 还没有项目时的首页，与 Coda 新建页同一版式：正中是标记和名称框。工作区必选：加号和回车都先选工作区，选好即创建；名称留空时用工作区文件夹名称。
defineProps<{ busy?: boolean }>();
const emit = defineEmits<{ create: [name: string] }>();
const name = ref("");
const nameInput = ref<HTMLInputElement>();

onMounted(async () => {
  await nextTick();
  nameInput.value?.focus({ preventScroll: true });
});
</script>

<style scoped lang="scss">
.homeHero {
  --heroSize: 116px;
  position: absolute;
  inset: 0;
  box-sizing: border-box;
  display: flex;
  align-items: center;
  justify-content: center;
  padding-inline: var(--modeSwitchRailOffset, 0px);
  // 与 Coda 新建页的视觉重心一致：Coda 下方有卡牌栏，这里等量上移。
  padding-bottom: var(--uiSpace64);

  // 不分屏时按视口，分屏时按所在分区宽度（docs/moduleSplitDesign.md §4.3）。
  @media (max-width: 760px) { :where(:root:not(.moduleSplit)) & { --heroSize: 90px; } }
  @container codaPane (max-width: 760px) { --heroSize: 90px; }

  .hero {
    position: relative;
    display: flex;
    justify-content: center;
  }

  .heroFrame {
    position: relative;
    display: flex;
    padding: var(--uiSpace12);

    .heroMark { animation: markPop var(--uiDurationSpringSnappy) var(--uiSpringSnappy); }
  }

  .nameForm {
    position: absolute;
    top: calc(100% + var(--uiSpace16));
    left: 50%;
    width: min(440px, 86cqw, calc(100cqw - var(--modeSwitchRailOffset, 0px) * 2 - var(--uiSpace16)));
    transform: translateX(-50%);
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
      &:focus { background: var(--uiBgElevated); box-shadow: none; }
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
    background: var(--uiInkFill);
    color: var(--uiTextOnInk);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover:not(:disabled) { background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk)); }
    &:active:not(:disabled) { background: var(--uiInkFillPressed); transform: scale(0.97); }
    &:focus-visible { outline: none; background: var(--uiInkFillPressed); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }

    .spin { animation: heroSpin 0.9s linear infinite; }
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
