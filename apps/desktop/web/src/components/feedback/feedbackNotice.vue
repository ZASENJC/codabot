<template>
  <!-- 常驻的播报区：通知出现时读屏会读出其中的文字。 -->
  <div class="feedbackNoticeHost" aria-live="polite">
    <transition name="feedbackNotice">
      <aside
        v-if="feedbackNotice"
        class="feedbackNotice"
        aria-label="报错通知"
        @pointerenter="pause"
        @pointerleave="resume"
        @focusin="pause"
        @focusout="resume">
        <img class="noticeAvatar" :src="codaAvatar" width="32" height="32" alt="" />
        <p class="noticeText">Oops！Coda 遇到了些问题</p>
        <actionButton variant="ink" size="medium" compactTouch class="reportButton" @click="openFeedback(feedbackNotice)">报告给开发者</actionButton>
        <button type="button" class="closeButton" aria-label="关闭报错通知" title="关闭" @click="dismissFeedbackNotice">
          <icon-x :size="16" aria-hidden="true" />
        </button>
      </aside>
    </transition>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, watch } from "vue";
import { IconX } from "@tabler/icons-vue";
import codaAvatar from "@/assets/codaAvatar.svg";
import actionButton from "@/components/ui/actionButton.vue";
import { dismissFeedbackNotice, feedbackNotice, openFeedback } from "@/lib/feedback";

// 页面右上角的报错通知：12 秒后自动收起，指针停留或键盘聚焦时暂停计时。自动收起不计入“关掉”的次数。
const autoHideMs = 12_000;
let timer: ReturnType<typeof setTimeout> | undefined;

function pause() {
  clearTimeout(timer);
}

function resume() {
  clearTimeout(timer);
  if (feedbackNotice.value) timer = setTimeout(() => { feedbackNotice.value = undefined; }, autoHideMs);
}

watch(feedbackNotice, resume, { immediate: true });
onBeforeUnmount(pause);
</script>

<style scoped lang="scss">
.feedbackNoticeHost {
  position: fixed;
  top: calc(var(--windowInsetTop) + var(--uiSpace16));
  right: max(var(--uiSpace16), env(safe-area-inset-right));
  z-index: var(--uiZNotification);
  pointer-events: none;
}

// 独立胶囊：玻璃材质 + e1，内部按钮同为胶囊，圆角同心（§6、§11.2）。
.feedbackNotice {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  box-sizing: border-box;
  max-width: calc(100vw - var(--uiSpace32));
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
  backdrop-filter: blur(20px) saturate(180%);
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  pointer-events: auto;

  .noticeAvatar {
    flex-shrink: 0;
    width: 32px;
    height: 32px;
    border-radius: var(--uiRadiusFull);
  }

  .noticeText {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBody);
    font-weight: 500;
    line-height: var(--uiLineBody);
    white-space: nowrap;
  }

  .reportButton {
    flex-shrink: 0;
  }

  .closeButton {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: none;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover { background: var(--uiFillSubtle); }
    &:active { background: var(--uiFillDefault); transform: scale(0.97); }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
  }
}

// 新内容到达：位移用弹簧，透明度用 OutExpo；离开只淡出（§9.2、§9.3）。
.feedbackNotice-enter-active {
  transition: transform var(--uiDurationSpringPlayful) var(--uiSpringPlayful), opacity var(--uiDurationBase) var(--uiEaseOutExpo);
}
.feedbackNotice-leave-active {
  transition: opacity var(--uiDurationFast) var(--uiEaseExit);
}
.feedbackNotice-enter-from {
  opacity: 0;
  transform: translateY(-12px) scale(0.96);
}
.feedbackNotice-leave-to {
  opacity: 0;
}

@supports not (backdrop-filter: blur(1px)) {
  .feedbackNotice { background: var(--uiBgElevated); }
}

@media (prefers-reduced-transparency: reduce) {
  .feedbackNotice { background: var(--uiBgElevated); backdrop-filter: none; -webkit-backdrop-filter: none; }
}

// 窄屏铺满宽度，文字放不下时按钮换到下一行。
@media (max-width: 640px) {
  .feedbackNoticeHost { left: max(var(--uiSpace12), env(safe-area-inset-left)); right: max(var(--uiSpace12), env(safe-area-inset-right)); }
  .feedbackNotice {
    flex-wrap: wrap;
    max-width: none;
    border-radius: var(--uiRadiusMd);

    .noticeText { flex: 1; min-width: 0; white-space: normal; }
    .reportButton.actionButton { order: 1; width: 100%; height: 40px; }
    .closeButton { width: 44px; height: 44px; }
  }
}
</style>
