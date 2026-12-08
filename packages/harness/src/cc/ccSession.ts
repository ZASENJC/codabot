// 中栏 Claude Code 内核的前端状态（设计 harnessTermViewDesign §4、§6）：CC 会话索引、当前会话的会话记录（分页 + `term.transcript`
// 增量推送 + `term.live` 实时层）、中栏发送与新建；TV5 的对话框作答、权限模式与模型切换、子代理记录、接入已有终端与续接。
// 会话内容只在内存里，不落盘；只用远端原版 TUI，不用 `claude -p`。
import { computed, reactive, ref, watch } from "vue";
import type {
  HarnessCcHistory,
  HarnessCcSession,
  HarnessConvCompose,
  HarnessConvComposeOutcome,
  HarnessConvEntry,
  HarnessConvLive,
  HarnessConvMeta,
  HarnessRemoteTerminal,
} from "@coda/contracts/harnessRemote";
import type { HarnessAgentHistory } from "../host";
import * as api from "../remote/remoteApi";
import type { ConversationFeedEvent, RemoteSession } from "../remote/remoteSession";

export const ccSessionPrefix = "tui:claudeCode:";

export function ccFileKey(sessionId: string): string {
  return `${ccSessionPrefix}${sessionId}`;
}

export function parseCcFileKey(file: string | undefined): string | null {
  if (!file || !file.startsWith(ccSessionPrefix)) return null;
  const id = file.slice(ccSessionPrefix.length);
  return id.length > 0 ? id : null;
}

/** 一个会话的会话记录视图。条目 `id` 前加了文件代号（`/clear` 换文件后偏移从 0 重来，两份文件的 id 会撞）。 */
export interface CcConversation {
  terminalId: string;
  path: string;
  entries: HarnessConvEntry[];
  /** 已载入的最早一行的偏移（往前翻页用）。 */
  startOffset: number;
  /** 已载入到的完整行末尾；推送的 `fromOffset` 大于它时有缺口，重拉末页。 */
  endOffset: number;
  hasMore: boolean;
  meta: HarnessConvMeta;
  live: HarnessConvLive | null;
  liveSeq: number;
  loading: boolean;
  loadingOlder: boolean;
  /** 还没有会话记录（新会话首条消息之前 CC 不建文件）或读取失败的说明。 */
  error: string;
  generation: number;
}

/** 一个子代理的会话记录（TV5）。 */
export interface CcSubagentView {
  loading: boolean;
  error: string;
  entries: HarnessConvEntry[];
  truncated: boolean;
}

export type CcSendResult =
  | { ok: true; outcome: HarnessConvComposeOutcome }
  | { ok: false; code: string; message: string };

/** 中栏当前选中的 CC 会话与它的终端在新建过程中的阶段。 */
export type CcStartPhase = "" | "connecting" | "opening" | "waiting" | "blocked" | "sending";

const pageLimit = 200;
const startWaitMs = 90_000;

function emptyConversation(terminalId: string): CcConversation {
  return {
    terminalId, path: "", entries: [], startOffset: 0, endOffset: 0, hasMore: false, meta: {}, live: null, liveSeq: 0,
    loading: false, loadingOlder: false, error: "", generation: 0,
  };
}

function tagged(entries: HarnessConvEntry[], generation: number): HarnessConvEntry[] {
  return entries.map(entry => ({ ...entry, id: `${generation}/${entry.id}` }));
}

function mergeMeta(base: HarnessConvMeta, patch: HarnessConvMeta | undefined): HarnessConvMeta {
  if (!patch) return base;
  const next = { ...base };
  for (const [key, value] of Object.entries(patch)) if (value !== undefined && value !== null) (next as Record<string, unknown>)[key] = value;
  return next;
}

export function createCcStore(remote: RemoteSession) {
  const sessions = ref<HarnessCcSession[]>([]);
  const loaded = ref(false);
  const activeSessionId = ref("");
  const conversations = reactive<Record<string, CcConversation>>({});
  const startPhase = ref<CcStartPhase>("");
  const startError = ref("");
  // 新建会话发出的第一条消息：等 CC 启动到空闲后自动发出（遇到信任目录等对话框时先去终端完成）。
  const pendingFirst = ref<{ sessionId: string; text: string } | null>(null);

  const terminalsById = computed(() => new Map(remote.terminals.value.map(item => [item.terminalId, item])));
  const activeSession = computed(() => sessions.value.find(item => item.sessionId === activeSessionId.value));
  const activeTerminal = computed<HarnessRemoteTerminal | undefined>(() => {
    const id = activeSession.value?.terminalId;
    return id ? terminalsById.value.get(id) : undefined;
  });
  const activeConversation = computed(() => (activeSessionId.value ? conversations[activeSessionId.value] : undefined));

  function terminalOf(session: HarnessCcSession): HarnessRemoteTerminal | undefined {
    return session.terminalId ? terminalsById.value.get(session.terminalId) : undefined;
  }

  /** 终端仍开着（运行中或重连中）的会话才在左栏列出（§6.2）。 */
  function isOpen(session: HarnessCcSession): boolean {
    const terminal = terminalOf(session);
    return Boolean(terminal && (terminal.status === "running" || terminal.status === "reconnecting"));
  }

  async function load() {
    try {
      sessions.value = (await api.listCcSessions()).sessions;
    } catch {
      // 索引读不到时左栏只是暂时不列 CC 会话
    } finally {
      loaded.value = true;
    }
  }

  // 终端出现或消失（Coda 重启后受管 tmux 接回、关闭标签）时重读索引，让后端按 tmux 会话名重新认领终端。
  let reloadTimer: ReturnType<typeof setTimeout> | undefined;
  watch(
    () => remote.terminals.value.map(item => `${item.terminalId}:${item.status}`).join(","),
    () => {
      if (reloadTimer) clearTimeout(reloadTimer);
      reloadTimer = setTimeout(() => void load(), 300);
    },
  );

  // 重启 Coda 后受管 tmux 会话还在远端：主机连上时按索引里的会话名自动接回（每个会话本次运行只试一次；
  // 本次运行里接入过的不再自动接回，主人在右栏手动断开的不会弹回来），接回后由后端认领（§6.2）。
  const reattachSeen = new Set<string>();
  watch(
    () => [sessions.value, remote.hostStates.value, remote.terminals.value] as const,
    () => {
      for (const item of sessions.value) {
        if (terminalOf(item)) reattachSeen.add(item.sessionId);
        if (!item.tmuxSession || reattachSeen.has(item.sessionId)) continue;
        if (remote.hostStates.value[item.hostId]?.status !== "connected") continue;
        if (remote.terminals.value.some(t => t.hostId === item.hostId && t.sessionName === item.tmuxSession)) continue;
        reattachSeen.add(item.sessionId);
        void api
          .openTerminal({ hostId: item.hostId, launch: "claudeCode", persistence: "tmux", cols: 120, rows: 36, attachSession: item.tmuxSession })
          .then(terminal => {
            remote.upsertTerminal(terminal);
            void load();
          })
          .catch(() => undefined);
      }
    },
  );

  function sessionsForProject(project: string): HarnessCcSession[] {
    return sessions.value.filter(item => item.project === project && isOpen(item));
  }

  function title(session: HarnessCcSession): string {
    if (session.title) return session.title;
    const name = session.cwd.split("/").filter(Boolean).at(-1) ?? session.cwd;
    const time = new Date(session.createdAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    return `${name} · ${time}`;
  }

  /** 左栏历史列表项（与 Coda / agy 会话合流）。 */
  function historyItemsForProject(project: string): HarnessAgentHistory[] {
    return sessionsForProject(project).map(item => ({
      file: ccFileKey(item.sessionId),
      name: title(item),
      modified: new Date(item.updatedAt).toISOString(),
      messageCount: 1,
      kernel: "tui:claudeCode",
    }));
  }

  // —— 会话记录 ——

  let detach: (() => void) | undefined;
  let attachedTerminal = "";

  async function loadPage(sessionId: string) {
    const state = conversations[sessionId];
    if (!state) return;
    const terminalId = state.terminalId;
    state.loading = true;
    try {
      const page = await api.conversationPage(terminalId, undefined, pageLimit);
      if (conversations[sessionId]?.terminalId !== terminalId) return;
      const generation = state.path && state.path !== page.path ? state.generation + 1 : state.generation;
      Object.assign(state, {
        path: page.path,
        entries: tagged(page.entries, generation),
        startOffset: page.startOffset,
        endOffset: page.endOffset,
        hasMore: page.hasMore,
        meta: mergeMeta(state.meta, page.meta),
        error: "",
        generation,
      });
    } catch (error) {
      // 新会话在首条消息之前没有会话记录：保持空列表，等推送
      if (!state.entries.length) state.error = api.errorCode(error) === "TRANSCRIPT_UNAVAILABLE" ? "" : api.errorMessage(error, "读取会话记录失败");
    } finally {
      state.loading = false;
    }
  }

  async function loadOlder() {
    const sessionId = activeSessionId.value;
    const state = conversations[sessionId];
    if (!state || !state.hasMore || state.loadingOlder) return;
    state.loadingOlder = true;
    try {
      const page = await api.conversationPage(state.terminalId, state.startOffset, pageLimit);
      if (page.path !== state.path) return;
      const known = new Set(state.entries.map(entry => entry.id));
      const older = tagged(page.entries, state.generation).filter(entry => !known.has(entry.id));
      state.entries = [...older, ...state.entries];
      state.startOffset = page.startOffset;
      state.hasMore = page.hasMore;
      state.meta = mergeMeta(page.meta, state.meta);
    } catch {
      // 往前翻失败不影响当前内容，下次滚动再试
    } finally {
      state.loadingOlder = false;
    }
  }

  function onFeed(sessionId: string, event: ConversationFeedEvent) {
    const state = conversations[sessionId];
    if (!state) return;
    if (event.type === "resync") {
      void loadPage(sessionId);
      return;
    }
    if (event.type === "term.live") {
      if (event.seq >= state.liveSeq) {
        state.liveSeq = event.seq;
        state.live = event.live;
      }
      return;
    }
    if (event.reset) {
      // `/clear`、`/resume` 换了文件：插一条分界，从新文件开头接着收
      state.generation += 1;
      state.entries = [
        ...state.entries,
        { kind: "divider", reason: "clear", id: `${state.generation}/divider`, offset: 0 } as HarnessConvEntry,
      ];
      state.path = event.path;
      state.startOffset = 0;
      state.endOffset = event.fromOffset;
      state.hasMore = false;
      state.meta = mergeMeta({}, event.meta);
      state.error = "";
    }
    if (!state.path) {
      // 页面还没读到（新会话首条消息前）：推送从文件开头来就直接接上，否则读末页
      if (event.fromOffset !== 0) {
        void loadPage(sessionId);
        return;
      }
      state.path = event.path;
      state.error = "";
    }
    if (event.path !== state.path) {
      void loadPage(sessionId);
      return;
    }
    if (event.fromOffset > state.endOffset) {
      void loadPage(sessionId);
      return;
    }
    const fresh = event.entries.filter(entry => entry.offset >= state.endOffset);
    if (fresh.length) state.entries = [...state.entries, ...tagged(fresh, state.generation)];
    state.endOffset = Math.max(state.endOffset, event.nextOffset);
    state.meta = mergeMeta(state.meta, event.meta);
  }

  function attach(sessionId: string, terminalId: string) {
    if (attachedTerminal === terminalId && detach) return;
    detach?.();
    attachedTerminal = terminalId;
    const existing = conversations[sessionId];
    if (!existing || existing.terminalId !== terminalId) conversations[sessionId] = emptyConversation(terminalId);
    detach = remote.attachConversation(terminalId, event => onFeed(sessionId, event));
    void loadPage(sessionId);
  }

  function release() {
    detach?.();
    detach = undefined;
    attachedTerminal = "";
  }

  watch(
    () => [activeSessionId.value, activeSession.value?.terminalId] as const,
    ([sessionId, terminalId]) => {
      if (sessionId && terminalId) attach(sessionId, terminalId);
      else release();
    },
    { immediate: true },
  );

  // 标题跟随会话记录的 `ai-title`（只写本机索引里的标题，§6.2）
  watch(
    () => [activeSessionId.value, activeConversation.value?.meta.title] as const,
    ([sessionId, metaTitle]) => {
      const session = sessions.value.find(item => item.sessionId === sessionId);
      const next = metaTitle?.trim();
      if (!session || !next || next === session.title) return;
      session.title = next;
      void api.renameCcSession(session.sessionId, next).catch(() => undefined);
    },
  );

  // —— 发送 ——

  function slashCommand(text: string): string | undefined {
    const trimmed = text.trim();
    return /^\/[A-Za-z][\w:-]*(\s|$)/.test(trimmed) && !trimmed.includes("\n") ? trimmed : undefined;
  }

  async function compose(terminalId: string, body: HarnessConvCompose): Promise<CcSendResult> {
    try {
      return { ok: true, outcome: await api.composeInput(terminalId, body) };
    } catch (error) {
      return { ok: false, code: api.errorCode(error), message: api.errorMessage(error, "发送失败") };
    }
  }

  /** 中栏发送：工作中按 CC 原生排队发出；斜杠命令原样作为命令发送。 */
  function send(text: string, options: { uploaded?: string[]; files?: string[]; clearPrompt?: boolean } = {}): Promise<CcSendResult> {
    const terminal = activeTerminal.value;
    if (!terminal) return Promise.resolve({ ok: false, code: "TERMINAL_NOT_FOUND", message: "这个会话的终端已经关闭" });
    const command = !options.uploaded?.length && !options.files?.length ? slashCommand(text) : undefined;
    const body: HarnessConvCompose = command
      ? { command, clearPrompt: options.clearPrompt }
      : { message: text, uploaded: options.uploaded, files: options.files, queue: terminal.agent.state === "working", clearPrompt: options.clearPrompt };
    return compose(terminal.terminalId, body);
  }

  /** 停止：发 `Escape`（CC 打断当前回合）。 */
  function stop(): Promise<CcSendResult> {
    const terminal = activeTerminal.value;
    if (!terminal) return Promise.resolve({ ok: false, code: "TERMINAL_NOT_FOUND", message: "这个会话的终端已经关闭" });
    return compose(terminal.terminalId, { key: "Escape" });
  }

  function composeActive(body: HarnessConvCompose): Promise<CcSendResult> {
    const terminal = activeTerminal.value;
    if (!terminal) return Promise.resolve({ ok: false, code: "TERMINAL_NOT_FOUND", message: "这个会话的终端已经关闭" });
    return compose(terminal.terminalId, body);
  }

  /** 回答编号菜单（权限卡、提问卡，TV5）：带对话框指纹，画面变了后端返回 `DIALOG_CHANGED`。 */
  function answer(key: string, dialogFingerprint?: string): Promise<CcSendResult> {
    return composeActive({ key, dialogFingerprint });
  }

  /** 切权限模式（§6.6）：后端按 `Shift+Tab` 循环并核对终端页脚。 */
  function setMode(mode: string): Promise<CcSendResult> {
    return composeActive({ mode });
  }

  /** 打开模型选择器：发 `/model`，选择器出现后由实时层带成卡片（`picker: "model"`）。 */
  function openModelPicker(): Promise<CcSendResult> {
    return composeActive({ command: "/model" });
  }

  /** 在模型选择器里选第 `index` 项：后端用方向键移过去再按 `s`，只改本会话，绝不回车（回车会改新会话的默认模型）。 */
  function pickModel(index: number, dialogFingerprint: string): Promise<CcSendResult> {
    return composeActive({ modelPick: index, dialogFingerprint });
  }

  // —— 子代理（TV5）：工具结果带 `agentId`，按它读主会话记录旁边子代理自己的记录 ——

  /** 当前会话里工具调用 → 子代理 id。 */
  const agentIds = computed(() => {
    const map = new Map<string, string>();
    for (const entry of activeConversation.value?.entries ?? []) {
      if (entry.kind !== "toolResult") continue;
      const agentId = entry.extra?.agentId;
      if (typeof agentId === "string" && agentId) map.set(entry.toolUseId, agentId);
    }
    return map;
  });

  const subagents = reactive<Record<string, CcSubagentView>>({});

  function subagentKey(agentId: string) {
    return `${activeTerminal.value?.terminalId ?? ""}/${agentId}`;
  }

  function subagentOf(agentId: string): CcSubagentView | undefined {
    return subagents[subagentKey(agentId)];
  }

  async function loadSubagent(agentId: string, force = false) {
    const terminal = activeTerminal.value;
    if (!terminal) return;
    const key = subagentKey(agentId);
    const existing = subagents[key];
    if (existing && (existing.loading || (!force && !existing.error && existing.entries.length))) return;
    const state = existing ?? (subagents[key] = { loading: false, error: "", entries: [], truncated: false });
    state.loading = true;
    state.error = "";
    try {
      const result = await api.conversationSubagent(terminal.terminalId, agentId);
      state.entries = result.entries;
      state.truncated = result.truncated;
    } catch (error) {
      state.error = api.errorMessage(error, "读取子代理记录失败");
    } finally {
      state.loading = false;
    }
  }

  // —— 接入已有终端与远端历史（TV5） ——

  /** 主机上开着、里面在运行 Claude Code、还没被中栏认领的终端（右栏手动开的或手动启动的 CC）。 */
  function attachableTerminals(hostId: string): HarnessRemoteTerminal[] {
    const claimed = new Set(sessions.value.map(item => item.terminalId).filter(Boolean));
    return remote.terminals.value.filter(item => item.hostId === hostId && item.status === "running" && item.agent.adapter === "claudeCode" && !claimed.has(item.terminalId));
  }

  /** 把已开着的终端认作中栏会话（后端按会话记录定位会话 id）。 */
  async function attachTerminal(terminalId: string, project?: string): Promise<string | undefined> {
    startError.value = "";
    try {
      const session = await api.attachCcSession({ terminalId, project });
      sessions.value = [session, ...sessions.value.filter(item => item.sessionId !== session.sessionId)];
      activeSessionId.value = session.sessionId;
      return session.sessionId;
    } catch (error) {
      startError.value = api.errorMessage(error, "接入这个终端失败");
      return undefined;
    }
  }

  /** 远端某目录下最近的 CC 会话（续接用）。 */
  function history(hostId: string, cwd: string): Promise<HarnessCcHistory> {
    return api.ccHistory(hostId, cwd);
  }

  // —— 新建 ——

  function waitForStart(sessionId: string): Promise<"idle" | "gone" | "timeout"> {
    return new Promise(resolve => {
      const deadline = setTimeout(() => finish("timeout"), startWaitMs);
      const stopWatch = watch(
        () => {
          const session = sessions.value.find(item => item.sessionId === sessionId);
          return session ? terminalOf(session) : undefined;
        },
        terminal => {
          if (!terminal) return;
          if (terminal.status === "ended" || terminal.agent.state === "ended") finish("gone");
          else if (terminal.agent.state === "idle") finish("idle");
          else if (terminal.agent.state === "awaitingHuman") startPhase.value = "blocked";
          else if (startPhase.value === "blocked") startPhase.value = "waiting";
        },
        { immediate: true },
      );
      function finish(result: "idle" | "gone" | "timeout") {
        clearTimeout(deadline);
        queueMicrotask(() => stopWatch());
        resolve(result);
      }
    });
  }

  /**
   * 在所选主机与远端目录新开受管 tmux 终端运行 CC，等它空闲后经 compose 发出第一条消息（§6.2）。
   * 主机须已连接（连接流程与指纹确认由调用方处理）。返回新会话 id；失败时 `startError` 给出原因。
   */
  async function create(input: {
    hostId: string;
    cwd: string;
    project?: string;
    text: string;
    resume?: string;
    /** 终端开好后上传附件，返回远端路径。 */
    upload?: (terminalId: string) => Promise<string[]>;
  }): Promise<string | undefined> {
    startError.value = "";
    startPhase.value = "opening";
    let session: HarnessCcSession;
    try {
      session = await api.createCcSession({ hostId: input.hostId, cwd: input.cwd, project: input.project, resume: input.resume });
    } catch (error) {
      startPhase.value = "";
      startError.value = api.errorMessage(error, "在远端启动 Claude Code 失败");
      return undefined;
    }
    sessions.value = [session, ...sessions.value.filter(item => item.sessionId !== session.sessionId)];
    activeSessionId.value = session.sessionId;
    void remote.refresh();
    if (!input.text.trim() && !input.upload) {
      startPhase.value = "";
      return session.sessionId;
    }
    pendingFirst.value = { sessionId: session.sessionId, text: input.text };
    startPhase.value = "waiting";
    const started = await waitForStart(session.sessionId);
    if (started !== "idle") {
      startPhase.value = "";
      pendingFirst.value = null;
      startError.value = started === "gone" ? "远端的 Claude Code 已退出，请在终端里查看原因" : "等待 Claude Code 启动超时，请在终端里查看";
      return session.sessionId;
    }
    startPhase.value = "sending";
    let uploaded: string[] = [];
    try {
      uploaded = input.upload && session.terminalId ? await input.upload(session.terminalId) : [];
    } catch (error) {
      startPhase.value = "";
      pendingFirst.value = null;
      startError.value = api.errorMessage(error, "上传附件失败");
      return session.sessionId;
    }
    const result = await send(input.text, { uploaded });
    startPhase.value = "";
    pendingFirst.value = null;
    if (!result.ok) startError.value = result.message;
    return session.sessionId;
  }

  function select(sessionId: string) {
    activeSessionId.value = sessionId;
    startError.value = "";
  }

  function clearActive() {
    activeSessionId.value = "";
    startError.value = "";
  }

  async function remove(sessionId: string, kill: boolean) {
    await api.deleteCcSession(sessionId, kill ? "kill" : "detach");
    sessions.value = sessions.value.filter(item => item.sessionId !== sessionId);
    delete conversations[sessionId];
    if (activeSessionId.value === sessionId) clearActive();
  }

  return {
    sessions, loaded, activeSessionId, activeSession, activeTerminal, activeConversation, conversations,
    startPhase, startError, pendingFirst,
    load, select, clearActive, remove, create, send, stop, answer, setMode, openModelPicker, pickModel, loadOlder,
    agentIds, subagentOf, loadSubagent, attachableTerminals, attachTerminal, history,
    terminalOf, isOpen, title, sessionsForProject, historyItemsForProject,
  };
}

export type CcStore = ReturnType<typeof createCcStore>;
