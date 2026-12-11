import type {
  HarnessSyncApproveRequest,
  HarnessSyncApproveResult,
  HarnessSyncArchiveRequest,
  HarnessSyncArchiveResult,
  HarnessSyncBindingInput,
  HarnessSyncBindingPatch,
  HarnessSyncConflict,
  HarnessSyncConflictOrigin,
  HarnessSyncConflictOriginsRequest,
  HarnessSyncDiff,
  HarnessSyncDiffRequest,
  HarnessSyncHandoffRequest,
  HarnessSyncHandoffResult,
  HarnessSyncHistoryRequest,
  HarnessSyncHistoryResult,
  HarnessSyncPending,
  HarnessSyncPreflight,
  HarnessSyncPreflightRequest,
  HarnessSyncResolveConflictRequest,
  HarnessSyncResolvePauseRequest,
  HarnessSyncRestoreRequest,
  HarnessSyncRestoreResult,
  HarnessSyncStatus,
  HarnessSyncTrashBatch,
  HarnessSyncWorktreeDismissRequest,
  HarnessSyncWorktreeList,
  HarnessSyncWorktreeProjectRequest,
  HarnessSyncWorktreeProjectResult,
  HarnessSyncWorktreeSwitchRequest,
  HarnessSyncWorktreeSwitchResult,
} from "@coda/contracts/harnessRemote";
import { useHost, type HarnessRemoteRequestError } from "../../host";

// 镜像同步路由的类型化封装：路径相对 `/api/harness/remote`。
const bridge = () => useHost().remote;
const base = (bindingId: string) => `/sync/bindings/${bindingId}`;

export const listBindings = () => bridge().request<HarnessSyncStatus[]>("GET", "/sync/bindings");
export const preflightSync = (body: HarnessSyncPreflightRequest) => bridge().request<HarnessSyncPreflight>("POST", "/sync/preflight", body);
export const createBinding = (body: HarnessSyncBindingInput) => bridge().request<HarnessSyncStatus>("POST", "/sync/bindings", body);
export const updateBinding = (bindingId: string, patch: HarnessSyncBindingPatch) => bridge().request<HarnessSyncStatus>("PATCH", base(bindingId), patch);
export const deleteBinding = (bindingId: string) => bridge().request<unknown>("DELETE", base(bindingId));
export const pauseBinding = (bindingId: string) => bridge().request<HarnessSyncStatus>("POST", `${base(bindingId)}/pause`, {});
export const resumeBinding = (bindingId: string) => bridge().request<HarnessSyncStatus>("POST", `${base(bindingId)}/resume`, {});
export const handoff = (bindingId: string, body: HarnessSyncHandoffRequest) => bridge().request<HarnessSyncHandoffResult>("POST", `${base(bindingId)}/handoff`, body);
export const resolvePause = (bindingId: string, body: HarnessSyncResolvePauseRequest) => bridge().request<HarnessSyncStatus>("POST", `${base(bindingId)}/resolvePause`, body);
export const resolveConflict = (bindingId: string, body: HarnessSyncResolveConflictRequest) => bridge().request<HarnessSyncStatus>("POST", `${base(bindingId)}/resolveConflict`, body);
export const approveReview = (bindingId: string, body: HarnessSyncApproveRequest) => bridge().request<HarnessSyncApproveResult>("POST", `${base(bindingId)}/approveReview`, body);
export const restoreTrash = (bindingId: string, body: HarnessSyncRestoreRequest) => bridge().request<HarnessSyncRestoreResult>("POST", `${base(bindingId)}/restore`, body);
export const listConflicts = (bindingId: string) => bridge().request<HarnessSyncConflict[]>("GET", `${base(bindingId)}/conflicts`);
export const listTrash = (bindingId: string) => bridge().request<HarnessSyncTrashBatch[]>("GET", `${base(bindingId)}/trash`);
export const getPending = (bindingId: string) => bridge().request<HarnessSyncPending>("GET", `${base(bindingId)}/pending`);
export const getDiff = (bindingId: string, body: HarnessSyncDiffRequest) => bridge().request<HarnessSyncDiff>("POST", `${base(bindingId)}/diff`, body);
export const getConflictOrigins = (bindingId: string, body: HarnessSyncConflictOriginsRequest) => bridge().request<HarnessSyncConflictOrigin[]>("POST", `${base(bindingId)}/conflictOrigins`, body);
export const pullHistory = (bindingId: string, body: HarnessSyncHistoryRequest) => bridge().request<HarnessSyncHistoryResult>("POST", `${base(bindingId)}/historyPull`, body);
export const listWorktrees = (bindingId: string) => bridge().request<HarnessSyncWorktreeList>("GET", `${base(bindingId)}/worktrees`);
export const switchWorktree = (bindingId: string, body: HarnessSyncWorktreeSwitchRequest) => bridge().request<HarnessSyncWorktreeSwitchResult>("POST", `${base(bindingId)}/switchWorktree`, body);
export const dismissWorktrees = (bindingId: string, body: HarnessSyncWorktreeDismissRequest) => bridge().request<HarnessSyncStatus>("POST", `${base(bindingId)}/dismissWorktrees`, body);
export const openWorktreeProject = (bindingId: string, body: HarnessSyncWorktreeProjectRequest) => bridge().request<HarnessSyncWorktreeProjectResult>("POST", `${base(bindingId)}/worktreeProject`, body);
export const archiveWorktreeProject = (bindingId: string, body: HarnessSyncArchiveRequest) => bridge().request<HarnessSyncArchiveResult>("POST", `${base(bindingId)}/archive`, body);

/** 后端尚未实现同步功能（501）。 */
export function isNotReady(error: unknown) {
  const failure = error as Partial<HarnessRemoteRequestError> | null;
  return failure?.status === 501 || failure?.code === "NOT_IMPLEMENTED";
}

/** 失败文案：未就绪时统一提示，其余沿用后端消息。 */
export function syncErrorText(error: unknown, fallback: string) {
  if (isNotReady(error)) return "同步功能尚未就绪";
  return error instanceof Error && error.message ? error.message : fallback;
}
