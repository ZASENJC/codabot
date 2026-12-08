import type {
  HarnessLinkAuditEntry,
  HarnessLinkConfig,
  HarnessLinkEnable,
  HarnessLinkOverview,
  HarnessLinkSettings,
  HarnessLinkStatus,
} from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";

// 远程联调路由（设计 harnessRemoteLinkDesign §3、§9）：按同步绑定开启，挂在 `/api/harness/remote` 下。
const bridge = () => useHost().remote;
const base = (bindingId: string) => `/sync/bindings/${bindingId}`;

export const linkOverview = () => bridge().request<HarnessLinkOverview>("GET", "/link");
export const linkConfig = () => bridge().request<HarnessLinkConfig>("GET", "/link/config");
export const linkAudit = (bindingId: string) => bridge().request<HarnessLinkAuditEntry[]>("GET", `${base(bindingId)}/linkAudit`);
export const enableLink = (bindingId: string, body: HarnessLinkEnable) => bridge().request<HarnessLinkStatus>("POST", `${base(bindingId)}/link`, body);
export const updateLink = (bindingId: string, settings: HarnessLinkSettings) => bridge().request<HarnessLinkStatus>("PATCH", `${base(bindingId)}/link`, settings);
export const disableLink = (bindingId: string) => bridge().request<unknown>("DELETE", `${base(bindingId)}/link`);
export const resumeLink = (bindingId: string) => bridge().request<unknown>("POST", `${base(bindingId)}/linkResume`);
export const stopLinkRun = (bindingId: string, reqId: string) => bridge().request<unknown>("POST", `${base(bindingId)}/linkStopRun`, { reqId });
export const deleteLinkMessage = (bindingId: string, messageId: string) =>
  bridge().request<unknown>("POST", `${base(bindingId)}/linkDeleteMessage`, { messageId });
