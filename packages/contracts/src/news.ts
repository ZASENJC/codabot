export const newsApiBase = "/api/news";

export const newsChannelIds = [
  "ai_frontier",
  "dev_oss",
  "cn_tech",
  "global_buzz",
  "x_radar",
  "fun_toys",
] as const;
export type NewsChannelId = typeof newsChannelIds[number];

export const newsTones = ["gossip", "roast", "deep"] as const;
export type NewsTone = typeof newsTones[number];

export type NewsArticleMode = "original" | "bilingual" | "zhDigest";
export type NewsEditionSlot = "am" | "pm";
export type NewsEditionSectionKey = "headline" | "modelsTools" | "funToys" | "communityBuzz";
export type NewsSourceKind = "rss" | "atom" | "jsonFeed";
export type NewsItemOrigin = "cloud" | "local" | "curatedX";
export type NewsExtractStatus = "pending" | "ok" | "fallback" | "blocked";
export type NewsCommentaryKind = "commentary" | "bilingual" | "translate";
export type NewsPulseStatus = "waitingApproval" | "running" | "settled";
export type NewsPulseSource = "codacli" | "bot" | "acp" | "remote";

export type NewsChannel = {
  id: string;
  name: string;
  description: string;
  enabled: boolean;
  sourceCount: number;
  official: boolean;
};

export type NewsSource = {
  id: string;
  name: string;
  url: string;
  kind: NewsSourceKind;
  groupName?: string;
  enabled: boolean;
  etag?: string;
  lastModified?: string;
  lastFetchedAt?: number;
  lastError?: string;
  failCount: number;
  itemCount: number;
  createdAt: number;
};

export type NewsClusterLink = {
  title: string;
  url: string;
  sourceName: string;
  publishedAt?: number;
};

export type NewsItem = {
  id: string;
  origin: NewsItemOrigin;
  channelId: string;
  sourceId: string;
  sourceName: string;
  url: string;
  canonicalUrl: string;
  originalTitle: string;
  zhTitle?: string;
  oneLiner?: string;
  summary?: string;
  author?: string;
  publishedAt: number;
  fetchedAt: number;
  hotScore: number;
  funScore: number;
  tags: string[];
  clusterId?: string;
  clusterCount: number;
  clusterLinks?: NewsClusterLink[];
  readAt?: number;
  bookmarkedAt?: number;
  readLaterAt?: number;
  dismissedAt?: number;
  userNote?: string;
  cachedTones?: NewsTone[];
};

export type NewsEditionSection = {
  key: NewsEditionSectionKey;
  title: string;
  items: NewsItem[];
};

export type NewsEditionSummary = {
  id: string;
  slot: NewsEditionSlot;
  publishedAt: number;
  title: string;
  intro: string;
  itemCount: number;
  readCount: number;
};

export type NewsEdition = {
  id: string;
  slot: NewsEditionSlot;
  publishedAt: number;
  title: string;
  intro: string;
  sections: NewsEditionSection[];
  itemCount: number;
  readCount: number;
  degraded?: boolean;
};

export type NewsArticle = {
  itemId: string;
  url: string;
  extractStatus: NewsExtractStatus;
  cleanMarkdown?: string;
  bilingualMarkdown?: string;
  plainExcerpt?: string;
  fallbackReason?: string;
  fetchedAt: number;
  cached: boolean;
};

export type NewsSettings = {
  enabled: boolean;
  useOfficialFeed: boolean;
  disabledChannels: string[];
  defaultTone: NewsTone;
  cloudBaseUrl?: string;
};

export type NewsUnreadStats = {
  editionUnread: number;
  feedUnread: number;
  bookmarkedCount: number;
  totalUnread: number;
};

export type NewsBootstrap = {
  settings: NewsSettings;
  channels: NewsChannel[];
  sources: NewsSource[];
  latestEdition?: NewsEdition;
  editionHistory: NewsEditionSummary[];
  unread: NewsUnreadStats;
  lastSyncedAt?: number;
  offlineFallback: boolean;
};

export type NewsEditionsLatestResponse = {
  edition?: NewsEdition;
  history: NewsEditionSummary[];
  offlineFallback: boolean;
};

export type NewsFeedQuery = {
  channel?: string;
  sourceId?: string;
  q?: string;
  sort?: "hot" | "latest";
  unreadOnly?: boolean;
  bookmarkedOnly?: boolean;
  readLaterOnly?: boolean;
  cursor?: string;
  limit?: number;
};

export type NewsFeedResponse = {
  items: NewsItem[];
  nextCursor?: string;
  total: number;
  offlineFallback: boolean;
};

export type NewsRefreshRequest = {
  force?: boolean;
  scope?: "all" | "cloud" | "local";
  sourceId?: string;
};

export type NewsRefreshError = {
  sourceId: string;
  message: string;
};

export type NewsRefreshResponse = {
  cloudSynced: boolean;
  cloudItemsUpdated: number;
  localSourcesRefreshed: number;
  localItemsAdded: number;
  errors: NewsRefreshError[];
  cooldownRemainingMs?: number;
  refreshedAt: number;
};

export type NewsReadStateRequest = {
  read?: boolean;
  bookmarked?: boolean;
  readLater?: boolean;
  dismissed?: boolean;
  userNote?: string | null;
};

export type NewsReadStateResponse = {
  itemId: string;
  readAt?: number;
  bookmarkedAt?: number;
  readLaterAt?: number;
  dismissedAt?: number;
  userNote?: string;
};

export type NewsCommentaryRequest = {
  kind: NewsCommentaryKind;
  tone?: NewsTone;
  modelId?: string;
  customProviderId?: string;
  forceRefresh?: boolean;
};

export type NewsCommentaryEvent =
  | { type: "start"; itemId: string; kind: NewsCommentaryKind; tone?: NewsTone; cached: boolean; modelId?: string }
  | { type: "delta"; delta: string }
  | { type: "done"; itemId: string; kind: NewsCommentaryKind; tone?: NewsTone; content: string; cached: boolean; modelId?: string }
  | { type: "error"; message: string; code?: string };

export type NewsRememberRequest = {
  excerpt?: string;
  note?: string;
};

export type NewsRememberResponse = {
  memoryId: string;
  content: string;
  created: boolean;
};

export type NewsSourcesResponse = {
  channels: NewsChannel[];
  sources: NewsSource[];
};

export type NewsSourceCreateRequest = {
  name?: string;
  url: string;
  kind?: NewsSourceKind;
  groupName?: string;
  enabled?: boolean;
};

export type NewsSourcePatchRequest = {
  name?: string;
  groupName?: string;
  enabled?: boolean;
};

export type NewsOpmlImportRequest = {
  opmlXml: string;
  groupName?: string;
};

export type NewsOpmlImportFailure = {
  url: string;
  reason: string;
};

export type NewsOpmlImportResponse = {
  imported: number;
  skipped: number;
  failed: NewsOpmlImportFailure[];
  sources: NewsSource[];
};

export type NewsOpmlExportResponse = {
  opmlXml: string;
  count: number;
};

export type NewsPulseTarget = {
  route: "/coda" | "/harness" | "/workbench";
  directory?: string;
  sessionId?: string;
  runId?: string;
  botId?: string;
  terminalId?: string;
  hostId?: string;
  approvalId?: string;
  requestId?: string;
  /** ACP 条目所属的供应商；其他来源没有。 */
  vendor?: "agy" | "dsh" | "codex";
};

export type NewsPulseItem = {
  id: string;
  source: NewsPulseSource;
  status: NewsPulseStatus;
  title: string;
  detail?: string;
  projectName?: string;
  directory?: string;
  startedAt?: number;
  updatedAt: number;
  settledOutcome?: "done" | "error" | "cancelled";
  target: NewsPulseTarget;
};

export type NewsPulseCounts = {
  waitingApproval: number;
  running: number;
  settled: number;
};

export type NewsPulseSnapshot = {
  items: NewsPulseItem[];
  counts: NewsPulseCounts;
  updatedAt: number;
};

export type NewsPulseStreamEvent =
  | { type: "hello"; streamId: string }
  | { type: "pulse.snapshot"; snapshot: NewsPulseSnapshot }
  | { type: "error"; message: string };
