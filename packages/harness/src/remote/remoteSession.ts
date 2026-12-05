import { computed, inject, ref, type InjectionKey } from "vue";
import type {
  HarnessRemoteEvent,
  HarnessRemoteHost,
  HarnessRemoteHostState,
  HarnessRemoteTerminal,
} from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import * as api from "./remoteApi";

export type TerminalFeedEvent = Extract<HarnessRemoteEvent, { type: "term.snapshot" | "term.output" }>;
type TerminalFeed = (event: TerminalFeedEvent) => void;

/** 右侧栏标签：工程记忆与远程终端。 */
// H1a-1 实机验收（macOS / Windows）完成前默认隐藏远程入口，现有功能不受影响；
// 本机预览：开发者工具执行 localStorage.setItem("codaHarnessRemotePreview", "1") 后重新打开 Harness 页面。验收通过后删除本开关。
function readRemotePreviewFlag() {
  try {
    return globalThis.localStorage?.getItem("codaHarnessRemotePreview") === "1";
  } catch {
    return false;
  }
}

export const remoteTerminalEnabled = readRemotePreviewFlag();

export type SidebarTab = "memory" | "remote";

const reconnectMaxMs = 10_000;

function sleep(ms: number, signal: AbortSignal) {
  return new Promise<void>(resolve => {
    const timer = setTimeout(done, ms);
    function done() { clearTimeout(timer); signal.removeEventListener("abort", done); resolve(); }
    signal.addEventListener("abort", done);
  });
}

// 每个 Harness 页面一个远程会话：持有主机 / 终端状态与唯一事件流；终端视图卸载（侧边栏隐藏、工作区切换）不影响后端终端，重新挂载后订阅即得快照。
export function createRemoteSession() {
  const { remote } = useHost();
  const hosts = ref<HarnessRemoteHost[]>([]);
  const hostStates = ref<Record<string, HarnessRemoteHostState>>({});
  const terminals = ref<HarnessRemoteTerminal[]>([]);
  const selectedHostId = ref("");
  const activeTerminalId = ref("");
  const loaded = ref(false);
  const loadError = ref("");
  const streamOnline = ref(false);
  // 首页「连接远程 VPS」请求：远程标签挂载后消费，打开添加主机对话框。
  const pendingAddHost = ref(false);

  const selectedHost = computed(() => hosts.value.find(item => item.hostId === selectedHostId.value));
  const selectedState = computed(() => hostStates.value[selectedHostId.value]);
  const connectedCount = computed(() => Object.values(hostStates.value).filter(item => item.status === "connected").length);
  const hostTerminals = computed(() => terminals.value.filter(item => item.hostId === selectedHostId.value));
  const activeTerminal = computed(() => terminals.value.find(item => item.terminalId === activeTerminalId.value));

  const feeds = new Map<string, TerminalFeed>();
  const wanted = new Set<string>();
  let streamId = "";
  let controller: AbortController | undefined;
  let pushTimer: ReturnType<typeof setTimeout> | undefined;
  let backoff = 500;

  function applyHostList(list: { hosts: HarnessRemoteHost[]; states: HarnessRemoteHostState[] }) {
    hosts.value = list.hosts;
    hostStates.value = Object.fromEntries(list.states.map(item => [item.hostId, item]));
    if (!hosts.value.some(item => item.hostId === selectedHostId.value)) selectedHostId.value = hosts.value[0]?.hostId ?? "";
  }

  function applyTerminals(list: HarnessRemoteTerminal[]) {
    terminals.value = list;
    ensureActiveTerminal();
  }

  function ensureActiveTerminal() {
    if (hostTerminals.value.some(item => item.terminalId === activeTerminalId.value)) return;
    activeTerminalId.value = hostTerminals.value[0]?.terminalId ?? "";
  }

  async function refresh() {
    try {
      const [hostList, terminalList] = await Promise.all([api.listHosts(), api.listTerminals()]);
      applyHostList(hostList);
      applyTerminals(terminalList.terminals);
      loadError.value = "";
    } catch (error) {
      loadError.value = api.errorMessage(error, "读取远程主机失败");
    } finally {
      loaded.value = true;
    }
  }

  function setHostState(state: HarnessRemoteHostState) {
    hostStates.value = { ...hostStates.value, [state.hostId]: state };
  }

  function selectHost(hostId: string) {
    selectedHostId.value = hostId;
    activeTerminalId.value = "";
    ensureActiveTerminal();
  }

  function upsertTerminal(terminal: HarnessRemoteTerminal) {
    const index = terminals.value.findIndex(item => item.terminalId === terminal.terminalId);
    if (index >= 0) terminals.value.splice(index, 1, terminal);
    else terminals.value.push(terminal);
  }

  function handleEvent(raw: unknown) {
    const event = raw as HarnessRemoteEvent;
    if (event.type === "hello") {
      streamId = event.streamId;
      backoff = 500;
      streamOnline.value = true;
      void refresh();
      pushSubscription();
    } else if (event.type === "term.snapshot" || event.type === "term.output") {
      feeds.get(event.terminalId)?.(event);
    } else if (event.type === "term.state") {
      upsertTerminal(event.terminal);
      if (event.terminal.hostId === selectedHostId.value && !activeTerminalId.value) activeTerminalId.value = event.terminal.terminalId;
    } else if (event.type === "term.removed") {
      terminals.value = terminals.value.filter(item => item.terminalId !== event.terminalId);
      ensureActiveTerminal();
    } else if (event.type === "host.state") {
      setHostState(event.state);
    }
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
      streamOnline.value = false;
      if (signal.aborted) return;
      await sleep(backoff, signal);
      backoff = Math.min(backoff * 2, reconnectMaxMs);
    }
  }

  function start() {
    if (controller) return;
    controller = new AbortController();
    void refresh();
    void runStream(controller.signal);
  }

  function stop() {
    controller?.abort();
    controller = undefined;
    if (pushTimer) clearTimeout(pushTimer);
    streamId = "";
    streamOnline.value = false;
  }

  // 合并同一时刻的多次订阅变化，并全量下发当前可见终端集合；`sync` 令服务端重发快照。
  function pushSubscription() {
    if (pushTimer) clearTimeout(pushTimer);
    pushTimer = setTimeout(async () => {
      pushTimer = undefined;
      if (!streamId) return;
      try {
        await api.subscribeEvents(streamId, { terminals: [...wanted], sync: true });
      } catch {
        // 流已失效时会随断线重连重新订阅，这里无需提示。
      }
    }, 0);
  }

  // 终端视图挂载时登记；返回的函数在卸载时取消登记。
  function attachTerminal(terminalId: string, feed: TerminalFeed) {
    feeds.set(terminalId, feed);
    wanted.add(terminalId);
    pushSubscription();
    return () => {
      if (feeds.get(terminalId) !== feed) return;
      feeds.delete(terminalId);
      wanted.delete(terminalId);
      pushSubscription();
    };
  }

  return {
    hosts, hostStates, terminals, selectedHostId, activeTerminalId, loaded, loadError, streamOnline, pendingAddHost,
    selectedHost, selectedState, connectedCount, hostTerminals, activeTerminal,
    refresh, setHostState, selectHost, upsertTerminal, start, stop, attachTerminal, resubscribe: pushSubscription,
  };
}

export type RemoteSession = ReturnType<typeof createRemoteSession>;
export const remoteSessionKey: InjectionKey<RemoteSession> = Symbol("harnessRemoteSession");

export function useRemoteSession(): RemoteSession {
  const session = inject(remoteSessionKey);
  if (!session) throw new Error("远程会话未提供");
  return session;
}
