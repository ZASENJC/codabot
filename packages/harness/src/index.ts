// Coda Harness 公开入口：宿主先 installHarness(host)，再按需加载页面组件；内部文件只经本入口取用。
export { installHarness } from "./host";
export type {
  HarnessHost,
  HarnessWorkspace,
  HarnessWorkspaceFiles,
  HarnessWorkspaceEntry,
  HarnessTextSnapshot,
  HarnessProject,
  HarnessPulseTarget,
  HarnessNewsDraft,
  HarnessQuoteItem,
  HarnessAgentScope,
  HarnessAgentState,
  HarnessAgentHistory,
  HarnessToast,
  HarnessConfirmDialog,
  HarnessRemoteBridge,
  HarnessRemoteRequestError,
  HarnessAcpBridge,
  HarnessAcpRequestError,
  HarnessFileDropEvent,
  HarnessServicesBridge,
  HarnessSessionService,
  HarnessSessionServiceOutput,
  HarnessBrowserBridge,
  HarnessBrowserSessionSummary,
  HarnessBrowserSidebarRequest,
  AgentHandle,
  WorkspacePickerHandle,
} from "./host";

export const loadHarnessPage = () => import("./harnessPage.vue");
export { default as harnessPage } from "./harnessPage.vue";
