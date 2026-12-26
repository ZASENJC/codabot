import axios from "axios";
import { computed, reactive, shallowReactive, toRaw, watch, onBeforeUnmount, type Ref } from "vue";
import type { AcpVendor, HarnessKernelId } from "@coda/contracts/harnessAcp";
import type { HarnessAgentHistory, HarnessAgentState, HarnessProject } from "./host";
import { parseAcpFileKey, acpVendorOfKernel, type AcpSessionStore } from "./acp/acpSession";
import { parseTuiFileKey, tuiFileKey, sessionAdapter, type CcStore } from "./cc/ccSession";

export function acpDirectoryOf(store: AcpSessionStore, sessionId: string): string | undefined {
  const openDir = store.openSessions[sessionId]?.directory;
  if (openDir) return openDir;
  for (const [dir, list] of Object.entries(store.sessionsByDirectory)) {
    if (list.some(item => item.sessionId === sessionId)) return dir;
  }
  return undefined;
}

export const isRemoteTuiKernel = (kernel: HarnessKernelId) => kernel === "tui:claudeCode" || kernel === "tui:agy" || kernel === "tui:codex";

// 文件键已包含外部内核前缀。元组编码只用于内存索引，不解析目录中的分隔符。
const sessionKey = (directory: string, file: string) => JSON.stringify([directory, file]);
type SessionEntry = { directory: string; file: string; hostId?: string; cwd?: string };
type SessionChange = { name: string } | { archived: boolean } | null;
type ProjectHistory = {
  load?: AbortController;
  lastList: number;
  lastEdit: number;
  edits: Map<string, number>;
};

function sameRow(a: HarnessAgentHistory, b: HarnessAgentHistory) {
  return a.file === b.file && a.name === b.name && a.modified === b.modified
    && a.messageCount === b.messageCount && Boolean(a.archived) === Boolean(b.archived);
}

// 宿主会原地改行。只复制变动的行，未变的行沿用上一份独立快照。
function snapshotHistory(history: HarnessAgentHistory[], previous?: HarnessAgentHistory[]) {
  if (!previous || previous.length !== history.length) return history.map(row => ({ ...toRaw(row) }));
  let snapshot = previous;
  for (let i = 0; i < history.length; i++) {
    const row = toRaw(history[i]);
    if (sameRow(previous[i], row)) continue;
    if (snapshot === previous) snapshot = previous.slice();
    snapshot[i] = { ...row };
  }
  return snapshot;
}

// 独立刷新的左栏可能已新增、移除或修改其他会话，只应用两次宿主快照间的差异。
function applyAgentChanges(
  current: HarnessAgentHistory[] | undefined,
  previous: HarnessAgentHistory[] | undefined,
  incoming: HarnessAgentHistory[],
) {
  if (!previous || !current || current === previous) return incoming;
  // 通常只改一行。遇到增删或换序时再按文件配对。
  const before = new Map<string, HarnessAgentHistory>();
  const after = new Map<string, HarnessAgentHistory>();
  for (let i = 0; i < Math.max(previous.length, incoming.length); i++) {
    const a = previous[i];
    const b = incoming[i];
    if (a && b && sameRow(a, b)) continue;
    if (a) before.set(a.file, a);
    if (b) after.set(b.file, b);
  }
  const kept: HarnessAgentHistory[] = [];
  for (const row of current) {
    const prior = before.get(row.file);
    const next = after.get(row.file);
    if (next) after.delete(row.file);
    if (!prior) {
      kept.push(row);
    } else if (next) {
      kept.push(sameRow(prior, next) ? row : {
        ...row,
        name: prior.name === next.name ? row.name : next.name,
        archived: Boolean(prior.archived) === Boolean(next.archived) ? row.archived : next.archived,
        messageCount: prior.messageCount === next.messageCount ? row.messageCount : next.messageCount,
        modified: prior.modified === next.modified ? row.modified : next.modified,
      });
    }
  }
  // 只有宿主新增且左栏缺失的会话才前插。已被左栏移除的旧会话不能重新出现。
  const created = [...after.values()].filter(row => !before.has(row.file));
  if (created.length) return [...created, ...kept];
  return current.length === kept.length && kept.every((row, i) => row === current[i]) ? current : kept;
}

// 与本地修改并发的旧列表只能补齐首轮落盘进度。后续正常刷新仍允许剪枝后计数减少。
function fillLateProgress(
  local: HarnessAgentHistory[],
  previous: HarnessAgentHistory[] | undefined,
  listed: HarnessAgentHistory[],
) {
  if (!local.length || !listed.length) return local;
  const before = new Map(previous?.map(row => [row.file, row]));
  const updates = new Map(listed.map(row => [row.file, row]));
  return local.map(row => {
    const update = updates.get(row.file);
    if (!update || (update.messageCount === row.messageCount && update.modified === row.modified)) return row;
    const prior = before.get(row.file);
    let { messageCount, modified } = row;
    if ((!prior || prior.messageCount === messageCount) && update.messageCount > messageCount) {
      messageCount = update.messageCount;
    }
    if ((!prior || prior.modified === modified) && Date.parse(update.modified) > Date.parse(modified)) {
      modified = update.modified;
    }
    return messageCount === row.messageCount && modified === row.modified ? row : { ...row, messageCount, modified };
  });
}

interface ProjectionOptions {
  currentDirectory: Ref<string>;
  displayProjects: Ref<readonly HarnessProject[]>;
  activeKernel: Ref<HarnessKernelId>;
  acpStores: Record<AcpVendor, AcpSessionStore>;
  ccStore: CcStore;
  archivedExternalSessions: Ref<Record<string, string[]>>;
  viewed: Ref<boolean>;
  isGuidePreview: Ref<boolean>;
  previewDirectory: string;
}

export function useSessionProjection(options: ProjectionOptions) {
  const { currentDirectory, displayProjects, activeKernel, acpStores, ccStore, archivedExternalSessions, viewed, isGuidePreview, previewDirectory } = options;
  const allAcpStores = Object.values(acpStores);
  const previewHistory: HarnessAgentHistory[] = [
    { file: "preview-1.jsonl", name: "修复模型上下文窗口推断", modified: new Date(Date.now() - 180_000).toISOString(), messageCount: 6 },
    { file: "preview-2.jsonl", name: "梳理三栏代码与 Diff 检视", modified: new Date(Date.now() - 3_600_000).toISOString(), messageCount: 4 },
  ];
  const sessionsByDirectory = shallowReactive<Record<string, HarnessAgentHistory[]>>({});
  const loadingDirectories = reactive<Record<string, boolean>>({});
  // 最近一次读取失败的工程。已有的列表照常显示，下次读到列表即清除。
  const failedDirectories = reactive<Record<string, boolean>>({});
  const projects = new Map<string, ProjectHistory>();
  let publishedDirectory: string | undefined;
  let sequence = 0;

  const agentState = reactive<HarnessAgentState>({
    name: "新对话",
    sessionFile: undefined,
    parentFile: undefined,
    subAgents: [],
    history: [],
    runningFiles: [],
    loading: false,
    historyLoading: false,
    initialized: false,
  });

  // 当前内核是 ACP 内核时对应的存储（Coda 与远程 TUI 内核时为 null）。
  const activeAcpStore = computed<AcpSessionStore | null>(() => {
    const vendor = acpVendorOfKernel(activeKernel.value);
    return vendor ? acpStores[vendor] : null;
  });
  // 文件键 → 所属存储、内核与会话 id。
  function parseAcpTarget(file: string | undefined) {
    const key = parseAcpFileKey(file);
    return key ? { store: acpStores[key.vendor], kernel: acpStores[key.vendor].kernel, sessionId: key.sessionId } : null;
  }

  function mergeDirectoryHistory(directory: string, codacliList: readonly HarnessAgentHistory[]): HarnessAgentHistory[] {
    const activeRunning = directory === currentDirectory.value ? agentState.runningFiles : [];
    const filteredCodacli = codacliList.filter(
      item =>
        (item.messageCount ?? 0) > 0
        || activeRunning.includes(item.file)
        || sessionUnread(directory, item.file),
    );
    const archivedExternal = new Set(archivedExternalSessions.value[directory] ?? []);
    const acpList = allAcpStores.flatMap(store => store.historyItemsForDirectory(directory)).map(item =>
      archivedExternal.has(item.file) ? { ...item, archived: true } : item,
    );
    const ccList = ccStore.historyItemsForProject(directory).map(item =>
      archivedExternal.has(item.file) ? { ...item, archived: true } : item,
    );
    const rows = [...filteredCodacli, ...acpList, ...ccList].map(item => {
      const key = sessionKey(directory, item.file);
      const listed = Date.parse(item.modified) || 0;
      const settled = settledAt.get(key) ?? 0;
      return {
        item: settled > listed ? { ...item, modified: new Date(settled).toISOString() } : item,
        at: Math.max(settled, listed),
        running: runningKeys.value.has(key),
      };
    });
    // 进行中的排在最前，其余按最近活动；置顶的由左栏再提到最上面。
    return rows.sort((a, b) => Number(b.running) - Number(a.running) || b.at - a.at).map(row => row.item);
  }

  const displaySessionsByDirectory = computed<Readonly<Record<string, readonly HarnessAgentHistory[]>>>(() => {
    if (!currentDirectory.value && isGuidePreview.value) {
      return { [previewDirectory]: previewHistory };
    }
    const merged: Record<string, HarnessAgentHistory[]> = {};
    const dirs = new Set<string>([
      ...Object.keys(sessionsByDirectory),
      ...allAcpStores.flatMap(store => Object.keys(store.sessionsByDirectory)),
      ...ccStore.sessions.value.flatMap(item => (item.project ? [item.project] : [])),
      ...Object.keys(ccStore.remoteHistoryByProject),
    ]);
    for (const dir of dirs) {
      merged[dir] = mergeDirectoryHistory(dir, sessionsByDirectory[dir] ?? []);
    }
    return merged;
  });

  const displayHistory = computed<readonly HarnessAgentHistory[]>(() =>
    currentDirectory.value
      ? displaySessionsByDirectory.value[currentDirectory.value] ?? []
      : isGuidePreview.value
        ? previewHistory
        : [],
  );
  const displaySessionFile = computed(() => {
    if (!currentDirectory.value) return isGuidePreview.value ? previewHistory[0]?.file : undefined;
    const acp = activeAcpStore.value;
    if (acp) {
      // 选中的会话还在载入时也按它显示（左栏高亮、标题），不退回新对话。
      const sessionId = acp.activeSessionId.value;
      const active = acp.activeSession.value;
      if (!sessionId || (acp.isDraft(sessionId) && !active?.messages.length)) return undefined;
      return acp.fileKey(sessionId);
    }
    if (isRemoteTuiKernel(activeKernel.value)) {
      const sessionId = ccStore.activeSessionId.value;
      if (!sessionId) return undefined;
      const adapter = ccStore.activeSession.value ? sessionAdapter(ccStore.activeSession.value) : activeKernel.value === "tui:codex" ? "codex" : activeKernel.value === "tui:agy" ? "agy" : "claudeCode";
      return tuiFileKey(adapter, sessionId);
    }
    return agentState.sessionFile;
  });
  const displaySessionName = computed(() => {
    if (!currentDirectory.value) return isGuidePreview.value ? (previewHistory[0]?.name ?? "示例对话") : "";
    const acp = activeAcpStore.value;
    if (acp) {
      const sessionId = acp.activeSessionId.value;
      const loadingTitle = sessionId && !acp.activeSession.value
        ? acp.sessionsByDirectory[currentDirectory.value]?.find(item => item.sessionId === sessionId)?.title
        : "";
      return acp.activeSession.value?.title || loadingTitle || "新对话";
    }
    if (isRemoteTuiKernel(activeKernel.value)) {
      const session = ccStore.activeSession.value;
      return session ? ccStore.title(session) : "新对话";
    }
    return agentState.name;
  });
  const isCurrentSessionDraft = computed(() => {
    const acp = activeAcpStore.value;
    if (acp) {
      const sessionId = acp.activeSessionId.value;
      const active = acp.activeSession.value;
      return !sessionId || (acp.isDraft(sessionId) && !active?.messages.length);
    }
    if (isRemoteTuiKernel(activeKernel.value)) return !ccStore.activeSessionId.value;
    return !agentState.sessionFile;
  });

  const displayRunningFiles = computed<readonly string[]>(() => [
    ...agentState.runningFiles,
    ...allAcpStores.flatMap(store => store.runningFileKeys.value),
    ...ccStore.runningFileKeys.value,
  ]);
  const isAnySessionRunning = computed(() => displayRunningFiles.value.length > 0);

  // 记录每个目录实际运行的会话。远端重连或重绑时，不能把旧终端的未读交给其他主机。
  const remoteByKey = computed(() => {
    const map = new Map<string, (typeof ccStore.sessions.value)[number]>();
    for (const item of ccStore.sessions.value) {
      if (item.project) map.set(sessionKey(item.project, tuiFileKey(sessionAdapter(item), item.sessionId)), item);
    }
    return map;
  });

  const working = computed(() => {
    const entries = new Map<string, SessionEntry>();
    const add = (entry: SessionEntry) => entries.set(sessionKey(entry.directory, entry.file), entry);
    const directory = currentDirectory.value;
    if (directory) {
      for (const file of agentState.runningFiles) {
        if (file && file !== "__draft__") add({ directory, file });
      }
    }
    for (const store of allAcpStores) {
      for (const id of store.busyIds.value) {
        const dir = acpDirectoryOf(store, id) || directory;
        if (dir) add({ directory: dir, file: store.fileKey(id) });
      }
    }
    for (const item of ccStore.sessions.value) {
      if (!item.project) continue;
      const terminal = ccStore.terminalOf(item);
      if (!terminal || terminal.hostId !== item.hostId || (terminal.status !== "running" && terminal.status !== "reconnecting") || terminal.agent.state !== "working") continue;
      add({ directory: item.project, file: tuiFileKey(sessionAdapter(item), item.sessionId), hostId: item.hostId, cwd: item.cwd });
    }
    return entries;
  });

  const runningKeys = computed(() => {
    const keys = new Set(working.value.keys());
    // 远端 TUI 的启动和发送阶段也要禁用归档，但不能将它们单独算作一个已完成的回合。
    const remoteRunning = new Set(ccStore.runningFileKeys.value);
    for (const [key, item] of remoteByKey.value) {
      if (remoteRunning.has(tuiFileKey(sessionAdapter(item), item.sessionId))) keys.add(key);
    }
    return keys;
  });
  const sessionRunning = (directory: string, file: string) => runningKeys.value.has(sessionKey(directory, file));

  const viewedSessionKey = computed(() => {
    if (!viewed.value || !currentDirectory.value || !displaySessionFile.value) return undefined;
    if (activeKernel.value === "codacli" && agentState.parentFile) return undefined;
    return sessionKey(currentDirectory.value, displaySessionFile.value);
  });
  const unread = reactive(new Map<string, SessionEntry>());
  // 各会话最近一轮结束的时间：会话列表要等下次读取才带上新时间，先按它排序和显示，刚结束的不会掉回旧位置。
  const settledAt = reactive(new Map<string, number>());

  function clearUnreadSession(directory: string, file: string) {
    unread.delete(sessionKey(directory, file));
  }

  function clearUnreadDirectory(directory: string) {
    for (const [key, item] of unread) {
      if (item.directory === directory) unread.delete(key);
    }
  }

  function sameRemoteTarget(key: string, entry: SessionEntry) {
    const session = remoteByKey.value.get(key);
    return session && session.hostId === entry.hostId && session.cwd === entry.cwd ? session : undefined;
  }

  function sessionUnread(directory: string, file: string) {
    const key = sessionKey(directory, file);
    const entry = unread.get(key);
    return Boolean(entry && (entry.hostId === undefined || sameRemoteTarget(key, entry)));
  }

  function shouldMarkUnread(key: string, entry: SessionEntry) {
    if (key === viewedSessionKey.value) return false;
    const { directory, file } = entry;
    const acp = parseAcpTarget(file);
    if (acp || parseTuiFileKey(file)) {
      if (archivedExternalSessions.value[directory]?.includes(file)) return false;
      if (acp) {
        const detail = acp.store.openSessions[acp.sessionId];
        if (detail?.directory && detail.directory !== directory) return false;
        if (detail?.messages.length) return true;
        return !acp.store.isDraft(acp.sessionId)
          && Boolean(acp.store.sessionsByDirectory[directory]?.some(item => item.sessionId === acp.sessionId));
      }
      const session = sameRemoteTarget(key, entry);
      const terminal = session && ccStore.terminalOf(session);
      return terminal?.hostId === entry.hostId && terminal?.status === "running"
        && (terminal.agent.state === "idle" || terminal.agent.state === "awaitingHuman");
    }
    // 切换工程会中止原工程的 codacli 流，不误标为完成。
    if (directory !== currentDirectory.value) return false;
    const matched = sessionsByDirectory[directory]?.find(item => item.file === file);
    return Boolean(matched && !matched.archived);
  }

  watch(runningKeys, keys => {
    for (const key of keys) unread.delete(key);
  });
  watch(working, (next, previous) => {
    for (const [key, entry] of previous) {
      if (next.has(key)) continue;
      settledAt.set(key, Date.now());
      if (shouldMarkUnread(key, entry)) unread.set(key, entry);
    }
  });
  watch(viewedSessionKey, key => {
    if (key) unread.delete(key);
  });

  // 左栏开关只计当前列表中可见的未读。
  const hasListedUnread = computed(() => {
    for (const { directory, file } of unread.values()) {
      const listed = displaySessionsByDirectory.value[directory]
        ?? (directory === currentDirectory.value ? displayHistory.value : []);
      if (sessionUnread(directory, file) && listed.some(item => item.file === file && !item.archived)) return true;
    }
    return false;
  });

  function projectHistory(directory: string): ProjectHistory {
    let project = projects.get(directory);
    if (!project) {
      project = { lastList: 0, lastEdit: 0, edits: new Map() };
      projects.set(directory, project);
    }
    return project;
  }

  function forgetDirectory(directory: string) {
    projects.get(directory)?.load?.abort();
    projects.delete(directory);
    if (publishedDirectory === directory) publishedDirectory = undefined;
    delete sessionsByDirectory[directory];
    delete loadingDirectories[directory];
    delete failedDirectories[directory];
    clearUnreadDirectory(directory);
  }

  // 在发起操作时绑定工程实例。重开同名目录后，旧操作回执不能再修改新列表。
  function beginSessionChange(directory: string, file: string) {
    const project = projectHistory(directory);
    const started = ++sequence;
    return (change: SessionChange) => {
      if (projects.get(directory) !== project) return false;
      // 只用已成功的修改裁掉迟到回执。改名和归档互不覆盖，删除同时结束两者。
      const keys = change ? [("name" in change ? "name:" : "archive:") + file] : ["name:" + file, "archive:" + file];
      if (keys.some(key => (project.edits.get(key) ?? 0) > started)) return false;
      for (const key of keys) project.edits.set(key, started);
      project.lastEdit = ++sequence;
      const rows = sessionsByDirectory[directory];
      const index = rows?.findIndex(item => item.file === file) ?? -1;
      if (index < 0) return true;
      const row = rows[index];
      if (change && ("name" in change ? row.name === change.name : row.archived === change.archived)) return true;
      const next = rows.slice();
      if (change) next[index] = { ...row, ...change };
      else next.splice(index, 1);
      sessionsByDirectory[directory] = next;
      return true;
    };
  }

  // 宿主与左栏共用请求顺序。成功的较新列表可以替换旧缓存，失败的请求不拦截其他结果。
  function beginHistoryRead(directory: string) {
    const project = projectHistory(directory);
    const started = ++sequence;
    const previous = sessionsByDirectory[directory];
    return (listed: HarnessAgentHistory[]) => {
      if (projects.get(directory) !== project) return;
      const current = sessionsByDirectory[directory];
      if (project.lastList > started) return current;
      project.lastList = started;
      delete failedDirectories[directory];
      const next = project.lastEdit > started && current ? fillLateProgress(current, previous, listed) : listed;
      sessionsByDirectory[directory] = next;
      return next;
    };
  }

  function beginAgentHistoryRead(directory: string) {
    const accept = beginHistoryRead(directory);
    return (listed: HarnessAgentHistory[]) => {
      if (directory !== currentDirectory.value) return;
      const rows = accept(listed);
      if (!rows) return;
      // 先记录宿主即将收到的基线，再交出可原地修改的副本。
      publishedDirectory = directory;
      agentState.history = rows;
      return rows.map(row => ({ ...row }));
    };
  }

  async function loadProjectSessions(directory: string) {
    if (!directory || (isGuidePreview.value && !currentDirectory.value)) return;
    const project = projectHistory(directory);
    project.load?.abort();
    const accept = beginHistoryRead(directory);
    const started = sequence;
    const request = new AbortController();
    project.load = request;
    const current = () => projects.get(directory)?.load === request;
    loadingDirectories[directory] = true;
    // 外部内核各有自己的列表接口，内置列表读取失败不影响它们。
    for (const store of allAcpStores) void store.loadDirectorySessions(directory);
    try {
      const { data } = await axios.get<{ code: number; data?: HarnessAgentHistory[]; message?: string }>("/api/agent/list", {
        params: { directory },
        headers: { "x-coda-workspace": "1" },
        signal: request.signal,
      });
      if (!current()) return;
      if (data.code !== 200 || !Array.isArray(data.data)) throw new Error(data.message || "读取会话列表失败");
      accept(data.data);
    } catch {
      // 宿主在此期间已读到更新的列表时不算失败。
      if (current() && project.lastList < started) failedDirectories[directory] = true;
    } finally {
      if (current()) {
        project.load = undefined;
        loadingDirectories[directory] = false;
      }
    }
  }

  function refreshAllProjectSessions() {
    if (isGuidePreview.value && !currentDirectory.value) return;
    for (const project of displayProjects.value) {
      void loadProjectSessions(project.directory);
    }
  }

  function onAgentStateChange({ history, runningFiles, ...state }: HarnessAgentState) {
    Object.assign(agentState, state);
    // 宿主每次通知都复制运行文件列表，内容没变时不让整份左栏重新计算。
    const running = agentState.runningFiles;
    if (running.length !== runningFiles.length || running.some((file, i) => file !== runningFiles[i])) {
      agentState.runningFiles = [...runningFiles];
    }
    const directory = currentDirectory.value;
    // 切换工程加载中不覆写已缓存列表，避免目标工程会话列表闪烁消失。
    if (!directory || (!state.initialized && (state.loading || state.historyLoading || !history.length))) {
      publishedDirectory = undefined;
      agentState.history = history;
      return;
    }
    const previous = publishedDirectory === directory ? toRaw(agentState.history) : undefined;
    const snapshot = snapshotHistory(history, previous);
    if (snapshot === previous) return;
    const project = projectHistory(directory);
    agentState.history = snapshot;
    publishedDirectory = directory;
    // 首次列表返回前可以先打开草稿。空基线不代表用户删光了左栏会话。
    if (!previous && !snapshot.length) return;
    const current = sessionsByDirectory[directory];
    const next = applyAgentChanges(current, previous, snapshot);
    if (next === current) return;
    project.lastEdit = ++sequence;
    sessionsByDirectory[directory] = next;
  }

  watch(
    () => displayProjects.value.map(item => item.directory),
    directories => {
      if (isGuidePreview.value && !currentDirectory.value) return;
      const activeDirs = new Set(directories);
      for (const dir of projects.keys()) {
        if (!activeDirs.has(dir)) forgetDirectory(dir);
      }
      for (const dir of activeDirs) {
        if (!(dir in sessionsByDirectory) && !loadingDirectories[dir]) void loadProjectSessions(dir);
      }
    },
    { immediate: true },
  );
  onBeforeUnmount(() => {
    for (const directory of projects.keys()) forgetDirectory(directory);
  });

  return {
    agentState, onAgentStateChange, beginAgentHistoryRead, beginSessionChange, loadingDirectories, failedDirectories, loadProjectSessions, refreshAllProjectSessions, forgetDirectory,
    displaySessionsByDirectory, displayHistory, displaySessionFile, displaySessionName, displayRunningFiles, isAnySessionRunning,
    activeAcpStore, isCurrentSessionDraft, hasListedUnread, sessionRunning, sessionUnread, clearUnreadSession, parseAcpTarget,
  };
}
