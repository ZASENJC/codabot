<template>
  <article
    class="feedCard"
    :class="{ selected, read: Boolean(item.readAt), compact }"
    tabindex="0"
    role="button"
    :aria-pressed="selected"
    @click="emit('select', item, $event)"
    @keydown.enter.self.prevent="emit('select', item, $event)"
    @keydown.space.self.prevent="emit('select', item, $event)">
    <div class="metaRow">
      <span v-if="!item.readAt" class="unreadDot" aria-label="未读" />
      <span class="sourceBadge">{{ item.sourceName }}</span>
      <span v-if="item.channelId === 'fun_toys'" class="channelTag">今日玩具</span>
      <span v-else-if="item.origin === 'curatedX'" class="channelTag">X 精选</span>
      <span v-else-if="item.origin === 'local'" class="channelTag">自选订阅</span>
      <span v-if="item.clusterCount > 1" class="clusterTag">+{{ item.clusterCount - 1 }} 源</span>
      <span class="timeText">{{ relativeTime }}</span>
    </div>

    <h3 class="cardTitle">{{ displayTitle }}</h3>
    <p v-if="showOriginalSub" class="originalTitle">{{ item.originalTitle }}</p>
    <p v-if="summaryText" class="summaryText">{{ summaryText }}</p>

    <div class="footerRow">
      <div class="tagList">
        <span v-for="tag in visibleTags" :key="tag" class="tagChip">{{ tag }}</span>
      </div>
      <div class="quickActions" @click.stop>
        <button
          type="button"
          class="quickBtn"
          :class="{ active: Boolean(item.bookmarkedAt) }"
          :aria-label="item.bookmarkedAt ? '取消收藏' : '收藏'"
          :title="item.bookmarkedAt ? '取消收藏' : '收藏'"
          @click="emit('toggleBookmark', item)">
          <icon-bookmark-filled v-if="item.bookmarkedAt" :size="15" aria-hidden="true" />
          <icon-bookmark v-else :size="15" aria-hidden="true" />
        </button>
        <button
          type="button"
          class="quickBtn"
          :class="{ active: Boolean(item.readLaterAt) }"
          :aria-label="item.readLaterAt ? '移出稍后看' : '稍后看'"
          :title="item.readLaterAt ? '移出稍后看' : '稍后看'"
          @click="emit('toggleReadLater', item)">
          <icon-clock :size="15" aria-hidden="true" />
        </button>
        <button
          type="button"
          class="quickBtn"
          aria-label="不感兴趣"
          title="降权隐藏"
          @click="emit('dismiss', item)">
          <icon-eye-off :size="15" aria-hidden="true" />
        </button>
        <button
          type="button"
          class="quickBtn"
          aria-label="在浏览器中打开"
          title="浏览器打开原文"
          @click="emit('openExternal', item)">
          <icon-external-link :size="15" aria-hidden="true" />
        </button>
      </div>
    </div>
  </article>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconBookmark, IconBookmarkFilled, IconClock, IconExternalLink, IconEyeOff } from "@tabler/icons-vue";
import type { NewsItem } from "@coda/contracts/news";
import { formatRelativeTime } from "../draft";

const props = withDefaults(defineProps<{
  item: NewsItem;
  selected?: boolean;
  compact?: boolean;
}>(), {
  selected: false,
  compact: false,
});

const emit = defineEmits<{
  select: [item: NewsItem, event: Event];
  toggleBookmark: [item: NewsItem];
  toggleReadLater: [item: NewsItem];
  dismiss: [item: NewsItem];
  openExternal: [item: NewsItem];
}>();

const displayTitle = computed(() => props.item.zhTitle?.trim() || props.item.originalTitle);
const showOriginalSub = computed(() =>
  Boolean(props.item.zhTitle?.trim() && props.item.originalTitle && props.item.zhTitle.trim() !== props.item.originalTitle),
);
const summaryText = computed(() => props.item.oneLiner?.trim() || props.item.summary?.trim() || "");
const relativeTime = computed(() => formatRelativeTime(props.item.publishedAt || props.item.fetchedAt));
const visibleTags = computed(() => (props.item.tags ?? []).slice(0, props.compact ? 2 : 3));
</script>

<style scoped lang="scss">
.feedCard {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--newsCardBg, var(--uiBgNode));
  box-shadow: none;
  cursor: pointer;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationSpringBouncy) var(--uiSpringBouncy);

  &.compact {
    padding: var(--uiSpace12);
  }

  &:hover {
    background: var(--newsCardActiveBg, var(--uiFillSubtle));
    transform: translateY(-2px);
  }

  &.selected {
    background: var(--newsCardActiveBg, var(--uiFillSubtle));
  }

  &.read {
    .cardTitle {
      color: var(--uiTextSecondary);
      font-weight: 500;
    }
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .metaRow {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .unreadDot {
    width: 6px;
    height: 6px;
    flex-shrink: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
  }

  .sourceBadge {
    padding: 1px var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-weight: 500;
  }

  .channelTag,
  .clusterTag {
    padding: 1px var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
  }

  .timeText {
    margin-left: auto;
    font-variant-numeric: tabular-nums;
  }

  .cardTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
    line-height: var(--uiLineTitleSm);
    font-variation-settings: "ROND" var(--uiRondTitleSm);
  }

  .originalTitle {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    display: -webkit-box;
    -webkit-line-clamp: 1;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .summaryText {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .footerRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace2);
  }

  .tagList {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace4);
    min-width: 0;
  }

  .tagChip {
    padding: 1px var(--uiSpace6);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .quickActions {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace2);
    flex-shrink: 0;
    opacity: 0.72;
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
  }

  &:hover .quickActions,
  &:focus-within .quickActions,
  &.selected .quickActions {
    opacity: 1;
  }

  .quickBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextTertiary);
    cursor: pointer;

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &.active {
      color: var(--uiTextPrimary);
      background: var(--uiFillDefault);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .feedCard,
  .feedCard .quickActions {
    transition: none;
  }

  .feedCard:hover {
    transform: none;
  }
}
</style>
