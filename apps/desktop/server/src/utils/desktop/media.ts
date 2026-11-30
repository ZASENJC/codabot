import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { lstat, mkdir, open, readFile, realpath, unlink, writeAtomic } from "@coda/file";
import { maxMediaSize } from "@coda/media/assets";
import { createMediaGenerator } from "@coda/media/generation";
import { fetchPublicFile } from "@/utils/workspace/download";
import type { GeneratedMedia, MediaGenerationRequest, MediaModel, MediaOutput, MediaReference, MediaStorage, MediaType, MusicGenerationRequest, MusicTaskPayload } from "@coda/media/types";
import { musicInputSchema, resolveMusicVariant } from "@coda/music";
import type { AudioRequest, ImageRequest, VideoRequest } from "@coda/providers";
import { resolveModelVendor, type MediaVendorFamily } from "@coda/providers/compat";
import { createNewApiMediaProvider, validateNewApiMediaRequest, type NewApiMediaModel } from "@coda/providers/media/newApi";
import type { TenantId } from "@coda/identity/types";
import { z } from "zod";
import { translateMessage } from "@/lib/i18n";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import type { ManifestAsset } from "@coda/contracts/projectManifest";
import { error, errorFromCause, success } from "@/lib/responseFormat";
import { createCloudModelCatalog } from "@/utils/modelCatalog";
import * as desktopAccount from "@/utils/desktop/account";
import { accountEpochHeader, accountTenantHeader } from "@/utils/desktop/accountVaultAuthority";
import { desktopProjectSession, generatedAssetPath, readDesktopManifestAllowOffline, writeDesktopManifest } from "@/utils/desktop/manifest";
import * as desktopProviders from "@/utils/desktop/providers";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";
import { readReference } from "@/utils/media/storage";
import { isNativeMediaManaged } from "@/utils/desktop/mediaAuthority";
import { createMusicCatalog } from "@/utils/music/catalog";
import { resolveWorkspacePath, withWorkspaceFileLock } from "@/utils/workspace/files";

export type DesktopMediaRequest = MediaGenerationRequest;
type MediaTaskResult = { code: number; data: GeneratedMedia[] | null; message: string };
type MediaTaskStatus = { taskId: string; state?: string; result?: MediaTaskResult };
type MusicTaskStatus = { taskId: string; state?: string; result?: { code: number; data: MusicTaskPayload | null; message: string } };
type DesktopProject = Awaited<ReturnType<typeof readDesktopManifestAllowOffline>>;

type LocalDesktopTask = {
  id: string;
  requestId: string;
  projectId: string;
  siteId: TenantId;
  userId?: string;
  directory: string;
  mediaType: MediaType;
  kind?: "music";
  modelId: string;
  customProviderId?: string;
  prompt?: string;
  request?: MediaGenerationRequest | MusicGenerationRequest;
  model?: MediaModel;
  upstreamTaskId?: string;
  state: "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
  result?: MediaTaskResult | MusicTaskStatus["result"];
  createdAt: number;
  updatedAt: number;
};

const activeLocalTasks = new Map<string, { directory: string; controller: AbortController; done: Promise<void> }>();
// 本进程正在提交或执行的媒体任务数；手机原生壳据此决定是否保持前台服务。
export function countActiveMediaTasks() {
  return activeLocalTasks.size;
}
// 状态轮询触发的自动恢复按任务退避，避免产物持续不可下载时每次轮询都重查网关并重下载。
// ACT: 仅进程内记录、固定 30 秒间隔；如需跨重启或指数退避，再落盘到任务记录。
const autoRecoveryCooldownMs = 30_000;
const lastAutoRecoveryAt = new Map<string, number>();
const localTasksByWorkspace = new Map<string, Map<string, LocalDesktopTask>>();
const pendingMusicSubmissions = new Set<string>();
const taskKey = (directory: string, requestId: string) => JSON.stringify([directory, requestId]);

function createDesktopCatalog() {
  return createCloudModelCatalog({
    ...process.env,
    CODA_SSO_ORIGIN: desktopAccount.ssoOrigin(),
  });
}

const desktopMusicCatalog = createMusicCatalog({
  configured: () => false,
  status: async () => ({ configured: false, connected: false }),
  publicRequest: async () => new Response(null, { status: 404 }),
});

function catalogModel(model: MediaModel): NewApiMediaModel {
  if (!model.protocol) throw Object.assign(new Error("所选媒体模型缺少站点协议声明"), { status: 400 });
  return { ...model, protocol: model.protocol } as NewApiMediaModel;
}

function providerRequest(mediaType: MediaType, request: MediaGenerationRequest) {
  return { ...request, model: request.modelId, ...(mediaType === "audio" ? { text: request.prompt } : {}) } as ImageRequest | VideoRequest | AudioRequest;
}

const musicRecordSchema = z.strictObject({
  version: z.literal(1), requestId: z.uuid(), state: z.enum(["submitting", "queued", "running", "succeeded", "failed", "unknown", "cancelled", "stopped", "recovering"]), input: musicInputSchema,
  taskNotCreated: z.literal(true).optional(), failureCode: z.number().int().min(400).max(599).optional(), failureMessage: z.string().max(2000).optional(),
});
type MusicRecordState = z.infer<typeof musicRecordSchema>["state"];

function conflict(message: string): never {
  throw Object.assign(new Error(message), { status: 409 });
}

async function regularFile(path: string) {
  const info = await lstat(path).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return null; throw error; });
  if (!info) return null;
  if (!info.isFile() || info.isSymbolicLink()) throw Object.assign(new Error("生成素材或下载凭据必须是普通文件"), { status: 403 });
  return info;
}

async function localTasksPath(directory: string, create: boolean) {
  if (create) {
    const folder = await resolveWorkspacePath(directory, ".coda", true);
    await mkdir(folder.path, { recursive: true });
    await resolveWorkspacePath(directory, ".coda");
  }
  return (await resolveWorkspacePath(directory, ".coda/tasks.json", true)).path;
}

// 桌面端由 Rust 原生 MediaTaskEngine 独占 `.coda/tasks.json` 写权，此 Bun 引擎仅保留给 Android。
function assertBunMediaAllowed() {
  if (isNativeMediaManaged()) {
    throw Object.assign(new Error("桌面媒体任务已由原生引擎接管，禁止经 Bun 读写任务记录"), { status: 503 });
  }
}

async function loadWorkspaceTasks(directory: string): Promise<Map<string, LocalDesktopTask>> {
  assertBunMediaAllowed();
  const key = await realpath(directory).catch(() => directory);
  let map = localTasksByWorkspace.get(key);
  if (map) return map;
  const pending = workspaceTaskLoads.get(key);
  if (pending) return pending;
  const loading = readWorkspaceTasks(key);
  workspaceTaskLoads.set(key, loading);
  try { return await loading; }
  finally { workspaceTaskLoads.delete(key); }
}

const workspaceTaskLoads = new Map<string, Promise<Map<string, LocalDesktopTask>>>();
async function readWorkspaceTasks(key: string): Promise<Map<string, LocalDesktopTask>> {
  const map = new Map<string, LocalDesktopTask>();
  const path = await localTasksPath(key, false).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return; throw error; });
  if (path && await regularFile(path)) {
    let parsed: unknown;
    try { parsed = JSON.parse(await readFile(path, "utf8")); }
    catch (cause) { throw Object.assign(new Error("媒体任务记录无法读取，已保留原文件"), { status: 409, cause }); }
    if (!Array.isArray(parsed)) throw Object.assign(new Error("媒体任务记录格式无效，已保留原文件"), { status: 409 });
    for (const item of parsed as LocalDesktopTask[]) {
      if (!item || !z.uuid().safeParse(item.requestId).success || map.has(item.requestId) || !["queued", "running", "succeeded", "failed", "cancelled", "unknown"].includes(item.state)) {
        throw Object.assign(new Error("媒体任务记录格式无效，已保留原文件"), { status: 409 });
      }
      const state = item.state === "running" || item.state === "queued" ? "unknown" : item.state;
      map.set(item.requestId, { ...item, directory: key, state });
    }
  }
  localTasksByWorkspace.set(key, map);
  return map;
}

const workspaceTaskSaves = new Map<string, Promise<void>>();
async function saveWorkspaceTasks(directory: string) {
  assertBunMediaAllowed();
  const key = await realpath(directory).catch(() => directory);
  const map = localTasksByWorkspace.get(key);
  if (!map) return;
  const previous = workspaceTaskSaves.get(key) ?? Promise.resolve();
  const saving = previous.catch(() => {}).then(async () => {
    const path = await localTasksPath(key, true);
    await withWorkspaceFileLock([path], async () => {
      const entries = [...map.values()].sort((left, right) => right.createdAt - left.createdAt);
      await writeAtomic(path, JSON.stringify(entries), { mode: 0o600 });
    });
  });
  workspaceTaskSaves.set(key, saving);
  try { await saving; }
  finally { if (workspaceTaskSaves.get(key) === saving) workspaceTaskSaves.delete(key); }
}

function createDesktopWorkspaceStorage(directory: string, project: DesktopProject): MediaStorage {
  return {
    async read(reference: MediaReference, mediaType: MediaType, signal?: AbortSignal) {
      const normalized = reference.path.replaceAll("\\", "/");
      const current = await readDesktopManifestAllowOffline(directory, project.projectId).catch(() => project);
      const existing = current.manifest.assets.find(item => item.id === reference.path || item.path === normalized);
      const targetPath = existing ? existing.path : reference.path;
      const targetMime = existing ? existing.mimeType : reference.mimeType;
      return readReference(directory, { path: targetPath, mimeType: targetMime }, mediaType, signal);
    },
    async createOutput(_target: string, signal?: AbortSignal): Promise<MediaOutput> {
      signal?.throwIfAborted();
      const generatedDirectory = await resolveWorkspacePath(directory, "assets/generated", true);
      await mkdir(generatedDirectory.path, { recursive: true });
      const saved: { id: string; filePath: string }[] = [];
      return {
        async save(decoded, saveSignal) {
          saveSignal?.throwIfAborted();
          const assetId = randomUUID();
          const relativePath = generatedAssetPath(assetId, decoded.mimeType);
          const target = await resolveWorkspacePath(directory, relativePath, true);
          const manifestTarget = await resolveWorkspacePath(directory, ".coda.json");
          return await withWorkspaceFileLock([target.path, manifestTarget.path], async () => {
            const current = await readDesktopManifestAllowOffline(directory, project.projectId);
            if (project.origin === "cloud" && current.boundSiteId !== project.boundSiteId) conflict("生成期间工程站点绑定发生变化");
            await writeAtomic(target.path, decoded.bytes, { exclusive: true, mode: 0o644 });
            saved.push({ id: assetId, filePath: target.path });
            const entry: ManifestAsset = {
              id: assetId,
              path: relativePath,
              name: `${assetId}.${decoded.extension}`,
              mimeType: decoded.mimeType,
              size: decoded.bytes.byteLength,
              kind: "generated",
              state: "ready",
              complete: true,
            };
            const assets = [...current.manifest.assets.filter(item => item.id !== assetId), entry];
            await writeDesktopManifest(manifestTarget.path, { ...current.manifest, assets });
            project.manifest = { ...current.manifest, assets };
            return { path: relativePath, mimeType: decoded.mimeType, mediaType: decoded.mediaType };
          });
        },
        async rollback() {
          if (!saved.length) return;
          const manifestTarget = await resolveWorkspacePath(directory, ".coda.json").catch(() => null);
          const lockPaths = [...saved.map(item => item.filePath), ...(manifestTarget ? [manifestTarget.path] : [])];
          await withWorkspaceFileLock(lockPaths, async () => {
            for (const item of saved) await unlink(item.filePath).catch(() => {});
            if (manifestTarget) {
              const current = await readDesktopManifestAllowOffline(directory, project.projectId).catch(() => null);
              if (current) {
                const removedIds = new Set(saved.map(item => item.id));
                const assets = current.manifest.assets.filter(item => !removedIds.has(item.id));
                await writeDesktopManifest(manifestTarget.path, { ...current.manifest, assets }).catch(() => {});
              }
            }
          });
        },
      };
    },
  };
}

async function musicRecordPath(directory: string, requestId: string, create: boolean) {
  z.uuid().parse(requestId);
  if (create) {
    const folder = await resolveWorkspacePath(directory, ".coda/music", true);
    await mkdir(folder.path, { recursive: true });
    await resolveWorkspacePath(directory, ".coda/music");
  }
  return (await resolveWorkspacePath(directory, `.coda/music/${requestId}.json`, true)).path;
}

async function readMusicRecord(path: string, requestId: string) {
  if (!await regularFile(path)) return null;
  try {
    const record = musicRecordSchema.parse(JSON.parse(await readFile(path, "utf8")));
    if (record.requestId !== requestId) throw new Error("请求标识不匹配");
    return record;
  } catch (cause) { throw Object.assign(new Error("音乐任务记录无效，已保留原文件"), { status: 409, cause }); }
}

async function persistMusicSubmission(directory: string, request: MusicGenerationRequest) {
  const input = musicInputSchema.parse(request.input);
  const path = await musicRecordPath(directory, request.requestId, true);
  await withWorkspaceFileLock([path], async () => {
    const previous = await readMusicRecord(path, request.requestId);
    if (previous) conflict("音乐请求标识已有本地记录，请查询原任务");
    const record = { version: 1 as const, requestId: request.requestId, state: "submitting" as const, input };
    await writeAtomic(path, JSON.stringify(record), { exclusive: true, mode: 0o600 });
    const saved = await readMusicRecord(path, request.requestId);
    if (!saved || saved.state !== "submitting" || JSON.stringify(saved.input) !== JSON.stringify(input)) conflict("音乐任务记录回读不一致");
  });
}

async function updateMusicRecord(directory: string, requestId: string, state: MusicRecordState, failure?: { code: number; message: string }) {
  const path = await musicRecordPath(directory, requestId, false);
  await withWorkspaceFileLock([path], async () => {
    const record = await readMusicRecord(path, requestId);
    if (!record) return;
    if (record.taskNotCreated && !failure) return;
    await writeAtomic(path, JSON.stringify({ ...record, state, ...(failure ? { taskNotCreated: true, failureCode: failure.code, failureMessage: failure.message } : {}) }), { mode: 0o600 });
  });
}

// 网关不可用（未登录、断网、故障）时仍返回自定义模型；接力连接仅允许使用当前登录账号的模型。
async function desktopMediaCatalog(project: Pick<DesktopProject, "origin" | "siteId" | "boundSiteId" | "userId"> | undefined, siteId?: TenantId, signal?: AbortSignal, fresh = false) {
  const customModels = isCloudRelayActive() ? [] : await desktopProviders.listEnabledCustomMediaModels();
  if (project?.origin === "cloud" && (!project.boundSiteId || !project.userId)) {
    return { models: customModels, gatewayError: Object.assign(new Error("工程尚未完成站点绑定，不能进行联网生产"), { status: 409 }) };
  }
  try {
    const { session, modelIds, modelMetadata } = await desktopAccount.listGatewayModels(project?.origin === "cloud" ? project.siteId : siteId, signal, fresh);
    const existing = createDesktopCatalog().media(session.profile.issuer, modelIds, modelMetadata);
    return { models: [...desktopMusicCatalog.project(existing, null).models, ...customModels] };
  } catch (cause) {
    if (signal?.aborted) throw cause;
    return { gatewayError: cause, models: customModels };
  }
}

// fresh 供页面目录接口跳过 30 秒短缓存，SSO 后台换绑分组渠道后热刷新即可生效。
export async function listDesktopMediaModels(siteId?: TenantId, signal?: AbortSignal, fresh = false): Promise<MediaModel[]> {
  return (await desktopMediaCatalog(undefined, siteId, signal, fresh)).models;
}

// 自定义模型的目录标识换回上游模型 ID 后再交给供应商。
function upstreamCustomModel(resolved: NonNullable<Awaited<ReturnType<typeof desktopProviders.resolveCustomMediaModel>>>): MediaModel {
  const { music } = resolved.model;
  return { ...resolved.model, modelId: resolved.upstreamModelId, ...(music ? { music: { ...music, modelId: resolved.upstreamModelId } } : {}) };
}

function upstreamRequest<T extends MediaGenerationRequest | MusicGenerationRequest>(request: T, modelId: string): T {
  return "kind" in request ? { ...request, input: { ...request.input, modelId } } : { ...request, modelId };
}

// 模型 API 可使用本机自定义 baseURL；返回的 URL 产物一律走公网 HTTPS、固定已校验 IP 且禁止重定向的下载通道。
async function fetchDesktopMediaAsset(input: string | URL | Request, init?: RequestInit): Promise<Response> {
  const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  const callerSignal = init?.signal ?? (input instanceof Request ? input.signal : undefined);
  const timeout = AbortSignal.timeout(120000);
  const signal = callerSignal ? AbortSignal.any([callerSignal, timeout]) : timeout;
  return fetchPublicFile(rawUrl, { signal });
}

// 先按所选模型确定路由：自定义模型只查本机配置，不需要账号会话也不请求网关；网关模型才要求当前登录账号；接力连接严禁使用自定义供应商模型。
async function selectDesktopMediaModel(project: DesktopProject, modelId: string, mediaType: MediaType, signal?: AbortSignal) {
  if (parseCustomModelKey(modelId)) {
    if (isCloudRelayActive()) {
      throw Object.assign(new Error("接力连接仅可使用当前登录账号有权限的模型"), { status: 403 });
    }
    const resolved = await desktopProviders.resolveCustomMediaModel(modelId, mediaType);
    if (!resolved) throw Object.assign(new Error("所选自定义供应商已停用或模型已移除，请重新选择"), { status: 409 });
    return { model: upstreamCustomModel(resolved), customProviderId: resolved.providerId, session: null };
  }
  const catalog = await desktopMediaCatalog(project, undefined, signal);
  const model = catalog.models.find(item => item.modelId === modelId && item.type === mediaType);
  if (!model) {
    const status = (catalog.gatewayError as { status?: number } | undefined)?.status;
    if (status === 401) throw Object.assign(new Error("尚未登录账号，请登录后使用账号模型，或改选自定义供应商模型"), { status: 401 });
    if (catalog.gatewayError) throw catalog.gatewayError;
    throw Object.assign(new Error("所选媒体模型未开放"), { status: 400 });
  }
  const session = await desktopProjectSession(project);
  if (!session) throw Object.assign(new Error("尚未登录账号"), { status: 401 });
  return { model, customProviderId: undefined, session };
}

function startLocalTaskExecution(
  directory: string,
  project: DesktopProject,
  task: LocalDesktopTask,
  model: MediaModel,
  request: MediaGenerationRequest | MusicGenerationRequest,
  recovery = false,
  reserved?: { directory: string; controller: AbortController; done: Promise<void> },
) {
  const key = taskKey(directory, task.requestId);
  if (reserved) {
    if (activeLocalTasks.get(key) !== reserved) throw Object.assign(new Error("任务正在处理中，请稍后再查询"), { status: 409 });
  } else {
    if (activeLocalTasks.has(key)) throw Object.assign(new Error("任务正在处理中，请稍后再查询"), { status: 409 });
  }
  const controller = reserved?.controller ?? new AbortController();
  const entry = reserved ?? { directory, controller, done: Promise.resolve() };
  activeLocalTasks.set(key, entry);
  const run = (async () => {
    try {
      controller.signal.throwIfAborted();
      const customProviderId = task.customProviderId ?? (model as { customProviderId?: string }).customProviderId;
      const useCustomProvider = Boolean(customProviderId);
      if (useCustomProvider && isCloudRelayActive()) {
        throw Object.assign(new Error("接力连接仅可使用当前登录账号有权限的模型"), { status: 403, upstreamTerminal: true });
      }
      const session = useCustomProvider ? null : await desktopProjectSession(project);
      const customMedia = useCustomProvider
        ? await desktopProviders.resolveCustomMediaModel(model.modelId, task.mediaType, customProviderId)
        : null;
      if (useCustomProvider) {
        if (!customMedia) {
          throw Object.assign(new Error("原自定义供应商已停用或模型已移除，无法执行该媒体任务"), { status: 409, upstreamTerminal: true });
        }
        if (recovery && !task.upstreamTaskId) {
          throw Object.assign(new Error("自定义供应商异步任务未记录上游任务标识，结果待确认，请勿重复提交"), { status: 409 });
        }
      } else {
        if (!session) throw Object.assign(new Error("尚未登录账号"), { status: 401 });
        // 网关任务归属提交时的账号；旧记录没有 userId 时以提交时的清单绑定为准。
        const expectedUserId = task.userId ?? project.userId;
        if (!expectedUserId || task.projectId !== project.projectId || task.siteId !== session.tenant || expectedUserId !== session.userId) {
          throw Object.assign(new Error("该任务由其他账号提交，请切回原账号后查询"), { status: 409 });
        }
      }
      const runModel = customMedia ? upstreamCustomModel(customMedia) : model;
      const runRequest = customMedia ? upstreamRequest(request, customMedia.upstreamModelId) : request;
      const compatModel = catalogModel(runModel);
      const currentSession = async () => {
        const current = await desktopAccount.siteSession(session?.tenant ?? project.siteId);
        if (!session || current.userId !== session.userId || current.tenant !== session.tenant
          || current.profile.issuer !== session.profile.issuer || current.credentials.sessionId !== session.credentials.sessionId) {
          throw Object.assign(new Error("提交任务的账号已切换，请切回原账号后查询"), { status: 409 });
        }
        return current;
      };
      if (!useCustomProvider && recovery && task.mediaType === "video" && !task.upstreamTaskId) {
        if (task.kind === "music" || "kind" in request || request.modelId !== task.modelId || model.modelId !== task.modelId || model.type !== "video") {
          throw Object.assign(new Error("原视频任务记录不匹配"), { status: 409 });
        }
        const activeSession = await currentSession();
        const taskId = await desktopAccount.gatewayVideoRequest(activeSession, task.requestId, task.modelId, controller.signal);
        controller.signal.throwIfAborted();
        await currentSession();
        const currentProject = await readDesktopManifestAllowOffline(directory, task.projectId);
        if (currentProject.origin === "cloud" && (currentProject.siteId !== task.siteId || currentProject.manifest.userId !== activeSession.userId)) {
          throw Object.assign(new Error("工程绑定的账号已切换，请切回原账号"), { status: 409 });
        }
        controller.signal.throwIfAborted();
        if (!taskId) throw Object.assign(new Error("原视频任务是否已创建尚未确认，请勿重复提交"), { status: 409 });
        task.upstreamTaskId = taskId;
        task.updatedAt = Date.now();
        await saveWorkspaceTasks(directory);
        controller.signal.throwIfAborted();
        await currentSession();
      }
      const vendor = resolveModelVendor(runModel.modelId, task.mediaType, runModel.protocol, runModel.vendor as MediaVendorFamily | undefined);
      const musicTask = task.kind === "music" || (task.mediaType === "audio" && vendor !== "seedAudio" && runModel.protocol === "newApiMusicAsync");
      const isAsyncTask = () => !useCustomProvider && (musicTask || task.mediaType === "video" || (task.mediaType === "audio" && vendor === "seedAudio" && !!task.upstreamTaskId));
      const fetchAsset: typeof fetch = Object.assign(async (input: string | URL | Request, init?: RequestInit) => {
        if (!isAsyncTask()) {
          if (!useCustomProvider) await currentSession();
          const response = await fetchDesktopMediaAsset(input, init);
          if (!useCustomProvider) {
            try { await currentSession(); }
            catch (cause) { await response.body?.cancel().catch(() => {}); throw cause; }
          }
          return response;
        }
        const current = await currentSession();
        const policy = await desktopAccount.gatewayDownloadPolicy(current, task.requestId, controller.signal);
        const expectedType = musicTask ? "music" : task.mediaType;
        if (policy.mediaType !== expectedType || !task.upstreamTaskId || policy.taskId !== task.upstreamTaskId) {
          throw Object.assign(new Error("生成素材下载策略与任务不匹配"), { status: 502 });
        }
        await currentSession();
        try {
          const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
          if (!policy.origins.includes(url.origin)) {
            throw Object.assign(new Error("生成素材下载来源未获允许，请联系管理员"), { status: 403 });
          }
          const response = await fetchDesktopMediaAsset(input, init);
          try { await currentSession(); }
          catch (cause) { await response.body?.cancel().catch(() => {}); throw cause; }
          return response;
        } catch (cause) {
          const status = (cause as { status?: number })?.status;
          if (status === 409) throw cause;
          // 只记录主机与原因，下载地址的查询参数是访问凭据，不进入日志或提示。
          const host = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url).host;
          const reason = cause instanceof Error ? cause.message.slice(0, 200) : String(cause);
          console.warn(`生成素材下载失败：${host}`, { status, code: (cause as { code?: unknown })?.code, reason });
          throw Object.assign(new Error(`生成素材下载失败（${host}：${reason}），请检查网络后查询原任务`), { status: status === 403 ? 403 : 503, cause });
        }
      }, fetch);
      const gatewayFetch: typeof fetch | undefined = !useCustomProvider && session?.viaAccountVaultProxy
        ? Object.assign(async (input: string | URL | Request, init?: RequestInit) => {
            const active = await currentSession();
            if (!active.viaAccountVaultProxy || !active.gatewayProxyBaseUrl) {
              throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
            }
            const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
            const parsed = new URL(rawUrl);
            if (parsed.origin !== desktopAccount.gatewayOrigin()) {
              throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
            }
            const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
            headers.set(accountTenantHeader, active.tenant);
            if (active.accountEpoch !== undefined) {
              headers.set(accountEpochHeader, String(active.accountEpoch));
            }
            return fetch(`${active.gatewayProxyBaseUrl}${parsed.pathname}${parsed.search}`, { ...init, headers });
          }, fetch)
        : undefined;
      const provider = useCustomProvider && customMedia
        ? createNewApiMediaProvider({
            origin: customMedia.baseUrl,
            model: compatModel,
            gateway: false,
            requestId: task.requestId,
            signal: controller.signal,
            authorize: async () => ({ apiKey: customMedia.apiKey }),
            reportTask: async (upstreamTaskId: string) => {
              task.upstreamTaskId = upstreamTaskId;
              task.updatedAt = Date.now();
              await saveWorkspaceTasks(directory);
            },
            outputSizeLimit: maxMediaSize,
            compat: {
              baseUrl: customMedia.baseUrl,
              apiKey: customMedia.apiKey,
              endpointStyle: "auto",
              vendor: runModel.vendor as MediaVendorFamily | undefined,
            },
          })
        : createNewApiMediaProvider({
            origin: desktopAccount.gatewayOrigin(),
            model: compatModel,
            gateway: true,
            requestId: task.requestId,
            signal: controller.signal,
            authorize: async () => ({ apiKey: (await currentSession()).credentials.accessToken }),
            ...(gatewayFetch ? { fetchRequest: gatewayFetch } : {}),
            reportTask: async (upstreamTaskId: string) => {
              task.upstreamTaskId = upstreamTaskId;
              task.updatedAt = Date.now();
              await saveWorkspaceTasks(directory);
            },
            outputSizeLimit: maxMediaSize,
            compat: {
              vendor: model.vendor as MediaVendorFamily | undefined,
              endpointStyle: "unified",
            },
          });
      const workspaceStorage = createDesktopWorkspaceStorage(directory, project);
      const storage: MediaStorage = {
        ...workspaceStorage,
        async createOutput(target, signal) {
          const output = await workspaceStorage.createOutput(target, signal);
          return {
            ...output,
            async save(decoded, saveSignal) {
              if (isAsyncTask()) await currentSession();
              const saved = await output.save(decoded, saveSignal);
              if (isAsyncTask()) await currentSession();
              return saved;
            },
          };
        },
      };
      const generator = createMediaGenerator({
        loadProvider: async () => recovery ? {
          ...provider,
          generateVideo: () => provider.recoverVideo(task.upstreamTaskId!),
          generateAudio: () => provider.recoverAudio(task.upstreamTaskId!),
        } : provider,
        storage,
        translateMessage,
        fetchAsset,
        outputSizeLimit: maxMediaSize,
      });
      if ("kind" in runRequest) {
        const payload = recovery
          ? await generator.generateMusic(
              runRequest,
              {
                ...provider,
                generateMusic: () =>
                  provider.recoverMusic(task.upstreamTaskId ? { taskId: task.upstreamTaskId } : { requestId: task.requestId }),
              },
              controller.signal,
            )
          : await generator.generateMusic(runRequest, provider, controller.signal);
        task.state = "succeeded";
        task.result = success(payload);
        task.updatedAt = Date.now();
        await updateMusicRecord(directory, task.requestId, "succeeded");
      } else {
        const recoveryRequest = recovery && task.mediaType === "video"
          ? { ...runRequest, images: undefined, videos: undefined, audios: undefined, firstFrame: undefined, lastFrame: undefined }
          : runRequest;
        const files = await generator.generate(task.mediaType, recoveryRequest, controller.signal);
        task.state = "succeeded";
        task.result = success(files);
        task.updatedAt = Date.now();
      }
    } catch (cause) {
      try {
        if (controller.signal.aborted) {
          task.state = "unknown";
          task.result = error<GeneratedMedia[]>("任务已取消，结果待确认，请勿重复提交", null, 499);
          if (task.kind === "music") await updateMusicRecord(directory, task.requestId, "stopped");
        } else {
          const detail = cause as { upstreamTerminal?: boolean; upstreamRejected?: boolean; submissionOutcome?: string; noCharge?: boolean };
          const rejected = detail.upstreamTerminal || detail.upstreamRejected || detail.submissionOutcome === "rejected";
          task.state = rejected ? "failed" : "unknown";
          task.result = { ...errorFromCause(cause), data: null };
          if (task.kind === "music") {
            const failure = errorFromCause(cause);
            if (rejected && !task.upstreamTaskId) {
              await updateMusicRecord(directory, task.requestId, "failed", {
                code: failure.code >= 400 && failure.code <= 599 ? failure.code : 500,
                message: failure.message.slice(0, 2000),
              });
            } else {
              await updateMusicRecord(directory, task.requestId, task.state === "failed" ? "failed" : "unknown");
            }
          }
        }
      } catch (persistError) {
        task.state = "unknown";
        task.result = error<GeneratedMedia[]>("任务状态记录更新失败，结果待确认，请勿重复提交", null, 503);
        console.error("音乐任务记录更新失败", persistError);
      }
      task.updatedAt = Date.now();
    } finally {
      try { await saveWorkspaceTasks(directory); }
      catch (cause) {
        task.state = "unknown";
        task.result = error<GeneratedMedia[]>("任务结果保存失败，结果待确认，请勿重复提交", null, 503);
        console.error("媒体任务结果保存失败", cause);
      }
      if (activeLocalTasks.get(key) === entry) activeLocalTasks.delete(key);
    }
  })();
  if (!reserved) entry.done = run;
  return run;
}

async function prepareLocalTaskRecovery(
  directory: string,
  project: DesktopProject,
  task: LocalDesktopTask,
  model: MediaModel,
  request: MediaGenerationRequest | MusicGenerationRequest,
  entry: { directory: string; controller: AbortController; done: Promise<void> },
) {
  const previousState = task.state;
  const previousResult = task.result;
  const previousUpdatedAt = task.updatedAt;
  task.state = "running";
  task.result = undefined;
  task.updatedAt = Date.now();
  try {
    await saveWorkspaceTasks(directory);
    return { run: startLocalTaskExecution(directory, project, task, model, request, true, entry) };
  } catch (cause) {
    task.state = previousState;
    task.result = previousResult;
    task.updatedAt = previousUpdatedAt;
    const key = taskKey(directory, task.requestId);
    if (activeLocalTasks.get(key) === entry) activeLocalTasks.delete(key);
    throw cause;
  }
}

export async function submitDesktopMedia(directory: string, requestId: string, mediaType: MediaType, request: DesktopMediaRequest, signal?: AbortSignal) {
  signal?.throwIfAborted();
  directory = await realpath(directory);
  z.uuid().parse(requestId);
  const key = taskKey(directory, requestId);
  if (activeLocalTasks.has(key)) throw Object.assign(new Error("请求标识正在用于媒体任务，请查询原任务"), { status: 409 });
  let finishDone!: () => void;
  const placeholder = { directory, controller: new AbortController(), done: new Promise<void>(resolve => { finishDone = resolve; }) };
  activeLocalTasks.set(key, placeholder);
  signal = signal ? AbortSignal.any([signal, placeholder.controller.signal]) : placeholder.controller.signal;
  let started = false;
  try {
  const project = await readDesktopManifestAllowOffline(directory);
  const tasks = await loadWorkspaceTasks(directory);
  if (pendingMusicSubmissions.has(key)) throw Object.assign(new Error("请求标识正在用于音乐任务"), { status: 409 });
  const existing = tasks.get(requestId);
  if (existing) {
    if (existing.projectId !== project.projectId || (project.origin === "cloud" && existing.siteId !== project.siteId) || existing.mediaType !== mediaType || existing.kind === "music" || JSON.stringify(existing.request) !== JSON.stringify(request)) {
      throw Object.assign(new Error("请求标识已用于其他媒体任务"), { status: 409 });
    }
    if (existing.state === "unknown" && existing.request && existing.model
      && ((existing.mediaType === "video" && (!existing.customProviderId || !!existing.upstreamTaskId)) || (existing.mediaType === "audio" && existing.upstreamTaskId))) {
      const { run } = await prepareLocalTaskRecovery(directory, project, existing, existing.model, existing.request, placeholder);
      started = true;
      void run.then(finishDone, finishDone);
    }
    return { taskId: requestId };
  }
  const musicPath = await musicRecordPath(directory, requestId, false).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return; throw error; });
  if (musicPath && await readMusicRecord(musicPath, requestId)) throw Object.assign(new Error("请求标识已有音乐任务，请查询原任务"), { status: 409 });
  let selected: Awaited<ReturnType<typeof selectDesktopMediaModel>>;
  try {
    selected = await selectDesktopMediaModel(project, request.modelId, mediaType, signal);
    validateNewApiMediaRequest(catalogModel(selected.model), mediaType, providerRequest(mediaType, upstreamRequest(request, selected.model.modelId)));
    signal?.throwIfAborted();
  } catch (cause) {
    // 尚未调用生成；先持久化失败终态，提交应答丢失后仍可按原 ID 查询，不把普通 404 当未创建证据。
    const failure = errorFromCause(cause);
    const now = Date.now();
    const rejected: LocalDesktopTask = {
      id: randomUUID(), requestId, projectId: project.projectId, siteId: project.siteId,
      directory, mediaType, modelId: request.modelId, prompt: request.prompt, request,
      state: "failed", result: error(failure.message, null, failure.code), createdAt: now, updatedAt: now,
    };
    tasks.set(requestId, rejected);
    try { await saveWorkspaceTasks(directory); }
    catch (saveError) { if (tasks.get(requestId) === rejected) tasks.delete(requestId); throw saveError; }
    throw Object.assign(new Error(failure.message), { status: failure.code, data: { requestId, taskNotCreated: true as const } });
  }
  const { model, customProviderId: modelCustomProviderId, session } = selected;
  if (pendingMusicSubmissions.has(taskKey(directory, requestId))) throw Object.assign(new Error("请求标识正在用于音乐任务"), { status: 409 });
  if (tasks.has(requestId)) {
    const concurrent = tasks.get(requestId)!;
    if (concurrent.projectId !== project.projectId || (project.origin === "cloud" && concurrent.siteId !== project.siteId) || concurrent.mediaType !== mediaType || concurrent.kind === "music" || JSON.stringify(concurrent.request) !== JSON.stringify(request)) {
      throw Object.assign(new Error("请求标识已用于其他媒体任务"), { status: 409 });
    }
    return { taskId: requestId };
  }
  const now = Date.now();
  const task: LocalDesktopTask = {
    id: randomUUID(),
    requestId,
    projectId: project.projectId,
    siteId: session?.tenant ?? project.siteId,
    ...(session && !modelCustomProviderId ? { userId: session.userId } : {}),
    directory,
    mediaType,
    modelId: request.modelId,
    ...(modelCustomProviderId ? { customProviderId: modelCustomProviderId } : {}),
    prompt: request.prompt,
    request,
    model,
    state: "queued",
    createdAt: now,
    updatedAt: now,
  };
  tasks.set(requestId, task);
  try { await saveWorkspaceTasks(directory); }
  catch (error) { if (tasks.get(requestId) === task) tasks.delete(requestId); throw error; }
  if (signal?.aborted || task.state !== "queued") {
    if (task.state === "queued") {
      task.state = "cancelled";
      task.result = error<GeneratedMedia[]>("任务已取消", null, 499);
      task.updatedAt = Date.now();
      await saveWorkspaceTasks(directory);
    }
    signal?.throwIfAborted();
    throw Object.assign(new Error("任务已取消"), { status: 499 });
  }
  task.state = "running";
  const run = startLocalTaskExecution(directory, project, task, model, request, false, placeholder);
  started = true;
  void run.then(finishDone, finishDone);
  return { taskId: requestId, created: true as const };
  } finally {
    if (!started) {
      if (activeLocalTasks.get(key) === placeholder) activeLocalTasks.delete(key);
      finishDone();
    }
  }
}

export async function submitDesktopMusic(directory: string, request: MusicGenerationRequest, signal?: AbortSignal) {
  signal?.throwIfAborted();
  directory = await realpath(directory);
  const project = await readDesktopManifestAllowOffline(directory);
  if (request.outputDirectory !== undefined) throw Object.assign(new Error("音乐输出目录由工程清单管理"), { status: 400 });
  const knownTasks = await loadWorkspaceTasks(directory);
  const key = taskKey(directory, request.requestId);
  if (knownTasks.has(request.requestId) || pendingMusicSubmissions.has(key) || activeLocalTasks.has(key)) throw Object.assign(new Error("请求标识已有媒体任务，请查询原任务"), { status: 409 });
  pendingMusicSubmissions.add(key);
  let finishDone!: () => void;
  const placeholder = { directory, controller: new AbortController(), done: new Promise<void>(resolve => { finishDone = resolve; }) };
  activeLocalTasks.set(key, placeholder);
  signal = signal ? AbortSignal.any([signal, placeholder.controller.signal]) : placeholder.controller.signal;
  let started = false;
  try {
  if (request.input.op !== "lyrics" && request.input.op !== "boost_style") {
    const generated = await resolveWorkspacePath(directory, "assets/generated", true);
    await mkdir(generated.path, { recursive: true });
    const info = await lstat(generated.path);
    if (!info.isDirectory() || info.isSymbolicLink()) throw Object.assign(new Error("生成素材目录无效"), { status: 409 });
    await resolveWorkspacePath(directory, "assets/generated");
    for (const parent of [dirname(project.path), generated.path]) {
      const probe = join(parent, `.coda-write-${randomUUID()}`);
      let handle: Awaited<ReturnType<typeof open>> | undefined;
      let created = false;
      try {
        handle = await open(probe, "wx", 0o600);
        created = true;
        await handle.writeFile("probe");
        await handle.sync();
      } finally {
        if (handle) await handle.close();
        if (created) await unlink(probe);
      }
    }
  }
  signal?.throwIfAborted();
  await persistMusicSubmission(directory, request);
  try {
    let selected: Awaited<ReturnType<typeof selectDesktopMediaModel>>;
    try {
      selected = await selectDesktopMediaModel(project, request.input.modelId, "audio", signal);
    } catch (selectionError) {
      signal?.throwIfAborted();
      const failure = errorFromCause(selectionError);
      const code = failure.code >= 400 && failure.code <= 599 ? failure.code : 500;
      await updateMusicRecord(directory, request.requestId, "failed", { code, message: failure.message.slice(0, 2000) });
      throw Object.assign(new Error(failure.message), { status: code, data: { requestId: request.requestId, taskNotCreated: true as const } });
    }
    const { model, customProviderId, session } = selected;
    if (!model.music) {
      await updateMusicRecord(directory, request.requestId, "failed", { code: 400, message: "所选模型不是音乐模型" });
      throw Object.assign(new Error("所选模型不是音乐模型"), { status: 400, data: { requestId: request.requestId, taskNotCreated: true as const } });
    }
    try {
      validateNewApiMediaRequest(catalogModel(model), "audio", upstreamRequest(request, model.modelId));
      if (model.music) resolveMusicVariant(model.music, request.input.variantId);
    } catch (validationError) {
      const failure = errorFromCause(validationError);
      await updateMusicRecord(directory, request.requestId, "failed", { code: 400, message: failure.message });
      throw Object.assign(new Error(failure.message), { status: 400, data: { requestId: request.requestId, taskNotCreated: true as const } });
    }
    const variantId = model.music ? (request.input.variantId ?? model.music.defaultVariantId ?? model.music.variants?.[0]?.id) : request.input.variantId;
    const normalizedRequest: MusicGenerationRequest = {
      ...request,
      input: { ...request.input, ...(variantId ? { variantId } : {}) },
    };
    signal?.throwIfAborted();
    const tasks = await loadWorkspaceTasks(directory);
    if (tasks.has(request.requestId)) {
      throw Object.assign(new Error("请求标识已有媒体任务，请查询原任务"), { status: 409, data: { requestId: request.requestId, taskNotCreated: true as const } });
    }
    const now = Date.now();
    const task: LocalDesktopTask = {
      id: randomUUID(),
      requestId: request.requestId,
      projectId: project.projectId,
      siteId: session?.tenant ?? project.siteId,
      ...(session && !customProviderId ? { userId: session.userId } : {}),
      directory,
      mediaType: "audio",
      kind: "music",
      modelId: request.input.modelId,
      ...(customProviderId ? { customProviderId } : {}),
      prompt: request.input.title || request.input.prompt || request.input.lyrics || request.input.op,
      request: normalizedRequest,
      model,
      state: "queued",
      createdAt: now,
      updatedAt: now,
    };
    tasks.set(request.requestId, task);
    try {
      await saveWorkspaceTasks(directory);
      await updateMusicRecord(directory, request.requestId, "running");
      if (placeholder.controller.signal.aborted || signal?.aborted || task.state !== "queued") {
        task.state = "cancelled";
        task.result = error<GeneratedMedia[]>("任务在提交前取消", null, 499);
        task.updatedAt = Date.now();
        await saveWorkspaceTasks(directory);
        await updateMusicRecord(directory, request.requestId, "failed", { code: 499, message: "任务在提交前取消" });
        throw Object.assign(new Error("任务在提交前取消"), { status: 499, data: { requestId: request.requestId, taskNotCreated: true as const } });
      }
      task.state = "running";
      task.updatedAt = Date.now();
      const run = startLocalTaskExecution(directory, project, task, model, normalizedRequest, false, placeholder);
      started = true;
      void run.then(finishDone, finishDone);
      return { taskId: request.requestId };
    } catch (cause) {
      if (!started) {
        if (task.state !== "cancelled") {
          task.state = "unknown";
          task.result = error<GeneratedMedia[]>("任务记录保存失败，请查询原请求，勿重复提交", null, 503);
        }
        if (activeLocalTasks.get(key) === placeholder) activeLocalTasks.delete(key);
        finishDone();
      }
      throw cause;
    }
  } catch (cause) {
    const evidence = z.object({ requestId: z.uuid(), taskNotCreated: z.literal(true) }).safeParse((cause as { data?: unknown })?.data);
    if (signal?.aborted && !evidence.success) {
      await updateMusicRecord(directory, request.requestId, "failed", { code: 499, message: "任务在提交前取消" });
      throw Object.assign(new Error("任务在提交前取消"), { status: 499, data: { requestId: request.requestId, taskNotCreated: true as const } });
    }
    if (!evidence.success || evidence.data.requestId !== request.requestId) {
      await updateMusicRecord(directory, request.requestId, "unknown");
    }
    throw cause;
  }
  } finally {
    pendingMusicSubmissions.delete(key);
    if (!started) {
      if (activeLocalTasks.get(key) === placeholder) activeLocalTasks.delete(key);
      finishDone();
    }
  }
}

async function statusDesktopTasks(directory: string, requestIds: string[], signal?: AbortSignal): Promise<(MediaTaskStatus | MusicTaskStatus)[]> {
  directory = await realpath(directory);
  const tasks = await loadWorkspaceTasks(directory);
  return requestIds.map(requestId => {
    const local = tasks.get(requestId);
    if (local) {
      return {
        taskId: requestId,
        state: local.state,
        ...(local.result ? { result: local.result } : {}),
      } as MediaTaskStatus | MusicTaskStatus;
    }
    return { taskId: requestId, result: error("任务不存在", null, 404) };
  });
}

export async function statusDesktopMedia(directory: string, requestIds: string[], signal?: AbortSignal): Promise<MediaTaskStatus[]> {
  directory = await realpath(directory);
  const tasks = await loadWorkspaceTasks(directory);
  const project = await readDesktopManifestAllowOffline(directory).catch(() => null);
  if (project) {
    for (const requestId of requestIds) {
      const local = tasks.get(requestId);
      const key = taskKey(directory, requestId);
      if (local && local.state === "unknown" && local.request && local.model && local.kind !== "music"
        && ((local.mediaType === "video" && (!local.customProviderId || !!local.upstreamTaskId)) || (local.mediaType === "audio" && local.upstreamTaskId)) && !activeLocalTasks.has(key)
        && Date.now() - (lastAutoRecoveryAt.get(key) ?? 0) >= autoRecoveryCooldownMs) {
        lastAutoRecoveryAt.set(key, Date.now());
        const entry = { directory, controller: new AbortController(), done: Promise.resolve() };
        activeLocalTasks.set(key, entry);
        const run = prepareLocalTaskRecovery(directory, project, local, local.model, local.request, entry)
          .then(({ run }) => run);
        entry.done = run;
        void run.catch(cause => console.error("媒体任务恢复失败", cause));
      }
    }
  }
  const statuses = await statusDesktopTasks(directory, requestIds, signal);
  return statuses.map(status => status.result?.data && !Array.isArray(status.result.data)
    ? { ...status, result: { code: 409, data: null, message: "音乐任务须使用音乐状态接口" } } : status as MediaTaskStatus);
}

export async function statusDesktopMusic(directory: string, requestIds: string[], signal?: AbortSignal): Promise<MusicTaskStatus[]> {
  directory = await realpath(directory);
  const statuses = await statusDesktopTasks(directory, requestIds, signal);
  const results: MusicTaskStatus[] = [];
  for (const status of statuses) {
    if (status.result?.code === 404) {
      const record = await readMusicRecord(await musicRecordPath(directory, status.taskId, false), status.taskId);
      if (record?.state === "failed" && record.taskNotCreated) {
        results.push({ taskId: status.taskId, state: "failed", result: { code: record.failureCode ?? 409, data: null, message: record.failureMessage ?? "音乐任务未创建" } });
        continue;
      }
      if (record) {
        const activeSubmitting = pendingMusicSubmissions.has(taskKey(directory, status.taskId));
        const nextState: MusicRecordState = activeSubmitting
          ? "submitting"
          : record.state === "submitting" || record.state === "queued" || record.state === "running" || record.state === "recovering"
            ? "unknown"
            : record.state;
        if (nextState !== record.state) await updateMusicRecord(directory, status.taskId, nextState);
        results.push({
          taskId: status.taskId,
          state: nextState,
          ...(nextState === "unknown"
            ? { result: error("生成结果待确认，请勿重复提交；可保留原请求标识联系管理员查询", null, 409) }
            : {}),
        });
        continue;
      }
      results.push(status as MusicTaskStatus);
      continue;
    }
    const state = musicRecordSchema.shape.state.safeParse(status.state);
    if (state.success) await updateMusicRecord(directory, status.taskId, state.data);
    results.push(status.result?.data && Array.isArray(status.result.data)
      ? { ...status, result: { ...status.result, data: { kind: "media", assets: status.result.data } } } : status as MusicTaskStatus);
  }
  return results;
}

export async function recoverDesktopMusic(directory: string, requestId: string, signal?: AbortSignal) {
  directory = await realpath(directory);
  const project = await readDesktopManifestAllowOffline(directory);
  const tasks = await loadWorkspaceTasks(directory);
  const local = tasks.get(requestId);
  if (local) {
    const key = taskKey(directory, requestId);
    if (activeLocalTasks.has(key)) throw Object.assign(new Error("任务正在处理中，请稍后再查询"), { status: 409 });
    if (local.kind !== "music" || !local.request || !("kind" in local.request) || local.request.requestId !== local.requestId || !local.model || !(local.state === "unknown" || (local.state === "failed" && local.upstreamTaskId))) {
      throw Object.assign(new Error("结果待确认，请查询原请求；勿重复提交"), { status: 409 });
    }
    const previousState = local.state;
    const previousResult = local.result;
    const previousUpdatedAt = local.updatedAt;
    let finishDone!: () => void;
    const placeholder = { directory, controller: new AbortController(), done: new Promise<void>(resolve => { finishDone = resolve; }) };
    activeLocalTasks.set(key, placeholder);
    let run: Promise<void> | undefined;
    try {
      await updateMusicRecord(directory, requestId, "recovering");
      local.state = "running";
      local.result = undefined;
      local.updatedAt = Date.now();
      await saveWorkspaceTasks(directory);
      run = startLocalTaskExecution(directory, project, local, local.model, local.request, true, placeholder);
      void run.then(finishDone, finishDone);
      return { taskId: requestId };
    } catch (cause) {
      if (!run) {
        local.state = previousState;
        local.result = previousResult;
        local.updatedAt = previousUpdatedAt;
        await updateMusicRecord(directory, requestId, previousState === "failed" ? "failed" : "unknown").catch(() => {});
        await saveWorkspaceTasks(directory).catch(() => {});
        if (activeLocalTasks.get(key) === placeholder) activeLocalTasks.delete(key);
        finishDone();
      }
      throw cause;
    }
  }
  const record = await readMusicRecord(await musicRecordPath(directory, requestId, false), requestId);
  if (record?.taskNotCreated) {
    throw Object.assign(new Error(record.failureMessage || "音乐任务未创建"), { status: 409 });
  }
  // 本机没有任务记录时无法确认上游结果；线上接手已下线，不再到云端恢复。
  await desktopAccount.siteSession();
  throw Object.assign(new Error("结果待确认，请查询原请求；勿重复提交"), { status: 409 });
}

const workLifetime = 14 * 24 * 60 * 60 * 1000;

export async function listDesktopLocalMusicWorks(directory: string, projectId: string, siteId: TenantId) {
  directory = await realpath(directory).catch(() => directory);
  const tasks = await loadWorkspaceTasks(directory);
  const now = Date.now();
  return [...tasks.values()]
    .filter(task => task.projectId === projectId && task.siteId === siteId && task.state === "succeeded" && !!task.upstreamTaskId)
    .sort((left, right) => right.createdAt - left.createdAt)
    .flatMap(task => {
      const expiresAt = task.createdAt + workLifetime;
      if (!Number.isSafeInteger(task.createdAt) || task.createdAt > now || expiresAt <= now || task.result?.code !== 200) return [];
      const data = task.result.data;
      if (!data || Array.isArray(data) || data.kind !== "media") return [];
      return data.assets.flatMap(asset => {
        const music = asset.music;
        if (asset.mediaType !== "audio" || !music || music.upstreamTaskId !== task.upstreamTaskId || typeof music.clip !== "number" || !Number.isSafeInteger(music.clip) || music.clip < 0) return [];
        return [{
          taskId: task.upstreamTaskId!,
          clip: music.clip,
          title: music.title || "",
          createdAt: task.createdAt,
          expiresAt,
          ...(typeof music.duration === "number" && Number.isFinite(music.duration) && music.duration >= 0 ? { duration: music.duration } : {}),
        }];
      });
    });
}

export async function cancelDesktopMedia(directory: string, requestIds: string[], _signal?: AbortSignal) {
  directory = await realpath(directory);
  const tasks = await loadWorkspaceTasks(directory);
  for (const requestId of requestIds) {
    const local = tasks.get(requestId);
    const running = activeLocalTasks.get(taskKey(directory, requestId));
    if (running) running.controller.abort(new Error("任务已取消"));
    if (local) {
      if (!running && (local.state === "running" || local.state === "queued")) {
        local.state = local.state === "running" || local.upstreamTaskId ? "unknown" : "cancelled";
        local.result = error<GeneratedMedia[]>(local.state === "unknown" ? "任务已停止跟踪，结果待确认，请勿重复提交" : "任务已取消", null, 499);
        local.updatedAt = Date.now();
      }
    }
    if (local?.kind === "music" || !local) await updateMusicRecord(directory, requestId, "stopped");
  }
  await saveWorkspaceTasks(directory);
}

export type DesktopMediaTaskRecord = {
  id: string;
  requestId: string;
  projectId: string;
  state: "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
  mediaType: MediaType;
  // 音乐任务的状态须走音乐状态接口（tasks/status 带 kind: "music"）。
  kind?: "music";
  modelId?: string;
  prompt?: string;
  result?: MediaTaskResult | MusicTaskStatus["result"];
  createdAt: number;
  updatedAt: number;
};

export async function listDesktopMediaTasks(directory: string, limit = 20, offset = 0, _signal?: AbortSignal): Promise<DesktopMediaTaskRecord[]> {
  directory = await realpath(directory).catch(() => directory);
  const project = await readDesktopManifestAllowOffline(directory).catch(() => null);
  if (!project) return [];
  const tasks = await loadWorkspaceTasks(directory);
  return [...tasks.values()]
    .filter(item => item.projectId === project.projectId)
    .sort((left, right) => right.createdAt - left.createdAt)
    .slice(offset, offset + limit)
    .map(item => ({
      id: item.id,
      requestId: item.requestId,
      projectId: item.projectId,
      state: item.state,
      mediaType: item.mediaType,
      ...(item.kind === "music" ? { kind: "music" as const } : {}),
      modelId: item.modelId,
      prompt: item.prompt,
      result: item.result,
      createdAt: item.createdAt,
      updatedAt: item.updatedAt,
    }));
}

function delay(milliseconds: number, signal?: AbortSignal) {
  return new Promise<void>((resolve, reject) => {
    const done = () => { clearTimeout(timer); signal?.removeEventListener("abort", abort); };
    const timer = setTimeout(() => { done(); resolve(); }, milliseconds);
    const abort = () => { done(); reject(signal?.reason); };
    signal?.addEventListener("abort", abort, { once: true });
  });
}

export async function generateDesktopMedia(directory: string, mediaType: MediaType, request: DesktopMediaRequest, signal?: AbortSignal, requestId: string = randomUUID()) {
  let submitted = false;
  try {
    const receipt = await submitDesktopMedia(directory, requestId, mediaType, request, signal);
    submitted = receipt.created === true;
    while (true) {
      signal?.throwIfAborted();
      const [status] = await statusDesktopMedia(directory, [requestId], signal);
      if (!status) throw Object.assign(new Error("未找到原生成任务"), { status: 502 });
      if (status.state === "unknown" && !status.result) throw Object.assign(new Error("原任务结果待确认，请勿重复提交"), { status: 409 });
      if (status.result) {
        if (status.result.code === 200 && status.result.data) return status.result.data;
        throw Object.assign(new Error(status.result.message || "生成结果待确认，请勿重新提交"), { status: status.result.code });
      }
      await delay(500, signal);
    }
  } catch (error) {
    if (signal?.aborted && submitted) await cancelDesktopMedia(directory, [requestId]).catch(() => {});
    throw error;
  }
}
