import { computed, inject, ref, shallowRef, watch, type InjectionKey } from "vue";
import type {
  HarnessRemoteEvent,
  HarnessRemoteFileProgress,
  HarnessRemoteForward,
  HarnessRemoteHost,
  HarnessRemoteHostState,
  HarnessRemoteTerminal,
  HarnessRemoteTransferStatus,
} from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { agentName } from "./agentBadge";
import { forgetForward, rememberForward, rememberedForwards, sameTarget } from "./ports/portMemory";
import * as api from "./remoteApi";
import { useSyncStore } from "./sync/syncStore";
import { useToolkitStore } from "./toolkit/toolkitStore";
import { useLinkStore } from "./link/linkStore";

export type TerminalFeedEvent = Extract<HarnessRemoteEvent, { type: "term.snapshot" | "term.output" }>;
type TerminalFeed = (event: TerminalFeedEvent) => void;
/** 中栏 CC 会话的推送：会话记录增量、屏幕实时层，以及事件流重连（`resync`：可能漏了推送，重新拉取末页）。 */
export type ConversationFeedEvent = Extract<HarnessRemoteEvent, { type: "term.transcript" | "term.live" }> | { type: "resync" };
type ConversationFeed = (event: ConversationFeedEvent) => void;

// 远程面板的两个视图：终端与远端文件（检视栏的远程面与首页侧边栏共用）。
export type RemotePanelView = "terminal" | "files";

const reconnectMaxMs = 10_000;
const verifyDebounceMs = 800;
const uploadDoneKeepMs = 4000;
const subRetryDelaysMs = [250, 750, 2000];
const focusRequestMs = 3000;

/** 单个终端的一次上传进度（`percent` 为 0–100）。 */
export type UploadItem = { uploadId: string; name: string; percent: number; status: HarnessRemoteTransferStatus; error?: string };
/** 终端输出中检测到的本地端口，等待用户确认转发。 */
export type PortHint = { hostId: string; port: number; text: string };

function sleep(ms: number, signal: AbortSignal) {
  return new Promise<void>(resolve => {
    const timer = setTimeout(done, ms);
    function done() { clearTimeout(timer); signal.removeEventListener("abort", done); resolve(); }
    signal.addEventListener("abort", done);
  });
}

// 主人点过「知道了」的「由 Harness 打开」提示条，按终端记。终端 id 由后端在打开时随机生成、只在本次运行内有效，
// 而切换标签会重挂终端视图、每次进入 Harness 页面也会重建远程会话，所以记在模块里：本次运行内同一终端只提示一次。
export const dismissedOpenedBars = new Set<string>();

// 每个 Harness 页面一个远程会话：持有主机 / 终端状态与唯一事件流；终端视图卸载（侧边栏隐藏、工作区切换）不影响后端终端，重新挂载后订阅即得快照。
export function createRemoteSession() {
  const { remote, toast } = useHost();
  const syncStore = useSyncStore();
  const toolkitStore = useToolkitStore();
  const linkStore = useLinkStore();
  const hosts = ref<HarnessRemoteHost[]>([]);
  const hostStates = ref<Record<string, HarnessRemoteHostState>>({});
  const terminals = ref<HarnessRemoteTerminal[]>([]);
  const selectedHostId = ref("");
  const activeTerminalId = ref("");
  const explicitTerminalId = ref("");
  const loaded = ref(false);
  const loadError = ref("");
  const streamOnline = ref(false);
  // 首页「连接远程 VPS」请求：远程标签挂载后消费（已有主机时打开添加主机对话框，否则先展示本机导入列表）。
  const pendingAddHost = ref(false);
  const uploads = ref<Record<string, UploadItem[]>>({});
  const portHints = ref<Record<string, PortHint[]>>({});
  const forwards = ref<Record<string, HarnessRemoteForward[]>>({});
  // 远端文件栏传输进度（`files.progress`，按 opId）。
  const fileProgress = ref<Record<string, HarnessRemoteFileProgress>>({});
  // 系统拖放悬停中的终端（用于高亮落点）。
  const dropTargetId = ref("");
  // 新终端首个快照到达后以真人按键方式键入的命令（提权或 linger 等，由用户确认后在可见终端执行）。
  const pendingCommands = new Map<string, string>();
  // tmux 终端的历史缓存：同一终端只拉取一次，重连后失效。
  const histories = new Map<string, Uint8Array>();
  // 已移除的终端（id 不会复用）。后端发出 `term.removed` 之后仍可能再发它的 `term.state`：关闭时 PTY 读取任务补发的「已结束」、
  // Agent 跟踪任务的状态更新；移除之前发出的列表请求也可能在之后才返回。这些都不能把标签加回来，否则留下一个要刷新才消失的占位。
  const removedIds = new Set<string>();

  const selectedHost = computed(() => hosts.value.find(item => item.hostId === selectedHostId.value));
  const selectedState = computed(() => hostStates.value[selectedHostId.value]);
  const connectedCount = computed(() => Object.values(hostStates.value).filter(item => item.status === "connected").length);
  const hostTerminals = computed(() => terminals.value.filter(item => item.hostId === selectedHostId.value));
  const activeTerminal = computed(() => hostTerminals.value.find(item => item.terminalId === activeTerminalId.value));

  const feeds = new Map<string, TerminalFeed>();
  const wanted = new Set<string>();
  const pendingResync = new Set<string>();
  // 中栏 CC 会话订阅（设计 harnessTermViewDesign §4.3）：与终端画面订阅分开，中栏看会话不必挂终端视图。
  const conversations = new Map<string, ConversationFeed>();
  let streamId = "";
  let lastSubKey = "";
  let subSeq = 0;
  let latestIntentId = 0;
  let hasConnected = false;
  let refreshing: Promise<void> | undefined;
  let controller: AbortController | undefined;
  let pushTimer: ReturnType<typeof setTimeout> | undefined;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let backoff = 500;

  function applyHostList(list: { hosts: HarnessRemoteHost[]; states: HarnessRemoteHostState[] }) {
    hosts.value = list.hosts;
    hostStates.value = Object.fromEntries(list.states.map(item => [item.hostId, item]));
    if (!hosts.value.some(item => item.hostId === selectedHostId.value)) selectHost(hosts.value[0]?.hostId ?? "");
  }

  function applyTerminals(list: HarnessRemoteTerminal[]) {
    terminals.value = list.filter(item => !removedIds.has(item.terminalId));
    ensureActiveTerminal();
  }

  // 只记最近一批，足够挡住这类迟到的事件与应答。
  function markRemoved(terminalId: string) {
    removedIds.add(terminalId);
    if (removedIds.size > 200) removedIds.delete(removedIds.values().next().value!);
  }

  // 自动选中不会落到「由 Harness 打开」的标签上：它们只在标签栏出现，由真人点击后才激活。
  function ensureActiveTerminal() {
    if (hostTerminals.value.some(item => item.terminalId === activeTerminalId.value)) return;
    activeTerminalId.value = hostTerminals.value.find(item => item.openedBy !== "harness")?.terminalId ?? "";
  }

  // Harness 接管期间，远端出现需要真人的对话框或回到空闲时提醒（宿主尚无系统通知接口，先用面板内提示）。
  function notifyAgentChange(before: HarnessRemoteTerminal | undefined, after: HarnessRemoteTerminal) {
    if (after.control.kind !== "harness" || !before || before.agent.state === after.agent.state) return;
    const became = after.agent.state;
    if (became !== "awaitingHuman" && !(became === "idle" && before.agent.state === "working")) return;
    const message = became === "idle" ? `${after.title}：${agentName(after)} 已回到空闲` : `${after.title}：${agentName(after)} 正在等待你处理`;
    toast.info({ message, type: became === "idle" ? "info" : "warning", onClick: () => { selectTerminal(after.terminalId); requestFocus(after.terminalId); } });
  }

  // 空闲超时被后端自动结束的终端：提示一次；中栏会话留在左栏，可读记录、可续接。
  function notifyIdleClosed(event: Extract<HarnessRemoteEvent, { type: "term.idleClosed" }>) {
    const minutes = event.idleMinutes;
    const span = minutes % 60 === 0 ? `${minutes / 60} 小时` : `${minutes} 分钟`;
    const host = hosts.value.find(item => item.hostId === event.hostId)?.alias;
    const where = host ? `（${host}）` : "";
    const tail = event.sessionId ? "，会话记录仍在左栏，可随时续接" : "";
    toast.info({ message: `「${event.title}」${where}空闲超过 ${span}，已自动结束${tail}`, duration: 8000, showClose: true });
  }

  type ControlGateHandle = { readonly busy: boolean; reclaimNow(): Promise<boolean> };
  const controlGates = new Map<string, ControlGateHandle>();

  function registerControlGate(terminalId: string, gate: ControlGateHandle) {
    controlGates.set(terminalId, gate);
    return () => {
      if (controlGates.get(terminalId) === gate) controlGates.delete(terminalId);
    };
  }

  function isControlBusy(terminalId: string) {
    return controlGates.get(terminalId)?.busy ?? false;
  }

  // 拖入文件前优先复用当前终端视图的收回闸门（与键盘输入共用串行队列），视图未挂载时直接向后端收回。
  async function ensureHumanControl(terminalId: string): Promise<boolean> {
    const gate = controlGates.get(terminalId);
    if (gate) return gate.reclaimNow();
    const terminal = terminals.value.find(item => item.terminalId === terminalId);
    if (!terminal) return false;
    if (terminal.control.kind !== "harness") return true;
    try {
      const updated = await reclaimTerminal(terminalId);
      return updated.control.kind !== "harness";
    } catch (error) {
      toast.error(api.errorMessage(error, "收回控制权失败"));
      return false;
    }
  }

  async function reclaimTerminal(terminalId: string) {
    const terminal = await api.reclaimTerminal(terminalId);
    upsertTerminal(terminal);
    return terminal;
  }

  function refresh() {
    if (refreshing) return refreshing;
    refreshing = (async () => {
      try {
        const [hostList, terminalList] = await Promise.all([api.listHosts(), api.listTerminals()]);
        applyHostList(hostList);
        applyTerminals(terminalList.terminals);
        loadError.value = "";
      } catch (error) {
        loadError.value = api.errorMessage(error, "读取远程主机失败");
      } finally {
        loaded.value = true;
        refreshing = undefined;
      }
    })();
    return refreshing;
  }

  function setHostState(state: HarnessRemoteHostState) {
    hostStates.value = { ...hostStates.value, [state.hostId]: state };
  }

  // 换主机时重新选标签；仍是同一台主机（如切换左侧工程时的左右对齐）保留正在看的终端。
  function selectHost(hostId: string) {
    if (hostId !== selectedHostId.value) activeTerminalId.value = "";
    explicitTerminalId.value = "";
    selectedHostId.value = hostId;
    ensureActiveTerminal();
  }

  // 选中指定终端并同步切换到它所属的主机；仅在终端存在（或调用方显式给出兜底主机，如列表刷新完成前跳转）时生效。
  function selectTerminal(terminalId: string, fallbackHostId?: string) {
    const terminal = terminals.value.find(item => item.terminalId === terminalId);
    const targetHostId = terminal?.hostId ?? fallbackHostId;
    if (!targetHostId) return;
    if (loaded.value && !hosts.value.some(item => item.hostId === targetHostId)) return;
    if (targetHostId !== selectedHostId.value) selectedHostId.value = targetHostId;
    explicitTerminalId.value = terminalId;
    activeTerminalId.value = terminalId;
  }

  // 键盘焦点只在用户主动点标签、新建或接入终端、点「去终端」时交给终端：这里登记一次，由终端视图取用。
  // 自动重连、按工程换标签、右栏跟随中栏会话引起的重新挂载没有登记，不会把正在别处输入的按键带到远端。
  // 新建与续接要等一会儿，期间用户已在别的输入框里打字就不登记；登记之后又按键或点了别处即作废，也只短时间有效，
  // 不留给之后的自动挂载。
  const focusRequest = shallowRef<{ terminalId: string; at: number }>();
  function requestFocus(terminalId: string) {
    const active = document.activeElement;
    const typing = active instanceof HTMLElement && !active.closest(".xterm") && (active.isContentEditable || active.matches("input, textarea"));
    if (typing) return;
    focusRequest.value = { terminalId, at: Date.now() };
    window.addEventListener("keydown", dropFocusRequest, true);
    window.addEventListener("pointerdown", dropFocusRequest, true);
  }

  function dropFocusRequest() {
    focusRequest.value = undefined;
    window.removeEventListener("keydown", dropFocusRequest, true);
    window.removeEventListener("pointerdown", dropFocusRequest, true);
  }

  function takeFocus(terminalId: string) {
    const request = focusRequest.value;
    if (request?.terminalId !== terminalId) return false;
    dropFocusRequest();
    return Date.now() - request.at < focusRequestMs;
  }

  // 当前工程的同步绑定（工程根目录的优先，其次工程子目录的）即该工程的远端工作区：打开或切换工程（含重启后恢复）、绑定载入、绑定所在主机出现在主机列表时选中该主机；
  // 只在这几样变化时生效，之后用户手动切换主机、主机列表照常刷新都不会被改回。
  const projectBinding = computed(() => syncStore.forProject(syncStore.workspaceDirectory.value)[0]?.binding);
  watch(
    () => {
      const binding = projectBinding.value;
      if (!binding || !hosts.value.some(item => item.hostId === binding.hostId)) return "";
      return `${syncStore.workspaceDirectory.value}|${binding.bindingId}`;
    },
    key => {
      const hostId = projectBinding.value?.hostId;
      if (key && hostId && hostId !== selectedHostId.value) selectHost(hostId);
    },
    { immediate: true },
  );

  function upsertTerminal(terminal: HarnessRemoteTerminal) {
    if (removedIds.has(terminal.terminalId)) return;
    const index = terminals.value.findIndex(item => item.terminalId === terminal.terminalId);
    if (index >= 0) terminals.value.splice(index, 1, terminal);
    else terminals.value.push(terminal);
  }

  function handleEvent(raw: unknown) {
    const event = raw as HarnessRemoteEvent;
    if (event.type === "hello") {
      const reconnected = hasConnected;
      hasConnected = true;
      streamId = event.streamId;
      lastSubKey = "";
      backoff = 500;
      streamOnline.value = true;
      toolkitStore.reset();
      if (reconnected) {
        for (const feed of conversations.values()) feed({ type: "resync" });
        void refresh();
      } else if (!loaded.value && !refreshing) {
        void refresh();
      }
      void syncStore.load();
      void linkStore.load();
      pushSubscription();
    } else if (event.type === "term.snapshot" || event.type === "term.output") {
      feeds.get(event.terminalId)?.(event);
    } else if (event.type === "term.state") {
      if (removedIds.has(event.terminal.terminalId)) return;
      const before = terminals.value.find(item => item.terminalId === event.terminal.terminalId);
      if (before?.status === "reconnecting" && event.terminal.status === "running") histories.delete(before.terminalId);
      upsertTerminal(event.terminal);
      notifyAgentChange(before, event.terminal);
      if (event.terminal.hostId === selectedHostId.value && !activeTerminalId.value && event.terminal.openedBy !== "harness") activeTerminalId.value = event.terminal.terminalId;
    } else if (event.type === "term.transcript" || event.type === "term.live") {
      conversations.get(event.terminalId)?.(event);
    } else if (event.type === "term.removed") {
      markRemoved(event.terminalId);
      terminals.value = terminals.value.filter(item => item.terminalId !== event.terminalId);
      forgetTerminal(event.terminalId);
      ensureActiveTerminal();
    } else if (event.type === "term.idleClosed") {
      notifyIdleClosed(event);
    } else if (event.type === "host.state") {
      setHostState(event.state);
    } else if (event.type === "upload.progress") {
      applyUpload(event);
    } else if (event.type === "term.portHint") {
      addPortHint(event.terminalId, { hostId: event.hostId, port: event.port, text: event.text });
    } else if (event.type === "files.progress") {
      fileProgress.value = { ...fileProgress.value, [event.progress.opId]: event.progress };
    } else if (event.type === "forward.state") {
      upsertForward(event.forward);
    } else if (event.type === "forward.removed") {
      forwards.value = { ...forwards.value, [event.hostId]: (forwards.value[event.hostId] ?? []).filter(item => item.forwardId !== event.forwardId) };
    } else if (!toolkitStore.handleEvent(event) && !linkStore.handleEvent(event)) {
      syncStore.handleEvent(event);
    }
  }

  function forgetTerminal(terminalId: string) {
    controlGates.delete(terminalId);
    dismissedOpenedBars.delete(terminalId);
    histories.delete(terminalId);
    pendingCommands.delete(terminalId);
    const restUploads = { ...uploads.value };
    const restHints = { ...portHints.value };
    delete restUploads[terminalId];
    delete restHints[terminalId];
    uploads.value = restUploads;
    portHints.value = restHints;
  }

  function applyUpload(event: Extract<HarnessRemoteEvent, { type: "upload.progress" }>) {
    if (event.status === "cancelled") {
      dismissUpload(event.terminalId, event.uploadId);
      return;
    }
    const percent = event.total > 0 ? Math.min(100, Math.round((event.sent / event.total) * 100)) : event.status === "done" ? 100 : 0;
    const item: UploadItem = { uploadId: event.uploadId, name: event.name, percent, status: event.status, error: event.error };
    const list = (uploads.value[event.terminalId] ?? []).filter(entry => entry.uploadId !== event.uploadId);
    uploads.value = { ...uploads.value, [event.terminalId]: [...list, item] };
    if (event.status === "done") setTimeout(() => dismissUpload(event.terminalId, event.uploadId), uploadDoneKeepMs);
  }

  function forgetFileProgress(opId: string) {
    const { [opId]: _gone, ...rest } = fileProgress.value;
    fileProgress.value = rest;
  }

  function dismissUpload(terminalId: string, uploadId: string) {
    const list = (uploads.value[terminalId] ?? []).filter(entry => entry.uploadId !== uploadId);
    uploads.value = { ...uploads.value, [terminalId]: list };
  }

  function addPortHint(terminalId: string, hint: PortHint) {
    const list = portHints.value[terminalId] ?? [];
    if (list.some(item => item.port === hint.port)) return;
    portHints.value = { ...portHints.value, [terminalId]: [...list, hint] };
  }

  function dismissPortHint(terminalId: string, port: number) {
    portHints.value = { ...portHints.value, [terminalId]: (portHints.value[terminalId] ?? []).filter(item => item.port !== port) };
  }

  function upsertForward(forward: HarnessRemoteForward) {
    const list = (forwards.value[forward.hostId] ?? []).filter(item => item.forwardId !== forward.forwardId);
    forwards.value = { ...forwards.value, [forward.hostId]: [...list, forward] };
  }

  async function loadForwards(hostId: string) {
    try {
      forwards.value = { ...forwards.value, [hostId]: (await api.listForwards(hostId)).forwards };
    } catch {
      // 未连接或路由暂不可用时保持现有列表。
    }
  }

  // 建立转发：给了本机端口（记住的原端口）时先试它，被占用（FORWARD_FAILED）再交给后端另选；打开工程时按工程记住，供重连、重启后恢复。
  // 只建转发，打开浏览器由调用方在用户点击时做。
  type ForwardTarget = { remotePort: number; remoteHost?: string; localPort?: number };
  async function establish(hostId: string, target: ForwardTarget, project: string) {
    const { localPort, ...rest } = target;
    let forward: HarnessRemoteForward | undefined;
    if (localPort) {
      try {
        forward = await api.openForward(hostId, { ...rest, localPort });
      } catch (error) {
        if (api.errorCode(error) !== "FORWARD_FAILED") throw error;
      }
    }
    forward ??= await api.openForward(hostId, rest);
    upsertForward(forward);
    rememberForward(project, hostId, forward);
    return forward;
  }

  const forwardPort = (hostId: string, target: ForwardTarget) => establish(hostId, target, syncStore.workspaceDirectory.value);

  // 用户停止转发：同时从当前工程的记忆中删除（其他工程记住的同一目标不受影响）；后端已经没有这条转发时按已停止处理。
  async function stopForward(forward: HarnessRemoteForward) {
    try {
      await api.closeForward(forward.forwardId);
    } catch (error) {
      if (api.errorCode(error) !== "FORWARD_NOT_FOUND") throw error;
    }
    forwards.value = { ...forwards.value, [forward.hostId]: (forwards.value[forward.hostId] ?? []).filter(item => item.forwardId !== forward.forwardId) };
    forgetForward(syncStore.workspaceDirectory.value, forward.hostId, forward);
  }

  // 恢复当前工程在该主机上记住的转发：先读后端现有转发、跳过已在的，其余按原本机端口重建；失败的留在记忆里，端口面板可重试或忘记。从不打开浏览器。
  const restoring = new Set<string>();
  async function restoreForwards(hostId: string) {
    const project = syncStore.workspaceDirectory.value;
    const key = `${project}|${hostId}`;
    if (!rememberedForwards(project, hostId).length || restoring.has(key)) return;
    restoring.add(key);
    try {
      await loadForwards(hostId);
      for (const item of rememberedForwards(project, hostId)) {
        if (hostStates.value[hostId]?.status !== "connected") return;
        if ((forwards.value[hostId] ?? []).some(active => sameTarget(active, item))) continue;
        await establish(hostId, item, project).catch(() => undefined);
      }
    } finally {
      restoring.delete(key);
    }
  }

  // 主机连上（含重连、Coda 重启后重新连接）或切换工程时，为每台已连接主机恢复当前工程记住的转发。
  watch(
    () => {
      const connected = Object.values(hostStates.value).filter(item => item.status === "connected").map(item => item.hostId).sort();
      return `${syncStore.workspaceDirectory.value}|${connected.join(",")}`;
    },
    () => {
      for (const state of Object.values(hostStates.value)) {
        if (state.status === "connected") void restoreForwards(state.hostId);
      }
    },
    { immediate: true },
  );

  // 休眠唤醒、网络恢复后立即核实连接：失效则后端马上断开并重连，不必等 keepalive 超时；已在自动重连的主机只提前下一次重试。
  // 后端等到这次重试有结果才应答，同一主机上一次还没回来就不再发；失败不用提示，状态与原因经 `host.state` 推送。
  let verifyTimer: ReturnType<typeof setTimeout> | undefined;
  const verifying = new Set<string>();
  function verifyConnections() {
    if (verifyTimer) clearTimeout(verifyTimer);
    verifyTimer = setTimeout(() => {
      verifyTimer = undefined;
      for (const state of Object.values(hostStates.value)) {
        if ((state.status !== "connected" && state.status !== "reconnecting") || verifying.has(state.hostId)) continue;
        verifying.add(state.hostId);
        void api.verifyHost(state.hostId).then(result => {
          if (result.state === "connected") setHostState(result.host);
        }).catch(() => {}).finally(() => verifying.delete(state.hostId));
      }
    }, verifyDebounceMs);
  }

  function onVisibility() {
    if (document.visibilityState === "visible") verifyConnections();
  }

  // 事件流断开后指数退避重连；重连成功（hello）会重新拉取列表并重订阅，由服务端补发快照。
  async function runStream(signal: AbortSignal) {
    while (!signal.aborted) {
      try {
        await remote.stream("/events", handleEvent, signal);
      } catch {
        // 断线统一走下面的退避重连。
      }
      streamId = "";
      lastSubKey = "";
      latestIntentId += 1;
      clearSubTimers();
      streamOnline.value = false;
      if (signal.aborted) return;
      await sleep(backoff, signal);
      backoff = Math.min(backoff * 2, reconnectMaxMs);
    }
  }

  function clearSubTimers() {
    if (pushTimer) {
      clearTimeout(pushTimer);
      pushTimer = undefined;
    }
    if (retryTimer) {
      clearTimeout(retryTimer);
      retryTimer = undefined;
    }
  }

  function start() {
    if (controller) return;
    controller = new AbortController();
    window.addEventListener("online", verifyConnections);
    document.addEventListener("visibilitychange", onVisibility);
    void refresh();
    void runStream(controller.signal);
  }

  function stop() {
    controller?.abort();
    controller = undefined;
    window.removeEventListener("online", verifyConnections);
    document.removeEventListener("visibilitychange", onVisibility);
    latestIntentId += 1;
    clearSubTimers();
    if (verifyTimer) clearTimeout(verifyTimer);
    streamId = "";
    lastSubKey = "";
    hasConnected = false;
    streamOnline.value = false;
  }

  // 合并同一时刻的多次订阅变化，按同流去重并附带单调序号后下发当前终端与中栏订阅集合。
  function pushSubscription(force = false) {
    if (force) lastSubKey = "";
    clearSubTimers();
    const intentId = ++latestIntentId;
    pushTimer = setTimeout(() => {
      pushTimer = undefined;
      void flushSubscription(intentId, 0);
    }, 0);
  }

  async function flushSubscription(intentId: number, attempt: number) {
    const activeStreamId = streamId;
    if (intentId !== latestIntentId || !activeStreamId) return;
    const terminalIds = [...wanted];
    const conversationIds = [...conversations.keys()];
    const resyncIds = [...pendingResync].filter(id => wanted.has(id));
    const key = `${activeStreamId}|${terminalIds.join(",")}|${conversationIds.join(",")}`;
    if (key === lastSubKey && !resyncIds.length) return;
    const seq = ++subSeq;
    try {
      await api.subscribeEvents(activeStreamId, {
        terminals: terminalIds,
        conversation: conversationIds,
        sync: true,
        resync: resyncIds.length ? resyncIds : undefined,
        seq,
      });
      if (intentId !== latestIntentId || streamId !== activeStreamId) return;
      lastSubKey = key;
      for (const id of resyncIds) pendingResync.delete(id);
    } catch (error) {
      if (intentId !== latestIntentId || streamId !== activeStreamId) return;
      if (lastSubKey === key) lastSubKey = "";
      if (api.errorCode(error) === "STREAM_NOT_FOUND" || attempt >= subRetryDelaysMs.length) return;
      const delay = subRetryDelaysMs[attempt]!;
      retryTimer = setTimeout(() => {
        retryTimer = undefined;
        void flushSubscription(intentId, attempt + 1);
      }, delay);
    }
  }

  function resubscribe(terminalId?: string) {
    if (terminalId) {
      if (wanted.has(terminalId)) pendingResync.add(terminalId);
    } else {
      for (const id of wanted) pendingResync.add(id);
    }
    pushSubscription(true);
  }

  // 终端视图挂载时登记；返回的函数在卸载时取消登记。
  function attachTerminal(terminalId: string, feed: TerminalFeed) {
    feeds.set(terminalId, feed);
    wanted.add(terminalId);
    pendingResync.add(terminalId);
    pushSubscription();
    return () => {
      if (feeds.get(terminalId) !== feed) return;
      feeds.delete(terminalId);
      wanted.delete(terminalId);
      pendingResync.delete(terminalId);
      pushSubscription();
    };
  }

  // 中栏会话挂载时登记（同一终端只保留最后一个订阅者）；返回的函数在卸载时取消登记。
  function attachConversation(terminalId: string, feed: ConversationFeed) {
    conversations.set(terminalId, feed);
    pushSubscription();
    return () => {
      if (conversations.get(terminalId) !== feed) return;
      conversations.delete(terminalId);
      pushSubscription();
    };
  }

  return {
    hosts, hostStates, terminals, selectedHostId, activeTerminalId, explicitTerminalId, loaded, loadError, streamOnline, pendingAddHost,
    uploads, portHints, forwards, fileProgress, dropTargetId, pendingCommands, histories,
    dismissUpload, forgetFileProgress, dismissPortHint, loadForwards, upsertForward, forwardPort, stopForward,
    selectedHost, selectedState, connectedCount, hostTerminals, activeTerminal,
    refresh, reclaimTerminal, registerControlGate, isControlBusy, ensureHumanControl, setHostState, selectHost, selectTerminal, focusRequest, requestFocus, takeFocus, upsertTerminal, start, stop, attachTerminal, attachConversation, resubscribe,
  };
}

export type RemoteSession = ReturnType<typeof createRemoteSession>;
/** 当前右栏的已运行终端由 Harness 页面接入中栏，复用同一条远程会话。 */
export const openTerminalChatKey: InjectionKey<(terminalId: string) => Promise<void>> = Symbol("openTerminalChat");
export const remoteSessionKey: InjectionKey<RemoteSession> = Symbol("harnessRemoteSession");

export function useRemoteSession(): RemoteSession {
  const session = inject(remoteSessionKey);
  if (!session) throw new Error("远程会话未提供");
  return session;
}
