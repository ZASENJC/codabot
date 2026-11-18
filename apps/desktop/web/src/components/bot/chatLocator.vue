<template>
  <nav class="chatLocator" aria-label="对话定位" @keydown.esc="hovered = undefined">
    <ol ref="track" class="locatorTrack" @scroll="hovered = undefined">
      <li v-for="(item, index) in items" :key="item.id">
        <button
          type="button"
          class="locatorTick"
          :class="{ active: item.id === activeId }"
          :aria-label="`跳到第 ${index + 1} 条消息：${item.text.slice(0, 40)}`"
          :aria-current="item.id === activeId ? 'location' : undefined"
          :aria-describedby="hovered?.id === item.id ? cardId : undefined"
          @mouseenter="show(item, $event)"
          @focus="show(item, $event)"
          @mouseleave="hovered = undefined"
          @blur="hovered = undefined"
          @click="emit('select', item.id)"><i /></button>
      </li>
    </ol>
    <div v-if="hovered" :id="cardId" class="locatorCard" role="tooltip" :style="{ top: `${hovered.top}px` }">{{ hovered.text }}</div>
  </nav>
</template>

<script setup lang="ts">
import { ref, useId } from "vue";

export type LocatorItem = { id: string; text: string };

const { items, activeId } = defineProps<{ items: LocatorItem[]; activeId?: string }>();
const emit = defineEmits<{ select: [id: string] }>();
const cardId = useId();
const track = ref<HTMLOListElement>();
const hovered = ref<{ id: string; text: string; top: number }>();
// 卡片只截取前 120 字，其余交给三行省略。
const previewLength = 120;

function show(item: LocatorItem, event: Event) {
  const tick = (event.currentTarget as HTMLElement).getBoundingClientRect();
  const nav = track.value?.parentElement?.getBoundingClientRect();
  if (!nav) return;
  const top = tick.top + tick.height / 2 - nav.top;
  hovered.value = { id: item.id, text: item.text.slice(0, previewLength), top };
}
</script>

<style lang="scss" scoped>
// 定位条贴在消息列表右缘、垂直居中，只在桌面且指针可悬停时出现。
.chatLocator {
  position: absolute;
  top: var(--uiSpace12);
  right: var(--uiSpace4);
  bottom: calc(var(--bottomInset, 0px) + 64px);
  z-index: 1;
  isolation: isolate;
  display: flex;
  align-items: center;
  pointer-events: none;

  .locatorTrack {
    display: flex;
    flex-direction: column;
    max-height: 100%;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
    pointer-events: auto;
    scrollbar-width: none;

    &::-webkit-scrollbar { display: none; }
  }

  .locatorTick {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    width: 24px;
    height: 12px;
    padding: 0 var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    cursor: pointer;

    i {
      width: 10px;
      height: 2px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextTertiary);
      transition: width var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:hover i { width: 14px; background: var(--uiTextSecondary); }
    &.active i { width: 16px; background: var(--uiTextPrimary); }
    &:focus { outline: none; }
    &:focus-visible { background: var(--uiBrandTintStrong); }
  }

  .locatorCard {
    position: absolute;
    right: 28px;
    z-index: 2;
    display: -webkit-box;
    max-width: 280px;
    padding: var(--uiSpace8) var(--uiSpace12);
    overflow: hidden;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowFloat);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    white-space: pre-wrap;
    word-break: break-word;
    translate: 0 -50%;
    pointer-events: none;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
  }
}
</style>
