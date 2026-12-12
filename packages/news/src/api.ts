import { clientApi } from "@coda/contracts/clientApi";
import axios from "axios";
import {
  newsApiBase,
  type NewsArticle,
  type NewsBootstrap,
  type NewsCommentaryEvent,
  type NewsCommentaryRequest,
  type NewsEdition,
  type NewsEditionSlot,
  type NewsEditionsLatestResponse,
  type NewsFeedQuery,
  type NewsFeedResponse,
  type NewsOpmlExportResponse,
  type NewsOpmlImportRequest,
  type NewsOpmlImportResponse,
  type NewsPulseSnapshot,
  type NewsPulseStreamEvent,
  type NewsReadStateRequest,
  type NewsReadStateResponse,
  type NewsRefreshRequest,
  type NewsRefreshResponse,
  type NewsRememberRequest,
  type NewsRememberResponse,
  type NewsSource,
  type NewsSourceCreateRequest,
  type NewsSourcePatchRequest,
  type NewsSourcesResponse,
} from "@coda/contracts/news";
import { tryUseNewsHost } from "./host";

export type ApiEnvelope<T> = {
  code: number;
  data: T;
  message?: string;
};

export class NewsApiError extends Error {
  status: number;
  code: string;

  constructor(message: string, status: number, code: string) {
    super(message);
    this.name = "NewsApiError";
    this.status = status;
    this.code = code;
  }
}

function buildNewsHeaders(extra?: Record<string, string>): Record<string, string> {
  const locale = tryUseNewsHost()?.locale?.value?.trim();
  return {
    "x-coda-desktop": "1",
    "x-coda-workspace": "1",
    ...(locale ? { "Accept-Language": locale } : {}),
    ...extra,
  };
}

// 后端 extractSegmentId 不对 %3A 做解码，local:<32hex> 须保持冒号原文（符合 RFC 3986 pchar）。
function newsSegment(id: string): string {
  if (!id || id === "." || id === ".." || id.length > 256 || /[/\\]|%2f|%2e|%5c|\.\./i.test(id)) {
    throw new NewsApiError("无效的资讯资源标识", 400, "invalidInput");
  }
  return encodeURIComponent(id).replace(/%3A/gi, ":");
}

function envelopeErrorCode(payload: unknown): string {
  const obj = payload as { data?: { code?: unknown } | null } | null;
  const code = obj?.data?.code;
  return typeof code === "string" ? code : "";
}

function unwrapEnvelope<T>(payload: ApiEnvelope<T>): T {
  if (payload && typeof payload === "object" && "code" in payload && "data" in payload) {
    if (payload.code !== 200) {
      throw new NewsApiError(
        payload.message || `请求失败（${payload.code}）`,
        payload.code,
        envelopeErrorCode(payload),
      );
    }
    return payload.data;
  }
  return payload as T;
}

function toNewsApiError(error: unknown, fallback: string): NewsApiError {
  if (error instanceof NewsApiError) return error;
  if (axios.isAxiosError<{ code?: number; data?: { code?: string } | null; message?: string }>(error)) {
    const status = error.response?.status ?? 0;
    const body = error.response?.data;
    const code = typeof body?.data?.code === "string" ? body.data.code : "";
    const message = (typeof body?.message === "string" && body.message) || error.message || fallback;
    return new NewsApiError(message, status, code);
  }
  if (error instanceof Error) {
    return new NewsApiError(error.message || fallback, 0, "");
  }
  return new NewsApiError(fallback, 0, "");
}

async function newsRequest<T>(
  method: "get" | "post" | "patch" | "delete",
  path: string,
  options?: { params?: Record<string, string | number | undefined>; data?: unknown; signal?: AbortSignal; fallback?: string },
): Promise<T> {
  try {
    const response = await axios.request<ApiEnvelope<T>>({
      method,
      url: path.startsWith(newsApiBase + "/") ? path : `${newsApiBase}${path}`,
      params: options?.params,
      data: options?.data,
      headers: buildNewsHeaders(),
      signal: options?.signal,
    });
    return unwrapEnvelope(response.data);
  } catch (error) {
    if (options?.signal?.aborted) throw error;
    throw toNewsApiError(error, options?.fallback ?? "资讯请求失败，请稍后重试");
  }
}

export function fetchBootstrap(signal?: AbortSignal): Promise<NewsBootstrap> {
  return newsRequest<NewsBootstrap>("get", clientApi.newsBootstrap.path, { signal, fallback: "加载资讯首页失败" });
}

export function fetchLatestEdition(slot?: NewsEditionSlot, signal?: AbortSignal): Promise<NewsEditionsLatestResponse> {
  return newsRequest<NewsEditionsLatestResponse>("get", clientApi.newsEditionsLatest.path, {
    params: slot ? { slot } : undefined,
    signal,
    fallback: "加载早晚报失败",
  });
}

export async function fetchEdition(id: string, signal?: AbortSignal): Promise<NewsEdition> {
  return newsRequest<NewsEdition>("get", clientApi.newsEditions.path.replace(":id", newsSegment(id)), {
    signal,
    fallback: "加载指定早晚报失败",
  });
}

export function fetchFeed(query: NewsFeedQuery, signal?: AbortSignal): Promise<NewsFeedResponse> {
  const params: Record<string, string | number | undefined> = {};
  if (query.channel) params.channel = query.channel;
  if (query.sourceId) params.sourceId = query.sourceId;
  if (query.q?.trim()) params.q = query.q.trim();
  if (query.sort) params.sort = query.sort;
  if (typeof query.unreadOnly === "boolean") params.unreadOnly = query.unreadOnly ? "true" : "false";
  if (typeof query.bookmarkedOnly === "boolean") params.bookmarkedOnly = query.bookmarkedOnly ? "true" : "false";
  if (typeof query.readLaterOnly === "boolean") params.readLaterOnly = query.readLaterOnly ? "true" : "false";
  if (query.cursor) params.cursor = query.cursor;
  if (typeof query.limit === "number") params.limit = query.limit;
  return newsRequest<NewsFeedResponse>("get", clientApi.newsFeed.path, { params, signal, fallback: "加载快讯流失败" });
}

export function refreshNews(body?: NewsRefreshRequest, signal?: AbortSignal): Promise<NewsRefreshResponse> {
  return newsRequest<NewsRefreshResponse>("post", clientApi.newsRefresh.path, {
    data: body ?? {},
    signal,
    fallback: "刷新资讯失败",
  });
}

export async function fetchArticle(
  itemId: string,
  options?: { refresh?: boolean },
  signal?: AbortSignal,
): Promise<NewsArticle> {
  return newsRequest<NewsArticle>("get", clientApi.newsItemsArticle.path.replace(":id", newsSegment(itemId)), {
    params: options?.refresh ? { refresh: "1" } : undefined,
    signal,
    fallback: "获取正文失败",
  });
}

export async function updateReadState(
  itemId: string,
  body: NewsReadStateRequest,
  signal?: AbortSignal,
): Promise<NewsReadStateResponse> {
  return newsRequest<NewsReadStateResponse>("post", clientApi.newsItemsReadState.path.replace(":id", newsSegment(itemId)), {
    data: body,
    signal,
    fallback: "更新阅读状态失败",
  });
}

export async function rememberItem(
  itemId: string,
  body?: NewsRememberRequest,
  signal?: AbortSignal,
): Promise<NewsRememberResponse> {
  return newsRequest<NewsRememberResponse>("post", `/items/${newsSegment(itemId)}/remember`, {
    data: body ?? {},
    signal,
    fallback: "沉淀到记忆失败",
  });
}

export function fetchSources(signal?: AbortSignal): Promise<NewsSourcesResponse> {
  return newsRequest<NewsSourcesResponse>("get", "/sources", { signal, fallback: "获取订阅源失败" });
}

export function createSource(body: NewsSourceCreateRequest, signal?: AbortSignal): Promise<NewsSource> {
  return newsRequest<NewsSource>("post", "/sources", {
    data: body,
    signal,
    fallback: "添加订阅源失败",
  });
}

export async function patchSource(id: string, body: NewsSourcePatchRequest, signal?: AbortSignal): Promise<NewsSource> {
  return newsRequest<NewsSource>("patch", `/sources/${newsSegment(id)}`, {
    data: body,
    signal,
    fallback: "更新订阅源失败",
  });
}

export async function deleteSource(id: string, signal?: AbortSignal): Promise<{ deleted: boolean }> {
  return newsRequest<{ deleted: boolean }>("delete", `/sources/${newsSegment(id)}`, {
    signal,
    fallback: "删除订阅源失败",
  });
}

export function importOpml(body: NewsOpmlImportRequest, signal?: AbortSignal): Promise<NewsOpmlImportResponse> {
  return newsRequest<NewsOpmlImportResponse>("post", "/sources/opml/import", {
    data: body,
    signal,
    fallback: "导入 OPML 失败",
  });
}

export function exportOpml(signal?: AbortSignal): Promise<NewsOpmlExportResponse> {
  return newsRequest<NewsOpmlExportResponse>("get", "/sources/opml/export", {
    signal,
    fallback: "导出 OPML 失败",
  });
}

export function fetchPulse(signal?: AbortSignal): Promise<NewsPulseSnapshot> {
  return newsRequest<NewsPulseSnapshot>("get", "/pulse", { signal, fallback: "获取 Agent 脉搏失败" });
}

async function readNdjsonStream<T>(
  response: Response,
  onEvent: (event: T) => void,
  signal: AbortSignal,
  fallbackError: string,
): Promise<void> {
  if (!response.ok) {
    const result = await response.json().catch(() => null) as { message?: unknown; data?: { code?: unknown } | null } | null;
    const message = typeof result?.message === "string" && result.message ? result.message : `${fallbackError}（${response.status}）`;
    throw new NewsApiError(message, response.status, envelopeErrorCode(result));
  }
  if (!response.body) {
    throw new NewsApiError("未收到事件流响应", 0, "");
  }
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let pending = "";
  try {
    while (true) {
      const { value, done } = await reader.read();
      pending += value ?? "";
      const lines = pending.split("\n");
      pending = done ? "" : (lines.pop() ?? "");
      for (const line of lines) {
        const trimmed = line.trim();
        if (!trimmed) continue;
        onEvent(JSON.parse(trimmed) as T);
      }
      if (done) break;
    }
    const trailing = pending.trim();
    if (trailing) {
      onEvent(JSON.parse(trailing) as T);
    }
  } catch (error) {
    if (signal.aborted) throw error;
    throw toNewsApiError(error, fallbackError);
  } finally {
    await reader.cancel().catch(() => {});
  }
}

export async function streamCommentary(
  itemId: string,
  body: NewsCommentaryRequest,
  onEvent: (event: NewsCommentaryEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  let response: Response;
  try {
    response = await fetch(clientApi.newsItemsCommentary.path.replace(":id", newsSegment(itemId)), {
      method: "POST",
      headers: buildNewsHeaders({
        "Content-Type": "application/json",
        Accept: "application/x-ndjson, application/json",
      }),
      body: JSON.stringify(body),
      signal,
    });
  } catch (error) {
    if (signal.aborted) throw error;
    throw toNewsApiError(error, "生成伴读内容失败");
  }
  await readNdjsonStream<NewsCommentaryEvent>(response, onEvent, signal, "伴读流请求失败");
}

export async function streamPulse(
  onEvent: (event: NewsPulseStreamEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  let response: Response;
  try {
    response = await fetch(`${newsApiBase}/pulse/stream`, {
      method: "GET",
      headers: buildNewsHeaders({
        Accept: "application/x-ndjson, application/json",
      }),
      signal,
    });
  } catch (error) {
    if (signal.aborted) throw error;
    throw toNewsApiError(error, "连接 Agent 脉搏流失败");
  }
  await readNdjsonStream<NewsPulseStreamEvent>(response, onEvent, signal, "Agent 脉搏流请求失败");
  if (!signal.aborted) {
    throw new NewsApiError("Agent 脉搏流连接已中断", 0, "");
  }
}
