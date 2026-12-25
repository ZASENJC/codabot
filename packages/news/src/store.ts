import { computed, reactive } from "vue";
import type {
  NewsArticle,
  NewsArticleMode,
  NewsChannel,
  NewsCommentaryKind,
  NewsEdition,
  NewsEditionSlot,
  NewsEditionSummary,
  NewsItem,
  NewsOpmlImportResponse,
  NewsPulseSnapshot,
  NewsReadStateRequest,
  NewsReadStateResponse,
  NewsRefreshRequest,
  NewsSettings,
  NewsSource,
  NewsSourceCreateRequest,
  NewsSourcePatchRequest,
  NewsTone,
  NewsUnreadStats,
} from "@coda/contracts/news";
import {
  createSource,
  deleteSource,
  exportOpml,
  fetchArticle,
  fetchBootstrap,
  fetchEdition,
  fetchFeed,
  fetchLatestEdition,
  fetchPulse,
  importOpml,
  NewsApiError,
  patchSource,
  refreshNews,
  rememberItem,
  streamCommentary,
  streamPulse,
  updateReadState,
} from "./api";
import { tryUseNewsHost } from "./host";

export type NewsMainView = "edition" | "feed" | "saved";
export type NewsSavedFilter = "all" | "bookmarked" | "readLater";
export type NewsDrawerView = "list" | "detail";

export type NewsCommentaryEntry = {
  status: "idle" | "streaming" | "done" | "error";
  content: string;
  cached: boolean;
  modelId?: string;
  error?: string;
};

export function resolveNewsSettings(rawSettings?: Record<string, unknown>): NewsSettings {
  const section = rawSettings?.news as Partial<NewsSettings> | undefined;
  return {
    enabled: section?.enabled !== false,
    useOfficialFeed: section?.useOfficialFeed !== false,
    disabledChannels: Array.isArray(section?.disabledChannels)
      ? section.disabledChannels.filter((id): id is string => typeof id === "string")
      : [],
    defaultTone: section?.defaultTone === "roast" || section?.defaultTone === "deep" ? section.defaultTone : "gossip",
    cloudBaseUrl: typeof section?.cloudBaseUrl === "string" ? section.cloudBaseUrl : undefined,
  };
}

export function commentaryKey(itemId: string, kind: NewsCommentaryKind, tone?: NewsTone): string {
  return `${itemId}:${kind}:${kind === "commentary" ? (tone ?? "gossip") : ""}`;
}

const state = reactive({
  bootstrapped: false,
  loadingBootstrap: false,
  bootstrapError: "",
  channels: [] as NewsChannel[],
  sources: [] as NewsSource[],
  latestEdition: undefined as NewsEdition | undefined,
  activeEdition: undefined as NewsEdition | undefined,
  editionHistory: [] as NewsEditionSummary[],
  selectedEditionId: "",
  editionLoading: false,
  activeView: "edition" as NewsMainView,
  savedFilter: "bookmarked" as NewsSavedFilter,
  drawerView: "list" as NewsDrawerView,
  // 抽屉详情点「展开全页」时置真，/news 打开时取走一次；普通导航进入仍显示列表。
  fullPageReaderRequested: false,
  selectedChannel: undefined as string | undefined,
  selectedSourceId: undefined as string | undefined,
  feedSort: "hot" as "hot" | "latest",
  feedSearch: "",
  feedUnreadOnly: false,
  feedItems: [] as NewsItem[],
  feedTotal: 0,
  feedNextCursor: undefined as string | undefined,
  feedLoading: false,
  feedLoadingMore: false,
  feedError: "",
  offlineFallback: false,
  lastSyncedAt: undefined as number | undefined,
  unread: {
    editionUnread: 0,
    feedUnread: 0,
    bookmarkedCount: 0,
    totalUnread: 0,
  } as NewsUnreadStats,
  refreshing: false,
  cooldownUntil: 0,
  selectedItemId: "",
  selectedItemSnapshot: undefined as NewsItem | undefined,
  articleById: {} as Record<string, NewsArticle>,
  articleLoadingId: "",
  articleErrorById: {} as Record<string, string>,
  articleMode: "original" as NewsArticleMode,
  selectedTone: "gossip" as NewsTone,
  selectedModelId: "",
  commentaryByKey: {} as Record<string, NewsCommentaryEntry>,
  pulse: null as NewsPulseSnapshot | null,
  pulseError: "",
});

let bootstrapPromise: Promise<void> | undefined;
let bootstrapSeq = 0;
// 上次套用的默认口吻：只有默认值本身变了才覆盖用户在锐评卡选的口吻。
let appliedDefaultTone: NewsTone | undefined;
let autoSyncTimer: ReturnType<typeof setInterval> | undefined;
let feedSeq = 0;
let feedAbort: AbortController | undefined;
let articleAbort: AbortController | undefined;
const commentaryAborts = new Map<string, AbortController>();
let pulseConsumers = 0;
let pulseSessionSeq = 0;
let pulseStreamDelivered = false;
let pulseAbort: AbortController | undefined;
let pulseRetryTimer: ReturnType<typeof setTimeout> | undefined;
let pulseRetryResolve: (() => void) | undefined;
let pulseLoopRunning = false;

function syncHostUnread() {
  if (autoSyncTimer === undefined) return;
  tryUseNewsHost()?.setHasUnread?.(state.unread.editionUnread > 0);
}

function findItemInLists(itemId: string): NewsItem | undefined {
  if (state.activeEdition) {
    for (const section of state.activeEdition.sections) {
      const hit = section.items.find(item => item.id === itemId);
      if (hit) return hit;
    }
  }
  if (state.latestEdition) {
    for (const section of state.latestEdition.sections) {
      const hit = section.items.find(item => item.id === itemId);
      if (hit) return hit;
    }
  }
  const feedHit = state.feedItems.find(item => item.id === itemId);
  if (feedHit) return feedHit;
  if (state.selectedItemSnapshot?.id === itemId) return state.selectedItemSnapshot;
  return undefined;
}

function patchEditionItem(edition: NewsEdition | undefined, itemId: string, apply: (item: NewsItem) => void) {
  if (!edition) return;
  let matched = false;
  for (const section of edition.sections) {
    for (const item of section.items) {
      if (item.id === itemId) {
        apply(item);
        matched = true;
      }
    }
  }
  if (matched) {
    edition.readCount = edition.sections.reduce(
      (sum, section) => sum + section.items.filter(item => Boolean(item.readAt)).length,
      0,
    );
  }
}

function applyItemMutation(itemId: string, mutate: (item: NewsItem) => void) {
  patchEditionItem(state.activeEdition, itemId, mutate);
  if (state.latestEdition && state.latestEdition !== state.activeEdition) {
    patchEditionItem(state.latestEdition, itemId, mutate);
  }
  for (const item of state.feedItems) {
    if (item.id === itemId) mutate(item);
  }
  if (state.selectedItemSnapshot?.id === itemId) {
    mutate(state.selectedItemSnapshot);
  }
}

function applyReadStateResponse(itemId: string, res: NewsReadStateResponse) {
  const existing = findItemInLists(itemId);
  const wasRead = Boolean(existing?.readAt);
  const wasBookmarked = Boolean(existing?.bookmarkedAt);
  const inLatestEdition = Boolean(
    state.latestEdition?.sections.some(section => section.items.some(item => item.id === itemId)),
  );

  applyItemMutation(itemId, item => {
    item.readAt = res.readAt;
    item.bookmarkedAt = res.bookmarkedAt;
    item.readLaterAt = res.readLaterAt;
    item.dismissedAt = res.dismissedAt;
    item.userNote = res.userNote;
  });

  const nowRead = Boolean(res.readAt);
  const nowBookmarked = Boolean(res.bookmarkedAt);
  if (wasRead !== nowRead) {
    const delta = nowRead ? -1 : 1;
    state.unread.totalUnread = Math.max(0, state.unread.totalUnread + delta);
    state.unread.feedUnread = Math.max(0, state.unread.feedUnread + delta);
    if (inLatestEdition) {
      state.unread.editionUnread = Math.max(0, state.unread.editionUnread + delta);
    }
  }
  if (wasBookmarked !== nowBookmarked) {
    state.unread.bookmarkedCount = Math.max(0, state.unread.bookmarkedCount + (nowBookmarked ? 1 : -1));
  }
  if (res.dismissedAt) {
    const before = state.feedItems.length;
    state.feedItems = state.feedItems.filter(item => item.id !== itemId);
    if (state.feedItems.length < before && state.feedTotal > 0) {
      state.feedTotal -= 1;
    }
    if (state.selectedItemId === itemId && state.activeView !== "edition") {
      state.selectedItemId = "";
      state.selectedItemSnapshot = undefined;
      state.drawerView = "list";
    }
  }
  syncHostUnread();
}

const selectedItem = computed<NewsItem | undefined>(() => {
  if (!state.selectedItemId) return undefined;
  return findItemInLists(state.selectedItemId) ?? state.selectedItemSnapshot;
});

const selectedArticle = computed<NewsArticle | undefined>(() => {
  if (!state.selectedItemId) return undefined;
  return state.articleById[state.selectedItemId];
});

const activeEditionSummary = computed(() => {
  if (!state.activeEdition) return undefined;
  return {
    id: state.activeEdition.id,
    slot: state.activeEdition.slot,
    publishedAt: state.activeEdition.publishedAt,
    itemCount: state.activeEdition.itemCount,
    readCount: state.activeEdition.readCount,
  };
});

async function bootstrap(force = false): Promise<void> {
  if (bootstrapPromise && !force) return bootstrapPromise;
  if (state.bootstrapped && !force) return;

  const seq = ++bootstrapSeq;
  const task = (async () => {
    // 已有内容时在后台更新，不用加载态替换列表。
    state.loadingBootstrap = !state.bootstrapped;
    state.bootstrapError = "";
    try {
      const host = tryUseNewsHost();
      const data = await fetchBootstrap();
      if (seq !== bootstrapSeq) return;
      state.channels = data.channels;
      state.sources = data.sources;
      // 正在看最新一期时，新一期到了就跟过去；选了历史期次则不动。
      const followLatest = state.selectedEditionId === state.latestEdition?.id;
      state.latestEdition = data.latestEdition;
      if (!state.selectedEditionId || followLatest || state.selectedEditionId === "offline-seed" || state.selectedEditionId === data.latestEdition?.id) {
        state.activeEdition = data.latestEdition;
        state.selectedEditionId = data.latestEdition?.id ?? "";
      }
      state.editionHistory = data.editionHistory;
      state.unread = data.unread;
      state.lastSyncedAt = data.lastSyncedAt;
      state.offlineFallback = data.offlineFallback;
      const defaultTone = data.settings.defaultTone ?? resolveNewsSettings(host?.settings.value).defaultTone;
      if (defaultTone !== appliedDefaultTone) {
        appliedDefaultTone = defaultTone;
        state.selectedTone = defaultTone;
      }
      if (!state.selectedModelId && host?.defaultModelId.value) {
        state.selectedModelId = host.defaultModelId.value;
      }
      state.bootstrapped = true;
      if (!autoSyncTimer) {
        autoSyncTimer = setInterval(() => void syncCloudIfStale(), autoSyncCheckMs);
        void syncCloudIfStale();
      }
      syncHostUnread();
    } catch (error) {
      if (seq !== bootstrapSeq) return;
      state.bootstrapError = error instanceof Error ? error.message : "加载资讯数据失败";
    } finally {
      if (seq === bootstrapSeq) {
        state.loadingBootstrap = false;
        bootstrapPromise = undefined;
      }
    }
  })();

  bootstrapPromise = task;
  return task;
}

async function selectEdition(id: string): Promise<void> {
  if (!id) return;
  if (state.latestEdition?.id === id) {
    state.activeEdition = state.latestEdition;
    state.selectedEditionId = id;
    return;
  }
  state.editionLoading = true;
  try {
    const edition = await fetchEdition(id);
    state.activeEdition = edition;
    state.selectedEditionId = edition.id;
  } catch (error) {
    tryUseNewsHost()?.toast.error(error instanceof Error ? error.message : "加载指定期次失败");
  } finally {
    state.editionLoading = false;
  }
}

async function switchEditionSlot(slot: NewsEditionSlot): Promise<void> {
  state.editionLoading = true;
  try {
    const res = await fetchLatestEdition(slot);
    state.editionHistory = res.history;
    state.offlineFallback = res.offlineFallback;
    if (res.edition) {
      state.activeEdition = res.edition;
      state.selectedEditionId = res.edition.id;
    }
  } catch (error) {
    tryUseNewsHost()?.toast.error(error instanceof Error ? error.message : "切换早晚报期次失败");
  } finally {
    state.editionLoading = false;
  }
}

async function loadFeed(options?: { append?: boolean }): Promise<void> {
  const append = Boolean(options?.append);
  if (append && (!state.feedNextCursor || state.feedLoadingMore || state.feedLoading)) return;
  const seq = ++feedSeq;
  if (!append) {
    feedAbort?.abort();
  }
  const controller = new AbortController();
  feedAbort = controller;
  if (append) {
    state.feedLoadingMore = true;
  } else {
    state.feedLoading = true;
    state.feedLoadingMore = false;
  }
  state.feedError = "";
  try {
    const isSaved = state.activeView === "saved";
    const res = await fetchFeed(
      {
        channel: isSaved ? undefined : state.selectedChannel,
        sourceId: isSaved ? undefined : state.selectedSourceId,
        q: state.feedSearch.trim() || undefined,
        sort: isSaved ? "latest" : state.feedSort,
        unreadOnly: isSaved ? false : (state.feedUnreadOnly || undefined),
        bookmarkedOnly: isSaved && state.savedFilter === "bookmarked" ? true : undefined,
        readLaterOnly: isSaved && state.savedFilter === "readLater" ? true : undefined,
        cursor: append ? state.feedNextCursor : undefined,
        limit: 30,
      },
      controller.signal,
    );
    if (seq !== feedSeq || controller.signal.aborted) return;
    if (append) {
      const seen = new Set(state.feedItems.map(item => item.id));
      const additions = res.items.filter(item => !seen.has(item.id));
      state.feedItems = [...state.feedItems, ...additions];
    } else {
      state.feedItems = res.items;
    }
    state.feedTotal = res.total;
    state.feedNextCursor = res.nextCursor;
    state.offlineFallback = res.offlineFallback;
  } catch (error) {
    if (seq !== feedSeq || controller.signal.aborted) return;
    state.feedError = error instanceof Error ? error.message : "加载快讯列表失败";
  } finally {
    if (feedAbort === controller) feedAbort = undefined;
    if (seq === feedSeq) {
      state.feedLoading = false;
      state.feedLoadingMore = false;
    }
  }
}

async function setMainView(view: NewsMainView): Promise<void> {
  state.activeView = view;
  if (view === "feed" || view === "saved") {
    await loadFeed();
  }
}

const autoSyncStaleMs = 30 * 60_000;
const autoSyncCheckMs = 10 * 60_000;

// 云端每 30 分钟更新、早晚报一天两期：模块加载后每 10 分钟检查一次，本机距上次同步超过 30 分钟就在后台静默同步云端。
// 只刷新期次与未读数，不重载快讯列表，避免打断正在浏览的位置；失败不弹提示，手动刷新会给出具体原因。
async function syncCloudIfStale(): Promise<void> {
  if (state.refreshing || !resolveNewsSettings(tryUseNewsHost()?.settings.value).useOfficialFeed) return;
  if (state.lastSyncedAt && Date.now() - state.lastSyncedAt < autoSyncStaleMs) return;
  state.refreshing = true;
  try {
    const res = await refreshNews({ scope: "cloud" });
    if (res.cloudSynced) await bootstrap(true);
  } catch {
    // 静默同步失败时保留本机已有内容。
  } finally {
    state.refreshing = false;
  }
}

async function refresh(options?: NewsRefreshRequest): Promise<void> {
  if (state.refreshing) return;
  const host = tryUseNewsHost();
  state.refreshing = true;
  try {
    const res = await refreshNews(options);
    if (res.cooldownRemainingMs && res.cooldownRemainingMs > 0 && !res.cloudSynced && res.localSourcesRefreshed === 0) {
      state.cooldownUntil = Date.now() + res.cooldownRemainingMs;
      host?.toast.info(`刚刚已刷新，请 ${Math.ceil(res.cooldownRemainingMs / 1000)} 秒后再试`);
      return;
    }
    if (res.errors.length > 0) {
      host?.toast.warning(`部分信源刷新异常（${res.errors.length} 个）：${res.errors[0]?.message ?? ""}`);
    } else if (res.cloudItemsUpdated > 0 || res.localItemsAdded > 0) {
      host?.toast.success(`已更新 ${res.cloudItemsUpdated + res.localItemsAdded} 条资讯`);
    } else {
      host?.toast.info("已是最新资讯");
    }
    await bootstrap(true);
    if (state.activeView !== "edition" || state.feedItems.length > 0) {
      await loadFeed();
    }
  } catch (error) {
    host?.toast.error(error instanceof Error ? error.message : "刷新失败，请稍后重试");
  } finally {
    state.refreshing = false;
  }
}

async function loadArticle(itemId: string, options?: { refresh?: boolean }): Promise<void> {
  if (!options?.refresh && state.articleById[itemId]) return;
  articleAbort?.abort();
  const controller = new AbortController();
  articleAbort = controller;
  state.articleLoadingId = itemId;
  delete state.articleErrorById[itemId];
  try {
    const article = await fetchArticle(itemId, options, controller.signal);
    if (controller.signal.aborted) return;
    state.articleById[itemId] = article;
  } catch (error) {
    if (controller.signal.aborted) return;
    state.articleErrorById[itemId] = error instanceof Error ? error.message : "加载正文失败";
  } finally {
    if (articleAbort === controller) {
      articleAbort = undefined;
      if (state.articleLoadingId === itemId) state.articleLoadingId = "";
    }
  }
}

async function setReadState(itemId: string, patch: NewsReadStateRequest): Promise<void> {
  try {
    const res = await updateReadState(itemId, patch);
    applyReadStateResponse(itemId, res);
    if (state.activeView === "saved") {
      if ((state.savedFilter === "bookmarked" && !res.bookmarkedAt) || (state.savedFilter === "readLater" && !res.readLaterAt)) {
        state.feedItems = state.feedItems.filter(item => item.id !== itemId);
      }
    }
  } catch (error) {
    tryUseNewsHost()?.toast.error(error instanceof Error ? error.message : "更新阅读状态失败");
  }
}

async function selectItem(item: NewsItem, options?: { openDrawerDetail?: boolean }): Promise<void> {
  if (state.selectedItemId !== item.id) {
    state.articleMode = "original";
  }
  state.selectedItemId = item.id;
  state.selectedItemSnapshot = { ...item };
  if (options?.openDrawerDetail) {
    state.drawerView = "detail";
  }
  const articleTask = loadArticle(item.id);
  const readTask = !item.readAt ? setReadState(item.id, { read: true }) : Promise.resolve();
  await Promise.all([articleTask, readTask]);
}

async function requestCommentary(
  itemId: string,
  options: { kind: NewsCommentaryKind; tone?: NewsTone; modelId?: string; forceRefresh?: boolean },
): Promise<void> {
  const host = tryUseNewsHost();
  const tone = options.kind === "commentary" ? (options.tone ?? state.selectedTone) : undefined;
  const key = commentaryKey(itemId, options.kind, tone);
  const existing = state.commentaryByKey[key];
  if (!options.forceRefresh && existing?.status === "done" && existing.content) return;

  commentaryAborts.get(key)?.abort();
  const controller = new AbortController();
  commentaryAborts.set(key, controller);

  const effectiveModelId = (options.modelId || state.selectedModelId || host?.defaultModelId.value || "").trim() || undefined;
  const customProviderId = effectiveModelId
    ? host?.availableModels.value.find(model => model.id === effectiveModelId)?.customProviderId
    : undefined;

  state.commentaryByKey[key] = {
    status: "streaming",
    content: "",
    cached: false,
    modelId: effectiveModelId,
  };

  try {
    await streamCommentary(
      itemId,
      {
        kind: options.kind,
        tone,
        modelId: effectiveModelId,
        customProviderId,
        forceRefresh: options.forceRefresh,
      },
      event => {
        if (controller.signal.aborted || commentaryAborts.get(key) !== controller) return;
        const entry = state.commentaryByKey[key];
        if (!entry) return;
        if (event.type === "start") {
          entry.cached = event.cached;
          entry.modelId = event.modelId;
        } else if (event.type === "delta") {
          entry.content += event.delta;
        } else if (event.type === "done") {
          entry.status = "done";
          entry.content = event.content || entry.content;
          entry.cached = event.cached;
          entry.modelId = event.modelId;
          if (event.kind === "commentary" && event.tone) {
            const toneTag = event.tone;
            applyItemMutation(itemId, item => {
              const tones = item.cachedTones ?? [];
              if (!tones.includes(toneTag)) item.cachedTones = [...tones, toneTag];
            });
          } else if (event.kind === "bilingual" && state.articleById[itemId]) {
            state.articleById[itemId] = {
              ...state.articleById[itemId],
              bilingualMarkdown: entry.content,
            };
          }
        } else if (event.type === "error") {
          entry.status = "error";
          entry.error = event.message;
        }
      },
      controller.signal,
    );
    if (controller.signal.aborted || commentaryAborts.get(key) !== controller) return;
    const finalEntry = state.commentaryByKey[key];
    if (finalEntry && finalEntry.status === "streaming") {
      finalEntry.status = finalEntry.content ? "done" : "error";
      if (!finalEntry.content) finalEntry.error = "生成未返回内容";
    }
  } catch (error) {
    if (controller.signal.aborted || commentaryAborts.get(key) !== controller) return;
    state.commentaryByKey[key] = {
      status: "error",
      content: state.commentaryByKey[key]?.content ?? "",
      cached: false,
      error: error instanceof Error ? error.message : "生成伴读内容失败",
    };
  } finally {
    if (commentaryAborts.get(key) === controller) {
      commentaryAborts.delete(key);
    }
  }
}

async function switchArticleMode(mode: NewsArticleMode): Promise<void> {
  state.articleMode = mode;
  const itemId = state.selectedItemId;
  if (!itemId) return;
  if (mode === "bilingual") {
    const cachedBilingual = state.articleById[itemId]?.bilingualMarkdown;
    const key = commentaryKey(itemId, "bilingual");
    if (cachedBilingual) {
      state.commentaryByKey[key] = {
        status: "done",
        content: cachedBilingual,
        cached: true,
      };
      return;
    }
    await requestCommentary(itemId, { kind: "bilingual" });
  } else if (mode === "zhDigest") {
    await requestCommentary(itemId, { kind: "translate" });
  }
}

async function toggleOfficialChannel(channel: NewsChannel, enabled: boolean): Promise<void> {
  const host = tryUseNewsHost();
  if (!host) return;
  const previousEnabled = channel.enabled;
  channel.enabled = enabled;
  try {
    await host.saveSettings(current => {
      const currentNews = resolveNewsSettings(current);
      const disabled = new Set(currentNews.disabledChannels);
      if (enabled) disabled.delete(channel.id);
      else disabled.add(channel.id);
      return {
        news: {
          ...currentNews,
          disabledChannels: [...disabled],
        },
      };
    });
    if (!enabled && state.selectedChannel === channel.id) {
      state.selectedChannel = undefined;
    }
    await Promise.all([bootstrap(true), state.activeView !== "edition" ? loadFeed() : Promise.resolve()]);
  } catch (error) {
    channel.enabled = previousEnabled;
    host.toast.error(error instanceof Error ? error.message : "保存频道设置失败");
  }
}

async function addLocalSource(payload: NewsSourceCreateRequest): Promise<NewsSource> {
  const created = await createSource(payload);
  state.sources = [created, ...state.sources.filter(item => item.id !== created.id)];
  await Promise.all([bootstrap(true), state.activeView !== "edition" ? loadFeed() : Promise.resolve()]);
  return created;
}

async function toggleLocalSource(source: NewsSource, enabled: boolean): Promise<void> {
  const previous = source.enabled;
  source.enabled = enabled;
  try {
    const updated = await patchSource(source.id, { enabled });
    state.sources = state.sources.map(item => (item.id === updated.id ? updated : item));
    if (state.activeView !== "edition") await loadFeed();
  } catch (error) {
    source.enabled = previous;
    tryUseNewsHost()?.toast.error(error instanceof Error ? error.message : "更新订阅源状态失败");
  }
}

async function removeLocalSource(sourceId: string): Promise<void> {
  await deleteSource(sourceId);
  state.sources = state.sources.filter(item => item.id !== sourceId);
  if (state.selectedSourceId === sourceId) {
    state.selectedSourceId = undefined;
  }
  await Promise.all([bootstrap(true), state.activeView !== "edition" ? loadFeed() : Promise.resolve()]);
}

async function importSourcesOpml(opmlXml: string, groupName?: string): Promise<NewsOpmlImportResponse> {
  const res = await importOpml({ opmlXml, groupName });
  state.sources = res.sources;
  await Promise.all([bootstrap(true), state.activeView !== "edition" ? loadFeed() : Promise.resolve()]);
  return res;
}

async function exportSourcesOpml(): Promise<string> {
  const res = await exportOpml();
  return res.opmlXml;
}

async function remember(itemId: string, payload?: { excerpt?: string; note?: string }): Promise<boolean> {
  const host = tryUseNewsHost();
  try {
    const res = await rememberItem(itemId, payload);
    host?.toast.success(res.created ? "已沉淀到长期记忆" : "记忆中已存在相似条目，已更新命中");
    return true;
  } catch (error) {
    host?.toast.error(error instanceof Error ? error.message : "沉淀到记忆失败");
    return false;
  }
}

async function runPulseLoop() {
  if (pulseLoopRunning) return;
  pulseLoopRunning = true;
  let backoffMs = 2000;
  let fatalError = false;
  try {
    while (pulseConsumers > 0) {
      const controller = new AbortController();
      pulseAbort = controller;
      try {
        await streamPulse(event => {
          if (event.type === "hello") {
            backoffMs = 2000;
            state.pulseError = "";
          } else if (event.type === "pulse.snapshot") {
            backoffMs = 2000;
            pulseStreamDelivered = true;
            state.pulse = event.snapshot;
            state.pulseError = "";
          } else if (event.type === "error") {
            state.pulseError = event.message;
          }
        }, controller.signal);
      } catch (error) {
        if (pulseConsumers <= 0) break;
        if (controller.signal.aborted) {
          backoffMs = 2000;
          continue;
        }
        if (error instanceof NewsApiError && error.status === 403) {
          state.pulseError = error.message;
          fatalError = true;
          break;
        }
        state.pulseError = error instanceof Error ? error.message : "Agent 脉搏连接中断";
      } finally {
        if (pulseAbort === controller) pulseAbort = undefined;
      }
      if (pulseConsumers <= 0) break;
      if (controller.signal.aborted) {
        backoffMs = 2000;
        continue;
      }
      await new Promise<void>(resolve => {
        pulseRetryResolve = resolve;
        pulseRetryTimer = setTimeout(() => {
          pulseRetryTimer = undefined;
          pulseRetryResolve = undefined;
          resolve();
        }, backoffMs);
      });
      backoffMs = Math.min(15000, Math.round(backoffMs * 2));
    }
  } finally {
    pulseLoopRunning = false;
    if (!fatalError && pulseConsumers > 0) {
      void runPulseLoop();
    }
  }
}

function retainPulse() {
  pulseConsumers += 1;
  if (pulseConsumers === 1) {
    const sessionSeq = ++pulseSessionSeq;
    pulseStreamDelivered = false;
    void fetchPulse()
      .then(snapshot => {
        if (pulseConsumers > 0 && pulseSessionSeq === sessionSeq && !pulseStreamDelivered) {
          state.pulse = snapshot;
        }
      })
      .catch(() => {});
    void runPulseLoop();
  }
}

function releasePulse() {
  pulseConsumers = Math.max(0, pulseConsumers - 1);
  if (pulseConsumers === 0) {
    pulseAbort?.abort();
    pulseAbort = undefined;
    if (pulseRetryTimer) {
      clearTimeout(pulseRetryTimer);
      pulseRetryTimer = undefined;
    }
    if (pulseRetryResolve) {
      const resolve = pulseRetryResolve;
      pulseRetryResolve = undefined;
      resolve();
    }
  }
}

export function useNewsStore() {
  return {
    state,
    selectedItem,
    selectedArticle,
    activeEditionSummary,
    bootstrap,
    selectEdition,
    switchEditionSlot,
    loadFeed,
    setMainView,
    refresh,
    loadArticle,
    setReadState,
    selectItem,
    requestCommentary,
    switchArticleMode,
    toggleOfficialChannel,
    addLocalSource,
    toggleLocalSource,
    removeLocalSource,
    importSourcesOpml,
    exportSourcesOpml,
    remember,
    retainPulse,
    releasePulse,
  };
}
