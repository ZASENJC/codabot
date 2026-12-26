import type {
  HarnessAccountQuota,
  HarnessCcAdapter,
  HarnessCcAttach,
  HarnessCcCreate,
  HarnessCcHistory,
  HarnessCcHistoryBatch,
  HarnessCcHistoryBatchRequest,
  HarnessCcHistoryRequest,
  HarnessCcPatch,
  HarnessCcSession,
  HarnessCcSessionList,
  HarnessConvCompose,
  HarnessConvComposeOutcome,
  HarnessConvEntry,
  HarnessConvPage,
  HarnessConvSubagent,
  HarnessRemoteConnectRequest,
  HarnessRemoteConnectResult,
  HarnessRemoteCloseMode,
  HarnessRemoteFootprint,
  HarnessRemoteForward,
  HarnessRemoteForwardList,
  HarnessRemoteForwardRequest,
  HarnessRemoteHelperConsentRequest,
  HarnessRemoteHelperStatus,
  HarnessRemoteHistory,
  HarnessRemoteHost,
  HarnessRemoteHostInput,
  HarnessRemoteHostList,
  HarnessRemoteHostPatch,
  HarnessRemoteImportPreview,
  HarnessRemoteImportRequest,
  HarnessRemoteInput,
  HarnessRemoteInputAck,
  HarnessRemoteListeningPortList,
  HarnessRemoteOpenTerminal,
  HarnessRemoteProbe,
  HarnessRemoteResize,
  HarnessRemoteResized,
  HarnessRemoteSubscribe,
  HarnessRemoteTerminal,
  HarnessRemoteTerminalList,
  HarnessRemoteUploadRequest,
  HarnessRemoteUploadResult,
} from "@coda/contracts/harnessRemote";
import { useHost, type HarnessRemoteRequestError } from "../host";

// 远程路由的类型化封装：路径相对 `/api/harness/remote`，请求头与信封由宿主桥处理。
const bridge = () => useHost().remote;

export const listHosts = () => bridge().request<HarnessRemoteHostList>("GET", "/hosts");
export const createHost = (input: HarnessRemoteHostInput) => bridge().request<HarnessRemoteHost>("POST", "/hosts", input);
export const patchHost = (hostId: string, patch: HarnessRemoteHostPatch) => bridge().request<HarnessRemoteHost>("PATCH", `/hosts/${hostId}`, patch);
export const deleteHost = (hostId: string) => bridge().request<unknown>("DELETE", `/hosts/${hostId}`);
export const previewImport = () => bridge().request<HarnessRemoteImportPreview>("POST", "/hosts/import", {});
export const importHosts = (body: HarnessRemoteImportRequest) => bridge().request<HarnessRemoteImportPreview>("POST", "/hosts/import", body);
export const connectHost = (hostId: string, body: HarnessRemoteConnectRequest) => bridge().request<HarnessRemoteConnectResult>("POST", `/hosts/${hostId}/connect`, body);
export const verifyHost = (hostId: string) => bridge().request<HarnessRemoteConnectResult>("POST", `/hosts/${hostId}/connect`, { verify: true } satisfies HarnessRemoteConnectRequest);
export const probeHost = (hostId: string) => bridge().request<HarnessRemoteProbe>("GET", `/hosts/${hostId}/probe`);
export const fetchHostUsage = (
  hostId: string,
  adapter: HarnessCcAdapter,
  options?: { terminalId?: string; force?: boolean },
  signal?: AbortSignal,
) => {
  const query = [
    `adapter=${encodeURIComponent(adapter)}`,
    options?.terminalId ? `terminalId=${encodeURIComponent(options.terminalId)}` : "",
    options?.force ? "force=1" : "",
  ]
    .filter(Boolean)
    .join("&");
  return bridge().request<HarnessAccountQuota>("GET", `/hosts/${hostId}/usage?${query}`, undefined, signal);
};
export const killSession = (hostId: string, name: string) => bridge().request<unknown>("DELETE", `/hosts/${hostId}/sessions/${name}`);
export const getFootprint = (hostId: string) => bridge().request<HarnessRemoteFootprint>("GET", `/hosts/${hostId}/footprint`);
export const getHelper = (hostId: string) => bridge().request<HarnessRemoteHelperStatus>("GET", `/hosts/${hostId}/helper`);
export const setHelperConsent = (hostId: string, consent: HarnessRemoteHelperConsentRequest["consent"]) => bridge().request<HarnessRemoteHelperStatus>("POST", `/hosts/${hostId}/helper`, { consent } satisfies HarnessRemoteHelperConsentRequest);
export const clearFootprint = (hostId: string, killSessions: boolean) => bridge().request<HarnessRemoteFootprint>("DELETE", `/hosts/${hostId}/footprint${killSessions ? "?sessions=kill" : ""}`);
export const listForwards = (hostId: string) => bridge().request<HarnessRemoteForwardList>("GET", `/hosts/${hostId}/forwards`);
export const openForward = (hostId: string, body: HarnessRemoteForwardRequest) => bridge().request<HarnessRemoteForward>("POST", `/hosts/${hostId}/forwards`, body);
export const closeForward = (forwardId: string) => bridge().request<unknown>("DELETE", `/forwards/${forwardId}`);
export const listListeningPorts = (hostId: string) => bridge().request<HarnessRemoteListeningPortList>("GET", `/hosts/${hostId}/ports`);
export const disconnectHost = (hostId: string) => bridge().request<unknown>("POST", `/hosts/${hostId}/disconnect`, {});

export const listTerminals = () => bridge().request<HarnessRemoteTerminalList>("GET", "/terminals");
export const openTerminal = (body: HarnessRemoteOpenTerminal) => bridge().request<HarnessRemoteTerminal>("POST", "/terminals", body);
export const closeTerminal = (terminalId: string, mode: HarnessRemoteCloseMode) => bridge().request<unknown>("DELETE", `/terminals/${terminalId}?mode=${mode}`);
export const terminalHistory = (terminalId: string) => bridge().request<HarnessRemoteHistory>("GET", `/terminals/${terminalId}/history`);
export const uploadFiles = (terminalId: string, body: HarnessRemoteUploadRequest) => bridge().request<HarnessRemoteUploadResult>("POST", `/terminals/${terminalId}/files`, body);
export const sendInput = (terminalId: string, body: HarnessRemoteInput) => bridge().request<HarnessRemoteInputAck>("POST", `/terminals/${terminalId}/input`, body);
export const reclaimTerminal = (terminalId: string) => bridge().request<HarnessRemoteTerminal>("POST", `/terminals/${terminalId}/reclaim`, {});
export const resizeTerminal = (terminalId: string, body: HarnessRemoteResize) => bridge().request<HarnessRemoteResized>("POST", `/terminals/${terminalId}/resize`, body);
export const subscribeEvents = (streamId: string, body: HarnessRemoteSubscribe) => bridge().request<unknown>("POST", `/events/${streamId}/subscribe`, body);
// 中栏 CC 会话（设计 harnessTermViewDesign §4.4）：末尾一页 / `before` 之前一页 / `after` 之后增量追平、按偏移取单条全文。
export const conversationPage = (terminalId: string, before?: number, limit?: number, after?: number) => {
  const query = [
    before === undefined ? "" : `before=${before}`,
    after === undefined ? "" : `after=${after}`,
    limit === undefined ? "" : `limit=${limit}`,
  ].filter(Boolean).join("&");
  return bridge().request<HarnessConvPage>("GET", `/terminals/${terminalId}/conversation${query ? `?${query}` : ""}`);
};
export const conversationItem = (terminalId: string, offset: number, index: number) =>
  bridge().request<HarnessConvEntry>("GET", `/terminals/${terminalId}/conversation/item?offset=${offset}&index=${index}`);
/** 中栏输入：按真人输入写入终端（收回 Harness 控制权、工作中原生排队、清空半句、回答编号菜单）。 */
export const conversationSubagent = (terminalId: string, agentId: string) =>
  bridge().request<HarnessConvSubagent>("GET", `/terminals/${terminalId}/conversation/subagent?agentId=${encodeURIComponent(agentId)}`);

export const composeInput = (terminalId: string, body: HarnessConvCompose) => bridge().request<HarnessConvComposeOutcome>("POST", `/terminals/${terminalId}/compose`, body);
// 中栏 CC 会话索引（§6.2）：本机只存元数据。
export const listCcSessions = () => bridge().request<HarnessCcSessionList>("GET", "/cc/sessions");
export const createCcSession = (body: HarnessCcCreate) => bridge().request<HarnessCcSession>("POST", "/cc/sessions", body);
export const patchCcSession = (sessionId: string, patch: HarnessCcPatch) => bridge().request<HarnessCcSession>("PATCH", `/cc/sessions/${sessionId}`, patch);
// 终端已结束或未入本机索引的远端历史会话：按索引或传入的定位线索在远端读取会话记录，只读（主机须已连接）。
export interface CcConversationLookup {
  hostId: string;
  adapter: HarnessCcAdapter;
  cwd?: string;
}

export const ccConversationPage = (
  sessionId: string,
  before?: number,
  limit?: number,
  after?: number,
  lookup?: CcConversationLookup,
) => {
  const query = [
    before === undefined ? "" : `before=${before}`,
    after === undefined ? "" : `after=${after}`,
    limit === undefined ? "" : `limit=${limit}`,
    lookup?.hostId ? `hostId=${encodeURIComponent(lookup.hostId)}` : "",
    lookup?.adapter ? `adapter=${encodeURIComponent(lookup.adapter)}` : "",
    lookup?.cwd ? `cwd=${encodeURIComponent(lookup.cwd)}` : "",
  ].filter(Boolean).join("&");
  return bridge().request<HarnessConvPage>("GET", `/cc/sessions/${sessionId}/conversation${query ? `?${query}` : ""}`);
};
export const deleteCcSession = (sessionId: string, mode?: HarnessRemoteCloseMode) => bridge().request<unknown>("DELETE", `/cc/sessions/${sessionId}${mode ? `?mode=${mode}` : ""}`);
export const attachCcSession = (body: HarnessCcAttach) => bridge().request<HarnessCcSession>("POST", "/cc/attach", body);
export const ccHistory = (
  hostId: string,
  cwd: string,
  adapter?: HarnessCcAdapter,
  filterByCwd?: boolean,
  limit?: number,
) => {
  const body: HarnessCcHistoryRequest = { cwd };
  if (adapter) body.adapter = adapter;
  if (filterByCwd !== undefined) body.filterByCwd = filterByCwd;
  if (limit !== undefined) body.limit = limit;
  return bridge().request<HarnessCcHistory>("POST", `/hosts/${hostId}/cc/history`, body);
};
export const ccHistoryBatch = (hostId: string, body: HarnessCcHistoryBatchRequest) =>
  bridge().request<HarnessCcHistoryBatch>("POST", `/hosts/${hostId}/cc/history/batch`, body);

export function errorCode(error: unknown) {
  return (error as Partial<HarnessRemoteRequestError> | null)?.code ?? "";
}

/** 传输由主人取消，不算出错。 */
export const isTransferCancelled = (error: unknown) => errorCode(error) === "TRANSFER_CANCELLED";

/** 出错的主机（目前只有 `HOST_KEY_CHANGED` 带：经跳板连接时可能是途经的一跳）。 */
export function errorHostId(error: unknown) {
  return (error as Partial<HarnessRemoteRequestError> | null)?.hostId;
}

export function errorMessage(error: unknown, fallback: string) {
  return error instanceof Error && error.message ? error.message : fallback;
}
