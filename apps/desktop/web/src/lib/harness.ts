import type {
  HarnessAcpBridge,
  HarnessAcpRequestError,
  HarnessBrowserBridge,
  HarnessHost,
  HarnessRemoteBridge,
  HarnessRemoteRequestError,
  HarnessServicesBridge,
  HarnessSessionService,
  HarnessSessionServiceOutput,
} from "@coda/harness";
import {
  browserSessions,
  browserSidebarRequest,
  requestBrowserSidebar,
  setBrowserSidebarState,
} from "@/components/builtinTools/browser/browserState";
import { harnessAcpApiBase } from "@coda/contracts/harnessAcp";
import { onFileDrop } from "@/lib/fileDrop";
import { notifyAttention } from "@/lib/notifications";
import { harnessRemoteApiBase } from "@coda/contracts/harnessRemote";
import router from "@/router";
import harnessMark from "@/components/bot/harnessMark.vue";
import pixelStatusIcon from "@/components/bot/pixelStatusIcon.vue";
import thinkingSlider from "@/components/thinkingSlider.vue";
import { modelIcon } from "@coda/model-icons";
import settingsPanel from "@/components/settings/index.vue";
import agent from "@/components/agent/index.vue";
import { agentScopeKey } from "@/components/agent/scope";
import workspacePicker from "@/components/workspacePicker.vue";
import memoryPanel from "@/components/memory/memoryPanel.vue";
import messageMarkdown from "@/components/messageMarkdown.vue";
import actionButton from "@/components/ui/actionButton.vue";
import glowField from "@/components/ui/glowField.vue";
import imageEditor from "@/components/ui/imageEditor/index.vue";
import imageGenCard from "@/components/ui/imageGenCard.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import trajectoryGraph from "@/components/ui/trajectoryGraph/trajectoryGraph.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import checkBox from "@/components/ui/checkBox.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import useWorkspaceFiles, { isMediaFile } from "@/lib/workspaceFiles";
import { readClipboardText, writeClipboardText } from "@/lib/clipboard";
import { openExternalUrl } from "@/lib/externalLinks";
import { clientId } from "@/lib/projectLease";
import { useHarnessWorkspaceStore } from "@/stores/harnessWorkspace";
import { isStandaloneApp } from "@/lib/appProduct";
import { hostCapabilities } from "@/lib/host";
import { kernelPrefs } from "@/lib/kernelPrefs";
import { hasInsetTitlebar, isDesktop, isRemoteConnection } from "@/lib/platform";
import { paneContext, paneNarrowScreen } from "@/lib/paneContext";
import { appMode, pendingHarnessDirectory, pendingHarnessNewsDraft, pendingHarnessPulseTarget } from "@/lib/appMode";
import { appShortcutHintFor, matchAppShortcut } from "@/lib/appShortcuts";
import { useMenuCommand } from "@/lib/menuCommand";
import { keptHarnessRoute, registerHarnessLeaveGuard } from "@/lib/modeRoute";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadHarnessModule } from "@/lib/harnessSource";
import { locale } from "@coda/i18n/vue";
import { defineAsyncComponent } from "vue";

// Coda Harness（@coda/harness）只经这里接入：宿主在加载前注入 HarnessHost，路由只经 loadHarness() 取用其公开入口。
const remoteHeaders = () => ({ "x-coda-desktop": "1", "x-coda-workspace": "1", "Accept-Language": locale.value });

function remoteError(status: number, code: string, message: string, hostId?: string): HarnessRemoteRequestError {
  return Object.assign(new Error(message), { status, code }, hostId ? { hostId } : {});
}

// 运行时失败信封为 `{ code: HTTP 状态, data: { code: 错误码 }, message }`：路由错误码在 `data.code`，顶层 `code` 是数字。
function envelopeCode(result: unknown) {
  const envelope = result as { code?: unknown; data?: { code?: unknown } | null } | null;
  const code = envelope?.data?.code ?? envelope?.code;
  return typeof code === "string" ? code : "";
}

// 出错的主机（如经跳板连接时指纹变化的那一跳）在 `data.hostId`。
function envelopeHostId(result: unknown) {
  const hostId = (result as { data?: { hostId?: unknown } | null } | null)?.data?.hostId;
  return typeof hostId === "string" ? hostId : undefined;
}

async function remoteRequest<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const headers: Record<string, string> = remoteHeaders();
  if (body !== undefined) headers["Content-Type"] = "application/json";
  let response: Response;
  try {
    response = await fetch(`${harnessRemoteApiBase}${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal });
  } catch (error) {
    if (signal?.aborted) throw error;
    throw remoteError(0, "", "无法连接本机服务，请稍后重试");
  }
  const result = await response.json().catch(() => null) as { code?: unknown; data?: T; message?: unknown } | null;
  if (!response.ok) {
    const message = typeof result?.message === "string" && result.message ? result.message : `远程请求失败（${response.status}）`;
    throw remoteError(response.status, envelopeCode(result), message, envelopeHostId(result));
  }
  return result?.data as T;
}

// NDJSON 事件流：逐行解析，空行为心跳；流被服务端结束时视为中断，由调用方重连。
async function remoteStream(path: string, onEvent: (event: unknown) => void, signal: AbortSignal) {
  const response = await fetch(`${harnessRemoteApiBase}${path}`, { headers: remoteHeaders(), signal });
  if (!response.ok) {
    const result = await response.json().catch(() => null);
    throw remoteError(response.status, envelopeCode(result), typeof result?.message === "string" ? result.message : `事件流请求失败（${response.status}）`);
  }
  if (!response.body) throw remoteError(0, "", "未收到事件流");
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let pending = "";
  try {
    while (true) {
      const { value, done } = await reader.read();
      pending += value ?? "";
      const lines = pending.split("\n");
      pending = done ? "" : lines.pop() ?? "";
      for (const line of lines) if (line.trim()) onEvent(JSON.parse(line));
      if (done) throw remoteError(0, "", "事件流连接已中断");
    }
  } finally {
    await reader.cancel().catch(() => {});
  }
}

async function openExternal(url: string) {
  if (!/^https?:\/\//i.test(url)) throw new Error("只允许打开 http / https 链接");
  if (!openExternalUrl(url)) throw new Error("链接地址无效");
}

// 路径可能来自会话内容：只收本机（含 WSL）的完整路径，不去访问网络上的其他主机。
const localFullPath = /^(?:\/(?![\\/])|[a-z]:[\\/]|[\\/]{2}wsl(?:\$|\.localhost)[\\/])/iu;

async function revealInFileManager(path: string) {
  if (!localFullPath.test(path)) throw new Error("只能定位本机上的完整路径");
  // 后端收「目录 + 其中的相对路径」。以分隔符结尾时没有名称，用 `.` 指目录本身：空串是打开它，macOS 上会启动应用。
  const name = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1;
  await useWorkspaceFiles(path.slice(0, name)).reveal(path.slice(name) || ".");
}

const remote: HarnessRemoteBridge = {
  request: remoteRequest,
  stream: remoteStream,
  revealInFileManager,
  openExternal,
  writeClipboard: writeClipboardText,
  readClipboard: readClipboardText,
  onFileDrop,
  // 经本机运行时让桌面外壳发起系统拖拽；请求在拖拽会话结束（放下或取消）后才返回，失败会 reject。
  startFileDrag: async paths => { await remoteRequest("POST", "/stages/drag", { paths }); },
};

// ACP 单次请求的客户端兜底超时：覆盖后端冷启动、模型目录拉取与 RPC 耗时，同时防止连接异常时界面无限转圈。
function acpRequestTimeoutMs(path: string): number {
  const clean = path.split("?", 1)[0] ?? "";
  if (clean === "/auth") return 330_000;
  // 冷启动可能串行等待初始化、目录、建线程与 turn/start，单轮合计可超过 110 秒。
  if (clean.endsWith("/prompt") || clean.endsWith("/codex")) return 150_000;
  if (
    clean === "/status"
    || clean === "/sessions/list"
    || clean === "/sessions/create"
    || clean === "/sessions/open"
    || clean.endsWith("/fork")
  ) {
    return 90_000;
  }
  return 45_000;
}

const acp: HarnessAcpBridge = {
  async request<T>(method: "GET" | "POST" | "PATCH" | "DELETE", path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
    const headers: Record<string, string> = remoteHeaders();
    if (body !== undefined) headers["Content-Type"] = "application/json";
    const timeoutSignal = AbortSignal.timeout(acpRequestTimeoutMs(path));
    const requestSignal = signal ? AbortSignal.any([signal, timeoutSignal]) : timeoutSignal;
    let response: Response;
    try {
      response = await fetch(`${harnessAcpApiBase}${path}`, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: requestSignal,
      });
    } catch (error) {
      if (signal?.aborted) throw error;
      if (timeoutSignal.aborted) {
        throw Object.assign(new Error("请求本机服务超时，请稍后重试"), { status: 0, code: "TIMEOUT" }) as HarnessAcpRequestError;
      }
      throw Object.assign(new Error("无法连接本机服务，请稍后重试"), { status: 0, code: "" }) as HarnessAcpRequestError;
    }
    const result = await response.json().catch(() => null) as { code?: unknown; data?: T; message?: unknown } | null;
    if (signal?.aborted) throw signal.reason;
    if (timeoutSignal.aborted) {
      throw Object.assign(new Error("请求本机服务超时，请稍后重试"), { status: 0, code: "TIMEOUT" }) as HarnessAcpRequestError;
    }
    if (!response.ok) {
      const message = typeof result?.message === "string" && result.message ? result.message : `ACP 请求失败（${response.status}）`;
      throw Object.assign(new Error(message), { status: response.status, code: envelopeCode(result) }) as HarnessAcpRequestError;
    }
    return result?.data as T;
  },
  async stream(path: string, onEvent: (event: unknown) => void, signal: AbortSignal) {
    const response = await fetch(`${harnessAcpApiBase}${path}`, { headers: remoteHeaders(), signal });
    if (!response.ok) {
      const result = await response.json().catch(() => null);
      throw Object.assign(
        new Error(typeof result?.message === "string" && result.message ? result.message : `ACP 事件流请求失败（${response.status}）`),
        { status: response.status, code: envelopeCode(result) },
      ) as HarnessAcpRequestError;
    }
    if (!response.body) throw Object.assign(new Error("未收到 ACP 事件流"), { status: 0, code: "" }) as HarnessAcpRequestError;
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let pending = "";
    try {
      while (true) {
        const { value, done } = await reader.read();
        pending += value ?? "";
        const lines = pending.split("\n");
        pending = done ? "" : lines.pop() ?? "";
        for (const line of lines) if (line.trim()) onEvent(JSON.parse(line));
        if (done) throw Object.assign(new Error("ACP 事件流连接已中断"), { status: 0, code: "" }) as HarnessAcpRequestError;
      }
    } finally {
      await reader.cancel().catch(() => {});
    }
  },
};

// 会话后台服务走工作台历史管理面（`/api/agent/services*`）：带工作区与租约头，由运行时按目录、会话与本机主人核验。
async function servicesRequest<T>(method: "GET" | "POST", path: string, params: Record<string, string>, signal?: AbortSignal): Promise<T> {
  const headers: Record<string, string> = { "x-coda-workspace": "1", "x-coda-lease": clientId(), "Accept-Language": locale.value };
  const query = method === "GET" ? `?${new URLSearchParams(params)}` : "";
  if (method === "POST") headers["Content-Type"] = "application/json";
  const response = await fetch(`/api/agent/services${path}${query}`, {
    method, headers, body: method === "POST" ? JSON.stringify(params) : undefined, signal,
  });
  const result = await response.json().catch(() => null) as { data?: T; message?: unknown } | null;
  if (!response.ok) throw new Error(typeof result?.message === "string" && result.message ? result.message : `后台服务请求失败（${response.status}）`);
  return result?.data as T;
}

const services: HarnessServicesBridge = {
  async list(directory, sessionFile, signal) {
    const data = await servicesRequest<{ services: HarnessSessionService[] }>("GET", "", { directory, sessionFile }, signal);
    return data?.services ?? [];
  },
  output: (directory, sessionFile, id, signal) =>
    servicesRequest<HarnessSessionServiceOutput>("GET", "/output", { directory, sessionFile, id }, signal),
  async stop(directory, sessionFile, id) {
    await servicesRequest("POST", "/stop", { directory, sessionFile, id });
  },
  async sessions(directory, signal) {
    const data = await servicesRequest<{ sessions: string[] }>("GET", "/sessions", { directory }, signal);
    return data?.sessions ?? [];
  },
};

const browser: HarnessBrowserBridge = {
  sessions: browserSessions,
  sidebarRequest: browserSidebarRequest,
  openInSidebar: requestBrowserSidebar,
  setSidebarState: setBrowserSidebarState,
};

function createHarnessHost(): HarnessHost {
  return {
    remote,
    acp,
    services,
    browser,
    workspace: useHarnessWorkspaceStore(),
    pendingDirectory: pendingHarnessDirectory,
    pendingPulseTarget: pendingHarnessPulseTarget,
    pendingNewsDraft: pendingHarnessNewsDraft,
    useWorkspaceFiles,
    isMediaFile,
    leaseClientId: clientId,
    hostCapabilities: {
      agent: hostCapabilities.agent,
      kernelManage: isDesktop && !isRemoteConnection,
    },
    kernelPrefs,
    hasInsetTitlebar,
    isStandaloneApp,
    narrowScreen: paneNarrowScreen("harness"),
    pane: paneContext("harness"),
    appMode,
    useMenuCommand,
    appShortcutHint: appShortcutHintFor,
    isAppShortcut: event => Boolean(matchAppShortcut(event)),
    agentScopeKey,
    toast,
    confirmDialog,
    notifyAttention,
    exitHarness: () => router.push("/coda"),
    // 切到其他一级入口时 Harness 页面留在后台；关闭或删除 Harness 时先清掉保留的路由，照常走离开确认。
    staysInBackground: () => Boolean(keptHarnessRoute.value),
    registerLeaveGuard: registerHarnessLeaveGuard,
    components: {
      agent,
      settings: settingsPanel,
      workspacePicker,
      actionButton,
      dropdownMenu,
      dropdownItem,
      modalDialog,
      popoverPanel,
      selectBox,
      selectOption,
      checkBox,
      textInput,
      memoryPanel,
      harnessMark,
      thinkingSlider,
      modelIcon,
      glowField,
      imageGenCard,
      imageEditor,
      spinnerIcon,
      pixelStatusIcon,
      markdownView: defineAsyncComponent(() => import("@/components/harnessMarkdown.vue")),
      messageMarkdown,
      browserPane: defineAsyncComponent(() => import("@/components/builtinTools/browser/browserSidebarPane.vue")),
      browserPreview: defineAsyncComponent(() => import("@/components/builtinTools/browser/browserPanel.vue")),
      trajectoryGraph,
    },
  };
}

let host: HarnessHost | undefined;

export async function loadHarness() {
  await ensureElementPlus();
  const harness = await loadHarnessModule();
  harness.installHarness(host ??= createHarnessHost());
  return harness;
}
