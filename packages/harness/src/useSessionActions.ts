import axios from "axios";
import { onBeforeUnmount, onMounted, ref, type Ref } from "vue";
import { useHost, type AgentHandle } from "./host";
import { isAcpFileKey } from "./acp/acpSession";
import { parseTuiFileKey, sessionAdapter, type CcStore } from "./cc/ccSession";
import type { useSessionProjection } from "./useSessionProjection";

const pinnedSessionsStorageKey = "coda.harness.pinnedSessions";
const archivedSessionsStorageKey = "coda.harness.archivedSessions";
// 外部会话（ACP、远程 TUI）的归档表存在电脑设置里，与已批准的手机共用；旧版存在页面本地存储，首次读取时迁移。
const archivedSessionsPath = "/api/settings/harnessArchived";
// 电脑上那张表的本地副本：只用来在读到电脑的表之前先按上次的结果显示，免得已归档的会话闪一下。
const archivedSessionsCacheKey = "coda.harness.archivedSessionsCache";
// 电脑每次最多接受的会话键数。
const archiveBatch = 200;
const settingsHeaders = { "x-coda-workspace": "1" };

function cleanStringMap(value: unknown): Record<string, string[]> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  const clean: Record<string, string[]> = {};
  for (const [dir, list] of Object.entries(value)) {
    if (!Array.isArray(list)) continue;
    const files = list.filter((item): item is string => typeof item === "string" && item.length > 0);
    if (files.length) clean[dir] = files;
  }
  return clean;
}

function mergeStringMaps(a: Record<string, string[]>, b: Record<string, string[]>): Record<string, string[]> {
  const merged = { ...a };
  for (const [dir, files] of Object.entries(b)) merged[dir] = [...new Set([...(merged[dir] ?? []), ...files])];
  return merged;
}

function loadSavedStringMap(key: string): Record<string, string[]> {
  if (typeof localStorage === "undefined") return {};
  try {
    const raw = localStorage.getItem(key);
    return raw ? cleanStringMap(JSON.parse(raw)) : {};
  } catch {
    return {};
  }
}

function saveStringMap(key: string, map: Record<string, string[]>) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(key, JSON.stringify(map));
  } catch { /* 忽略存储异常 */ }
}

export function useSessionPreferences() {
  const { toast } = useHost();
  const pinnedSessions = ref<Record<string, string[]>>(loadSavedStringMap(pinnedSessionsStorageKey));
  const archivedExternalSessions = ref<Record<string, string[]>>(mergeStringMaps(
    loadSavedStringMap(archivedSessionsCacheKey), loadSavedStringMap(archivedSessionsStorageKey),
  ));

  function prunePinnedSession(directory: string, file: string) {
    const list = pinnedSessions.value[directory];
    if (!list || !list.includes(file)) return;
    const nextList = list.filter(item => item !== file);
    const nextMap = { ...pinnedSessions.value };
    if (nextList.length) nextMap[directory] = nextList;
    else delete nextMap[directory];
    pinnedSessions.value = nextMap;
    saveStringMap(pinnedSessionsStorageKey, nextMap);
  }

  // 电脑不支持这张表（旧版本）时退回页面本地存储。
  let archiveShared = true;

  function showShared(shared: Record<string, string[]>) {
    archivedExternalSessions.value = shared;
    saveStringMap(archivedSessionsCacheKey, shared);
  }

  async function postArchived(directory: string, files: string[], archived: boolean) {
    let shared: Record<string, string[]> | undefined;
    for (let start = 0; start < files.length; start += archiveBatch) {
      const { data } = await axios.post<{ code: number; data?: unknown; message?: string }>(
        archivedSessionsPath,
        { directory, files: files.slice(start, start + archiveBatch), archived },
        { headers: settingsHeaders },
      );
      if (data.code !== 200) throw new Error(data.message || "保存归档状态失败");
      shared = cleanStringMap(data.data);
    }
    return shared ?? { ...archivedExternalSessions.value };
  }

  /** 从电脑取归档表；本地存储里还有旧条目时一并迁移过去再清掉。 */
  async function syncArchived() {
    if (!archiveShared) return;
    try {
      const { data } = await axios.get<{ code: number; data?: unknown }>(archivedSessionsPath, { headers: settingsHeaders });
      if (data.code !== 200) throw new Error("读取归档状态失败");
      let shared = cleanStringMap(data.data);
      const legacy = loadSavedStringMap(archivedSessionsStorageKey);
      for (const [dir, files] of Object.entries(legacy)) {
        const missing = files.filter(file => !(shared[dir] ?? []).includes(file));
        if (missing.length) shared = await postArchived(dir, missing, true);
      }
      if (Object.keys(legacy).length && typeof localStorage !== "undefined") {
        try { localStorage.removeItem(archivedSessionsStorageKey); } catch { /* 忽略存储异常 */ }
      }
      showShared(shared);
    } catch (error) {
      if (axios.isAxiosError(error) && [403, 404].includes(error.response?.status ?? 0)) archiveShared = false;
    }
  }

  function setArchivedExternalSession(directory: string, file: string, archived: boolean) {
    const current = archivedExternalSessions.value[directory] ?? [];
    const exists = current.includes(file);
    if (exists === archived) return;
    const before = archivedExternalSessions.value;
    const nextList = archived ? [file, ...current] : current.filter(item => item !== file);
    const nextMap = { ...archivedExternalSessions.value };
    if (nextList.length) nextMap[directory] = nextList;
    else delete nextMap[directory];
    archivedExternalSessions.value = nextMap;
    if (!archiveShared) {
      saveStringMap(archivedSessionsStorageKey, nextMap);
      return;
    }
    postArchived(directory, [file], archived)
      .then(showShared)
      .catch(error => {
        if (archivedExternalSessions.value === nextMap) archivedExternalSessions.value = before;
        toast.error(error instanceof Error && error.message ? error.message : "保存归档状态失败");
      });
  }

  // 手机上的归档、恢复在页面回到前台时同步过来。
  const onFocus = () => void syncArchived();
  onMounted(() => {
    void syncArchived();
    window.addEventListener("focus", onFocus);
  });
  onBeforeUnmount(() => window.removeEventListener("focus", onFocus));

  function onTogglePinSession(directory: string, file: string) {
    if (!directory || !file) return;
    const current = pinnedSessions.value[directory] ?? [];
    const exists = current.includes(file);
    const nextList = exists
      ? current.filter(item => item !== file)
      : [file, ...current];
    const nextMap = { ...pinnedSessions.value };
    if (nextList.length) nextMap[directory] = nextList;
    else delete nextMap[directory];
    pinnedSessions.value = nextMap;
    saveStringMap(pinnedSessionsStorageKey, nextMap);
  }

  function forgetPreferences(directory: string) {
    if (directory in pinnedSessions.value) {
      const nextMap = { ...pinnedSessions.value };
      delete nextMap[directory];
      pinnedSessions.value = nextMap;
      saveStringMap(pinnedSessionsStorageKey, nextMap);
    }
    const archived = archivedExternalSessions.value[directory];
    if (archived) {
      const nextMap = { ...archivedExternalSessions.value };
      delete nextMap[directory];
      archivedExternalSessions.value = nextMap;
      if (!archiveShared) saveStringMap(archivedSessionsStorageKey, nextMap);
      else void postArchived(directory, archived, false).then(showShared, () => undefined);
    }
  }

  return { pinnedSessions, archivedExternalSessions, prunePinnedSession, setArchivedExternalSession, onTogglePinSession, forgetPreferences };
}

interface SessionActions {
  currentDirectory: Ref<string>;
  isGuidePreview: Ref<boolean>;
  agentView: Ref<AgentHandle | undefined>;
  ccStore: CcStore;
  preferences: ReturnType<typeof useSessionPreferences>;
  projection: ReturnType<typeof useSessionProjection>;
  onSelectSession: (file: string) => void;
}

export function useSessionActions(options: SessionActions) {
  const { currentDirectory, isGuidePreview, agentView, ccStore, preferences, projection, onSelectSession } = options;
  const { toast, confirmDialog, leaseClientId, useWorkspaceFiles } = useHost();
  const { prunePinnedSession, setArchivedExternalSession, forgetPreferences } = preferences;
  const { beginSessionChange, displaySessionFile, sessionRunning, agentState, clearUnreadSession, parseAcpTarget, isCurrentSessionDraft } = projection;
  const archiveToasts = new Map<string, { close(): void }>();

  function knownToAgent(file: string) {
    return agentState.sessionFile === file || agentState.history.some(item => item.file === file);
  }

  async function onRenameProjectSession(directory: string, file: string, name: string) {
    if (!directory || !file) return;
    // 左栏单独刷新后，当前工程也可能有宿主尚未载入的会话。
    if (directory === currentDirectory.value && knownToAgent(file) && agentView.value?.renameConversation) {
      void agentView.value.renameConversation(file, name);
      return;
    }
    if (!/^[\w-]+\.jsonl$/.test(file)) {
      toast.error("对话文件名无效");
      return;
    }
    const nextName = name.trim();
    if (!nextName || nextName.length > 80) return;
    const commit = beginSessionChange(directory, file);
    try {
      const headers: Record<string, string> = { "x-coda-workspace": "1" };
      const lease = leaseClientId?.();
      if (lease) headers["x-coda-lease"] = lease;
      const { data } = await axios.patch<{ code: number; data?: { name: string }; message?: string }>(
        "/api/agent/rename",
        { directory, sessionFile: file, name: nextName },
        { headers },
      );
      if (data.code !== 200) throw new Error(data.message || "重命名对话失败");
      commit({ name: data.data?.name ?? nextName });
    } catch (error) {
      toast.error(axios.isAxiosError(error)
        ? error.response?.data?.message || "重命名对话失败"
        : error instanceof Error ? error.message : "重命名对话失败");
    }
  }

  function archiveToastKey(directory: string, file: string): string {
    return `${directory}\0${file}`;
  }

  function dismissArchiveToast(directory?: string, file?: string) {
    if (directory && file) {
      const key = archiveToastKey(directory, file);
      const handle = archiveToasts.get(key);
      if (handle) {
        archiveToasts.delete(key);
        handle.close();
      }
      return;
    }
    if (directory) {
      const prefix = `${directory}\0`;
      for (const [key, handle] of archiveToasts.entries()) {
        if (key.startsWith(prefix)) {
          archiveToasts.delete(key);
          handle.close();
        }
      }
      return;
    }
    for (const handle of archiveToasts.values()) {
      handle.close();
    }
    archiveToasts.clear();
  }

  function showArchiveUndoToast(directory: string, file: string, onUndo: () => Promise<void> | void) {
    const key = archiveToastKey(directory, file);
    dismissArchiveToast(directory, file);
    if (!toast.archive) {
      toast.success("已归档对话");
      return;
    }
    const handle = toast.archive({
      onUndo: async () => {
        archiveToasts.delete(key);
        await onUndo();
      },
      onComplete: () => {
        archiveToasts.delete(key);
      },
    });
    archiveToasts.set(key, handle);
  }

  async function patchCodacliArchive(directory: string, file: string, archived: boolean) {
    const headers: Record<string, string> = { "x-coda-workspace": "1" };
    const lease = leaseClientId?.();
    if (lease) headers["x-coda-lease"] = lease;
    const { data } = await axios.patch<{ code: number; data?: { file: string; archived: boolean }; message?: string }>(
      "/api/agent/archive",
      { directory, sessionFile: file, archived },
      { headers },
    );
    if (data.code !== 200) throw new Error(data.message || (archived ? "归档对话失败" : "取消归档失败"));
    return { file: data.data?.file ?? file, archived: data.data?.archived ?? archived };
  }

  async function onArchiveProjectSession(directory: string, file: string, archived: boolean) {
    if (!directory || !file || (isGuidePreview.value && !currentDirectory.value)) return;
    const isExternal = Boolean(isAcpFileKey(file) || parseTuiFileKey(file));
    const running = sessionRunning(directory, file);
    if (archived && running) {
      toast.warning("对话正在进行中，请等待结束后再归档");
      return;
    }

    if (isExternal) {
      const wasCurrent = directory === currentDirectory.value && file === displaySessionFile.value;
      setArchivedExternalSession(directory, file, archived);
      dismissArchiveToast(directory, file);
      if (archived) {
        clearUnreadSession(directory, file);
        if (wasCurrent) {
          const acp = parseAcpTarget(file);
          if (acp) acp.store.clearActiveDraft();
          else ccStore.clearActive();
        }
        showArchiveUndoToast(directory, file, () => {
          setArchivedExternalSession(directory, file, false);
          if (wasCurrent && currentDirectory.value === directory && isCurrentSessionDraft.value) {
            onSelectSession(file);
          }
        });
      } else {
        toast.success("已恢复对话");
      }
      return;
    }

    const commit = beginSessionChange(directory, file);
    const useAgent = directory === currentDirectory.value && (knownToAgent(file) || agentState.parentFile === file);
    if (useAgent && agentView.value?.archiveConversation) {
      dismissArchiveToast(directory, file);
      const ok = await agentView.value.archiveConversation(file, archived);
      if (ok === false || !commit({ archived })) return;
      if (archived) clearUnreadSession(directory, file);
      return;
    }

    if (!/^[\w-]+\.jsonl$/.test(file)) {
      toast.error("对话文件名无效");
      return;
    }
    try {
      const result = await patchCodacliArchive(directory, file, archived);
      if (!commit({ archived: result.archived })) return;
      dismissArchiveToast(directory, file);
      if (result.archived) {
        clearUnreadSession(directory, file);
        showArchiveUndoToast(directory, file, async () => {
          try {
            const restored = await patchCodacliArchive(directory, file, false);
            if (!commit({ archived: restored.archived })) return;
            if (directory === currentDirectory.value) {
              void agentView.value?.loadHistory?.(false);
            }
          } catch (error) {
            toast.error(axios.isAxiosError(error)
              ? error.response?.data?.message || "取消归档失败"
              : error instanceof Error ? error.message : "取消归档失败");
            throw error;
          }
        });
      } else {
        toast.success("已恢复对话");
      }
    } catch (error) {
      toast.error(axios.isAxiosError(error)
        ? error.response?.data?.message || (archived ? "归档对话失败" : "取消归档失败")
        : error instanceof Error ? error.message : (archived ? "归档对话失败" : "取消归档失败"));
    }
  }

  // 从左栏删除远程 TUI 会话时才结束运行中的终端，远端历史文件仍保留。
  async function closeCcSession(sessionId: string): Promise<boolean> {
    const item = ccStore.sessionById(sessionId);
    const adapter = sessionAdapter(item);
    const cliName = adapter === "codex" ? "Codex" : adapter === "agy" ? "Antigravity" : "Claude Code";
    const historyHint = adapter === "agy" ? "这台主机最近的 Antigravity 会话" : "此目录的历史会话";
    const running = Boolean(item && ccStore.isOpen(item));
    const message = running
      ? `删除后左栏不再列出这个会话，远端终端里的 ${cliName} 会一并结束。远端的会话记录保留，新建会话时可从「${historyHint}」续接。`
      : `删除后左栏不再列出这个会话。远端的会话记录保留，新建会话时可从「${historyHint}」续接。`;
    try {
      await confirmDialog.confirm(message, `删除 ${cliName} 会话`, { type: "warning", confirmButtonText: "删除" });
    } catch {
      return false;
    }
    try {
      await ccStore.remove(sessionId, running);
      return true;
    } catch (error) {
      toast.error(error instanceof Error && error.message ? error.message : "删除会话失败");
      return false;
    }
  }

  // 所有入口均以发起时的目录和文件为准，删除失败时保留置顶、未读及归档。
  async function onRemoveProjectSession(directory: string, file: string) {
    if (!directory || !file) return;
    const tui = parseTuiFileKey(file);
    const acp = parseAcpTarget(file);
    if (tui) {
      if (!await closeCcSession(tui.sessionId)) return;
    } else if (acp) {
      if (!await acp.store.closeSession(acp.sessionId)) return;
    } else {
      const commit = beginSessionChange(directory, file);
      if (directory === currentDirectory.value) {
        const view = agentView.value;
        if (!view?.removeConversation) {
          toast.warning("对话视图还没准备好，请稍后再删除");
          return;
        }
        if (await view.removeConversation(file) === false) return;
      } else {
        if (!/^[\w-]+\.jsonl$/.test(file)) {
          toast.error("对话文件名无效");
          return;
        }
        try {
          await useWorkspaceFiles(directory).remove(`.agent/sessions/${file}`);
        } catch (error) {
          toast.error(axios.isAxiosError(error)
            ? error.response?.data?.message || "移除历史对话失败"
            : error instanceof Error ? error.message : "移除历史对话失败");
          return;
        }
      }
      if (!commit(null)) return;
    }
    dismissArchiveToast(directory, file);
    prunePinnedSession(directory, file);
    setArchivedExternalSession(directory, file, false);
    clearUnreadSession(directory, file);
  }

  function forgetSessions(directory: string) {
    projection.forgetDirectory(directory);
    forgetPreferences(directory);
    dismissArchiveToast(directory);
  }

  onBeforeUnmount(() => dismissArchiveToast());
  return { onRenameProjectSession, onArchiveProjectSession, onRemoveProjectSession, forgetSessions };
}
