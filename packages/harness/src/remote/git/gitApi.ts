import type { HarnessRemoteGitDiff, HarnessRemoteGitDiffRequest, HarnessRemoteGitStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";

// 远端 git 审阅路由的类型化封装（只读）：路径相对 `/api/harness/remote`，路径一律放在 JSON 请求体里。
const bridge = () => useHost().remote;
const gitPath = (hostId: string, action: string) => `/hosts/${hostId}/git/${action}`;

export const getGitStatus = (hostId: string, path: string) => bridge().request<HarnessRemoteGitStatus>("POST", gitPath(hostId, "status"), { path });
export const getGitDiff = (hostId: string, body: HarnessRemoteGitDiffRequest) => bridge().request<HarnessRemoteGitDiff>("POST", gitPath(hostId, "diff"), body);

/** 失败文案：沿用后端中文消息。 */
export function gitErrorText(error: unknown, fallback: string) {
  return error instanceof Error && error.message ? error.message : fallback;
}
