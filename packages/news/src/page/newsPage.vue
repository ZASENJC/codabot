<template>
  <main class="newsPage" :class="{ standalone: host.isStandaloneApp, narrow: isNarrow }">
    <div v-if="host.hasInsetTitlebar" class="windowDragRegion newsDragRegion electrobun-webkit-app-region-drag" :class="{ aboveDrawer: isNarrow && narrowNavOpen }" aria-hidden="true" />

    <div class="newsShell">
      <!-- 桌面端左栏（频道与自选订阅，默认收起） -->
      <aside
        v-if="!isNarrow"
        class="leftDockWrap"
        :class="{ isCollapsed: leftCollapsed }"
        :inert="leftCollapsed"
        :style="{ '--dockWidth': `${leftWidth}px` }"
        aria-label="频道与订阅源">
        <div class="dockInner leftRail">
          <div class="railHeader">
            <div class="brandRow">
              <component :is="newsMark" v-if="newsMark" :size="20" />
              <span class="brandTitle">Coda News</span>
            </div>
            <component
              :is="actionButton"
              variant="ghost"
              size="compact"
              iconOnly
              aria-label="收起左侧栏"
              title="收起左侧栏"
              @click="leftCollapsed = true">
              <icon-layout-sidebar-left-collapse :size="16" aria-hidden="true" />
            </component>
          </div>

          <div class="railScroll">
            <nav class="primaryNav" aria-label="主视图">
              <button
                type="button"
                class="navItem"
                :class="{ active: store.state.activeView === 'edition' }"
                @click="selectMainView('edition')">
                <icon-news :size="16" aria-hidden="true" />
                <span class="navLabel">今日早晚报</span>
                <span v-if="store.state.unread.editionUnread > 0" class="navCount">{{ store.state.unread.editionUnread }}</span>
              </button>
              <button
                type="button"
                class="navItem"
                :class="{ active: store.state.activeView === 'feed' && !store.state.selectedChannel && !store.state.selectedSourceId }"
                @click="selectAllFeed">
                <icon-flame :size="16" aria-hidden="true" />
                <span class="navLabel">实时快讯</span>
                <span v-if="store.state.unread.feedUnread > 0" class="navCount">{{ store.state.unread.feedUnread }}</span>
              </button>
              <button
                type="button"
                class="navItem"
                :class="{ active: store.state.activeView === 'saved' }"
                @click="selectMainView('saved')">
                <icon-bookmark :size="16" aria-hidden="true" />
                <span class="navLabel">稍后看与收藏</span>
                <span v-if="store.state.unread.bookmarkedCount > 0" class="navCount">{{ store.state.unread.bookmarkedCount }}</span>
              </button>
            </nav>

            <div class="railGroup">
              <div class="groupTitle">官方精选频道</div>
              <div class="channelList">
                <div
                  v-for="channel in store.state.channels"
                  :key="channel.id"
                  class="channelRow"
                  :class="{ active: store.state.activeView === 'feed' && store.state.selectedChannel === channel.id }">
                  <button
                    type="button"
                    class="channelBtn"
                    :title="channel.description"
                    @click="selectChannel(channel.id)">
                    <span class="channelName">{{ channel.name }}</span>
                  </button>
                  <component
                    :is="toggleSwitch"
                    size="small"
                    :modelValue="channel.enabled"
                    :aria-label="`启停频道 ${channel.name}`"
                    @change="(val: boolean) => store.toggleOfficialChannel(channel, val)" />
                </div>
              </div>
            </div>

            <div class="railGroup">
              <div class="groupHead">
                <span class="groupTitle">我的订阅源</span>
                <button
                  v-if="store.state.sources.length > 0"
                  type="button"
                  class="groupAction"
                  @click="selectLocalChannel">
                  全部本地
                </button>
              </div>
              <div v-if="store.state.sources.length === 0" class="emptySourceHint">
                暂未添加自定义 RSS / OPML 订阅源
              </div>
              <div v-else class="sourceMiniList">
                <button
                  v-for="source in store.state.sources"
                  :key="source.id"
                  type="button"
                  class="sourceMiniRow"
                  :class="{ active: store.state.activeView === 'feed' && store.state.selectedSourceId === source.id }"
                  @click="selectSource(source.id)">
                  <icon-rss :size="14" class="sourceIcon" aria-hidden="true" />
                  <span class="sourceMiniName">{{ source.name }}</span>
                  <span v-if="source.failCount > 0" class="sourceErrDot" title="拉取失败" />
                </button>
              </div>
            </div>
          </div>

          <div class="railFooter">
            <component
              :is="actionButton"
              variant="secondary"
              size="small"
              class="manageBtn"
              @click="sourceManagerOpen = true">
              <icon-settings :size="15" aria-hidden="true" />
              <span>管理信源 / 导入 OPML</span>
            </component>
          </div>
        </div>
      </aside>

      <div
        v-if="!isNarrow"
        class="columnResizer left"
        :class="{ active: draggingLeft, isCollapsed: leftCollapsed }"
        :inert="leftCollapsed"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整左侧栏宽度"
        :tabindex="leftCollapsed ? -1 : 0"
        @pointerdown="startResize($event)"
        @keydown="resizeByKey($event)" />

      <!-- 单栏全屏工作区：列表浏览与正文阅读各自占满整张底板 -->
      <div class="workspacePlate">
        <!-- 全屏资讯列表（保留 DOM 以在返回时维持滚动位置） -->
        <section v-show="!showReader" class="listStage" aria-label="资讯主舞台">
          <div class="centerHeader">
            <div class="headerLeft">
              <component
                :is="actionButton"
                v-if="isNarrow || leftCollapsed"
                variant="ghost"
                size="compact"
                iconOnly
                aria-label="打开频道与订阅"
                title="打开频道与订阅"
                @click="isNarrow ? (narrowNavOpen = true) : (leftCollapsed = false)">
                <icon-layout-sidebar-left-expand :size="16" aria-hidden="true" />
              </component>
              <h1 class="viewTitle">{{ viewHeading }}</h1>
            </div>

            <div class="headerControls">
              <template v-if="store.state.activeView === 'edition'">
                <div class="slotSwitch">
                  <button
                    type="button"
                    class="slotBtn"
                    :class="{ active: store.state.activeEdition?.slot === 'am' }"
                    @click="store.switchEditionSlot('am')">
                    早报
                  </button>
                  <button
                    type="button"
                    class="slotBtn"
                    :class="{ active: store.state.activeEdition?.slot === 'pm' }"
                    @click="store.switchEditionSlot('pm')">
                    晚报
                  </button>
                </div>

                <component
                  :is="selectBox"
                  v-if="store.state.editionHistory.length > 0"
                  :modelValue="store.state.selectedEditionId"
                  size="small"
                  ariaLabel="切换历史早晚报"
                  class="historySelect"
                  @change="(id: string) => store.selectEdition(id)">
                  <component
                    :is="selectOption"
                    v-for="item in store.state.editionHistory"
                    :key="item.id"
                    :value="item.id"
                    :label="`${item.slot === 'am' ? '早报' : '晚报'} · ${formatEditionTime(item.publishedAt)}`" />
                </component>
              </template>

              <template v-else-if="store.state.activeView === 'feed'">
                <div class="searchBox">
                  <component
                    :is="textInput"
                    v-model="searchQuery"
                    type="search"
                    size="small"
                    clearable
                    placeholder="搜索标题或摘要…"
                    @keydown.enter="store.loadFeed()" />
                </div>
                <component
                  :is="selectBox"
                  :modelValue="store.state.feedSort"
                  size="small"
                  ariaLabel="排序方式"
                  class="sortSelect"
                  @change="setFeedSort">
                  <component :is="selectOption" value="hot" label="按热度" />
                  <component :is="selectOption" value="latest" label="按最新" />
                </component>
                <button
                  type="button"
                  class="unreadChip"
                  :class="{ active: store.state.feedUnreadOnly }"
                  @click="toggleUnreadOnly">
                  仅未读
                </button>
              </template>

              <template v-else>
                <div class="slotSwitch">
                  <button
                    type="button"
                    class="slotBtn"
                    :class="{ active: store.state.savedFilter === 'bookmarked' }"
                    @click="setSavedFilter('bookmarked')">
                    已收藏
                  </button>
                  <button
                    type="button"
                    class="slotBtn"
                    :class="{ active: store.state.savedFilter === 'readLater' }"
                    @click="setSavedFilter('readLater')">
                    稍后看
                  </button>
                </div>
              </template>

              <component
                :is="actionButton"
                variant="ghost"
                size="compact"
                iconOnly
                :loading="store.state.refreshing"
                aria-label="刷新资讯"
                title="刷新资讯"
                @click="store.refresh()">
                <icon-refresh :size="16" aria-hidden="true" />
              </component>
            </div>
          </div>

          <div ref="listScrollRef" class="centerScroll">
            <div class="stageInner">
              <div class="pulseContainer">
                <agentPulseBar />
              </div>

              <div v-if="store.state.bootstrapError && !store.state.bootstrapped" class="centerNotice" role="alert">
                <span>{{ store.state.bootstrapError }}</span>
                <component :is="actionButton" variant="secondary" size="small" @click="store.bootstrap(true)">重试</component>
              </div>

              <editionView
                v-if="store.state.activeView === 'edition'"
                :edition="store.state.activeEdition"
                :selectedItemId="store.state.selectedItemId"
                :loading="store.state.loadingBootstrap || store.state.editionLoading"
                :offlineFallback="store.state.offlineFallback"
                @select="selectArticle"
                @toggleBookmark="toggleBookmark"
                @toggleReadLater="toggleReadLater"
                @dismiss="dismissItem"
                @openExternal="openExternal"
                @goFeed="selectAllFeed" />

              <div v-else class="feedContainer">
                <div v-if="store.state.feedLoading" class="centerNotice">
                  <component :is="spinnerIcon" :size="18" />
                  <span>正在加载资讯列表…</span>
                </div>

                <div v-else-if="store.state.feedError" class="centerNotice" role="alert">
                  <span>{{ store.state.feedError }}</span>
                  <component :is="actionButton" variant="secondary" size="small" @click="store.loadFeed()">重试</component>
                </div>

                <div v-else-if="store.state.feedItems.length === 0" class="centerNotice">
                  <icon-news :size="36" stroke-width="1.3" aria-hidden="true" />
                  <span>当前筛选下暂无资讯</span>
                </div>

                <div v-else class="feedList">
                  <feedCard
                    v-for="item in store.state.feedItems"
                    :key="item.id"
                    :item="item"
                    :selected="item.id === store.state.selectedItemId"
                    @select="selectArticle"
                    @toggleBookmark="toggleBookmark"
                    @toggleReadLater="toggleReadLater"
                    @dismiss="dismissItem"
                    @openExternal="openExternal" />
                  <div v-if="store.state.feedNextCursor" class="loadMoreBox">
                    <component
                      :is="actionButton"
                      variant="secondary"
                      size="small"
                      :loading="store.state.feedLoadingMore"
                      @click="store.loadFeed({ append: true })">
                      加载更多（已显示 {{ store.state.feedItems.length }} / {{ store.state.feedTotal }}）
                    </component>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </section>

        <!-- 全屏正文阅读与 AI 伴读 -->
        <section v-if="showReader && selectedItem" class="readerStage" aria-label="正文阅读与 AI 伴读">
          <div class="readerTopbar">
            <div class="readerTopLeft">
              <component
                :is="actionButton"
                v-if="isNarrow || leftCollapsed"
                variant="ghost"
                size="compact"
                iconOnly
                aria-label="打开频道与订阅"
                title="打开频道与订阅"
                @click="isNarrow ? (narrowNavOpen = true) : (leftCollapsed = false)">
                <icon-layout-sidebar-left-expand :size="16" aria-hidden="true" />
              </component>
              <button type="button" class="backBtn" @click="backToList">
                <icon-arrow-left :size="15" aria-hidden="true" />
                <span>返回列表</span>
              </button>
            </div>
            <span class="readerTopTitle">{{ viewHeading }}</span>
          </div>

          <articleReader
            ref="readerRef"
            :key="selectedItem.id"
            :item="selectedItem"
            fullPage />
        </section>
      </div>
    </div>

    <!-- 窄屏左栏抽屉 -->
    <transition name="newsDrawerLeft">
      <div v-if="isNarrow && narrowNavOpen" class="drawerBackdrop left" @click.self="narrowNavOpen = false">
        <aside class="drawerSheet leftDrawerSheet" aria-label="频道与订阅源">
          <div class="railHeader">
            <div class="brandRow">
              <component :is="newsMark" v-if="newsMark" :size="20" />
              <span class="brandTitle">Coda News</span>
            </div>
            <component
              :is="actionButton"
              variant="ghost"
              size="compact"
              iconOnly
              aria-label="关闭侧栏"
              @click="narrowNavOpen = false">
              <icon-x :size="16" aria-hidden="true" />
            </component>
          </div>
          <div class="railScroll">
            <nav class="primaryNav" aria-label="主视图">
              <button type="button" class="navItem" :class="{ active: store.state.activeView === 'edition' }" @click="selectMainView('edition'); narrowNavOpen = false">
                <icon-news :size="16" aria-hidden="true" />
                <span class="navLabel">今日早晚报</span>
                <span v-if="store.state.unread.editionUnread > 0" class="navCount">{{ store.state.unread.editionUnread }}</span>
              </button>
              <button type="button" class="navItem" :class="{ active: store.state.activeView === 'feed' && !store.state.selectedChannel && !store.state.selectedSourceId }" @click="selectAllFeed(); narrowNavOpen = false">
                <icon-flame :size="16" aria-hidden="true" />
                <span class="navLabel">实时快讯</span>
                <span v-if="store.state.unread.feedUnread > 0" class="navCount">{{ store.state.unread.feedUnread }}</span>
              </button>
              <button type="button" class="navItem" :class="{ active: store.state.activeView === 'saved' }" @click="selectMainView('saved'); narrowNavOpen = false">
                <icon-bookmark :size="16" aria-hidden="true" />
                <span class="navLabel">稍后看与收藏</span>
                <span v-if="store.state.unread.bookmarkedCount > 0" class="navCount">{{ store.state.unread.bookmarkedCount }}</span>
              </button>
            </nav>
            <div class="railGroup">
              <div class="groupTitle">官方精选频道</div>
              <div class="channelList">
                <div
                  v-for="channel in store.state.channels"
                  :key="channel.id"
                  class="channelRow"
                  :class="{ active: store.state.activeView === 'feed' && store.state.selectedChannel === channel.id }">
                  <button
                    type="button"
                    class="channelBtn"
                    :title="channel.description"
                    @click="selectChannel(channel.id); narrowNavOpen = false">
                    <span class="channelName">{{ channel.name }}</span>
                  </button>
                  <component
                    :is="toggleSwitch"
                    size="small"
                    :modelValue="channel.enabled"
                    :aria-label="`启停频道 ${channel.name}`"
                    @change="(val: boolean) => store.toggleOfficialChannel(channel, val)" />
                </div>
              </div>
            </div>
            <div class="railGroup">
              <div class="groupHead">
                <span class="groupTitle">我的订阅源</span>
                <button
                  v-if="store.state.sources.length > 0"
                  type="button"
                  class="groupAction"
                  @click="selectLocalChannel(); narrowNavOpen = false">
                  全部本地
                </button>
              </div>
              <div v-if="store.state.sources.length === 0" class="emptySourceHint">
                暂未添加自定义 RSS / OPML 订阅源
              </div>
              <div v-else class="sourceMiniList">
                <button
                  v-for="source in store.state.sources"
                  :key="source.id"
                  type="button"
                  class="sourceMiniRow"
                  :class="{ active: store.state.activeView === 'feed' && store.state.selectedSourceId === source.id }"
                  @click="selectSource(source.id); narrowNavOpen = false">
                  <icon-rss :size="14" class="sourceIcon" aria-hidden="true" />
                  <span class="sourceMiniName">{{ source.name }}</span>
                  <span v-if="source.failCount > 0" class="sourceErrDot" title="拉取失败" />
                </button>
              </div>
            </div>
          </div>
          <div class="railFooter">
            <component
              :is="actionButton"
              variant="secondary"
              size="small"
              class="manageBtn"
              @click="narrowNavOpen = false; sourceManagerOpen = true">
              <icon-settings :size="15" aria-hidden="true" />
              <span>管理信源 / 导入 OPML</span>
            </component>
          </div>
        </aside>
      </div>
    </transition>

    <sourceManagerDialog v-model="sourceManagerOpen" />
  </main>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconArrowLeft,
  IconBookmark,
  IconFlame,
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconNews,
  IconRefresh,
  IconRss,
  IconSettings,
  IconX,
} from "@tabler/icons-vue";
import type { NewsItem } from "@coda/contracts/news";
import { formatEditionTime } from "../draft";
import { useNewsHost } from "../host";
import { useNewsStore, type NewsMainView, type NewsSavedFilter } from "../store";
import agentPulseBar from "../components/agentPulseBar.vue";
import articleReader from "../components/articleReader.vue";
import editionView from "../components/editionView.vue";
import feedCard from "../components/feedCard.vue";
import sourceManagerDialog from "../components/sourceManagerDialog.vue";

const host = useNewsHost();
const store = useNewsStore();

const actionButton = host.components.actionButton;
const newsMark = host.components.newsMark;
const selectBox = host.components.selectBox;
const selectOption = host.components.selectOption;
const spinnerIcon = host.components.spinnerIcon;
const textInput = host.components.textInput;
const toggleSwitch = host.components.toggleSwitch;

const leftWidthKey = "coda.news.leftWidth";
const leftMin = 192;
const leftMax = 320;

function readSavedWidth(key: string, fallback: number, min: number, max: number): number {
  try {
    const val = Number(localStorage.getItem(key));
    if (Number.isFinite(val) && val >= min && val <= max) return val;
  } catch { /* 存储不可用时使用默认值 */ }
  return fallback;
}

const leftCollapsedKey = "coda.news.leftCollapsed";

function readLeftCollapsed(): boolean {
  try {
    return localStorage.getItem(leftCollapsedKey) !== "0";
  } catch {
    return true;
  }
}

const leftWidth = ref(readSavedWidth(leftWidthKey, 224, leftMin, leftMax));
const leftCollapsed = ref(readLeftCollapsed());
const draggingLeft = ref(false);
const viewportWidth = ref(typeof window !== "undefined" ? window.innerWidth : 1280);
const narrowNavOpen = ref(false);
const sourceManagerOpen = ref(false);
const selectedItem = computed(() => store.selectedItem.value);
const readerOpen = ref(false);
const readerRef = ref<{ focus: () => void }>();
const showReader = computed(() => readerOpen.value && Boolean(selectedItem.value));

// 单栏下左栏收为抽屉的断点按分区宽度判断（分屏时视口宽度是整个窗口）；宿主不提供分区上下文时沿用视口宽度。
const isNarrow = computed(() => host.narrowScreen.value || (host.pane?.size().width ?? viewportWidth.value) <= 760);

watch(leftCollapsed, collapsed => {
  try {
    localStorage.setItem(leftCollapsedKey, collapsed ? "1" : "0");
  } catch { /* 忽略持久化失败 */ }
});

const viewHeading = computed(() => {
  if (store.state.activeView === "edition") return "今日 AI 早晚报";
  if (store.state.activeView === "saved") return store.state.savedFilter === "readLater" ? "稍后看" : "我的收藏";
  if (store.state.selectedSourceId) {
    const src = store.state.sources.find(item => item.id === store.state.selectedSourceId);
    if (src) return src.name;
  }
  if (store.state.selectedChannel === "local") return "本地自选订阅";
  if (store.state.selectedChannel) {
    const channel = store.state.channels.find(item => item.id === store.state.selectedChannel);
    if (channel) return channel.name;
  }
  return "实时快讯流";
});

const searchQuery = computed({
  get: () => store.state.feedSearch,
  set: value => { store.state.feedSearch = value; },
});

watch(
  () => store.state.channels,
  channels => {
    if (!store.state.bootstrapped) return;
    if (
      store.state.selectedChannel
      && store.state.selectedChannel !== "local"
      && !channels.some(channel => channel.id === store.state.selectedChannel)
    ) {
      store.state.selectedChannel = undefined;
      if (store.state.activeView === "feed") {
        void store.loadFeed();
      }
    }
  },
  { immediate: true },
);

let searchTimer: ReturnType<typeof setTimeout> | undefined;
watch(searchQuery, () => {
  if (store.state.activeView !== "feed") return;
  if (searchTimer) clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    void store.loadFeed();
  }, 260);
});

function closeReader() {
  readerOpen.value = false;
}

function selectMainView(view: NewsMainView) {
  closeReader();
  void store.setMainView(view);
}

function selectAllFeed() {
  closeReader();
  store.state.selectedChannel = undefined;
  store.state.selectedSourceId = undefined;
  void store.setMainView("feed");
}

function selectChannel(channelId: string) {
  closeReader();
  store.state.selectedChannel = channelId;
  store.state.selectedSourceId = undefined;
  void store.setMainView("feed");
}

function selectLocalChannel() {
  closeReader();
  store.state.selectedChannel = "local";
  store.state.selectedSourceId = undefined;
  void store.setMainView("feed");
}

function selectSource(sourceId: string) {
  closeReader();
  store.state.selectedChannel = undefined;
  store.state.selectedSourceId = sourceId;
  void store.setMainView("feed");
}

function setFeedSort(sort: string) {
  if (sort !== "hot" && sort !== "latest") return;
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

const listScrollRef = ref<HTMLElement>();
let savedScrollTop = 0;
let lastTriggerCard: HTMLElement | undefined;
let readerItemId = "";

function openReader() {
  if (!readerOpen.value && listScrollRef.value) {
    savedScrollTop = listScrollRef.value.scrollTop;
  }
  readerItemId = store.state.selectedItemId;
  readerOpen.value = true;
  void nextTick(() => readerRef.value?.focus());
}

function selectArticle(item: NewsItem, event: Event) {
  lastTriggerCard = event.currentTarget instanceof HTMLElement ? event.currentTarget : undefined;
  void store.selectItem(item);
  openReader();
}

function backToList() {
  closeReader();
  void nextTick(() => {
    if (listScrollRef.value) {
      listScrollRef.value.scrollTop = savedScrollTop;
    }
    if (lastTriggerCard?.isConnected) {
      lastTriggerCard.focus({ preventScroll: true });
    }
  });
}

// 只有在抽屉详情里点「展开全页」才承接对应文章的全屏阅读，从导航进入 /news 保留离开前的视图。
function takeFullPageRequest() {
  if (host.appMode.value !== "news") return;
  if (!store.state.fullPageReaderRequested) {
    // 选中文章与抽屉共用：离开期间在抽屉换了文章时回到列表，不显示另一篇。
    if (readerOpen.value && store.state.selectedItemId !== readerItemId) closeReader();
    return;
  }
  store.state.fullPageReaderRequested = false;
  if (!selectedItem.value) return;
  lastTriggerCard = undefined;
  openReader();
}

// 页面保留在后台时等布局恢复后再读滚动位置与移焦点。
watch(() => host.appMode.value, takeFullPageRequest, { flush: "post" });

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

let dragStartX = 0;
let dragStartWidth = 0;

function onPointerMove(event: PointerEvent) {
  if (!draggingLeft.value) return;
  leftWidth.value = Math.min(leftMax, Math.max(leftMin, Math.round(dragStartWidth + (event.clientX - dragStartX))));
}

function stopResize() {
  if (!draggingLeft.value) return;
  draggingLeft.value = false;
  document.body.style.userSelect = "";
  window.removeEventListener("pointermove", onPointerMove);
  window.removeEventListener("pointerup", stopResize);
  window.removeEventListener("pointercancel", stopResize);
  try {
    localStorage.setItem(leftWidthKey, String(leftWidth.value));
  } catch { /* 忽略持久化异常 */ }
}

function startResize(event: PointerEvent) {
  draggingLeft.value = true;
  dragStartX = event.clientX;
  dragStartWidth = leftWidth.value;
  document.body.style.userSelect = "none";
  window.addEventListener("pointermove", onPointerMove);
  window.addEventListener("pointerup", stopResize);
  window.addEventListener("pointercancel", stopResize);
}

function resizeByKey(event: KeyboardEvent) {
  const step = event.shiftKey ? 40 : 16;
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  event.preventDefault();
  const delta = event.key === "ArrowRight" ? step : -step;
  leftWidth.value = Math.min(leftMax, Math.max(leftMin, leftWidth.value + delta));
  try { localStorage.setItem(leftWidthKey, String(leftWidth.value)); } catch { /* 忽略 */ }
}

function syncViewport() {
  viewportWidth.value = window.innerWidth;
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);

function onGlobalKeydown(event: KeyboardEvent) {
  if (host.appMode.value !== "news") return;
  if (event.defaultPrevented || event.isComposing || (isLinux && event.keyCode === 229) || event.altKey) return;
  if (event.key === "Escape") {
    if (isNarrow.value && narrowNavOpen.value) {
      narrowNavOpen.value = false;
    } else if (showReader.value) {
      backToList();
    }
  }
}

// Ctrl/⌘+B：收放左栏（窄屏为频道抽屉）。
host.useMenuCommand?.("toggleSidebar", () => {
  if (host.appMode.value !== "news") return;
  if (isNarrow.value) narrowNavOpen.value = !narrowNavOpen.value;
  else leftCollapsed.value = !leftCollapsed.value;
});

// 默认 ⇧⌘M：在全屏阅读与全屏列表间切换（仅已有选中文章时可重新打开阅读）。
host.useMenuCommand?.("news.toggleMaximize", () => {
  if (host.appMode.value !== "news") return;
  if (showReader.value) {
    backToList();
  } else if (selectedItem.value) {
    openReader();
  }
});

onMounted(() => {
  window.addEventListener("resize", syncViewport);
  window.addEventListener("keydown", onGlobalKeydown);
  void store.bootstrap();
  takeFullPageRequest();
});

onBeforeUnmount(() => {
  stopResize();
  if (searchTimer) clearTimeout(searchTimer);
  window.removeEventListener("resize", syncViewport);
  window.removeEventListener("keydown", onGlobalKeydown);
});
</script>

<style scoped lang="scss">
@use "../motion.scss";

.newsPage {
  position: relative;
  box-sizing: border-box;
  width: 100%;
  height: var(--appHeight, 100vh);
  // 页面与窄屏抽屉共用的外边距：避开窗口按钮与一级入口导航轨。
  --newsPadding: max(var(--uiSpace12), var(--windowInsetTop, 0px), var(--windowControlsTop, 0px)) var(--uiSpace12) var(--uiSpace12) var(--newsPadLeft);
  --newsPadLeft: max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));

  padding: var(--newsPadding);
  background: var(--uiBgApp);
  color: var(--uiTextPrimary);
  overflow: hidden;

  &.standalone {
    --newsPadLeft: var(--uiSpace12);
  }

  .newsDragRegion {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    height: max(var(--windowInsetTop, 0px), var(--windowControlsTop, 0px));
    z-index: 2;

    // 抽屉打开时遮罩铺满整页，拖动带提到遮罩之上，顶边仍可拖动窗口。
    &.aboveDrawer { z-index: calc(var(--uiZModeOverlay) + 1); }
  }

  .newsShell {
    display: flex;
    align-items: stretch;
    width: 100%;
    height: 100%;
    min-width: 0;
    min-height: 0;
  }

  // 左栏取消底色卡片，直接承接页面基底（浅/深画布或 macGlass 原生玻璃），对齐 Harness / Science。
  .leftDockWrap {
    order: 1;
    flex: 0 0 auto;
    width: var(--dockWidth);
    height: 100%;
    min-height: 0;
    border-radius: 0;
    background: transparent;
    box-shadow: none;
    contain: layout style;
    overflow: hidden;
    transition:
      width var(--uiDurationFold) var(--uiEaseOutExpo),
      opacity var(--uiDurationBase) var(--uiEaseOutExpo);

    > .dockInner {
      width: var(--dockWidth);
      height: 100%;
      min-height: 0;
    }

    &.isCollapsed {
      width: 0;
      opacity: 0;
      pointer-events: none;
    }
  }

  .leftRail,
  .leftDrawerSheet {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  .railHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 44px;
    padding: 0 var(--uiSpace10) 0 var(--uiSpace12);
    flex-shrink: 0;
  }

  .brandRow {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .brandTitle {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
    font-variation-settings: "ROND" var(--uiRondTitleSm);
  }

  .railScroll {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace4) var(--uiSpace8) var(--uiSpace12);
  }

  .primaryNav {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
  }

  .navItem {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    width: 100%;
    height: var(--uiControlMd);
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(.active) {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }

    &.active {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font-weight: 600;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }

  .navLabel {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .navCount {
    padding: 1px var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
  }

  .railGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
  }

  .groupHead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 var(--uiSpace4);
  }

  .groupTitle {
    padding: 0 var(--uiSpace4);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-weight: 600;
  }

  .groupHead .groupTitle {
    padding: 0;
  }

  .groupAction {
    padding: 2px var(--uiSpace6);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    cursor: pointer;

    &:hover {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .channelList,
  .sourceMiniList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
  }

  .channelRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    height: var(--uiControlSm);
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusControl);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillSubtle);
    }

    &.active {
      background: var(--uiFillSubtle);

      .channelName {
        color: var(--uiTextPrimary);
        font-weight: 600;
      }
    }
  }

  .channelBtn {
    display: flex;
    align-items: center;
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    text-align: left;
    cursor: pointer;

    &:focus-visible {
      outline: none;
      color: var(--uiTextPrimary);
    }
  }

  .channelName {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .emptySourceHint {
    padding: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .sourceMiniRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    width: 100%;
    height: var(--uiControlDense);
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    text-align: left;
    cursor: pointer;

    &:hover,
    &.active {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .sourceIcon {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }

  .sourceMiniName {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sourceErrDot {
    width: 6px;
    height: 6px;
    flex-shrink: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiDangerIcon);
  }

  .railFooter {
    padding: var(--uiSpace8);
    flex-shrink: 0;
  }

  .manageBtn {
    width: 100%;
  }

  .columnResizer {
    position: relative;
    z-index: 4;
    flex-shrink: 0;
    width: var(--uiSpace12);
    height: 100%;
    background: transparent;
    cursor: col-resize;
    touch-action: none;
    user-select: none;
    transition: width var(--uiDurationFold) var(--uiEaseOutExpo), opacity var(--uiDurationBase) var(--uiEaseOutExpo);

    &.left { order: 2; }

    &.isCollapsed {
      width: 0;
      opacity: 0;
      pointer-events: none;
    }

    &::after {
      content: "";
      position: absolute;
      top: 50%;
      left: 50%;
      width: 3px;
      height: 36px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBorderControl);
      transform: translate(-50%, -50%) scaleY(0.75);
      opacity: 0;
      pointer-events: none;
      transition:
        opacity var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationFast) var(--uiEaseStandard),
        background-color var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:hover::after {
      opacity: 0.72;
      transform: translate(-50%, -50%) scaleY(1);
    }

    &.active::after,
    &:focus-visible::after {
      opacity: 1;
      transform: translate(-50%, -50%) scaleY(1.15);
      background: var(--uiAccent);
    }

    &:focus-visible {
      outline: none;
    }
  }

  // 单栏全屏工作区底板：列表浏览与正文阅读各自占满整张 16px 圆角底板。
  .workspacePlate {
    order: 3;
    display: flex;
    flex-direction: column;
    flex: 1 1 0%;
    min-width: 0;
    height: 100%;
    min-height: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgSurface);
    box-shadow: none;
    contain: layout style paint;
    overflow: hidden;
  }

  .listStage {
    // 卡片铺在 bgSurface 底板上，改用填充色区分层级（侧抽屉等其他位置仍用默认底色）。
    --newsCardBg: var(--uiFillSubtle);
    --newsCardActiveBg: var(--uiFillDefault);

    display: flex;
    flex-direction: column;
    flex: 1;
    box-sizing: border-box;
    min-width: 0;
    height: 100%;
    min-height: 0;
    padding-top: var(--uiSpace6);
    gap: var(--uiSpace8);
    contain: layout style;
  }

  .centerHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace10);
    min-height: 44px;
    padding: 0 var(--uiSpace16);
    flex-shrink: 0;
  }

  .headerLeft {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;
  }

  .viewTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    font-variation-settings: "ROND" var(--uiRondTitle);
  }

  .headerControls {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .slotSwitch {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
  }

  .slotBtn {
    height: 26px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    cursor: pointer;

    &.active {
      background: var(--uiSegIndicator);
      color: var(--uiTextPrimary);
      font-weight: 600;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .historySelect {
    width: 170px;
  }

  .searchBox {
    width: 190px;
  }

  .sortSelect {
    width: 96px;
  }

  .unreadChip {
    height: var(--uiControlDense);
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

  .pulseContainer {
    flex-shrink: 0;
    margin-bottom: var(--uiSpace12);

    &:empty {
      display: none;
    }
  }

  .centerScroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .stageInner {
    box-sizing: border-box;
    width: 100%;
    max-width: 880px;
    margin: 0 auto;
    padding: var(--uiSpace4) var(--uiSpace24) var(--uiSpace24);
  }

  .centerNotice {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace10);
    padding: var(--uiSpace32) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--newsCardBg);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    text-align: center;
  }

  .feedContainer {
    padding-bottom: var(--uiSpace24);
  }

  .feedList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .loadMoreBox {
    display: flex;
    justify-content: center;
    padding-top: var(--uiSpace8);
  }

  .readerStage {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    height: 100%;
    min-height: 0;
    padding-top: var(--uiSpace6);
    box-sizing: border-box;
    overflow: hidden;
  }

  .readerTopbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace10);
    height: 44px;
    padding: 0 var(--uiSpace16);
    flex-shrink: 0;
  }

  .readerTopLeft {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;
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
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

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

  .readerTopTitle {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .drawerBackdrop {
    position: absolute;
    inset: 0;
    z-index: var(--uiZModeOverlay);
    display: flex;
    box-sizing: border-box;
    padding: var(--newsPadding);
    background: var(--uiScrim);
  }

  .drawerSheet {
    height: 100%;
    border-radius: var(--uiRadiusMd);
    // 抽屉压在列表之上，用实色底：macGlass 下 --uiBgSurface 半透明，会透出后面的内容。
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowModal);
    overflow: hidden;
  }

  .leftDrawerSheet {
    width: min(280px, 100%);
  }
}

:global(html:has(.newsPage:not(.embedded)) .windowDragRegion:not(.newsDragRegion)) {
  display: none;
}

:global(html.winWindowInset .newsPage .electrobun-webkit-app-region-drag:not(.windowDragRegion)) {
  -webkit-app-region: no-drag;
  app-region: no-drag;
}

:global(html.macLiveResizing) .newsPage {
  .leftDockWrap,
  .listStage,
  .readerStage,
  .columnResizer {
    transition: none !important;
  }
}

@media (prefers-reduced-motion: reduce) {
  .newsPage {
    .leftDockWrap,
    .columnResizer,
    .columnResizer::after,
    .navItem,
    .channelRow,
    .backBtn {
      transition: none;
    }
  }
}
</style>
