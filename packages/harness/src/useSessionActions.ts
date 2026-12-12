import axios from "axios";
import { onBeforeUnmount, ref, type Ref } from "vue";
import { useHost, type AgentHandle } from "./host";
import { isAcpFileKey } from "./acp/acpSession";
import { parseTuiFileKey, sessionAdapter, type CcStore } from "./cc/ccSession";
import type { useSessionProjection } from "./useSessionProjection";

const pinnedSessionsStorageKey = "coda.harness.pinnedSessions";
const archivedSessionsStorageKey = "coda.harness.archivedSessions";

function loadSavedStringMap(key: string): Record<string, string[]> {
  if (typeof localStorage === "undefined") return {};
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const clean: Record<string, string[]> = {};
    for (const [dir, list] of Object.entries(parsed)) {
      if (typeof dir === "string" && Array.isArray(list)) {
        const files = list.filter((item): item is string => typeof item === "string" && item.length > 0);
        if (files.length) clean[dir] = files;
      }
    }
    return clean;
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
  const pinnedSessions = ref<Record<string, string[]>>(loadSavedStringMap(pinnedSessionsStorageKey));
  const archivedExternalSessions = ref<Record<string, string[]>>(loadSavedStringMap(archivedSessionsStorageKey));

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

  function setArchivedExternalSession(directory: string, file: string, archived: boolean) {
    const current = archivedExternalSessions.value[directory] ?? [];
    const exists = current.includes(file);
    if (exists === archived) return;
    const nextList = archived ? [file, ...current] : current.filter(item => item !== file);
    const nextMap = { ...archivedExternalSessions.value };
    if (nextList.length) nextMap[directory] = nextList;
    else delete nextMap[directory];
    archivedExternalSessions.value = nextMap;
    saveStringMap(archivedSessionsStorageKey, nextMap);
  }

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
    if (directory in archivedExternalSessions.value) {
      const nextMap = { ...archivedExternalSessions.value };
      delete nextMap[directory];
      archivedExternalSessions.value = nextMap;
      saveStringMap(archivedSessionsStorageKey, nextMap);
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
  const { sessionsByDirectory, displaySessionFile, sessionRunning, agentState, clearUnreadSession, parseAcpTarget, isCurrentSessionDraft } = projection;
  const archiveToasts = new Map<string, { close(): void }>();

  async function onRenameProjectSession(directory: string, file: string, name: string) {
    if (!directory || !file) return;
    if (directory === currentDirectory.value) {
      void agentView.value?.renameConversation?.(file, name);
      return;
    }
    const nextName = name.trim();
    if (!nextName || nextName.length > 80) return;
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
      const list = sessionsByDirectory[directory];
      if (list) {
        const target = list.find(item => item.file === file);
        if (target) target.name = data.data?.name ?? nextName;
      }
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

  function updateCachedCodacliArchive(directory: string, file: string, archived: boolean) {
    const list = sessionsByDirectory[directory];
    if (!list || !list.some(item => item.file === file)) return;
    sessionsByDirectory[directory] = list.map(item => (item.file === file ? { ...item, archived } : item));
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

    const knownToAgent = directory === currentDirectory.value
      && (agentState.history.some(item => item.file === file)
        || agentState.sessionFile === file
        || agentState.parentFile === file);
    if (knownToAgent && agentView.value?.archiveConversation) {
      dismissArchiveToast(directory, file);
      const ok = await agentView.value.archiveConversation(file, archived);
      if (ok !== false) {
        updateCachedCodacliArchive(directory, file, archived);
        if (archived) clearUnreadSession(directory, file);
      }
      return;
    }

    if (!/^[\w-]+\.jsonl$/.test(file)) {
      toast.error("对话文件名无效");
      return;
    }
    try {
      const result = await patchCodacliArchive(directory, file, archived);
      updateCachedCodacliArchive(directory, file, result.archived);
      dismissArchiveToast(directory, file);
      if (result.archived) {
        clearUnreadSession(directory, file);
        showArchiveUndoToast(directory, file, async () => {
          try {
            const restored = await patchCodacliArchive(directory, file, false);
            updateCachedCodacliArchive(directory, file, restored.archived);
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
    const isAgy = sessionAdapter(item) === "agy";
    const cliName = isAgy ? "Antigravity" : "Claude Code";
    const historyHint = isAgy ? "这台主机最近的 Antigravity 会话" : "此目录的历史会话";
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
      const list = sessionsByDirectory[directory];
      if (list) sessionsByDirectory[directory] = list.filter(item => item.file !== file);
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
