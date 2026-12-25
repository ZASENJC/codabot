<template>
  <!-- 上翻离开底部时浮在消息区右下角：零高占位夹在滚动区与输入区之间，按钮贴着滚动区底缘。观感与内置内核（messageList.vue 的 scrollBottom）一致 -->
  <div class="backToLatest" data-quote-skip="1">
    <transition name="backToLatestPop">
      <actionButton v-if="visible" class="latestBtn" iconOnly size="medium" compactTouch :aria-label="label" :title="label" @click="emit('go')">
        <icon-arrow-down :size="18" aria-hidden="true" />
      </actionButton>
    </transition>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconArrowDown } from "@tabler/icons-vue";
import { useHost } from "./host";

const props = defineProps<{
  visible: boolean;
  /** 下方有等主人处理的卡片：授权或提问。 */
  pending?: "permission" | "question";
}>();
const emit = defineEmits<{ go: [] }>();

const { components: { actionButton } } = useHost();

const label = computed(() => {
  if (props.pending === "permission") return "有待处理的授权，点击查看";
  if (props.pending === "question") return "有待回答的提问，点击查看";
  return "回到最新消息";
});
</script>

<style scoped lang="scss">
.backToLatest {
  position: relative;
  z-index: 2;
  flex: none;
  height: 0;

  .latestBtn {
    position: absolute;
    right: 16px;
    bottom: 12px;
    // 浮在消息之上，叠在不透明的 bgElevated 上，免得透底叠印。
    background: linear-gradient(var(--uiFillDefault), var(--uiFillDefault)), var(--uiBgElevated);
    color: var(--uiTextPrimary);
    box-shadow: var(--uiShadowFloat);

    &:hover:not(:disabled),
    &:active:not(:disabled) {
      background: linear-gradient(var(--uiFillStrong), var(--uiFillStrong)), var(--uiBgElevated);
    }

    &:focus,
    &:focus-visible {
      box-shadow: var(--uiShadowFloat);
    }

    &:focus-visible:not(:disabled) {
      background: var(--uiFocusPlate);
    }
  }

  .backToLatestPop-enter-active { transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy); }
  .backToLatestPop-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationFast) var(--uiEaseExit); }
  .backToLatestPop-enter-from,
  .backToLatestPop-leave-to { opacity: 0; transform: translateY(10px) scale(0.7); }
}
</style>
