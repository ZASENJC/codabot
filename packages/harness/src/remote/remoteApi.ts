import type {
  HarnessRemoteConnectRequest,
  HarnessRemoteConnectResult,
  HarnessRemoteHost,
  HarnessRemoteHostInput,
  HarnessRemoteHostList,
  HarnessRemoteHostPatch,
  HarnessRemoteImportPreview,
  HarnessRemoteInput,
  HarnessRemoteInputAck,
  HarnessRemoteOpenTerminal,
  HarnessRemoteResize,
  HarnessRemoteSubscribe,
  HarnessRemoteTerminal,
  HarnessRemoteTerminalList,
} from "@coda/contracts/harnessRemote";
import { useHost, type HarnessRemoteRequestError } from "../host";

// 远程路由的类型化封装：路径相对 `/api/harness/remote`，请求头与信封由宿主桥处理。
const bridge = () => useHost().remote;

export const listHosts = () => bridge().request<HarnessRemoteHostList>("GET", "/hosts");
export const createHost = (input: HarnessRemoteHostInput) => bridge().request<HarnessRemoteHost>("POST", "/hosts", input);
export const patchHost = (hostId: string, patch: HarnessRemoteHostPatch) => bridge().request<HarnessRemoteHost>("PATCH", `/hosts/${hostId}`, patch);
export const deleteHost = (hostId: string) => bridge().request<unknown>("DELETE", `/hosts/${hostId}`);
export const previewImport = () => bridge().request<HarnessRemoteImportPreview>("POST", "/hosts/import", {});
export const importHosts = (aliases: string[]) => bridge().request<unknown>("POST", "/hosts/import", { aliases });
export const connectHost = (hostId: string, body: HarnessRemoteConnectRequest) => bridge().request<HarnessRemoteConnectResult>("POST", `/hosts/${hostId}/connect`, body);
export const disconnectHost = (hostId: string) => bridge().request<unknown>("POST", `/hosts/${hostId}/disconnect`, {});

export const listTerminals = () => bridge().request<HarnessRemoteTerminalList>("GET", "/terminals");
export const openTerminal = (body: HarnessRemoteOpenTerminal) => bridge().request<HarnessRemoteTerminal>("POST", "/terminals", body);
export const closeTerminal = (terminalId: string) => bridge().request<unknown>("DELETE", `/terminals/${terminalId}`);
export const sendInput = (terminalId: string, body: HarnessRemoteInput) => bridge().request<HarnessRemoteInputAck>("POST", `/terminals/${terminalId}/input`, body);
export const resizeTerminal = (terminalId: string, body: HarnessRemoteResize) => bridge().request<unknown>("POST", `/terminals/${terminalId}/resize`, body);
export const subscribeEvents = (streamId: string, body: HarnessRemoteSubscribe) => bridge().request<unknown>("POST", `/events/${streamId}/subscribe`, body);

export function errorCode(error: unknown) {
  return (error as Partial<HarnessRemoteRequestError> | null)?.code ?? "";
}

export function errorMessage(error: unknown, fallback: string) {
  return error instanceof Error && error.message ? error.message : fallback;
}
