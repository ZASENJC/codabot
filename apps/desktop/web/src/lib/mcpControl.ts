import { locale } from "@coda/i18n/vue";
import { onScopeDispose, shallowRef, watch, type WatchSource } from "vue";
import { useRouter } from "vue-router";
import type { NodeToolInfo } from "@coda/tools-scaffold/runtime";
import type { WorkbenchControl as WorkspaceControl, WorkbenchControlCall as ControlCall } from "@coda/workbench";
import { generalSettings, saveSettings, settings } from "@/stores/settings";
import { useWorkspaceStore } from "@/stores/workspace";
import { scienceAvailable, workbenchAvailable } from "@/lib/appMode";
import { hostCapabilities } from "@/lib/host";
import { clientId } from "@/lib/projectLease";
import { isModuleWindow } from "@/lib/platform";
import { callWindow, onWindowMessage, postWindowMessage } from "@/lib/windowBus";
import { inWindow } from "@/lib/windowHandoff";
const workSettingsPath = hostCapabilities.modules ? "设置 → 模块 → Coda for Work 设置" : "设置 → 通用 → Coda for Work";
const workspaceControl = shallowRef<WorkspaceControl>();

export function mcpEnabled() {
  const config = settings.value.mcp as { enabled?: boolean; token?: string } | undefined;
  return config?.enabled === true && !!config.token;
}

/** 开关 MCP；首次开启时生成 64 位十六进制访问令牌。 */
export function setMcpEnabled(enabled: boolean) {
  return saveSettings(current => {
    const raw = current.mcp;
    const mcp = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    let token = typeof mcp.token === "string" ? mcp.token : "";
    if (enabled && !token) token = Array.from(crypto.getRandomValues(new Uint8Array(32)), value => value.toString(16).padStart(2, "0")).join("");
    return { mcp: { ...mcp, enabled, token } };
  });
}

// 当前挂载的工作区（Work 页面或后台工作台）；Coda 的工作台调用也经它执行。
export function currentWorkspaceControl() {
  return workspaceControl.value;
}

// Work 在独立窗口里时（docs/moduleSplitDesign.md MS3），窗口里挂着的工作台由窗口推来状态，主窗口的 Coda 与 MCP 经跨窗口调用操作它。
type WorkspaceState = ReturnType<WorkspaceControl["getState"]>;
const remoteWorkspaceState = shallowRef<WorkspaceState>();
const remoteWorkspaceControl: WorkspaceControl = {
  getState: () => remoteWorkspaceState.value ?? { directory: null, canvasId: null, panel: "", tools: [] },
  call: (request, signal) => callWindow("work", "workControl.call", { request }, signal),
  flushSave: async () => { await callWindow("work", "workControl.flushSave"); },
  stopAgents: () => { void postWindowMessage("work", { type: "workControl.stopAgents" }).catch(() => {}); },
};
if (!isModuleWindow) {
  onWindowMessage("workControl.state", message => {
    const state = message.state as WorkspaceState | null | undefined;
    remoteWorkspaceState.value = state && typeof state === "object" ? state : undefined;
  });
  window.addEventListener("coda:module-window", event => {
    if (event.detail?.type === "closed" && event.detail.module === "work") remoteWorkspaceState.value = undefined;
  });
}

// 主窗口当前可操作的工作区：本页挂着的工作台，或 Work 独立窗口里挂着的工作台（经跨窗口代理）。
export function activeWorkspaceControl(): WorkspaceControl | undefined {
  if (workspaceControl.value) return workspaceControl.value;
  return remoteWorkspaceState.value && inWindow("work") ? remoteWorkspaceControl : undefined;
}

export function registerWorkspaceControl(control: WorkspaceControl) {
  workspaceControl.value = control;
  onScopeDispose(() => { if (workspaceControl.value === control) workspaceControl.value = undefined; });
}

export function waitForControlValue<T>(read: WatchSource<T | undefined>, signal: AbortSignal): Promise<T> {
  signal.throwIfAborted();
  return new Promise((resolve, reject) => {
    let stop = () => {};
    const cancel = () => { stop(); reject(signal.reason); };
    signal.addEventListener("abort", cancel, { once: true });
    stop = watch(read, value => {
      if (value === undefined) return;
      stop();
      signal.removeEventListener("abort", cancel);
      resolve(value);
    }, { flush: "post" });
    const value = typeof read === "function" ? read() : read.value;
    if (value !== undefined) {
      stop();
      signal.removeEventListener("abort", cancel);
      resolve(value);
    }
  });
}

export function useMcpControl() {
  const router = useRouter();
  const workspaceStore = useWorkspaceStore();
  const calls = new Map<string, AbortController>();
  const readSettings = () => JSON.parse(JSON.stringify(settings.value, (key, value) => {
    if (key === "botLocalKernels" || key === "botPermissionMode" || key === "coda.harness.projectList") return undefined;
    return /(?:api.?key|token|password|secret)$/i.test(key) && value ? "[REDACTED]" : value;
  }));
  const getState = () => ({
    directory: null, canvasId: null, panel: router.currentRoute.value.path.slice(1), tools: [] as NodeToolInfo[],
    ...activeWorkspaceControl()?.getState(),
    projectList: workspaceStore.projectList,
  });
  watch(() => workspaceStore.project?.directory, () => {
    for (const controller of calls.values()) controller.abort(new Error("工作区已切换，本次调用已停止"));
  }, { flush: "sync" });

  watch(() => {
    const config = settings.value.mcp as { enabled?: boolean; token?: string } | undefined;
    return config?.enabled === true && config.token ? config.token : "";
  }, (token, _previous, onCleanup) => {
    if (!token) return;
    const lifetime = new AbortController();
    let reconnect: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => {
      lifetime.abort();
      clearTimeout(reconnect);
      for (const controller of calls.values()) controller.abort(new Error("MCP 连接已关闭"));
    });

    async function connect() {
      const connectionId = crypto.randomUUID();
      const connection = new AbortController();
      const signal = AbortSignal.any([lifetime.signal, connection.signal]);
      const headers = { Authorization: `Bearer ${token}`, "x-coda-workspace": "1", "x-coda-lease": clientId() };
      let revision = 0;
      async function post(path: "state" | "result", body: object, callSignal?: AbortSignal) {
        const response = await fetch(`/api/mcp/control/${path}`, {
          method: "POST", headers: { ...headers, "Content-Type": "application/json", "Accept-Language": locale.value },
          body: JSON.stringify({ connectionId, ...(path === "state" ? { revision: ++revision } : {}), ...body }), signal,
        });
        if (path === "result" && response.status === 404 && callSignal?.aborted) return;
        if (!response.ok) throw new Error(`MCP ${path} 请求失败（${response.status}）`);
      }
      let stopState = () => {};
      const connectionCalls = new Map<string, AbortController>();
      async function execute(request: ControlCall) {
        const controller = new AbortController();
        calls.set(request.callId, controller);
        connectionCalls.set(request.callId, controller);
        // ACT: 长音频转写由 ASR 检测停滞与收尾超时，连接关闭和主动取消仍立即中止。
        const callSignal = AbortSignal.any([signal, controller.signal, ...(request.name === "transcribeAudio" ? [] : [AbortSignal.timeout(120000)])]);
        let result: unknown;
        let error: string | undefined;
        try {
          callSignal.throwIfAborted();
          if (request.name === "getAppState") result = getState();
          else if (request.name === "getSettings") result = readSettings();
          else if (request.name === "updateSettings") {
            const patch = request.args.patch;
            if (!patch || typeof patch !== "object" || Array.isArray(patch)) throw new Error("设置 patch 必须是对象");
            if (Object.hasOwn(patch, "botLocalKernels") || Object.hasOwn(patch, "botPermissionMode")) {
              throw new Error("Bot 内核和权限模式只能由主人在电脑上选择");
            }
            if (Object.hasOwn(patch, "mcp") || Object.hasOwn(patch, "stores")) throw new Error("MCP 不允许修改连接配置或持久化 Store");
            JSON.stringify(patch, (_key, value) => {
              if (value === "[REDACTED]") throw new Error("不能将脱敏占位符保存为设置，请填写实际值");
              return value;
            });
            await saveSettings(() => { callSignal.throwIfAborted(); return patch as Record<string, unknown>; });
            result = readSettings();
          } else if (request.name === "refreshResources") {
            const { type, name } = request.args;
            if (type !== "node" && type !== "tool" && type !== "skill") throw new Error("未知资源类型");
            window.dispatchEvent(new CustomEvent("coda:plugin-installed", { detail: { type, name: typeof name === "string" ? name : "" } }));
            result = { refreshed: true };
          } else if (request.name === "openProject") {
            if (!workbenchAvailable.value) throw new Error("工作台已关闭或尚未下载，不能打开工程");
            if (!generalSettings.value.workCanvasVisible) throw new Error(`画布显示已关闭，请在「${workSettingsPath}」中开启后再打开工程`);
            const directory = request.args.directory;
            if (typeof directory !== "string" || !directory.trim()) throw new Error("缺少工作目录");
            if (inWindow("work")) {
              // Work 在独立窗口里：由窗口打开工程并进入画布工作台，等它推来该工程的工作台状态。
              const opened = await callWindow<string>("work", "workbench.openProject", { directory }, callSignal);
              await waitForControlValue(() => {
                const control = activeWorkspaceControl();
                return control?.getState().directory === opened ? control : undefined;
              }, callSignal);
            } else {
              await workspaceControl.value?.flushSave();
              callSignal.throwIfAborted();
              // ACT: 切换项目会取消旧工作台调用；当前打开项目命令属于应用层。
              calls.delete(request.callId);
              await workspaceStore.openProject(directory, directory, callSignal);
              const openedDirectory = workspaceStore.project?.directory;
              calls.set(request.callId, controller);
              callSignal.throwIfAborted();
              await router.push("/workbench");
              await waitForControlValue(() => workspaceControl.value, callSignal);
              callSignal.throwIfAborted();
              if (router.currentRoute.value.path !== "/workbench" || workspaceStore.project?.directory !== openedDirectory) throw new Error("工作区打开已取消");
            }
            result = getState();
          } else if (request.name === "openScienceProject" || request.name === "openInScience") {
            if (!scienceAvailable.value) throw new Error("Coda for Science 已关闭或尚未下载，不能打开论文工作区");
            const directory = request.args.directory;
            if (typeof directory !== "string" || !directory.trim()) throw new Error("缺少论文工作区目录");
            const { openScience } = await import("@/components/bot/openScience");
            await openScience({ directory }, { signal: callSignal, throwOnError: true });
            result = getState();
          } else if (request.name === "openWorkspace" || request.name === "openInWorkspace") {
            if (!workbenchAvailable.value) throw new Error("Coda for Work 已关闭或尚未下载，不能打开协作空间");
            const workspaceId = request.args.workspaceId;
            if (typeof workspaceId !== "string" || !workspaceId.trim()) throw new Error("缺少协作空间 ID");
            const docId = typeof request.args.docId === "string" ? request.args.docId : undefined;
            const section = typeof request.args.section === "string" ? request.args.section : undefined;
            const { openWorkspacePage } = await import("@/components/bot/openWorkspace");
            await openWorkspacePage({ workspaceId, docId, section }, { signal: callSignal, throwOnError: true });
            result = getState();
          } else {
            const control = activeWorkspaceControl();
            if (!control) throw new Error("请先打开工作区");
            if (request.directory && request.directory !== control.getState().directory) throw new Error("工作区已切换，请重新读取应用状态");
            result = await control.call(request, callSignal);
          }
        } catch (reason) {
          error = reason instanceof Error ? reason.message : String(reason);
        }
        try {
          if (!signal.aborted) {
            await post("state", { state: getState() });
            await post("result", { callId: request.callId, ...(error ? { error } : { result: result ?? null }) }, callSignal);
          }
        } finally {
          calls.delete(request.callId);
          connectionCalls.delete(request.callId);
        }
      }
      try {
        const response = await fetch(`/api/mcp/control/events?connectionId=${encodeURIComponent(connectionId)}`, { headers: { ...headers, "Accept-Language": locale.value }, signal });
        if (!response.ok || !response.body) throw new Error(`MCP 连接失败（${response.status}）`);
        stopState = watch(() => JSON.stringify(getState()), state => {
          void post("state", { state: JSON.parse(state) }).catch(error => { if (!signal.aborted) connection.abort(error); });
        }, { immediate: true, flush: "post" });
        const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
        let pending = "";
        let data: string[] = [];
        try {
          while (true) {
            const { value, done } = await reader.read();
            signal.throwIfAborted();
            if (done) break;
            pending += value;
            const lines = pending.split("\n");
            pending = lines.pop() ?? "";
            for (const rawLine of lines) {
              const line = rawLine.replace(/\r$/, "");
              if (line.startsWith("data:")) data.push(line.slice(5).trimStart());
              if (line || !data.length) continue;
              const event = JSON.parse(data.join("\n")) as ControlCall | { type: "cancel"; callId: string };
              data = [];
              if (event.type === "cancel") connectionCalls.get(event.callId)?.abort(new Error("MCP 调用已取消"));
              else if (event.type === "call") void execute(event).catch(error => { if (!signal.aborted) connection.abort(error); });
            }
          }
        } finally {
          await reader.cancel().catch(() => {});
          reader.releaseLock();
        }
      } catch (error) {
        if (!signal.aborted) console.warn("MCP 控制连接已中断", error);
      } finally {
        stopState();
        connection.abort();
        if (!lifetime.signal.aborted) reconnect = setTimeout(() => void connect(), 3000);
      }
    }
    void connect();
  }, { immediate: true });
}
