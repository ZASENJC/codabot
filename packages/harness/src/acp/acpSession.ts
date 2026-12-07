import { computed, reactive, ref } from "vue";
import type {
  AcpMessage,
  AcpPromptAttachment,
  AcpSessionDetail,
  AcpSessionSummary,
  AcpSettingsUpdateRequest,
  AcpStatusResponse,
  AcpStreamEvent,
  AcpToolCall,
} from "@coda/contracts/harnessAcp";
import { useHost, type HarnessAgentHistory } from "../host";
import * as api from "./acpApi";

export const acpSessionPrefix = "acp:agy:";

export function acpFileKey(sessionId: string): string {
  return `${acpSessionPrefix}${sessionId}`;
}

export function parseAcpFileKey(file: string | undefined): string | null {
  if (!file || !file.startsWith(acpSessionPrefix)) return null;
  const id = file.slice(acpSessionPrefix.length);
  return id.length > 0 ? id : null;
}

export function isAcpFileKey(file: string | undefined): boolean {
  return parseAcpFileKey(file) !== null;
}

// A2/A3 实机验收（macOS / Windows）完成前，正式构建默认藏在本机预览开关后；
// 开发/测试模式（import.meta.env.DEV）默认开启（除非显式设 localStorage.codaHarnessAcpPreview = "0"），避免每次重启换端口反复手开。
function readAcpPreviewFlag(): boolean {
  try {
    const raw = globalThis.localStorage?.getItem("codaHarnessAcpPreview");
    if (import.meta.env.DEV) return raw !== "0";
    return raw === "1";
  } catch {
    return Boolean(import.meta.env.DEV);
  }
}

export const acpKernelEnabled = readAcpPreviewFlag();

const reconnectMaxMs = 10_000;

function sleep(ms: number, signal: AbortSignal) {
  return new Promise<void>(resolve => {
    const timer = setTimeout(done, ms);
    function done() {
      clearTimeout(timer);
      signal.removeEventListener("abort", done);
      resolve();
    }
    signal.addEventListener("abort", done);
  });
}

// 一段思考后面接上了别的内容（或回合结束）：记下结束时间，界面据此显示思考用时。
function endThinking(msg: AcpMessage | undefined) {
  const last = msg?.parts?.at(-1);
  if (last?.type === "thinking" && last.startedAt && !last.endedAt) last.endedAt = Date.now();
}

function upsertMessageTool(session: AcpSessionDetail, incoming: AcpToolCall) {
  let msg = session.messages[session.messages.length - 1];
  if (!msg || msg.role !== "assistant") {
    msg = { id: crypto.randomUUID(), role: "assistant", text: "", parts: [], createdAt: Date.now() };
    session.messages.push(msg);
  }
  if (!msg.parts) msg.parts = [];
  for (let i = msg.parts.length - 1; i >= 0; i--) {
    const part = msg.parts[i];
    if (part?.type === "tool" && part.tool.toolCallId === incoming.toolCallId) {
      part.tool = { ...part.tool, ...incoming };
      return;
    }
  }
  endThinking(msg);
  msg.parts.push({ type: "tool", tool: incoming });
}

function appendAssistantPart(session: AcpSessionDetail, kind: "text" | "thinking", delta: string) {
  let msg = session.messages[session.messages.length - 1];
  if (!msg || msg.role !== "assistant") {
    msg = { id: crypto.randomUUID(), role: "assistant", text: "", parts: [], createdAt: Date.now() };
    session.messages.push(msg);
  }
  if (!msg.parts) msg.parts = [];
  if (kind === "text") msg.text += delta;
  const last = msg.parts[msg.parts.length - 1];
  if (last && last.type === kind) {
    last.text += delta;
  } else if (kind === "thinking") {
    msg.parts.push({ type: "thinking", text: delta, startedAt: Date.now() });
  } else {
    endThinking(msg);
    msg.parts.push({ type: "text", text: delta });
  }
}

export function createAcpSessionStore(options: { onTurnSettled?: (sessionId: string) => void } = {}) {
  const { toast } = useHost();
  const status = ref<AcpStatusResponse | null>(null);
  const loadingStatus = ref(false);
  const authenticating = ref(false);
  const loadingSession = ref(false);
  const streamOnline = ref(false);
  const activeSessionId = ref("");
  const lastError = ref("");

  const sessionsByDirectory = reactive<Record<string, AcpSessionSummary[]>>({});
  const openSessions = reactive<Record<string, AcpSessionDetail>>({});
  const runningIds = ref<Set<string>>(new Set());
  const draftIds = ref<Set<string>>(new Set());

  let controller: AbortController | undefined;
  let backoff = 500;
  let started = false;

  const activeSession = computed<AcpSessionDetail | null>(() =>
    activeSessionId.value ? (openSessions[activeSessionId.value] ?? null) : null,
  );

  const runningFileKeys = computed<string[]>(() =>
    Array.from(runningIds.value).map(id => acpFileKey(id)),
  );

  function markDraft(sessionId: string, draft: boolean) {
    if (draftIds.value.has(sessionId) === draft) return;
    const next = new Set(draftIds.value);
    if (draft) next.add(sessionId);
    else next.delete(sessionId);
    draftIds.value = next;
  }

  function isDraft(sessionId: string): boolean {
    return draftIds.value.has(sessionId);
  }

  function markRunning(sessionId: string, active: boolean) {
    const next = new Set(runningIds.value);
    if (active) next.add(sessionId);
    else next.delete(sessionId);
    runningIds.value = next;
    const detail = openSessions[sessionId];
    if (detail) detail.running = active;
    for (const list of Object.values(sessionsByDirectory)) {
      const target = list.find(item => item.sessionId === sessionId);
      if (target) target.running = active;
    }
  }

  function applyEvent(raw: unknown) {
    if (!raw || typeof raw !== "object") return;
    const event = raw as AcpStreamEvent;
    switch (event.type) {
      case "hello":
        streamOnline.value = true;
        backoff = 500;
        return;
      case "acp.status":
        status.value = event.status;
        return;
      case "acp.session.updated": {
        const detail = openSessions[event.sessionId];
        if (detail) {
          if (event.title !== undefined) detail.title = event.title;
          if (event.configOptions !== undefined) detail.configOptions = event.configOptions;
          if (event.commands !== undefined) detail.commands = event.commands;
          if (event.usage !== undefined) detail.usage = event.usage;
        }
        if (event.title !== undefined) {
          for (const list of Object.values(sessionsByDirectory)) {
            const target = list.find(item => item.sessionId === event.sessionId);
            if (target) {
              target.title = event.title;
              target.updatedAt = new Date().toISOString();
            }
          }
        }
        if (event.running !== undefined) {
          markRunning(event.sessionId, event.running);
        }
        return;
      }
      case "acp.turn.start": {
        markDraft(event.sessionId, false);
        const detail = openSessions[event.sessionId];
        if (detail && event.userMessage) {
          const exists = detail.messages.some(m => m.id === event.userMessage!.id);
          if (!exists) detail.messages.push(event.userMessage);
          if (detail.directory) {
            const list = sessionsByDirectory[detail.directory] ?? [];
            if (!list.some(item => item.sessionId === detail.sessionId)) {
              sessionsByDirectory[detail.directory] = [
                {
                  sessionId: detail.sessionId,
                  cwd: detail.directory,
                  title: detail.title || event.userMessage.text.slice(0, 48) || "Antigravity 对话",
                  updatedAt: new Date().toISOString(),
                  running: true,
                },
                ...list,
              ];
            }
          }
        }
        markRunning(event.sessionId, true);
        return;
      }
      case "acp.turn.text": {
        const detail = openSessions[event.sessionId];
        if (detail) appendAssistantPart(detail, "text", event.delta);
        return;
      }
      case "acp.turn.thinking": {
        const detail = openSessions[event.sessionId];
        if (detail) appendAssistantPart(detail, "thinking", event.delta);
        return;
      }
      case "acp.turn.tool": {
        const detail = openSessions[event.sessionId];
        if (detail) upsertMessageTool(detail, event.tool);
        return;
      }
      case "acp.turn.done": {
        const detail = openSessions[event.sessionId];
        if (detail && event.usage) detail.usage = event.usage;
        if (detail) endThinking(detail.messages.at(-1));
        markRunning(event.sessionId, false);
        options.onTurnSettled?.(event.sessionId);
        return;
      }
      case "acp.turn.error": {
        markRunning(event.sessionId, false);
        const detail = openSessions[event.sessionId];
        if (detail) {
          endThinking(detail.messages.at(-1));
          detail.messages.push({
            id: crypto.randomUUID(),
            role: "assistant",
            text: `请求失败：${event.message}`,
            parts: [{ type: "text", text: `请求失败：${event.message}` }],
            createdAt: Date.now(),
          });
        }
        if (event.code === "ACP_AUTH_REQUIRED" && status.value) {
          status.value = { ...status.value, authState: "authRequired" };
        }
        toast.error(event.message);
        return;
      }
      case "acp.permission.requested": {
        const detail = openSessions[event.permission.sessionId];
        if (detail && !detail.pendingPermissions.some(p => p.requestId === event.permission.requestId)) {
          detail.pendingPermissions.push(event.permission);
        }
        return;
      }
      case "acp.permission.resolved": {
        const detail = openSessions[event.sessionId];
        if (detail) {
          detail.pendingPermissions = detail.pendingPermissions.filter(p => p.requestId !== event.requestId);
        }
        return;
      }
      case "acp.elicit.requested": {
        const detail = openSessions[event.elicit.sessionId];
        if (detail && !detail.pendingElicitations.some(e => e.requestId === event.elicit.requestId)) {
          detail.pendingElicitations.push(event.elicit);
        }
        return;
      }
      case "acp.elicit.resolved": {
        const detail = openSessions[event.sessionId];
        if (detail) {
          detail.pendingElicitations = detail.pendingElicitations.filter(e => e.requestId !== event.requestId);
        }
        return;
      }
    }
  }

  async function runStreamLoop(signal: AbortSignal) {
    while (!signal.aborted) {
      try {
        await api.streamAcpEvents(applyEvent, signal);
      } catch {
        // 断线自动指数退避重连
      }
      streamOnline.value = false;
      if (signal.aborted) break;
      await sleep(backoff, signal);
      backoff = Math.min(reconnectMaxMs, backoff * 2);
    }
  }

  function start() {
    if (started || !acpKernelEnabled) return;
    started = true;
    controller = new AbortController();
    void runStreamLoop(controller.signal);
  }

  function stop() {
    controller?.abort();
    controller = undefined;
    started = false;
    streamOnline.value = false;
  }

  async function refreshStatus(connect = true): Promise<AcpStatusResponse | null> {
    if (!acpKernelEnabled) return null;
    loadingStatus.value = true;
    lastError.value = "";
    try {
      const res = await api.fetchAcpStatus(connect);
      status.value = res;
      if (res.available) start();
      return res;
    } catch (error) {
      lastError.value = error instanceof Error ? error.message : "检测 Antigravity 状态失败";
      return null;
    } finally {
      loadingStatus.value = false;
    }
  }

  async function saveSettings(patch: AcpSettingsUpdateRequest) {
    loadingStatus.value = true;
    try {
      const res = await api.updateAcpSettings(patch);
      status.value = res;
      toast.success("已更新 Antigravity 设置");
      return res;
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "保存 Antigravity 设置失败");
      return null;
    } finally {
      loadingStatus.value = false;
    }
  }

  async function authenticate(methodId: string) {
    authenticating.value = true;
    try {
      const res = await api.triggerAcpAuth(methodId);
      status.value = res.status;
      if (res.ok) toast.success("Antigravity 账号登录成功");
      else toast.warning("登录尚未完成，请检查浏览器或终端提示");
      return res.ok;
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "Antigravity 登录失败");
      return false;
    } finally {
      authenticating.value = false;
    }
  }

  async function loadDirectorySessions(directory: string) {
    if (!acpKernelEnabled || !directory) return;
    if (status.value && (!status.value.available || status.value.authState === "authRequired")) return;
    try {
      const res = await api.listAcpSessions(directory);
      sessionsByDirectory[directory] = res.sessions;
    } catch {
      // agy 未安装或未登录时静默保持空列表，不打扰 codacli 正常体验
      if (!(directory in sessionsByDirectory)) sessionsByDirectory[directory] = [];
    }
  }

  async function createSession(directory: string): Promise<AcpSessionDetail | null> {
    start();
    loadingSession.value = true;
    try {
      const detail = await api.createAcpSession(directory);
      openSessions[detail.sessionId] = detail;
      markDraft(detail.sessionId, true);
      activeSessionId.value = detail.sessionId;
      return detail;
    } catch (error) {
      const err = error as { code?: string; message?: string };
      if (err?.code === "ACP_AUTH_REQUIRED") {
        await refreshStatus(true);
      } else {
        toast.error(err?.message || "创建 Antigravity 会话失败");
      }
      return null;
    } finally {
      loadingSession.value = false;
    }
  }

  async function openSession(directory: string, sessionId: string): Promise<AcpSessionDetail | null> {
    start();
    loadingSession.value = true;
    try {
      const detail = await api.openAcpSession(directory, sessionId, "load");
      if (!detail.title) {
        const summary = sessionsByDirectory[directory]?.find(item => item.sessionId === detail.sessionId);
        if (summary?.title) detail.title = summary.title;
      }
      openSessions[detail.sessionId] = detail;
      markDraft(detail.sessionId, false);
      activeSessionId.value = detail.sessionId;
      markRunning(detail.sessionId, detail.running);
      if (!status.value) void refreshStatus(false);
      return detail;
    } catch (error) {
      const err = error as { code?: string; message?: string };
      if (err?.code === "ACP_AUTH_REQUIRED") {
        await refreshStatus(true);
      } else {
        toast.error(err?.message || "打开 Antigravity 会话失败");
      }
      return null;
    } finally {
      loadingSession.value = false;
    }
  }

  async function closeSession(sessionId: string) {
    try {
      await api.closeAcpSession(sessionId);
    } catch { /* 忽略远端关闭异常 */ }
    const detail = openSessions[sessionId];
    delete openSessions[sessionId];
    markDraft(sessionId, false);
    markRunning(sessionId, false);
    if (detail?.directory && sessionsByDirectory[detail.directory]) {
      sessionsByDirectory[detail.directory] = sessionsByDirectory[detail.directory]!.filter(
        item => item.sessionId !== sessionId,
      );
    }
    if (activeSessionId.value === sessionId) activeSessionId.value = "";
  }

  async function setConfig(sessionId: string, configId: string, value: string) {
    const detail = openSessions[sessionId];
    const opt = detail?.configOptions.find(item => item.id === configId);
    const prevValue = opt?.currentValue;
    if (opt) opt.currentValue = value;
    try {
      const res = await api.setAcpConfigOption(sessionId, configId, value);
      const current = openSessions[sessionId];
      if (current) current.configOptions = res.configOptions;
    } catch (error) {
      if (opt && prevValue !== undefined) opt.currentValue = prevValue;
      toast.error(error instanceof Error ? error.message : "切换配置项失败");
    }
  }

  async function sendPrompt(sessionId: string, text: string, attachments: AcpPromptAttachment[] = []) {
    try {
      return await api.sendAcpPrompt(sessionId, text, attachments);
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "发送消息失败");
      return null;
    }
  }

  async function cancelTurn(sessionId: string) {
    try {
      await api.cancelAcpTurn(sessionId);
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "中止对话失败");
    }
  }

  async function replyPermission(sessionId: string, requestId: string, optionId?: string, cancelled?: boolean) {
    try {
      await api.replyAcpPermission(sessionId, requestId, optionId, cancelled);
      const detail = openSessions[sessionId];
      if (detail) {
        detail.pendingPermissions = detail.pendingPermissions.filter(p => p.requestId !== requestId);
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "提交授权决定失败");
    }
  }

  async function replyElicit(sessionId: string, requestId: string, action: "accept" | "decline" | "cancel", content?: unknown) {
    try {
      await api.replyAcpElicit(sessionId, requestId, action, content);
      const detail = openSessions[sessionId];
      if (detail) {
        detail.pendingElicitations = detail.pendingElicitations.filter(e => e.requestId !== requestId);
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "提交答复失败");
    }
  }

  function historyItemsForDirectory(directory: string): HarnessAgentHistory[] {
    const list = sessionsByDirectory[directory] ?? [];
    return list.map(item => ({
      file: acpFileKey(item.sessionId),
      name: item.title || "Antigravity 对话",
      modified: item.updatedAt || "",
      messageCount: 1,
      kernel: "acp:agy",
    }));
  }

  function clearActiveDraft() {
    activeSessionId.value = "";
  }

  // 终端沙盒、完全访问等启动参数改动后 agy 会重启，旧进程里的会话随之失效：正在看的会话重新载入到新进程；
  // 还没发过消息的草稿直接换一个新会话。其余已打开的会话在左栏点开时本来就会重新载入。
  async function rebindAfterRestart(directory: string) {
    const current = activeSession.value;
    if (!current) return;
    if (isDraft(current.sessionId) && !current.messages.length) {
      delete openSessions[current.sessionId];
      markDraft(current.sessionId, false);
      activeSessionId.value = "";
      await createSession(current.directory || directory);
      return;
    }
    await openSession(current.directory || directory, current.sessionId);
  }

  return {
    status,
    loadingStatus,
    authenticating,
    loadingSession,
    streamOnline,
    activeSessionId,
    activeSession,
    lastError,
    sessionsByDirectory,
    openSessions,
    runningIds,
    runningFileKeys,
    start,
    stop,
    refreshStatus,
    saveSettings,
    authenticate,
    loadDirectorySessions,
    createSession,
    openSession,
    closeSession,
    setConfig,
    sendPrompt,
    cancelTurn,
    replyPermission,
    replyElicit,
    historyItemsForDirectory,
    isDraft,
    clearActiveDraft,
    rebindAfterRestart,
  };
}

export type AcpSessionStore = ReturnType<typeof createAcpSessionStore>;
export type { AcpMessage };
