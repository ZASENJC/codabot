<template>
  <section class="newsDrawer" :class="{ floating: !docked }" aria-label="Coda News 伴随抽屉">
    <header class="drawerTopbar">
      <div class="viewSwitch" role="tablist" aria-label="资讯视图">
        <button
          v-for="tab in viewTabs"
          :key="tab.id"
          type="button"
          role="tab"
          class="viewTab"
          :class="{ active: store.state.activeView === tab.id }"
          :aria-selected="store.state.activeView === tab.id"
          @click="switchView(tab.id)">
          {{ tab.label }}
        </button>
      </div>

      <div class="topbarActions">
        <component
          :is="actionButton"
          variant="ghost"
          size="compact"
          iconOnly
          :loading="store.state.refreshing"
          aria-label="刷新资讯"
          title="刷新资讯"
          @click="store.refresh()">
          <icon-refresh :size="15" aria-hidden="true" />
        </component>
        <component
          :is="actionButton"
          v-if="canDock"
          variant="ghost"
          size="compact"
          iconOnly
          :aria-label="docked ? '切回悬浮抽屉' : leftSide ? '停靠到左侧' : '停靠到右侧'"
          :title="docked ? '切回悬浮抽屉' : leftSide ? '停靠到左侧' : '停靠到右侧'"
          @click="emit('toggleDock')">
          <icon-layout-sidebar-right-collapse v-if="docked" :class="{ mirrored: leftSide }" :size="15" aria-hidden="true" />
          <icon-layout-sidebar-right v-else :class="{ mirrored: leftSide }" :size="15" aria-hidden="true" />
        </component>
        <component
          :is="actionButton"
          variant="ghost"
          size="compact"
          iconOnly
          aria-label="展开全页"
          title="展开全页 /news"
          @click="openFullPage">
          <icon-maximize :size="15" aria-hidden="true" />
        </component>
        <component
          :is="actionButton"
          variant="ghost"
          size="compact"
          iconOnly
          aria-label="收起抽屉"
          title="收起 (Esc)"
          @click="host.closeDrawer()">
          <icon-x :size="15" aria-hidden="true" />
        </component>
      </div>
    </header>

    <div class="pulseWrap">
      <agentPulseBar compact />
    </div>

    <div class="drawerBody">
      <div ref="listScrollRef" class="listPane" :inert="showDetail" :class="{ covered: showDetail }">
        <editionView
          v-if="store.state.activeView === 'edition'"
          compact
          :edition="store.state.activeEdition"
          :selectedItemId="store.state.selectedItemId"
          :loading="store.state.loadingBootstrap || store.state.editionLoading"
          :offlineFallback="store.state.offlineFallback"
          @select="openDetail"
          @toggleBookmark="toggleBookmark"
          @toggleReadLater="toggleReadLater"
          @dismiss="dismissItem"
          @openExternal="openExternal"
          @goFeed="switchView('feed')" />

        <div v-else class="feedPane">
          <div v-if="store.state.activeView === 'feed'" class="drawerFilters">
            <component
              :is="textInput"
              v-model="searchQuery"
              type="search"
              size="small"
              clearable
              placeholder="搜索快讯…"
              @keydown.enter="reloadFeed" />
            <div class="filterPills">
              <button
                type="button"
                class="filterChip"
                :class="{ active: store.state.feedSort === 'hot' }"
                @click="setSort('hot')">
                热门
              </button>
              <button
                type="button"
                class="filterChip"
                :class="{ active: store.state.feedSort === 'latest' }"
                @click="setSort('latest')">
                最新
              </button>
              <button
                type="button"
                class="filterChip"
                :class="{ active: store.state.feedUnreadOnly }"
                @click="toggleUnreadOnly">
                仅未读
              </button>
            </div>
          </div>

          <div v-else class="drawerFilters">
            <div class="filterPills">
              <button
                type="button"
                class="filterChip"
                :class="{ active: store.state.savedFilter === 'bookmarked' }"
                @click="setSavedFilter('bookmarked')">
                已收藏
              </button>
              <button
                type="button"
                class="filterChip"
                :class="{ active: store.state.savedFilter === 'readLater' }"
                @click="setSavedFilter('readLater')">
                稍后看
              </button>
            </div>
          </div>

          <div v-if="store.state.feedLoading" class="drawerStatus">
            <component :is="spinnerIcon" :size="18" />
            <span>正在加载…</span>
          </div>

          <div v-else-if="store.state.feedError" class="drawerStatus" role="alert">
            <span>{{ store.state.feedError }}</span>
            <component :is="actionButton" variant="secondary" size="small" @click="reloadFeed">重试</component>
          </div>

          <div v-else-if="store.state.feedItems.length === 0" class="drawerStatus">
            <span>当前筛选下暂无资讯</span>
          </div>

          <div v-else class="drawerCards">
            <feedCard
              v-for="item in store.state.feedItems"
              :key="item.id"
              compact
              :item="item"
              :selected="item.id === store.state.selectedItemId"
              @select="openDetail"
              @toggleBookmark="toggleBookmark"
              @toggleReadLater="toggleReadLater"
              @dismiss="dismissItem"
              @openExternal="openExternal" />
            <div v-if="store.state.feedNextCursor" class="loadMoreRow">
              <component
                :is="actionButton"
                variant="secondary"
                size="small"
                :loading="store.state.feedLoadingMore"
                @click="store.loadFeed({ append: true })">
                加载更多
              </component>
            </div>
          </div>
        </div>
      </div>

      <transition name="newsExpand" @enter="startExpansion" @beforeLeave="alignSurface">
        <div v-if="showDetail" class="detailSurface" aria-hidden="true" />
      </transition>
      <transition name="newsRead">
        <div v-if="showDetail && activeItem" class="detailPane">
          <div class="detailBackRow">
            <button type="button" class="backBtn" @click="backToList">
              <icon-arrow-left :size="15" aria-hidden="true" />
              <span>返回列表</span>
            </button>
          </div>
          <articleReader compact :item="activeItem" />
        </div>
      </transition>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconArrowLeft,
  IconLayoutSidebarRight,
  IconLayoutSidebarRightCollapse,
  IconMaximize,
  IconRefresh,
  IconX,
} from "@tabler/icons-vue";
import type { NewsItem } from "@coda/contracts/news";
import { useNewsHost } from "../host";
import { useNewsStore, type NewsMainView, type NewsSavedFilter } from "../store";
import agentPulseBar from "../components/agentPulseBar.vue";
import articleReader from "../components/articleReader.vue";
import editionView from "../components/editionView.vue";
import feedCard from "../components/feedCard.vue";

defineProps<{
  docked?: boolean;
  canDock?: boolean;
  leftSide?: boolean;
}>();

const emit = defineEmits<{
  toggleDock: [];
}>();

const host = useNewsHost();
const store = useNewsStore();

const actionButton = host.components.actionButton;
const spinnerIcon = host.components.spinnerIcon;
const textInput = host.components.textInput;

const listScrollRef = ref<HTMLElement>();
let searchTimer: ReturnType<typeof setTimeout> | undefined;

const viewTabs: Array<{ id: NewsMainView; label: string }> = [
  { id: "edition", label: "早晚报" },
  { id: "feed", label: "快讯" },
  { id: "saved", label: "收藏" },
];

const activeItem = computed(() => store.selectedItem.value);
const showDetail = computed(() => store.state.drawerView === "detail" && Boolean(activeItem.value));

// 导航被取消或转交给独立窗口时清掉请求，避免之后从导航进入时误开文章。
async function openFullPage() {
  store.state.fullPageReaderRequested = showDetail.value;
  await host.openFullPage();
  if (host.appMode.value !== "news") store.state.fullPageReaderRequested = false;
}

const searchQuery = computed({
  get: () => store.state.feedSearch,
  set: value => { store.state.feedSearch = value; },
});

watch(searchQuery, () => {
  if (store.state.activeView !== "feed") return;
  if (searchTimer) clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    void store.loadFeed();
  }, 260);
});

function switchView(view: NewsMainView) {
  store.state.drawerView = "list";
  void store.setMainView(view);
}

function reloadFeed() {
  void store.loadFeed();
}

function setSort(sort: "hot" | "latest") {
  store.state.feedSort = sort;
  void store.loadFeed();
}

function toggleUnreadOnly() {
  store.state.feedUnreadOnly = !store.state.feedUnreadOnly;
  void store.loadFeed();
}

function setSavedFilter(filter: NewsSavedFilter) {
  store.state.savedFilter = filter;
  void store.loadFeed();
}

let sourceCard: HTMLElement | undefined;
let sourceBounds: DOMRect | undefined;

function openDetail(item: NewsItem, event: Event) {
  sourceCard = event.currentTarget as HTMLElement;
  sourceBounds = sourceCard.getBoundingClientRect();
  void store.selectItem(item, { openDrawerDetail: true });
}

// 只移动卡片底板，阅读器始终按最终宽度排版。返回时重新测量，兼容拖宽和窗口缩放。
function alignSurface(surface: Element) {
  if (!(surface instanceof HTMLElement) || !sourceBounds) return;
  const parent = surface.offsetParent;
  if (!parent || !surface.offsetWidth || !surface.offsetHeight) return;
  const bounds = parent.getBoundingClientRect();
  const x = sourceBounds.left - bounds.left - surface.offsetLeft;
  const y = sourceBounds.top - bounds.top - surface.offsetTop;
  const sx = sourceBounds.width / surface.offsetWidth;
  const sy = sourceBounds.height / surface.offsetHeight;
  surface.style.setProperty("--newsOrigin", `translate(${x}px, ${y}px) scale(${sx}, ${sy})`);
}

function startExpansion(surface: Element) {
  if (!(surface instanceof HTMLElement)) return;
  // 先提交卡片原位，避免首次测量把完整底板当作动画起点。
  surface.style.transition = "none";
  alignSurface(surface);
  void surface.offsetWidth;
  surface.style.removeProperty("transition");
}

function backToList() {
  if (sourceCard?.isConnected) sourceBounds = sourceCard.getBoundingClientRect();
  store.state.drawerView = "list";
  void nextTick(() => sourceCard?.focus({ preventScroll: true }));
}

function toggleBookmark(item: NewsItem) {
  void store.setReadState(item.id, { bookmarked: !item.bookmarkedAt });
}

function toggleReadLater(item: NewsItem) {
  void store.setReadState(item.id, { readLater: !item.readLaterAt });
}

function dismissItem(item: NewsItem) {
  void store.setReadState(item.id, { dismissed: true });
}

function openExternal(item: NewsItem) {
  void host.openExternal(item.url);
}

onMounted(() => {
  void store.bootstrap();
});

onBeforeUnmount(() => {
  if (searchTimer) {
    clearTimeout(searchTimer);
    searchTimer = undefined;
  }
});
</script>

<style scoped lang="scss">
@use "../motion.scss";

.newsDrawer {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  min-width: 0;
  color: var(--uiTextPrimary);

  &.floating {
    --newsCardBg: var(--uiBgElevated);
    --newsCardActiveBg: color-mix(in srgb, var(--uiBgElevated) 93%, var(--uiTextPrimary));

    .drawerFilters,
    .drawerStatus,
    :deep(.sectionHead),
    :deep(.completionCard) {
      background: var(--newsCardBg);
      border-radius: var(--uiRadiusMd);
      box-shadow: var(--uiShadowKnob);
    }

    :deep(.sectionHead) {
      padding: var(--uiSpace4);
      border-radius: var(--uiRadiusFull);
    }

    .drawerTopbar {
      margin: 0 var(--uiSpace12);
      padding: 0 var(--uiSpace8);
      border-radius: var(--uiRadiusMd);
      background: var(--newsCardBg);
    }

    .viewSwitch {
      background: transparent;
      padding: 0;
    }

    .viewTab {
      position: relative;
      height: 32px;
      padding: 0 var(--uiSpace8);
      font-size: var(--uiFontBodySm);
      white-space: nowrap;

      &:hover {
        color: var(--uiTextPrimary);
      }

      &.active:not(:focus-visible) {
        background: transparent;
      }

      &.active::after {
        content: "";
        position: absolute;
        bottom: 0;
        left: 50%;
        transform: translateX(-50%);
        width: 16px;
        height: 2px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
      }
    }

    .drawerFilters,
    :deep(.sectionHead) {
      padding: var(--uiSpace10) var(--uiSpace12);
    }

    :deep(.sectionHead) {
      align-self: flex-start;
    }

    :deep(.feedCard),
    :deep(.editionHeader),
    :deep(.emptyState),
    :deep(.loadingState) {
      box-shadow: var(--uiShadowFloat);
    }

    :deep(.feedCard:focus-visible) {
      background: var(--newsCardActiveBg);
      outline: 2px solid var(--uiBrand);
      outline-offset: -2px;
    }
  }

  .drawerTopbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    height: 44px;
    padding: 0 var(--uiSpace12);
  }

  .viewSwitch {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
  }

  .viewTab {
    height: 26px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &.active {
      background: var(--uiSegIndicator);
      color: var(--uiTextPrimary);
      font-weight: 600;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }

  .topbarActions {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace2);
  }

  .mirrored {
    transform: scaleX(-1);
  }

  .pulseWrap {
    padding: 0 var(--uiSpace12);

    &:empty {
      display: none;
    }
  }

  .drawerBody {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    padding: var(--uiSpace8) var(--uiSpace12) var(--uiSpace12);
  }

  .listPane {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    margin: 0 calc(-1 * var(--uiSpace12));
    padding: 0 var(--uiSpace12) var(--uiSpace16);
    transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo);

    &.covered {
      opacity: 0;
      pointer-events: none;
    }
  }

  .feedPane {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .drawerFilters {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
  }

  .filterPills {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .filterChip {
    height: 26px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    cursor: pointer;

    &.active {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
      font-weight: 600;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .drawerStatus {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace10);
    padding: var(--uiSpace32) var(--uiSpace12);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    text-align: center;
  }

  .drawerCards {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
    padding-bottom: var(--uiSpace16);
  }

  .loadMoreRow {
    display: flex;
    justify-content: center;
    padding-top: var(--uiSpace6);
  }

  .detailSurface,
  .detailPane {
    position: absolute;
    inset: var(--uiSpace8) var(--uiSpace12) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
  }

  .detailSurface {
    transform-origin: top left;
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowFloat);
    pointer-events: none;
  }

  .detailPane {
    padding: var(--uiSpace12);
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    gap: var(--uiSpace8);
  }

  .detailBackRow {
    display: flex;
    align-items: center;
    flex-shrink: 0;
  }

  .backBtn {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    height: var(--uiControlDense);
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    cursor: pointer;

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }
}

.newsExpand-enter-active,
.newsExpand-leave-active {
  transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
}

.newsExpand-enter-from,
.newsExpand-leave-to {
  transform: var(--newsOrigin, none);
}

.newsRead-enter-active {
  transition: opacity var(--uiDurationEffects) var(--uiEaseEffects) var(--uiDurationFast);
}

.newsRead-leave-active {
  pointer-events: none;
  transition: opacity var(--uiDurationFast) var(--uiEaseExit);
}

.newsRead-enter-from,
.newsRead-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .newsExpand-enter-active,
  .newsExpand-leave-active,
  .newsRead-enter-active,
  .newsRead-leave-active,
  .newsDrawer .listPane,
  .newsDrawer .viewTab {
    transition: none;
  }
}
</style>
