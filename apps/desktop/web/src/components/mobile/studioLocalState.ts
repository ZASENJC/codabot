import axios from "axios";
import { isMobile } from "@/lib/platform";

export type StudioMode = "image" | "video" | "music";

export type VersionedValue<T> = { value: T; rev: number };

export type StudioLocalState = {
  noticeAccepted: boolean;
  mode?: StudioMode;
  modeRev: number;
  models: Partial<Record<StudioMode, string>>;
  modelRevs: Partial<Record<StudioMode, number>>;
  drafts: Record<string, string>;
  draftRevs: Record<string, number>;
  minDraftRev: number;
};

export type StudioLocalPatch = {
  noticeAccepted?: true;
  mode?: VersionedValue<StudioMode>;
  models?: Partial<Record<StudioMode, VersionedValue<string>>>;
  drafts?: Record<string, VersionedValue<string | null>>;
};

const endpoint = "/api/mobile/studio/state";
const debugFallbackKey = "coda.debugMobileStudioState";
const headers = { "Content-Type": "application/json", "x-coda-workspace": "1" };
const studioModes = new Set<string>(["image", "video", "music"]);
const maxNormalBatchBytes = 96 * 1024;
const maxKeepaliveBatchBytes = 56 * 1024;
const maxBatchDraftCount = 20;
const encoder = new TextEncoder();

let lastIssuedRev = 0;
export function nextStudioRev(): number {
  lastIssuedRev = Math.max(Date.now(), lastIssuedRev + 1);
  return lastIssuedRev;
}

function observeServerRevs(state: StudioLocalState) {
  if (state.modeRev > lastIssuedRev) lastIssuedRev = state.modeRev;
  if (state.minDraftRev > lastIssuedRev) lastIssuedRev = state.minDraftRev;
  for (const rev of Object.values(state.modelRevs)) {
    if (typeof rev === "number" && rev > lastIssuedRev) lastIssuedRev = rev;
  }
  for (const rev of Object.values(state.draftRevs)) {
    if (typeof rev === "number" && rev > lastIssuedRev) lastIssuedRev = rev;
  }
}

function emptyState(): StudioLocalState {
  return { noticeAccepted: false, modeRev: 0, models: {}, modelRevs: {}, drafts: {}, draftRevs: {}, minDraftRev: 0 };
}

function isRev(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function normalizeState(raw: unknown): StudioLocalState {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return emptyState();
  const record = raw as Record<string, unknown>;
  const models: Partial<Record<StudioMode, string>> = {};
  if (record.models && typeof record.models === "object" && !Array.isArray(record.models)) {
    for (const [key, val] of Object.entries(record.models as Record<string, unknown>)) {
      if (studioModes.has(key) && typeof val === "string" && val.trim()) {
        models[key as StudioMode] = val.trim();
      }
    }
  }
  const modelRevs: Partial<Record<StudioMode, number>> = {};
  if (record.modelRevs && typeof record.modelRevs === "object" && !Array.isArray(record.modelRevs)) {
    for (const [key, val] of Object.entries(record.modelRevs as Record<string, unknown>)) {
      if (studioModes.has(key) && isRev(val)) modelRevs[key as StudioMode] = val;
    }
  }
  const drafts: Record<string, string> = {};
  if (record.drafts && typeof record.drafts === "object" && !Array.isArray(record.drafts)) {
    for (const [key, val] of Object.entries(record.drafts as Record<string, unknown>)) {
      if (key && typeof val === "string" && val) drafts[key] = val;
    }
  }
  const draftRevs: Record<string, number> = {};
  if (record.draftRevs && typeof record.draftRevs === "object" && !Array.isArray(record.draftRevs)) {
    for (const [key, val] of Object.entries(record.draftRevs as Record<string, unknown>)) {
      if (key && isRev(val)) draftRevs[key] = val;
    }
  }
  return {
    noticeAccepted: record.noticeAccepted === true,
    ...(typeof record.mode === "string" && studioModes.has(record.mode) ? { mode: record.mode as StudioMode } : {}),
    modeRev: isRev(record.modeRev) ? record.modeRev : 0,
    models,
    modelRevs,
    drafts,
    draftRevs,
    minDraftRev: isRev(record.minDraftRev) ? record.minDraftRev : 0,
  };
}

function readDebugFallback(): StudioLocalState {
  try {
    const raw = localStorage.getItem(debugFallbackKey);
    return raw ? normalizeState(JSON.parse(raw)) : emptyState();
  } catch {
    return emptyState();
  }
}

function applyPatchOverlay(base: StudioLocalState, patch?: StudioLocalPatch): StudioLocalState {
  if (!patch) return base;
  let mode = base.mode;
  let modeRev = base.modeRev;
  if (patch.mode && patch.mode.rev >= modeRev) {
    mode = patch.mode.value;
    modeRev = patch.mode.rev;
  }
  const models: Partial<Record<StudioMode, string>> = { ...base.models };
  const modelRevs: Partial<Record<StudioMode, number>> = { ...base.modelRevs };
  if (patch.models) {
    for (const [key, item] of Object.entries(patch.models)) {
      if (!item || item.rev < (modelRevs[key as StudioMode] ?? 0)) continue;
      modelRevs[key as StudioMode] = item.rev;
      const trimmed = item.value.trim();
      if (trimmed) models[key as StudioMode] = trimmed;
      else delete models[key as StudioMode];
    }
  }
  const drafts: Record<string, string> = { ...base.drafts };
  const draftRevs: Record<string, number> = { ...base.draftRevs };
  if (patch.drafts) {
    for (const [key, item] of Object.entries(patch.drafts)) {
      const knownRev = draftRevs[key];
      if (!item || (knownRev !== undefined ? item.rev < knownRev : item.rev <= base.minDraftRev)) continue;
      draftRevs[key] = item.rev;
      if (item.value === null || item.value === "") delete drafts[key];
      else drafts[key] = item.value;
    }
  }
  return {
    noticeAccepted: base.noticeAccepted || patch.noticeAccepted === true,
    ...(mode ? { mode } : {}),
    modeRev,
    models,
    modelRevs,
    drafts,
    draftRevs,
    minDraftRev: base.minDraftRev,
  };
}

function applyPatchToDebugFallback(patch: StudioLocalPatch): StudioLocalState {
  const next = applyPatchOverlay(readDebugFallback(), patch);
  localStorage.setItem(debugFallbackKey, JSON.stringify(next));
  return next;
}

// 单一未确认真源：所有待发、在途及失败待重试的改动均保留在 unackedPatch 中，仅在收到服务端确认后按修订号剔除。
let unackedPatch: StudioLocalPatch | undefined;
let sendChain: Promise<StudioLocalState> = Promise.resolve(emptyState());
const activeKeepalives = new Set<Promise<unknown>>();
let activeKeepaliveSignature = "";

function mergePatches(base: StudioLocalPatch | undefined, next: StudioLocalPatch): StudioLocalPatch {
  if (!base) {
    return {
      ...(next.noticeAccepted ? { noticeAccepted: true } : {}),
      ...(next.mode ? { mode: { ...next.mode } } : {}),
      ...(next.models ? { models: { ...next.models } } : {}),
      ...(next.drafts ? { drafts: { ...next.drafts } } : {}),
    };
  }
  const nextMode = next.mode && (!base.mode || next.mode.rev >= base.mode.rev) ? next.mode : base.mode;
  const mergedModels: Partial<Record<StudioMode, VersionedValue<string>>> = { ...(base.models ?? {}) };
  if (next.models) {
    for (const [key, item] of Object.entries(next.models)) {
      const prev = mergedModels[key as StudioMode];
      if (item && (!prev || item.rev >= prev.rev)) mergedModels[key as StudioMode] = item;
    }
  }
  const mergedDrafts: Record<string, VersionedValue<string | null>> = { ...(base.drafts ?? {}) };
  if (next.drafts) {
    for (const [key, item] of Object.entries(next.drafts)) {
      const prev = mergedDrafts[key];
      if (item && (!prev || item.rev >= prev.rev)) mergedDrafts[key] = item;
    }
  }
  return {
    ...(base.noticeAccepted || next.noticeAccepted ? { noticeAccepted: true } : {}),
    ...(nextMode ? { mode: { ...nextMode } } : {}),
    ...(Object.keys(mergedModels).length ? { models: mergedModels } : {}),
    ...(Object.keys(mergedDrafts).length ? { drafts: mergedDrafts } : {}),
  };
}

function isEmptyPatch(patch?: StudioLocalPatch): boolean {
  if (!patch) return true;
  return !patch.noticeAccepted
    && !patch.mode
    && (!patch.models || Object.keys(patch.models).length === 0)
    && (!patch.drafts || Object.keys(patch.drafts).length === 0);
}

function planBatches(patch: StudioLocalPatch, maxBytes: number): StudioLocalPatch[] {
  const planned: StudioLocalPatch[] = [];
  const metaPatch: StudioLocalPatch = {
    ...(patch.noticeAccepted ? { noticeAccepted: true } : {}),
    ...(patch.mode ? { mode: patch.mode } : {}),
    ...(patch.models ? { models: patch.models } : {}),
  };
  const draftEntries = Object.entries(patch.drafts ?? {});
  if (!draftEntries.length) {
    if (!isEmptyPatch(metaPatch)) planned.push(metaPatch);
    return planned;
  }
  let currentBatch: StudioLocalPatch = isEmptyPatch(metaPatch) ? {} : metaPatch;
  let currentDraftCount = 0;
  const flushCurrent = () => {
    if (!isEmptyPatch(currentBatch)) {
      planned.push(currentBatch);
      currentBatch = {};
      currentDraftCount = 0;
    }
  };
  for (const [key, item] of draftEntries) {
    const candidate: StudioLocalPatch = {
      ...currentBatch,
      drafts: { ...(currentBatch.drafts ?? {}), [key]: item },
    };
    const byteSize = encoder.encode(JSON.stringify(candidate)).byteLength;
    if ((currentDraftCount >= maxBatchDraftCount || byteSize > maxBytes) && !isEmptyPatch(currentBatch)) {
      flushCurrent();
      currentBatch = { drafts: { [key]: item } };
      currentDraftCount = 1;
    } else {
      currentBatch = candidate;
      currentDraftCount += 1;
    }
  }
  flushCurrent();
  return planned;
}

// 仅依据服务端响应中实际已提交落盘的版本号清除未确认项，不依赖本地预估成功。
function acknowledgeFromServer(serverState: StudioLocalState) {
  if (!unackedPatch) return;
  let nextNotice = unackedPatch.noticeAccepted;
  if (serverState.noticeAccepted) nextNotice = undefined;
  let nextMode = unackedPatch.mode;
  if (nextMode && serverState.modeRev >= nextMode.rev) nextMode = undefined;
  const nextModels: Partial<Record<StudioMode, VersionedValue<string>>> = { ...(unackedPatch.models ?? {}) };
  for (const [key, cur] of Object.entries(nextModels)) {
    const serverRev = serverState.modelRevs[key as StudioMode] ?? 0;
    if (cur && serverRev >= cur.rev) delete nextModels[key as StudioMode];
  }
  const nextDrafts: Record<string, VersionedValue<string | null>> = { ...(unackedPatch.drafts ?? {}) };
  for (const [key, cur] of Object.entries(nextDrafts)) {
    const knownRev = serverState.draftRevs[key];
    const committed = knownRev !== undefined ? knownRev >= cur.rev : serverState.minDraftRev >= cur.rev;
    if (committed) delete nextDrafts[key];
  }
  const candidate: StudioLocalPatch = {
    ...(nextNotice ? { noticeAccepted: true } : {}),
    ...(nextMode ? { mode: nextMode } : {}),
    ...(Object.keys(nextModels).length ? { models: nextModels } : {}),
    ...(Object.keys(nextDrafts).length ? { drafts: nextDrafts } : {}),
  };
  unackedPatch = isEmptyPatch(candidate) ? undefined : candidate;
}

async function postPatch(patch: StudioLocalPatch, keepalive: boolean): Promise<StudioLocalState> {
  const serialized = JSON.stringify(patch);
  const response = await fetch(endpoint, {
    method: "POST",
    headers,
    body: serialized,
    keepalive,
  });
  if (!response.ok) {
    if (!isMobile && (response.status === 404 || response.status === 403)) {
      const fallback = applyPatchToDebugFallback(patch);
      observeServerRevs(fallback);
      acknowledgeFromServer(fallback);
      return fallback;
    }
    const payload = await response.json().catch(() => null) as { message?: string } | null;
    throw new Error(payload?.message || "保存创作页本地状态失败");
  }
  const body = await response.json() as { data?: unknown };
  const normalized = normalizeState(body?.data);
  observeServerRevs(normalized);
  acknowledgeFromServer(normalized);
  return normalized;
}

// 读取前先等待本进程前序写入队列与 keepalive 补发排空，避免快速退出再进入时 GET 早于上一轮 POST 到达；
// 若仍有尚未确认的 unackedPatch，则按版本号叠加展示，防止旧值覆盖新输入。
export async function readStudioLocalState(): Promise<StudioLocalState> {
  await sendChain.catch(() => {});
  if (activeKeepalives.size) {
    await Promise.allSettled([...activeKeepalives]);
  }
  try {
    const { data } = await axios.get<{ code?: number; data?: unknown }>(endpoint, { timeout: 10000 });
    const normalized = normalizeState(data?.data);
    observeServerRevs(normalized);
    return applyPatchOverlay(normalized, unackedPatch);
  } catch (error) {
    // 真实移动端必须使用应用私有目录持久化，禁止静默回退到随随机端口变化的 WebView 存储；
    // 仅桌面浏览器窄屏调试（无 /api/mobile 宿主）允许使用同源 localStorage 调试回退。
    if (!isMobile && axios.isAxiosError(error) && (error.response?.status === 404 || error.response?.status === 403)) {
      return applyPatchOverlay(readDebugFallback(), unackedPatch);
    }
    throw error;
  }
}

export function queueStudioLocalPatch(patch: StudioLocalPatch, keepalive = false): Promise<StudioLocalState> {
  unackedPatch = mergePatches(unackedPatch, patch);
  const task = sendChain.then(
    () => flushPending(keepalive),
    () => flushPending(keepalive),
  );
  sendChain = task;
  return task;
}

// 显式返回页面前调用：确保此前所有排队中及失败暂存的补丁全部真正落盘，任一批次失败均原样抛错。
export async function syncStudioLocalState(extraPatch?: StudioLocalPatch): Promise<StudioLocalState> {
  if (extraPatch && !isEmptyPatch(extraPatch)) {
    unackedPatch = mergePatches(unackedPatch, extraPatch);
  }
  let latest = await sendChain.catch(() => emptyState());
  let attempts = 0;
  while (!isEmptyPatch(unackedPatch)) {
    if (++attempts > 3) {
      throw new Error("创作草稿尚未保存完成，请重试");
    }
    const task = sendChain.then(
      () => flushPending(false),
      () => flushPending(false),
    );
    sendChain = task;
    latest = await task;
  }
  return latest;
}

// 页面隐藏、销毁或关闭时：切换会话已保证平时最多只有当前会话 1 条草稿（<= 8000 字符 < 56 KiB）未确认；
// 同一未确认快照在 visibilitychange / pagehide / unmount 连环触发时去重，同步单包发出真实 keepalive 请求。
export function flushStudioLocalKeepalive(extraPatch?: StudioLocalPatch): void {
  if (extraPatch) unackedPatch = mergePatches(unackedPatch, extraPatch);
  if (isEmptyPatch(unackedPatch)) return;
  const firstBatch = planBatches(unackedPatch!, maxKeepaliveBatchBytes)[0];
  if (!firstBatch) return;
  const signature = JSON.stringify(firstBatch);
  if (activeKeepaliveSignature === signature) return;
  activeKeepaliveSignature = signature;
  const run = postPatch(firstBatch, true).catch(() => {}).finally(() => {
    if (activeKeepaliveSignature === signature) activeKeepaliveSignature = "";
    activeKeepalives.delete(run);
  });
  activeKeepalives.add(run);
}

async function flushPending(keepalive: boolean): Promise<StudioLocalState> {
  if (isEmptyPatch(unackedPatch)) {
    return emptyState();
  }
  const batches = planBatches(unackedPatch!, keepalive ? maxKeepaliveBatchBytes : maxNormalBatchBytes);
  let lastResult = emptyState();
  for (const batch of batches) {
    lastResult = await postPatch(batch, keepalive);
  }
  return lastResult;
}
