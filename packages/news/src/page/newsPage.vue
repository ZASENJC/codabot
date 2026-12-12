<template>
  <main ref="pageRef" class="newsPage" :class="{ standalone: host.isStandaloneApp, narrow: isNarrow, maximized: rightMaximized }">
    <div v-if="host.hasInsetTitlebar" class="windowDragRegion newsDragRegion electrobun-webkit-app-region-drag" aria-hidden="true" />

    <div class="newsShell">
      <!-- 桌面端左栏（频道与自选订阅） -->
      <aside
        v-if="!isNarrow"
        class="leftDockWrap"
        :class="{ isCollapsed: leftCollapsed || rightMaximized }"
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
        :class="{ active: draggingSide === 'left', isCollapsed: leftCollapsed || rightMaximized }"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整左侧栏宽度"
        tabindex="0"
        @pointerdown="startResize('left', $event)"
        @keydown="resizeByKey('left', $event)" />

      <!-- 中栏与右栏共用一张底板（对齐 Harness / Science 的 D71 三栏）：中栏直接铺在底板上，右栏自带圆角分割底板 -->
      <div class="workspacePlate">
        <!-- 中栏：主舞台（脉搏条 + 早晚报 / 实时快讯 / 收藏） -->
        <section class="centerDockWrap" aria-label="资讯主舞台">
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

          <div class="pulseContainer">
            <agentPulseBar />
          </div>

          <div class="centerScroll">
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
        </section>

        <div
          v-if="!isNarrow && !rightMaximized"
          class="columnResizer right"
          :class="{ active: draggingSide === 'right' }"
          role="separator"
          aria-orientation="vertical"
          aria-label="调整右栏阅读区宽度"
          tabindex="0"
          @pointerdown="startResize('right', $event)"
          @keydown="resizeByKey('right', $event)" />

        <!-- 桌面端右栏（阅读、AI 锐评与伴读） -->
        <aside
          v-if="!isNarrow"
          class="rightDockWrap"
          :class="{ maximized: rightMaximized }"
          :style="rightMaximized ? undefined : { '--dockWidth': `${rightWidth}px` }"
          aria-label="正文阅读与 AI 伴读">
          <div class="dockInner rightPane rightSplitPlate">
            <div class="readerTopbar">
              <span class="readerTopTitle">{{ selectedItem ? "深度伴读" : "阅读与锐评" }}</span>
              <component
                :is="actionButton"
                variant="ghost"
                size="compact"
                iconOnly
                :aria-label="rightMaximized ? '恢复三栏视图' : '放大阅读区'"
                :title="`${rightMaximized ? '恢复三栏视图' : '放大阅读区'}${maximizeHint ? ` (${maximizeHint})` : ''}`"
                @click="rightMaximized = !rightMaximized">
                <icon-minimize v-if="rightMaximized" :size="15" aria-hidden="true" />
                <icon-maximize v-else :size="15" aria-hidden="true" />
              </component>
            </div>

            <articleReader
              v-if="selectedItem"
              :key="selectedItem.id"
              ref="readerRef"
              :class="{ titleInFlight: titleFlight?.id === selectedItem.id }"
              :item="selectedItem" />

            <div v-else class="readerEmpty">
              <icon-news :size="44" stroke-width="1.25" aria-hidden="true" />
              <strong>选择任意一条资讯开始伴读</strong>
              <p>支持原文清洗、双语对照、三口吻流式锐评，以及一键预填到 Coda 或 Harness。</p>
            </div>
          </div>
        </aside>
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

    <!-- 窄屏右栏阅读抽屉 -->
    <transition name="newsDrawerRight">
      <div v-if="isNarrow && narrowReaderOpen && selectedItem" class="drawerBackdrop right" @click.self="narrowReaderOpen = false">
        <aside class="drawerSheet rightDrawerSheet" aria-label="正文阅读">
          <div class="readerTopbar">
            <span class="readerTopTitle">深度伴读</span>
            <component
              :is="actionButton"
              variant="ghost"
              size="compact"
              iconOnly
              aria-label="关闭阅读"
              @click="narrowReaderOpen = false">
              <icon-x :size="16" aria-hidden="true" />
            </component>
          </div>
          <articleReader :item="selectedItem" />
        </aside>
      </div>
    </transition>

    <span
      v-if="titleFlight && !isNarrow && titleFlight.id === selectedItem?.id"
      :key="titleFlight.id"
      class="titleFlight"
      :style="titleFlight.style"
      aria-hidden="true"
      @animationend.self="titleFlight = undefined">
      {{ titleFlight.text }}
    </span>
    <sourceManagerDialog v-model="sourceManagerOpen" />
  </main>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconBookmark,
  IconFlame,
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconMaximize,
  IconMinimize,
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
const rightWidthKey = "coda.news.rightWidth";
const leftMin = 192;
const leftMax = 320;
const rightMin = 340;
const rightMax = 760;

function readSavedWidth(key: string, fallback: number, min: number, max: number): number {
  try {
    const val = Number(localStorage.getItem(key));
    if (Number.isFinite(val) && val >= min && val <= max) return val;
  } catch { /* 存储不可用时使用默认值 */ }
  return fallback;
}

const leftWidth = ref(readSavedWidth(leftWidthKey, 224, leftMin, leftMax));
const rightWidth = ref(readSavedWidth(rightWidthKey, 440, rightMin, rightMax));
const leftCollapsed = ref(false);
const rightMaximized = ref(false);
const draggingSide = ref<"left" | "right" | null>(null);
const viewportWidth = ref(typeof window !== "undefined" ? window.innerWidth : 1280);
const narrowNavOpen = ref(false);
const narrowReaderOpen = ref(false);
const sourceManagerOpen = ref(false);

// 三栏收为抽屉的断点按分区宽度判断（分屏时视口宽度是整个窗口）；宿主不提供分区上下文时沿用视口宽度。
const isNarrow = computed(() => host.narrowScreen.value || (host.pane?.size().width ?? viewportWidth.value) <= 1100);
const selectedItem = computed(() => store.selectedItem.value);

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

function selectMainView(view: NewsMainView) {
  void store.setMainView(view);
}

function selectAllFeed() {
  store.state.selectedChannel = undefined;
  store.state.selectedSourceId = undefined;
  void store.setMainView("feed");
}

function selectChannel(channelId: string) {
  store.state.selectedChannel = channelId;
  store.state.selectedSourceId = undefined;
  void store.setMainView("feed");
}

function selectLocalChannel() {
  store.state.selectedChannel = "local";
  store.state.selectedSourceId = undefined;
  void store.setMainView("feed");
}

function selectSource(sourceId: string) {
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

const pageRef = ref<HTMLElement>();
const readerRef = ref<InstanceType<typeof articleReader>>();
const titleFlight = ref<{ id: string; text: string; style: Record<string, string> }>();

async function selectArticle(item: NewsItem, event: Event) {
  const title = (event.currentTarget as HTMLElement).querySelector<HTMLElement>(".cardTitle");
  const move = !isNarrow.value && selectedItem.value?.id !== item.id && !matchMedia("(prefers-reduced-motion: reduce)").matches;
  const from = move && title?.getBoundingClientRect();
  const fontSize = from && title ? parseFloat(getComputedStyle(title).fontSize) : 0;
  titleFlight.value = undefined;
  void store.selectItem(item);
  if (isNarrow.value) narrowReaderOpen.value = true;
  if (!from || !title || !from.width) return;

  await nextTick();
  const target = readerRef.value?.titleRef;
  if (!target || !pageRef.value || selectedItem.value?.id !== item.id) return;
  const page = pageRef.value.getBoundingClientRect();
  const to = target.getBoundingClientRect();
  if (!to.width || to.left <= from.left) return;
  const scale = fontSize / parseFloat(getComputedStyle(target).fontSize);
  titleFlight.value = {
    id: item.id,
    text: title.textContent ?? "",
    style: {
      left: `${to.left - page.left}px`,
      top: `${to.top - page.top}px`,
      width: `${to.width}px`,
      "--titleFrom": `translate(${from.left - to.left}px, ${from.top - to.top}px) scale(${scale})`,
    },
  };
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

let dragStartX = 0;
let dragStartWidth = 0;

function onPointerMove(event: PointerEvent) {
  if (!draggingSide.value) return;
  if (draggingSide.value === "left") {
    leftWidth.value = Math.min(leftMax, Math.max(leftMin, Math.round(dragStartWidth + (event.clientX - dragStartX))));
  } else {
    rightWidth.value = Math.min(rightMax, Math.max(rightMin, Math.round(dragStartWidth + (dragStartX - event.clientX))));
  }
}

function stopResize() {
  if (!draggingSide.value) return;
  const side = draggingSide.value;
  draggingSide.value = null;
  document.body.style.userSelect = "";
  window.removeEventListener("pointermove", onPointerMove);
  window.removeEventListener("pointerup", stopResize);
  window.removeEventListener("pointercancel", stopResize);
  try {
    if (side === "left") localStorage.setItem(leftWidthKey, String(leftWidth.value));
    else localStorage.setItem(rightWidthKey, String(rightWidth.value));
  } catch { /* 忽略持久化异常 */ }
}

function startResize(side: "left" | "right", event: PointerEvent) {
  draggingSide.value = side;
  dragStartX = event.clientX;
  dragStartWidth = side === "left" ? leftWidth.value : rightWidth.value;
  document.body.style.userSelect = "none";
  window.addEventListener("pointermove", onPointerMove);
  window.addEventListener("pointerup", stopResize);
  window.addEventListener("pointercancel", stopResize);
}

function resizeByKey(side: "left" | "right", event: KeyboardEvent) {
  const step = event.shiftKey ? 40 : 16;
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  event.preventDefault();
  if (side === "left") {
    const delta = event.key === "ArrowRight" ? step : -step;
    leftWidth.value = Math.min(leftMax, Math.max(leftMin, leftWidth.value + delta));
    try { localStorage.setItem(leftWidthKey, String(leftWidth.value)); } catch { /* 忽略 */ }
  } else {
    const delta = event.key === "ArrowLeft" ? step : -step;
    rightWidth.value = Math.min(rightMax, Math.max(rightMin, rightWidth.value + delta));
    try { localStorage.setItem(rightWidthKey, String(rightWidth.value)); } catch { /* 忽略 */ }
  }
}

function syncViewport() {
  viewportWidth.value = window.innerWidth;
}

function onGlobalKeydown(event: KeyboardEvent) {
  if (host.appMode.value !== "news") return;
  if (event.defaultPrevented || event.isComposing || event.altKey) return;
  if (event.key === "Escape" && isNarrow.value) {
    if (narrowReaderOpen.value) {
      narrowReaderOpen.value = false;
    } else if (narrowNavOpen.value) {
      narrowNavOpen.value = false;
    }
  }
}

// Ctrl/⌘+B：收放左栏（窄屏为频道抽屉）。
host.useMenuCommand?.("toggleSidebar", () => {
  if (host.appMode.value !== "news") return;
  if (isNarrow.value) narrowNavOpen.value = !narrowNavOpen.value;
  else leftCollapsed.value = !leftCollapsed.value;
});

// 默认 ⇧⌘M：放大阅读区 / 还原三栏（键位可在「设置 → 通用 → 快捷键」改）；窄屏无三栏，不响应。
const maximizeHint = computed(() => host.appShortcutHint?.("news.toggleMaximize") ?? "");
host.useMenuCommand?.("news.toggleMaximize", () => {
  if (host.appMode.value === "news" && !isNarrow.value) rightMaximized.value = !rightMaximized.value;
});

onMounted(() => {
  window.addEventListener("resize", syncViewport);
  window.addEventListener("keydown", onGlobalKeydown);
  void store.bootstrap();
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
  --newsRightPlateBg: var(--uiBgSplitPlate);
  --newsRightPlateInset: var(--uiSpace6);

  position: relative;
  box-sizing: border-box;
  width: 100%;
  height: var(--appHeight, 100vh);
  padding: max(var(--uiSpace12), var(--windowInsetTop, 0px), var(--windowControlsTop, 0px)) var(--uiSpace12) var(--uiSpace12) max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));
  background: var(--uiBgApp);
  color: var(--uiTextPrimary);
  overflow: hidden;

  &.standalone {
    padding-left: var(--uiSpace12);
  }

  .titleFlight {
    position: absolute;
    z-index: 3;
    pointer-events: none;
    user-select: none;
    transform-origin: top left;
    font-size: var(--uiFontTitle);
    line-height: var(--uiLineTitle);
    font-weight: 600;
    overflow-wrap: anywhere;
    font-variation-settings: "ROND" var(--uiRondTitle);
    animation: newsTitleMove var(--uiDurationSpringGentle) var(--uiSpringGentle) both;
  }

  @keyframes newsTitleMove {
    from { transform: var(--titleFrom); }
    to { transform: none; }
  }

  @media (prefers-reduced-motion: reduce) {
    .titleFlight { display: none; }
  }

  .newsDragRegion {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    height: max(var(--windowInsetTop, 0px), var(--windowControlsTop, 0px));
    z-index: 2;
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
    &.right { order: 2; }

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

  // 中栏与右栏共用一张 16px 圆角底板；中栏直接铺于底板上，右栏在底板内自成圆角分割底板。
  .workspacePlate {
    order: 3;
    display: flex;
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

  .centerDockWrap {
    // 卡片铺在 bgSurface 底板上，改用填充色区分层级（侧抽屉等其他位置仍用默认底色）。
    --newsCardBg: var(--uiFillSubtle);
    --newsCardActiveBg: var(--uiFillDefault);

    order: 1;
    display: flex;
    flex-direction: column;
    flex: 1;
    box-sizing: border-box;
    min-width: 0;
    height: 100%;
    min-height: 0;
    padding: var(--uiSpace6) 0 0 var(--uiSpace12);
    gap: var(--uiSpace12);
    contain: layout style;
  }

  &.maximized .centerDockWrap {
    display: none;
  }

  .centerHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace10);
    min-height: 44px;
    padding: 0 var(--uiSpace12) 0 var(--uiSpace4);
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
    padding-right: var(--uiSpace12);

    &:empty {
      display: none;
    }
  }

  .centerScroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding-right: var(--uiSpace8);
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

  // 右栏在共用底板内留 6px 边距，自成 12px 圆角分割底板（--uiBgSplitPlate，含 10-bit / macGlass 适配）。
  .rightDockWrap {
    order: 3;
    display: flex;
    flex: 0 0 auto;
    box-sizing: border-box;
    width: var(--dockWidth);
    height: 100%;
    min-height: 0;
    padding: var(--newsRightPlateInset) var(--newsRightPlateInset) var(--newsRightPlateInset) 0;
    contain: layout style;
    overflow: hidden;

    &.maximized {
      flex: 1;
      width: auto;
      padding: var(--newsRightPlateInset);
    }

    > .dockInner {
      display: flex;
      flex-direction: column;
      flex: 1 1 auto;
      min-width: 0;
      height: 100%;
      min-height: 0;
      padding: var(--uiSpace6) var(--uiSpace12) var(--uiSpace10);
      border-radius: var(--uiRadiusControl);
      background: var(--newsRightPlateBg);
      box-shadow: none;
      box-sizing: border-box;
      overflow: hidden;
    }
  }

  .readerTopbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 36px;
    margin-bottom: var(--uiSpace8);
    flex-shrink: 0;
  }

  .readerTopTitle {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-weight: 600;
  }

  .readerEmpty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace10);
    flex: 1;
    padding: var(--uiSpace24);
    color: var(--uiTextSecondary);
    text-align: center;

    strong {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
    }

    p {
      margin: 0;
      max-width: 280px;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }

  .drawerBackdrop {
    position: fixed;
    inset: max(var(--windowInsetTop, 0px), var(--windowControlsTop, 0px)) 0 0;
    z-index: var(--uiZModeOverlay);
    display: flex;
    background: var(--uiScrim);

    &.right {
      justify-content: flex-end;
    }
  }

  .drawerSheet {
    height: 100%;
    max-width: calc(100cqw - var(--uiSpace32));
    background: var(--uiBgSurface);
    box-shadow: var(--uiShadowModal);
    overflow: hidden;
  }

  .leftDrawerSheet {
    width: min(280px, calc(100cqw - var(--uiSpace32)));
  }

  .rightDrawerSheet {
    display: flex;
    flex-direction: column;
    width: min(520px, calc(100cqw - var(--uiSpace32)));
    padding: var(--uiSpace12) var(--uiSpace16);
    box-sizing: border-box;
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
  .rightDockWrap,
  .centerDockWrap,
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
    .channelRow {
      transition: none;
    }
  }
}
</style>
