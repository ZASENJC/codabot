<template>
  <div class="editionView" :class="{ compact }">
    <div v-if="loading" class="loadingState">
      <component :is="spinnerIcon" :size="20" />
      <span>正在准备今日早晚报…</span>
    </div>

    <template v-else-if="edition">
      <header class="editionHeader">
        <div class="editionMeta">
          <span class="slotBadge">{{ edition.slot === "am" ? "早报" : "晚报" }}</span>
          <span class="editionDate">{{ formatEditionTime(edition.publishedAt) }}</span>
          <span v-if="offlineNotice" class="offlineBadge">
            <icon-wifi-off :size="13" aria-hidden="true" />
            <span>未连接云端</span>
          </span>
        </div>
        <h2 class="editionTitle">{{ edition.title }}</h2>
        <p v-if="edition.intro" class="editionIntro">{{ edition.intro }}</p>

        <div class="progressBlock">
          <div class="progressMeta">
            <span>今日已逛进度</span>
            <span class="progressCount">{{ edition.readCount }} / {{ edition.itemCount }}</span>
          </div>
          <div class="progressTrack" role="progressbar" :aria-valuenow="edition.readCount" :aria-valuemin="0" :aria-valuemax="Math.max(edition.itemCount, 1)">
            <div class="progressFill" :style="{ width: `${progressPercent}%` }" />
          </div>
        </div>
      </header>

      <div class="sectionsList">
        <section v-for="section in nonEmptySections" :key="section.key" class="editionSection">
          <div class="sectionHead">
            <h3 class="sectionTitle">{{ section.title }}</h3>
            <span class="sectionCount">{{ section.items.length }}</span>
          </div>
          <div class="cardsStack">
            <feedCard
              v-for="item in section.items"
              :key="item.id"
              :item="item"
              :selected="item.id === selectedItemId"
              :compact="compact"
              @select="(item, event) => emit('select', item, event)"
              @toggleBookmark="emit('toggleBookmark', $event)"
              @toggleReadLater="emit('toggleReadLater', $event)"
              @dismiss="emit('dismiss', $event)"
              @openExternal="emit('openExternal', $event)" />
          </div>
        </section>
      </div>

      <div v-if="isCompleted" class="completionCard">
        <span class="completionIcon" aria-hidden="true">
          <icon-circle-check :size="20" />
        </span>
        <div class="completionText">
          <strong>今日早晚报已逛完</strong>
          <span>共 {{ edition.itemCount }} 条精选，可以回到工作流或去实时快讯看看最新动态。</span>
        </div>
        <component :is="actionButton" variant="secondary" size="small" @click="emit('goFeed')">
          前往实时快讯
        </component>
      </div>
    </template>

    <div v-else class="emptyState">
      <icon-news :size="36" stroke-width="1.4" aria-hidden="true" />
      <p>暂未获取到早晚报，可点击右上角刷新或前往实时快讯。</p>
      <component :is="actionButton" variant="secondary" size="small" @click="emit('goFeed')">
        浏览实时快讯
      </component>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconCircleCheck, IconNews, IconWifiOff } from "@tabler/icons-vue";
import type { NewsEdition, NewsItem } from "@coda/contracts/news";
import { formatEditionTime } from "../draft";
import { useNewsHost } from "../host";
import feedCard from "./feedCard.vue";

const props = withDefaults(defineProps<{
  edition?: NewsEdition;
  selectedItemId?: string;
  loading?: boolean;
  offlineFallback?: boolean;
  compact?: boolean;
}>(), {
  edition: undefined,
  selectedItemId: "",
  loading: false,
  offlineFallback: false,
  compact: false,
});

const emit = defineEmits<{
  select: [item: NewsItem, event: Event];
  toggleBookmark: [item: NewsItem];
  toggleReadLater: [item: NewsItem];
  dismiss: [item: NewsItem];
  openExternal: [item: NewsItem];
  goFeed: [];
}>();

const host = useNewsHost();
const actionButton = host.components.actionButton;
const spinnerIcon = host.components.spinnerIcon;

const offlineNotice = computed(() => Boolean(props.offlineFallback || props.edition?.id === "offline-seed"));
const nonEmptySections = computed(() =>
  (props.edition?.sections ?? []).filter(section => section.items.length > 0),
);
const progressPercent = computed(() => {
  const total = props.edition?.itemCount ?? 0;
  if (total <= 0) return 0;
  return Math.min(100, Math.round(((props.edition?.readCount ?? 0) / total) * 100));
});
const isCompleted = computed(() =>
  Boolean(props.edition && props.edition.itemCount > 0 && props.edition.readCount >= props.edition.itemCount),
);
</script>

<style scoped lang="scss">
.editionView {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace20);
  padding-bottom: var(--uiSpace24);

  .loadingState,
  .emptyState {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace10);
    padding: var(--uiSpace32) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--newsCardBg, var(--uiBgSurface));
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    text-align: center;

    p {
      margin: 0;
    }
  }

  .editionHeader {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--newsCardBg, var(--uiBgSurface));
    box-shadow: none;
  }

  .editionMeta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    font-size: var(--uiFontCaption);
    color: var(--uiTextTertiary);
  }

  .slotBadge {
    padding: 2px var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
    font-weight: 600;
  }

  .editionDate {
    font-variant-numeric: tabular-nums;
  }

  .offlineBadge {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    padding: 2px var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
  }

  .editionTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    font-variation-settings: "ROND" var(--uiRondTitle);
  }

  .editionIntro {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .progressBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin-top: var(--uiSpace4);
  }

  .progressMeta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .progressCount {
    font-variant-numeric: tabular-nums;
    font-weight: 600;
    color: var(--uiTextSecondary);
  }

  .progressTrack {
    height: 4px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    overflow: hidden;
  }

  .progressFill {
    height: 100%;
    border-radius: var(--uiRadiusFull);
    background: var(--uiAccent);
    transition: width var(--uiDurationSpringGentle) var(--uiSpringGentle);
  }

  .sectionsList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace24);
  }

  .editionSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
  }

  .sectionHead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 var(--uiSpace4);
  }

  .sectionTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
    line-height: var(--uiLineTitleSm);
    font-variation-settings: "ROND" var(--uiRondTitleSm);
  }

  .sectionCount {
    padding: 1px var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
  }

  .cardsStack {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .completionCard {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
  }

  .completionIcon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--uiSuccessIcon);
  }

  .completionText {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    flex: 1;
    min-width: 180px;

    strong {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
    }

    span {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .editionView .progressFill {
    transition: none;
  }
}
</style>
