<template>
  <!-- 页面右侧空白够宽时竖向停靠在对话右侧，不够宽则切为宽松卡片弹窗；两种形态共用同一内容且不显示滚动条。 -->
  <div v-if="inline" class="detailSlot">
    <aside class="detailPanel" :aria-label="`${bot.name} 的详情`" @keydown.esc.stop="emit('close')">
      <header class="detailHead">
        <button
          v-if="!bot.members && canEditAvatar"
          type="button"
          class="avatarTrigger"
          title="更换头像"
          aria-label="更换头像"
          @click="emit('avatar', bot.file)">
          <botAvatar :file="bot.file" :mood="botMood(bot)" :size="32" />
        </button>
        <botAvatar v-else :file="bot.file" :members="bot.members" :mood="botMood(bot)" :size="32" />
        <div class="headText">
          <strong>{{ bot.name }}</strong>
          <span v-if="bot.members">群聊 · {{ bot.members.length }} 位成员</span>
        </div>
        <actionButton iconOnly size="medium" compactTouch aria-label="关闭详情" @click="emit('close')"><icon-x :size="16" aria-hidden="true" /></actionButton>
      </header>
      <botDetailBody :bot="bot" @timers="emit('timers', $event)" />
    </aside>
  </div>
  <modalDialog v-else :modelValue="true" class="workDialog detailDialog" width="540px" alignCenter @close="emit('close')">
    <template #header="{ titleId, titleClass }">
      <button
        v-if="!bot.members && canEditAvatar"
        type="button"
        class="avatarTrigger"
        title="更换头像"
        aria-label="更换头像"
        @click="emit('avatar', bot.file)">
        <botAvatar :file="bot.file" :mood="botMood(bot)" :size="28" />
      </button>
      <span v-else class="dialogBadge"><icon-info-circle /></span>
      <span :id="titleId" :class="titleClass">{{ bot.name }} 的详情</span>
      <span v-if="bot.members" class="dialogSubtitle">群聊 · {{ bot.members.length }} 位成员</span>
    </template>
    <botDetailBody :bot="bot" @timers="emit('timers', $event)" />
  </modalDialog>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconInfoCircle, IconX } from "@tabler/icons-vue";
import { mobileConnection } from "@/lib/mobile";
import { isRemoteConnection } from "@/lib/platform";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import botAvatar from "./botAvatar.vue";
import botDetailBody from "./botDetailBody.vue";
import { botMood, type BotSummary } from "./botState";

const { bot, inline } = defineProps<{ bot: BotSummary; inline: boolean }>();
const emit = defineEmits<{ close: []; avatar: [file: string]; timers: [file: string] }>();
const canEditAvatar = computed(() => !isRemoteConnection || mobileConnection.value.kind === "relay");
</script>

<style scoped lang="scss">
// 铺满对话区但不拦截点击，面板自己接收；无整块外底板，直接浮于右侧空白画布上，顶端对齐对话定位条（避开右上角用量胶囊）。
.detailSlot {
  pointer-events: none;

  .detailPanel {
    --detailCardBg: var(--uiChatBubbleAssistant, var(--uiBgNode));
    --detailCardBgHover: var(--uiChatBubbleUser, var(--uiBgElevated));
    --detailCardShadow: var(--uiSurfaceRim), var(--uiShadowNode);
    position: absolute;
    top: calc(var(--windowInsetTop) + var(--uiSpace16) + 40px + var(--uiSpace12));
    right: var(--uiSpace20);
    bottom: var(--uiSpace16);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    box-sizing: border-box;
    width: var(--detailWidth);
    padding: 0;
    overflow: visible;
    background: transparent;
    box-shadow: none;
    pointer-events: auto;
  }

  .detailHead {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace8);
    padding: 0 var(--uiSpace2);

    .headText {
      display: flex;
      flex: 1;
      flex-direction: column;
      min-width: 0;

      strong { overflow: hidden; color: var(--uiTextPrimary); font-size: var(--uiFontTitleSm); font-weight: 600; line-height: var(--uiLineTitleSm); text-overflow: ellipsis; white-space: nowrap; }
      span { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); line-height: var(--uiLineLabel); }
    }
  }
}

.avatarTrigger {
  display: inline-flex;
  flex-shrink: 0;
  padding: 2px;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), opacity var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}
</style>

<style lang="scss">
.modalDialogPanel.detailDialog {
  --detailCardBg: var(--uiFillSubtle);
  --detailCardBgHover: var(--uiFillDefault);
  --detailCardShadow: var(--uiSurfaceRim);
  height: min(640px, 82vh);
  padding: var(--uiSpace20) var(--uiSpace20) 0;
  overflow: hidden;

  @media (max-width: 640px) {
    height: min(82dvh, calc(var(--appHeight) - 48px));
    padding: var(--uiSpace20) var(--uiSpace16) env(safe-area-inset-bottom);
  }

  .modalDialogBody {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }
  }
}
</style>
