// ACT: 只声明用到的 D1、限流、定时任务、Workflows 与缓存接口，避免引入庞大的生成类型文件。
export interface D1PreparedStatement {
  bind(...values: unknown[]): D1PreparedStatement;
  run(): Promise<{ meta: { changes: number } }>;
  all<T = Record<string, unknown>>(): Promise<{ results: T[] }>;
  first<T = Record<string, unknown>>(): Promise<T | null>;
}

export interface D1QueryExecutor {
  prepare(query: string): D1PreparedStatement;
  batch(statements: D1PreparedStatement[]): Promise<{ results: Record<string, unknown>[] }[]>;
}

export interface D1Database extends D1QueryExecutor {
  withSession?(constraintOrBookmark?: string): D1QueryExecutor;
}

export interface RateLimit {
  limit(options: { key: string }): Promise<{ success: boolean }>;
}

export interface ExecutionContext {
  waitUntil(promise: Promise<unknown>): void;
}

export interface ScheduledController {
  readonly cron: string;
  readonly scheduledTime: number;
}

export interface NewsIngestParams {
  cron: string;
  now: number;
}

export interface WorkflowInstance {
  readonly id: string;
}

export interface Workflow<Params = unknown> {
  create(options?: { id?: string; params?: Params }): Promise<WorkflowInstance>;
}

export interface Env {
  DB: D1Database;
  IP_LIMIT: RateLimit;
  ADMIN_LIMIT: RateLimit;
  NEWS_WORKFLOW?: Workflow<NewsIngestParams>;
  NEWS_LLM_DAILY_CAP?: string;
  NEWS_LLM_BATCH_LIMIT?: string;
  NEWS_USER_AGENT?: string;
  NEWS_DEV_SEED?: string;
  ADMIN_TOKEN?: string;
  LLM_API_KEY?: string;
  LLM_BASE_URL?: string;
  LLM_MODEL?: string;
}

declare global {
  interface CacheStorage {
    readonly default: Cache;
  }
}

export const newsChannelIds = [
  "ai_frontier",
  "dev_oss",
  "cn_tech",
  "global_buzz",
  "x_radar",
  "fun_toys",
] as const;

export type NewsChannelId = (typeof newsChannelIds)[number];
export type NewsEditionSlot = "am" | "pm";
export type NewsEditionSectionKey = "headline" | "modelsTools" | "funToys" | "communityBuzz";
export type NewsItemOrigin = "cloud" | "curatedX";
export type SourceKind =
  | "rss"
  | "atom"
  | "jsonFeed"
  | "hfPapers"
  | "hnApi"
  | "githubApi"
  | "lobstersJson"
  | "v2exJson"
  | "redditJson"
  | "bilibiliJson"
  | "curatedX";

export interface NewsChannelDto {
  id: NewsChannelId;
  name: string;
  description: string;
  enabled: boolean;
  sourceCount: number;
  official: boolean;
}

export interface PublicSourceSummaryDto {
  id: string;
  channelId: NewsChannelId;
  name: string;
  url: string;
  kind: SourceKind;
  enabled: boolean;
  lastFetchedAt?: number;
}

export interface NewsClusterLinkDto {
  title: string;
  url: string;
  sourceName: string;
  publishedAt?: number;
}

export interface NewsItemDto {
  id: string;
  origin: NewsItemOrigin;
  channelId: NewsChannelId;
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
  clusterLinks?: NewsClusterLinkDto[];
}

export interface NewsEditionSectionDto {
  key: NewsEditionSectionKey;
  title: string;
  items: NewsItemDto[];
}

export interface NewsEditionSummaryDto {
  id: string;
  slot: NewsEditionSlot;
  publishedAt: number;
  title: string;
  intro: string;
  itemCount: number;
  readCount: number;
}

export interface NewsEditionDto {
  id: string;
  slot: NewsEditionSlot;
  publishedAt: number;
  title: string;
  intro: string;
  sections: NewsEditionSectionDto[];
  itemCount: number;
  readCount: number;
  degraded?: boolean;
}

export interface HealthResponseDto {
  ok: boolean;
  version: string;
  time: number;
  seeded?: boolean;
  latestEditionId?: string;
}

export interface ChannelsResponseDto {
  channels: NewsChannelDto[];
  sources: PublicSourceSummaryDto[];
}

export interface EditionResponseDto {
  edition: NewsEditionDto | null;
}

export interface EditionLatestResponseDto {
  edition: NewsEditionDto | null;
  history: NewsEditionSummaryDto[];
}

export interface FeedResponseDto {
  items: NewsItemDto[];
  nextCursor?: string;
  total: number;
}

export interface ErrorResponseDto {
  error: {
    code: string;
    message: string;
  };
}

export interface SourceRow {
  id: string;
  channelId: string;
  name: string;
  url: string;
  kind: string;
  enabled: number;
  pollIntervalMs: number;
  etag: string | null;
  lastModified: string | null;
  lastFetchedAt: number | null;
  nextFetchAt: number;
  failCount: number;
  lastError: string | null;
  updatedAt: number;
}

export interface ItemRow {
  id: string;
  origin: string;
  channelId: string;
  sourceId: string;
  sourceName: string;
  url: string;
  canonicalUrl: string;
  originalTitle: string;
  zhTitle: string | null;
  oneLiner: string | null;
  summary: string | null;
  author: string | null;
  publishedAt: number;
  fetchedAt: number;
  hotScore: number;
  funScore: number;
  tagsJson: string;
  clusterId: string | null;
  clusterCount: number;
  clusterLinksJson: string | null;
  llmEnriched: number;
  updatedAt: number;
}

export interface EditionRow {
  id: string;
  slot: string;
  dayKey: string;
  publishedAt: number;
  title: string;
  intro: string;
  payloadJson: string;
  itemCount: number;
  degraded: number;
  createdAt: number;
}
