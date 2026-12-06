import type {
  HarnessToolkitApproval,
  HarnessToolkitApprovalReply,
  HarnessToolkitGrant,
  HarnessToolkitGrantCreate,
  HarnessToolkitGrantIssued,
} from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";

// 远程工具包对外开放（设计 harnessRemoteToolkitDesign §4、§5）：外部授权收件箱与对外 MCP 授权。
const bridge = () => useHost().remote;

export const listToolkitApprovals = () => bridge().request<HarnessToolkitApproval[]>("GET", "/toolkit/approvals");
export const answerToolkitApproval = (approvalId: string, body: HarnessToolkitApprovalReply) =>
  bridge().request<unknown>("POST", `/toolkit/approvals/${approvalId}`, body);
export const listToolkitGrants = () => bridge().request<HarnessToolkitGrant[]>("GET", "/toolkit/grants");
export const createToolkitGrant = (body: HarnessToolkitGrantCreate) => bridge().request<HarnessToolkitGrantIssued>("POST", "/toolkit/grants", body);
export const revokeToolkitGrant = (grantId: string) => bridge().request<unknown>("DELETE", `/toolkit/grants/${grantId}`);
