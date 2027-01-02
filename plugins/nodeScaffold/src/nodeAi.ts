import { inject, onScopeDispose, ref, type Ref } from "vue";
import { useNodeId, useVueFlow } from "@vue-flow/core";
import { buildModelPricingRows, estimateMediaPrice, type MediaGenerationRequest, type MediaModel, type MediaModelPricing } from "@coda/media/types";
import { createMediaClient, createWorkspaceMediaTransport, createMusicClient, createWorkspaceMusicTransport } from "@coda/media/client";
import type { MusicGenerationRequest } from "@coda/media/types";
import { resolveModelChoice } from "@coda/contracts/modelCatalog";
import type { NodeOutput } from "./values";
import type { WorkspaceFiles } from "./workspaceFiles";

export type NodeModelPricing = MediaModelPricing;
export { buildModelPricingRows };
// 模型怎么分组、怎么命名、旧编号怎么对回条目，与宿主各处同一份；节点只经这里取用。
export { autoModels, createModelNamer, groupCaption, groupModels, isModelOffline, linkedAccountOf, modelGroupTitle, modelRatio, offlineModelHint, peerModels, resolveModelChoice } from "@coda/contracts/modelCatalog";
export type NodeAiModel = {
  providerLabel: string;
  modelId: string;
  label: string;
  protocol: "openai-completions" | "openai-responses" | "anthropic-messages";
  streaming?: boolean;
  toolCalls?: boolean;
  contextWindow?: number;
  maxOutputTokens?: number;
  reasoningLevels?: string[];
  category?: string;
  categoryOrder?: number;
  group?: string;
  groups?: string[];
  vendor?: string;
  pricing?: MediaModelPricing;
  customProviderId?: string;
  isPrimary?: boolean;
  upstreamModelId?: string;
  sourceId?: string;
  sourceTenant?: string;
  sourceLabel?: string;
  sourceAccount?: string;
  sourceModelLabel?: string;
};
export type NodeMediaModel = Omit<MediaModel, "mode"> & {
  mode?: (string | string[])[];
};

export function readNodeModelId(value: unknown): string {
  if (typeof value !== "string" || !value) return "";
  try {
    const legacy = JSON.parse(value) as unknown;
    if (Array.isArray(legacy) && legacy.length === 2 && legacy.every(item => typeof item === "string")) return legacy[1];
  } catch { /* 新配置是未加引号的模型 ID。 */ }
  return value;
}
export type NodeImageRequest = {
  directory: string;
  modelId: string;
  prompt: string;
  outputDirectory: string;
  images?: { path: string; mimeType: string }[];
  ratio?: string;
  size?: string;
};
export type NodeImageResult = { path: string; mimeType: string; mediaType: "image" };
export type NodeVideoRequest = Omit<MediaGenerationRequest, "size"> & { directory: string; outputDirectory: string };
export type NodeVideoResult = { path: string; mimeType: string; mediaType: "video" };
export type NodeMediaPriceRequest = (NodeImageRequest & { mediaType: "image" }) | (NodeVideoRequest & { mediaType: "video" }) | (NodeAudioRequest & { mediaType: "audio" });
export type NodeMediaPrice = { price: string; tips: string };
export type NodeAudioRequest = Pick<MediaGenerationRequest, "modelId" | "prompt" | "images" | "audios" | "duration" | "voice" | "speed" | "volume" | "pitch" | "language" | "format" | "sampleRate"> & { directory: string; outputDirectory: string };
export type NodeAudioResult = { path: string; mimeType: string; mediaType: "audio" };
export type NodeAiRequest = {
  modelId: string;
  prompt: string;
  systemPrompt?: string;
  directory?: string;
  references?: Extract<NodeOutput, { dataType: "STRING" | "IMAGE" | "VIDEO" | "FILE" }>[];
  tools?: NodeAiTool[];
  onEvent?: (event: NodeAiEvent) => void;
  signal?: AbortSignal;
  trackTask?: boolean;
};
export type NodeAiResult = {
  text: string;
  reasoning?: string;
};
export type NodeAiEvent = { type: "text" | "reasoning"; delta: string }
  | { type: "toolStart"; id: string; name: string; args: unknown }
  | { type: "toolEnd"; id: string; name: string; result: unknown; isError: boolean };
export type NodeAiTool = {
  name: string;
  description: string;
  parameters: Record<string, unknown>;
  execute(args: Record<string, unknown>, signal?: AbortSignal): unknown | Promise<unknown>;
};
export type NodeMusicAction = "config" | "connection/status" | "connection/start" | "connection/disconnect" | "uploads/create" | "uploads/content" | "uploads/status" | "uploads/remove" | "works" | "bilibili/resolve" | "bilibili/extract";
export type NodeMusicUpload = { name?: string; requestId: string; uploadId?: string; state: "unknown" | "awaiting_content" | "processing" | "ready" | "failed" | "deleted" | "expired"; bytes: number; mimeType?: string; durationMs?: number; expiresAt?: number; error?: string };
export type NodeMusicConnection = { configured: boolean; connected: boolean; expiresAt?: number };
export type NodeMusicWork = { taskId: string; clip: number; title: string; createdAt: number; expiresAt: number; duration?: number };
export type NodeAiRunInput = Pick<NodeAiRequest, "prompt" | "systemPrompt" | "references" | "tools" | "onEvent"> & {
  // 省略时为不在工程内的纯文本生成（如协作空间调研洞察报告）：只给主人页面，不能带 references。
  target?: NodeAiTarget;
  model: NodeAiModel;
};
export type NodeAiHost = {
  siteId(): "coda" | "siteA" | "siteB";
  run(input: NodeAiRunInput, signal: AbortSignal): Promise<NodeAiResult>;
  prepare(directory: string): Promise<{ projectId: string; siteId: "coda" | "siteA" | "siteB" }>;
};
export type NodeAiTarget = { directory: string; projectId: string; siteId: "coda" | "siteA" | "siteB" };
export type NodeAiHostFallback = {
  host: NodeAiHost;
  workspaceFiles: () => WorkspaceFiles;
  workspaceDirectory: () => string;
};

const aiHostFallbackKey = Symbol.for("coda.nodeAiHostFallback");
const aiHostFallbackContainer = globalThis as typeof globalThis & { [aiHostFallbackKey]?: NodeAiHostFallback };

export function setNodeAiHostFallback(fallback: NodeAiHostFallback) {
  aiHostFallbackContainer[aiHostFallbackKey] = fallback;
}

export type CanvasTaskState = "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
export type CanvasTaskItem = {
  id: string;
  requestId?: string;
  directory: string;
  nodeId?: string;
  nodeLabel?: string;
  mediaType: "image" | "video" | "audio" | "text";
  modelId: string;
  prompt: string;
  state: CanvasTaskState;
  error?: string;
  createdAt: number;
  updatedAt: number;
};

const canvasTasksKey = Symbol.for("coda.canvasTasks");
const canvasTasksStorageKey = "coda:canvasTasks";
const canvasTasksHost = globalThis as typeof globalThis & { [canvasTasksKey]?: Ref<CanvasTaskItem[]> };

function loadStoredCanvasTasks(): CanvasTaskItem[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const raw = JSON.parse(localStorage.getItem(canvasTasksStorageKey) ?? "null") as unknown;
    if (!Array.isArray(raw)) return [];
    return raw
      .filter((item): item is CanvasTaskItem =>
        !!item &&
        typeof item === "object" &&
        typeof (item as CanvasTaskItem).id === "string" &&
        typeof (item as CanvasTaskItem).mediaType === "string" &&
        typeof (item as CanvasTaskItem).createdAt === "number",
      )
      .map(item => ({
        ...item,
        state: item.state === "queued" || item.state === "running" ? "unknown" : item.state,
      }));
  } catch {
    return [];
  }
}

function saveStoredCanvasTasks(items: CanvasTaskItem[]) {
  if (typeof localStorage === "undefined") return;
  try {
    const serializable = items.slice(0, 1000);
    localStorage.setItem(canvasTasksStorageKey, JSON.stringify(serializable));
  } catch { /* 忽略存储配额异常。 */ }
}

const canvasTasks = canvasTasksHost[canvasTasksKey] ??= ref<CanvasTaskItem[]>(loadStoredCanvasTasks());

export function useCanvasTasks() {
  function clearFinishedTasks(directory?: string) {
    canvasTasks.value = canvasTasks.value.filter(task =>
      (directory && task.directory !== directory) || task.state === "queued" || task.state === "running",
    );
    saveStoredCanvasTasks(canvasTasks.value);
  }
  return { tasks: canvasTasks, clearFinishedTasks };
}

async function readResult<T>(response: Response): Promise<T> {
  const result = await response.json().catch(() => null);
  if (!response.ok || !result || result.code !== 200) throw new Error(result?.message || `AI 请求失败（HTTP ${response.status}）`);
  return result.data;
}

// ACT: 独立 UMD 各有模块作用域，共用宿主缓存；站点切换后失效，不按节点重复请求。
const modelCacheKey = Symbol.for("coda.nodeModels");
const modelCacheHost = globalThis as typeof globalThis & { [modelCacheKey]?: Map<string, Promise<unknown[]>> };
const modelCache = modelCacheHost[modelCacheKey] ??= new Map<string, Promise<unknown[]>>();

type MediaPriceCache = {
  prices: Map<string, { expires: number; value: Promise<NodeMediaPrice | null> }>;
  requestedAt: Map<string, number>;
};
const mediaPriceCacheKey = Symbol.for("coda.nodeMediaPrices");
const mediaPriceCacheHost = globalThis as typeof globalThis & { [mediaPriceCacheKey]?: MediaPriceCache };
const mediaPriceCache = mediaPriceCacheHost[mediaPriceCacheKey] ??= (() => {
  const cache: MediaPriceCache = { prices: new Map(), requestedAt: new Map() };
  if (typeof window !== "undefined") {
    const invalidate = () => cache.prices.clear();
    window.addEventListener("coda:cloud-site-changed", invalidate);
  }
  return cache;
})();

type LocalMediaClient = ReturnType<typeof createMediaClient<MediaGenerationRequest>>;
const mediaClientKey = Symbol.for("coda.mediaClient");
const mediaClientHost = globalThis as typeof globalThis & { [mediaClientKey]?: LocalMediaClient };
// ACT: 独立节点 UMD 共用媒体客户端和批量轮询，不按节点占用长连接。
const mediaClient = mediaClientHost[mediaClientKey] ??= createMediaClient(createWorkspaceMediaTransport());
const musicTransport = createWorkspaceMusicTransport();
const musicClient = createMusicClient(musicTransport);

export function invalidateNodeModels(type: "language" | "media") {
  if (type === "language") {
    modelCache.delete("/api/ai/models?siteId=coda");
    modelCache.delete("/api/ai/models?siteId=siteA");
    modelCache.delete("/api/ai/models?siteId=siteB");
  } else {
    modelCache.delete("/api/ai/media/models?siteId=coda");
    modelCache.delete("/api/ai/media/models?siteId=siteA");
    modelCache.delete("/api/ai/media/models?siteId=siteB");
  }
  if (type === "media") mediaPriceCache.prices.clear();
}

// 有关联站点没读到时，宿主先给手上有的。过一会儿重取，并让打开着的节点换上新列表。
function refetchLater(url: string) {
  const partial = modelCache.get(url);
  setTimeout(() => {
    // 缓存可能已被别处清掉或换新，打开着的节点手里仍是旧列表，所以都要通知。
    if (modelCache.get(url) === partial) modelCache.delete(url);
    window.dispatchEvent(new Event("coda:linked-models-ready"));
  }, 4000);
}

async function readModels<T>(url: string, signal: AbortSignal): Promise<T[]> {
  signal.throwIfAborted();
  let pending = modelCache.get(url);
  if (!pending) {
    const request = fetch(url, { cache: "no-store", headers: { "x-coda-desktop": "1", "x-coda-workspace": "1" } }).then(async response => {
      const models = await readResult<unknown[]>(response);
      if (response.headers.get("x-coda-linked-models") === "pending") refetchLater(url);
      return models;
    }).catch(error => {
      if (modelCache.get(url) === request) modelCache.delete(url);
      throw error;
    });
    pending = request;
    modelCache.set(url, request);
  }
  // 单个节点关闭只取消自己的等待，不能中断其他节点共用的请求。
  let cancel = () => {};
  try {
    const models = await Promise.race([
      pending,
      new Promise<never>((_resolve, reject) => {
        cancel = () => reject(signal.reason);
        signal.addEventListener("abort", cancel, { once: true });
      }),
    ]);
    signal.throwIfAborted();
    return modelCache.get(url) === pending ? models as T[] : readModels<T>(url, signal);
  } finally {
    signal.removeEventListener("abort", cancel);
  }
}

export function useNodeAi() {
  const controller = new AbortController();
  const injectedHost = inject<NodeAiHost | undefined>("nodeAiHost", undefined);
  const injectedCreateFiles = inject<(() => WorkspaceFiles) | undefined>("workspaceFiles", undefined);
  const injectedGetDirectory = inject<(() => string) | undefined>("workspaceDirectory", undefined);
  const resolveHost = () => injectedHost ?? aiHostFallbackContainer[aiHostFallbackKey]?.host;
  const resolveCreateFiles = () => injectedCreateFiles ?? aiHostFallbackContainer[aiHostFallbackKey]?.workspaceFiles;
  const resolveGetDirectory = () => injectedGetDirectory ?? aiHostFallbackContainer[aiHostFallbackKey]?.workspaceDirectory;
  let nodeId: string | undefined;
  let flow: ReturnType<typeof useVueFlow> | undefined;
  try {
    nodeId = useNodeId();
    flow = useVueFlow();
  } catch { /* 非工作台节点调用时忽略。 */ }
  onScopeDispose(() => controller.abort());
  const requestSignal = (signal?: AbortSignal) => signal ? AbortSignal.any([controller.signal, signal]) : controller.signal;

  function resolveNodeLabel() {
    if (!nodeId || !flow) return undefined;
    const node = flow.findNode(nodeId);
    const label = node?.data?.label ?? node?.label;
    return typeof label === "string" && label.trim() ? label.trim() : undefined;
  }

  function trackTask<T>(meta: { directory: string; mediaType: CanvasTaskItem["mediaType"]; modelId: string; prompt: string; requestId?: string; resolveErrorState?: (error: unknown, cancelled: boolean) => { state: CanvasTaskState; error: string } }, signal: AbortSignal | undefined, execute: (taskSignal: AbortSignal) => Promise<T>): Promise<T> {
    const taskSignal = requestSignal(signal);
    const now = Date.now();
    const id = meta.requestId ?? crypto.randomUUID();
    const updateItem = (patch: Partial<CanvasTaskItem>) => {
      canvasTasks.value = canvasTasks.value.map(entry => entry.id === id ? { ...entry, ...patch, updatedAt: Date.now() } : entry);
      saveStoredCanvasTasks(canvasTasks.value);
    };
    const run = () => execute(taskSignal).then(result => {
      updateItem({ state: "succeeded", error: undefined });
      return result;
    }, error => {
      const cancelled = taskSignal.aborted || (error instanceof Error && error.name === "AbortError");
      updateItem({
        ...(meta.resolveErrorState?.(error, cancelled) ?? {
          state: cancelled ? "cancelled" : "failed",
          error: cancelled ? "任务已取消" : error instanceof Error ? error.message : "任务失败",
        }),
      });
      throw error;
    });
    // 续查已有任务时沿用原记录，不新增一条。
    if (canvasTasks.value.some(entry => entry.id === id)) {
      updateItem({ state: "running", error: undefined });
      return run();
    }
    const item: CanvasTaskItem = {
      id,
      requestId: meta.requestId,
      directory: meta.directory,
      nodeId,
      nodeLabel: resolveNodeLabel(),
      mediaType: meta.mediaType,
      modelId: meta.modelId,
      prompt: meta.prompt.trim().slice(0, 4000),
      state: "running",
      createdAt: now,
      updatedAt: now,
    };
    canvasTasks.value = [item, ...canvasTasks.value].slice(0, 1000);
    saveStoredCanvasTasks(canvasTasks.value);
    return run();
  }

  function currentHost() {
    const host = resolveHost();
    if (!host) throw new Error("当前宿主未提供站点推理能力");
    return host;
  }
  async function getModels(signal?: AbortSignal, siteId = currentHost().siteId()) {
    return readModels<NodeAiModel>(`/api/ai/models?siteId=${siteId}`, requestSignal(signal));
  }
  async function prepare(directory?: string): Promise<NodeAiTarget> {
    const fixed = directory
      ?? (() => { try { return resolveGetDirectory()?.(); } catch { return undefined; } })()
      ?? (await resolveCreateFiles()?.().list())?.directory;
    if (!fixed) throw new Error("请先选择工作目录");
    return { directory: fixed, ...await currentHost().prepare(fixed) };
  }

  async function getMediaModels(signal?: AbortSignal) {
    return readModels<NodeMediaModel>(`/api/ai/media/models?siteId=${currentHost().siteId()}`, requestSignal(signal));
  }

  async function getMediaPrice(input: NodeMediaPriceRequest, signal?: AbortSignal): Promise<NodeMediaPrice | null> {
    const waitingSignal = requestSignal(signal);
    waitingSignal.throwIfAborted();
    const siteId = currentHost().siteId();
    const models = await getMediaModels(waitingSignal).catch(() => [] as NodeMediaModel[]);
    waitingSignal.throwIfAborted();
    const matchedModel = models.find(item => item.modelId === input.modelId && item.type === input.mediaType);
    if (matchedModel?.pricing) {
      const estimated = estimateMediaPrice(matchedModel.pricing, input.mediaType === "video" ? { duration: input.duration, resolution: input.resolution } : undefined);
      if (estimated) return estimated;
    }
    const now = Date.now();
    const { prices, requestedAt } = mediaPriceCache;
    for (const [key, entry] of prices) if (entry.expires <= now) prices.delete(key);
    for (const [key, time] of requestedAt) if (time + 2000 <= now) requestedAt.delete(key);
    const key = JSON.stringify({ ...input, siteId, outputDirectory: undefined });
    let entry = prices.get(key);
    if (!entry) {
      // ACT: 节流状态跨节点面板重建保留；每个节点最多每 2 秒发起一次新报价。
      const nodeKey = JSON.stringify([input.directory, input.outputDirectory, input.modelId]);
      const delay = (requestedAt.get(nodeKey) ?? 0) + 2000 - now;
      if (delay > 0) {
        let timer: ReturnType<typeof setTimeout> | undefined;
        let cancel = () => {};
        try {
          await new Promise<void>((resolve, reject) => {
            timer = setTimeout(resolve, delay);
            cancel = () => reject(waitingSignal.reason);
            waitingSignal.addEventListener("abort", cancel, { once: true });
          });
          return await getMediaPrice(input, signal);
        } finally {
          clearTimeout(timer);
          waitingSignal.removeEventListener("abort", cancel);
        }
      }
      requestedAt.set(nodeKey, now);
      if (requestedAt.size > 500) requestedAt.delete(requestedAt.keys().next().value!);
      if (prices.size >= 500) prices.delete(prices.keys().next().value!);
      const hasReferences = !!(input.images?.length || ("videos" in input && input.videos?.length) || ("audios" in input && input.audios?.length)
        || ("firstFrame" in input && input.firstFrame) || ("lastFrame" in input && input.lastFrame));
      const pending = { expires: Infinity, value: Promise.resolve<NodeMediaPrice | null>(null) };
      // ACT: 最多缓存 500 条 / 30 秒；参考文件没有前端修订号，只合并进行中的查询，避免同路径覆盖后复用旧价。
      pending.value = fetch("/api/ai/media/price", {
        method: "POST",
        headers: { "Content-Type": "application/json", "x-coda-desktop": "1", "x-coda-workspace": "1" },
        body: JSON.stringify({ ...input, siteId }),
        signal: AbortSignal.timeout(15000),
      }).then(readResult<NodeMediaPrice | null>).then(price => {
        if (price !== null && (!price || typeof price.price !== "string" || !price.price.trim() || typeof price.tips !== "string")) {
          throw new Error("价格响应格式不正确");
        }
        pending.expires = hasReferences ? 0 : Date.now() + 30000;
        return price;
      }).catch(error => {
        pending.expires = Date.now() + 5000;
        throw error;
      });
      prices.set(key, pending);
      entry = pending;
    }
    // 单个节点退出只取消自己的等待，共用请求继续为其他节点提供结果。
    let cancel = () => {};
    try {
      const price = await Promise.race([entry.value, new Promise<never>((_resolve, reject) => {
        cancel = () => reject(waitingSignal.reason);
        waitingSignal.addEventListener("abort", cancel, { once: true });
      })]);
      waitingSignal.throwIfAborted();
      return prices.get(key) === entry ? price : getMediaPrice(input, signal);
    } finally {
      waitingSignal.removeEventListener("abort", cancel);
    }
  }

  // 显式停止的任务标识；其余中止（节点卸载、切出画布）只停止跟踪，任务继续在服务端运行。
  const stoppedMedia = new Set<string>();
  function detachedErrorState(requestId: string) {
    return (error: unknown, cancelled: boolean): { state: CanvasTaskState; error: string } => {
      if (stoppedMedia.has(requestId)) return { state: "cancelled", error: "任务已取消" };
      if (cancelled) return { state: "unknown", error: "已停止跟踪，重新打开节点后自动继续查询" };
      if ((error as { resultUnknown?: boolean })?.resultUnknown) return { state: "unknown", error: error instanceof Error ? error.message : "结果待确认" };
      return { state: "failed", error: error instanceof Error ? error.message : "任务失败" };
    };
  }

  // 传入 requestId 时任务可续查：中止只停止跟踪，调用方保存 requestId 后可用 resumeMedia 取回结果。
  async function generateMedia<T extends "image" | "video" | "audio">(mediaType: T, input: NodeImageRequest | NodeVideoRequest | NodeAudioRequest, signal?: AbortSignal, requestId?: string) {
    return trackTask({
      directory: input.directory, mediaType, modelId: input.modelId, prompt: input.prompt, requestId,
      ...(requestId ? { resolveErrorState: detachedErrorState(requestId) } : {}),
    }, signal, async taskSignal => {
      await prepare(input.directory);
      const { directory, ...request } = input;
      return mediaClient.generate(directory, mediaType, request, taskSignal, requestId ? { taskId: requestId, detach: true } : {});
    });
  }

  function generateImage(input: NodeImageRequest, signal?: AbortSignal, requestId?: string) {
    return generateMedia("image", input, signal, requestId);
  }

  function generateVideo(input: NodeVideoRequest, signal?: AbortSignal, requestId?: string) {
    return generateMedia("video", input, signal, requestId);
  }

  function generateAudio(input: NodeAudioRequest, signal?: AbortSignal, requestId?: string) {
    return generateMedia("audio", input, signal, requestId);
  }

  function resumeMedia<T extends "image" | "video" | "audio">(mediaType: T, task: { directory: string; requestId: string; modelId: string; prompt: string }, signal?: AbortSignal) {
    return trackTask({ ...task, mediaType, resolveErrorState: detachedErrorState(task.requestId) }, signal,
      taskSignal => mediaClient.resume(task.directory, mediaType, task.requestId, taskSignal));
  }

  function cancelMedia(directory: string, requestId: string) {
    stoppedMedia.add(requestId);
    mediaClient.cancel(directory, requestId);
  }

  async function generateMusic(directory: string, request: MusicGenerationRequest, signal?: AbortSignal) {
    const { input } = request;
    return trackTask({
      directory, mediaType: "audio", modelId: input.modelId, requestId: request.requestId, prompt: input.title || input.prompt || input.lyrics || input.op,
      resolveErrorState(error, cancelled) {
        const err = error && typeof error === "object"
          ? (error as { data?: unknown; terminal?: unknown; recoveryAfter?: unknown; state?: unknown; taskId?: unknown })
          : undefined;
        const evidence = err?.data;
        const notCreated = !!evidence && typeof evidence === "object" && "taskNotCreated" in evidence && (evidence as { taskNotCreated?: unknown }).taskNotCreated === true;
        if (notCreated) return { state: "failed", error: error instanceof Error ? error.message : "任务失败" };
        if (err?.terminal === true && err.recoveryAfter !== true && err.taskId === request.requestId && (err.state === "failed" || err.state === "cancelled")) {
          return { state: err.state, error: error instanceof Error ? error.message : (err.state === "cancelled" ? "音乐任务已取消" : "任务失败") };
        }
        if (cancelled) return { state: "unknown", error: "已停止跟踪" };
        return { state: "unknown", error: error instanceof Error ? error.message : "结果待确认" };
      },
    }, signal, async taskSignal => {
      await prepare(directory);
      return musicClient.generate(directory, request, taskSignal);
    });
  }

  async function musicRequest<T>(directory: string, path: NodeMusicAction, input?: Record<string, unknown>, signal?: AbortSignal): Promise<T> {
    const siteId = currentHost().siteId();
    if (["uploads/create", "works", "bilibili/resolve", "bilibili/extract"].includes(path)) {
      const target = await prepare(directory);
      if (target.siteId !== siteId) throw new Error("工程站点与当前选中站点不一致");
    }
    const method = ["config", "connection/status", "works"].includes(path) ? "GET" : "POST";
    const query = method === "GET" ? `?${new URLSearchParams({ directory, siteId })}` : "";
    const headers = new Headers({ "Content-Type": "application/json", "x-coda-desktop": "1", "x-coda-workspace": "1" });
    if (path === "bilibili/extract") {
      const lease = sessionStorage.getItem("coda.leaseClientId");
      if (lease) headers.set("x-coda-lease", lease);
    }
    return readResult<T>(await fetch(`/api/ai/music/${path}${query}`, {
      method, headers,
      ...(method === "POST" ? { body: JSON.stringify({ ...input, directory, siteId }) } : {}), signal: requestSignal(signal),
    }));
  }

  function updateMusicTask(directory: string, taskId: string, state: CanvasTaskState, error?: string) {
    if (!canvasTasks.value.some(entry => entry.directory === directory && (entry.requestId === taskId || entry.id === taskId))) return;
    canvasTasks.value = canvasTasks.value.map(entry => entry.directory === directory && (entry.requestId === taskId || entry.id === taskId)
      ? { ...entry, state, error, updatedAt: Date.now() } : entry);
    saveStoredCanvasTasks(canvasTasks.value);
  }

  const musicTaskRevisions = new Map<string, number>();
  function nextMusicTaskRevision(directory: string, taskId: string) {
    const key = JSON.stringify([directory, taskId]);
    const revision = (musicTaskRevisions.get(key) ?? 0) + 1;
    musicTaskRevisions.set(key, revision);
    return () => musicTaskRevisions.get(key) === revision;
  }

  async function musicStatus(directory: string, taskId: string, signal?: AbortSignal) {
    const current = nextMusicTaskRevision(directory, taskId);
    const waitingSignal = requestSignal(signal);
    const status = await musicTransport.status(directory, taskId, waitingSignal);
    waitingSignal.throwIfAborted();
    const state: CanvasTaskState = status.state === "queued" || status.state === "running" || status.state === "succeeded" || status.state === "failed" || status.state === "cancelled" || status.state === "unknown"
      ? status.state : status.result ? status.result.code === 200 ? "succeeded" : "failed" : "running";
    if (current()) updateMusicTask(directory, taskId, state, status.result && status.result.code !== 200 ? status.result.message : undefined);
    return status;
  }

  async function recoverMusic(directory: string, taskId: string, signal?: AbortSignal) {
    const current = nextMusicTaskRevision(directory, taskId);
    const waitingSignal = requestSignal(signal);
    waitingSignal.throwIfAborted();
    try {
      const result = await musicClient.recover(directory, taskId, waitingSignal);
      if (current()) updateMusicTask(directory, taskId, waitingSignal.aborted ? "unknown" : "running", waitingSignal.aborted ? "已停止跟踪，请查询原任务" : undefined);
      return result;
    } catch (error) {
      if (current()) updateMusicTask(directory, taskId, "unknown", "音乐任务恢复结果待确认，请查询原任务");
      throw error;
    }
  }

  function musicTrackingUnavailable(directory: string, taskId: string, message: string) {
    nextMusicTaskRevision(directory, taskId);
    updateMusicTask(directory, taskId, "unknown", message);
  }

  async function stopMusic(directory: string, taskId: string, signal?: AbortSignal) {
    const current = nextMusicTaskRevision(directory, taskId);
    await createWorkspaceMediaTransport().cancel(directory, [taskId], requestSignal(signal));
    if (current()) updateMusicTask(directory, taskId, "unknown", "已停止跟踪");
  }

  async function generate(input: NodeAiRequest): Promise<NodeAiResult> {
    const fallbackDirectory = input.directory ?? (() => { try { return resolveGetDirectory()?.() ?? ""; } catch { return ""; } })();
    const runGenerate = async (taskSignal: AbortSignal) => {
      const callSignal = input.tools?.length ? AbortSignal.any([taskSignal, AbortSignal.timeout(600000)]) : taskSignal;
      const { modelId, prompt } = input;
      if (!prompt.trim()) throw new Error("请输入提示词");
      const definitions = input.tools ?? [];
      if (new Set(definitions.map(tool => tool.name)).size !== definitions.length) throw new Error("工具名称不能重复");
      const target = await prepare(input.directory);
      const selected = resolveModelChoice(modelId, await getModels(callSignal, target.siteId));
      if (!selected) throw new Error("所选模型不存在，请重新选择");
      return currentHost().run({
        prompt: input.prompt, systemPrompt: input.systemPrompt, references: input.references,
        // 这份列表可能是旧的：编号照原样交给宿主，由它按最新目录对回，免得按别的分组计费。
        tools: input.tools, onEvent: input.onEvent, target, model: { ...selected, modelId },
      }, callSignal);
    };
    if (input.trackTask === false) return runGenerate(requestSignal(input.signal));
    return trackTask({ directory: fallbackDirectory, mediaType: "text", modelId: input.modelId, prompt: input.prompt }, input.signal, runGenerate);
  }

  return { getModels, getMediaModels, getMediaPrice, generateImage, generateVideo, generateAudio, resumeMedia, cancelMedia, generateMusic, musicRequest, musicStatus, recoverMusic, musicTrackingUnavailable, stopMusic, generate };
}
