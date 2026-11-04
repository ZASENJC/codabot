import type { GeneratedMedia, MediaGenerationRequest, MediaModel, MediaType, MusicGenerationRequest, MusicTaskPayload } from "@coda/media/types";
import type { ApiResponse } from "@/lib/responseFormat";

export type ProjectOrigin = "cloud" | "desktop";
export type ProjectChannel = "web" | "device";
export type ProjectAction = "read" | "manage" | "produce" | "export";
export type ProjectAccess = { channel: ProjectChannel; action: ProjectAction; deviceId?: string };
export type CloudAssetKind = "input" | "generated" | "export";

export type CloudProject = { id: string; userId: string; name: string; origin: ProjectOrigin; createdAt: number; updatedAt: number };
export type CloudAsset = {
  id: string; userId: string; projectId: string; name: string; mimeType: string; size: number;
  state: "reserved" | "ready" | "deleting"; kind: CloudAssetKind; clientRef: string | null; createdAt: number;
};
export type CloudTask = {
  id: string; userId: string; projectId: string; requestId: string; requestHash: string;
  state: "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
  providerId: string; upstreamTaskId: string | null; sealed: string; createdAt: number; updatedAt: number;
};
export type CloudTaskData = {
  sessionId: string; issuer?: string; mediaType: MediaType; request: MediaGenerationRequest | MusicGenerationRequest;
  generationModel?: MediaModel;
  musicModel?: MediaModel;
  musicAuth?: "account";
  // 当前查询或提交授权的真实渠道；旧数据缺省按 web 处理，不能借任务提升权限。
  channel?: ProjectChannel;
  deviceId?: string;
  relayName?: string; relayId?: number; relayKey?: string; relayExpiresAt?: number;
  pendingRelayName?: string; pendingRelayId?: number; revokedRelayIds?: number[]; expiredRelayIds?: number[]; confirmedRelayNames?: string[];
  // workspace：线上 Web 工作台发起，参考素材与结果都在工程工作区；缺省为云端素材库。
  recoveryBlocked?: boolean; recoveryAfter?: number; trackingStopped?: boolean; recoveryRequested?: boolean;
  evidence?: { code?: string; submissionOutcome?: string; noCharge?: boolean; upstreamTerminal?: boolean };
  result?: ApiResponse<GeneratedMedia[] | MusicTaskPayload>;
};

export const legacyRelayConflictMessage = "旧站点内部令牌待人工核查，当前服务已迁移至统一网关，请勿重复提交";

export function hasUnresolvedLegacyRelay(data: CloudTaskData) {
  const unresolvedRelayIds = [...new Set([data.relayId, data.pendingRelayId].filter((id): id is number => id !== undefined))]
    .filter(id => {
      const expired = id === data.relayId && id !== data.pendingRelayId && data.relayExpiresAt !== undefined && data.relayExpiresAt <= Date.now();
      return !expired && !data.revokedRelayIds?.includes(id);
    });
  const unresolvedPendingRelay = Boolean(data.pendingRelayName && !data.confirmedRelayNames?.includes(data.pendingRelayName));
  return unresolvedRelayIds.length > 0 || unresolvedPendingRelay || Boolean(data.relayKey);
}

export function assertNoLegacyRelay(data: CloudTaskData) {
  if (hasUnresolvedLegacyRelay(data)) {
    throw Object.assign(new Error(legacyRelayConflictMessage), { status: 409, legacyRelayConflict: true });
  }
}
