import { computed, ref, shallowRef, type ShallowRef } from "vue";
import type { HarnessRemoteFileTransferResult } from "@coda/contracts/harnessRemote";
import { useHost, type WorkspacePickerHandle } from "../../host";
import { errorMessage, isTransferCancelled } from "../remoteApi";
import type { RemoteSession } from "../remoteSession";
import { cancelRemoteTransfer, downloadFromRemote, uploadToRemote } from "./filesApi";
import { baseName, isUnder } from "./filesFormat";

const doneKeepMs = 3000;

type EndStatus = "done" | "failed" | "cancelled";
type Entry = { hostId: string; label: string; waiting?: boolean; cancelling?: boolean; end?: { status: EndStatus; note?: string }; retry?: () => void };

export type TransferItem = { opId: string; label: string; percent: number; status: "queued" | "running" | "cancelling" | EndStatus; note?: string; canRetry: boolean };

type Deps = {
  /** 上传结束后刷新当前目录。 */
  refresh?: () => void;
  /** 选择本机目录（「下载到…」）；取消返回 null。 */
  pickDirectory?: () => Promise<string | null>;
};

// 进行中的传输按发起处存放（文件栏、终端、中栏会话）：界面卸掉再回来仍能看到进度、可以取消。
const stores: Record<"files" | "terminal" | "chat", ShallowRef<Record<string, Entry>>> = { files: shallowRef({}), terminal: shallowRef({}), chat: shallowRef({}) };

// 同一主机的传输在后端本就逐个进行。排队放在前端：等待中的请求若都发出去，会占满 WebView 对本机的 6 条并发连接，连取消都发不出。
const lanes = new Map<string, Promise<unknown>>();

/** 「下载到…」用的本机目录选择：`pickerRef` 接宿主的 `workspacePicker`（`hideTrigger`）。 */
export function useDirectoryPicker() {
  const { toast } = useHost();
  const pickerRef = ref<WorkspacePickerHandle>();
  async function pickDirectory() {
    try {
      return (await pickerRef.value?.chooseDirectory()) ?? null;
    } catch (failure) {
      toast.error(errorMessage(failure, "无法打开本机文件夹选择器"));
      return null;
    }
  }
  return { pickerRef, pickDirectory };
}

// 远端文件的上传 / 下载 / 暂存：每次操作分配 opId，进度来自事件流 `files.progress`，结果与冲突在这里统一处理。
export function useFileTransfers(session: RemoteSession, origin: keyof typeof stores, deps: Deps = {}) {
  const { toast, confirmDialog } = useHost();
  const entries = stores[origin];

  // 结束与否以请求返回为准，事件流只提供进度与是否排队。
  const items = computed<TransferItem[]>(() => Object.entries(entries.value).map(([opId, entry]) => {
    const progress = session.fileProgress.value[opId];
    const percent = progress && progress.total > 0 ? Math.min(100, Math.round((progress.done / progress.total) * 100)) : 0;
    const active = entry.cancelling ? "cancelling" : entry.waiting || progress?.status === "queued" ? "queued" : "running";
    return { opId, label: entry.label, percent, status: entry.end?.status ?? active, note: entry.end?.note, canRetry: Boolean(entry.retry) };
  }));

  function patch(opId: string, change: Partial<Entry>) {
    const entry = entries.value[opId];
    if (entry) entries.value = { ...entries.value, [opId]: { ...entry, ...change } };
  }

  function begin(hostId: string, label: string, retry?: () => void) {
    const opId = crypto.randomUUID();
    entries.value = { ...entries.value, [opId]: { hostId, label, retry } };
    return opId;
  }

  /** 轮到时才发出请求；排队期间已取消的不再发出，返回 undefined。 */
  function run<T>(opId: string, send: () => Promise<T>): Promise<T | undefined> {
    const { hostId } = entries.value[opId]!;
    const before = lanes.get(hostId);
    if (before) patch(opId, { waiting: true });
    const turn = (async () => {
      await before;
      const entry = entries.value[opId];
      if (!entry || entry.end) return undefined;
      patch(opId, { waiting: false });
      return send();
    })();
    const settled = turn.catch(() => {}).then(() => { if (lanes.get(hostId) === settled) lanes.delete(hostId); });
    lanes.set(hostId, settled);
    return turn;
  }

  function dismiss(opId: string) {
    const { [opId]: _entry, ...rest } = entries.value;
    entries.value = rest;
    session.forgetFileProgress(opId);
  }

  function end(opId: string, status: EndStatus, note?: string) {
    patch(opId, { end: { status, note } });
    if (status !== "failed") setTimeout(() => dismiss(opId), doneKeepMs);
  }

  const finish = (opId: string) => end(opId, "done");

  /** 请求出错：主人取消的显示片刻后收起，其余留着等关闭或重试。 */
  function fail(opId: string, error: unknown, fallback: string) {
    end(opId, isTransferCancelled(error) ? "cancelled" : "failed", errorMessage(error, fallback));
  }

  // 还没发出的直接取消；已发出的只发出取消，行内显示「正在取消…」，直到原请求清理完半成品后返回。
  async function cancel(opId: string) {
    const entry = entries.value[opId];
    if (!entry || entry.end || entry.cancelling) return;
    if (entry.waiting) {
      end(opId, "cancelled");
      return;
    }
    patch(opId, { cancelling: true });
    try {
      const { cancelled } = await cancelRemoteTransfer(entry.hostId, opId);
      if (!cancelled) patch(opId, { cancelling: false });
    } catch (error) {
      patch(opId, { cancelling: false });
      toast.error(errorMessage(error, "取消失败"));
    }
  }

  function retry(opId: string) {
    const again = entries.value[opId]?.retry;
    dismiss(opId);
    again?.();
  }

  const summary = (name: string, count: number) => (count > 1 ? `${name} 等 ${count} 项` : name);

  function askOverwrite(names: string[]) {
    const shown = names.slice(0, 6).join("、");
    return confirmDialog.confirm(`目标位置已有 ${names.length} 个同名项：${shown}${names.length > 6 ? " 等" : ""}。覆盖后原内容无法恢复。`, "同名项已存在", {
      type: "warning",
      confirmButtonText: "覆盖",
      cancelButtonText: "跳过这些",
      closeOnClickModal: false,
    }).then(() => true, () => false);
  }

  // 同名项确认后只重发含冲突的顶层路径，并带 `overwrite: true`。
  async function withOverwrite(paths: string[], send: (paths: string[], overwrite: boolean) => Promise<HarnessRemoteFileTransferResult | undefined>) {
    const result = await send(paths, false);
    if (!result) return undefined;
    const exists = result.skipped.filter(item => item.reason === "exists");
    if (!exists.length || !(await askOverwrite(exists.map(item => baseName(item.path))))) return result;
    const again = paths.filter(path => exists.some(item => isUnder(item.path, path)));
    const second = await send(again, true);
    if (!second) return undefined;
    // 重发会把首轮已完成的文件再传一遍，按远端路径去重，计数不重复
    const done = [...result.done.filter(item => !second.done.some(next => next.remotePath === item.remotePath)), ...second.done];
    return { done, skipped: [...result.skipped.filter(item => item.reason !== "exists"), ...second.skipped] };
  }

  function reportSkipped(result: HarnessRemoteFileTransferResult) {
    const other = result.skipped.filter(item => item.reason !== "exists").length;
    if (other) toast.warning(`已跳过 ${other} 项（符号链接、特殊文件或已不存在）`);
    const left = result.skipped.filter(item => item.reason === "exists").length;
    if (left) toast.info(`${left} 个同名项保持原样`);
  }

  /** `onDone` 在成功后调用（重试成功也算），失败与取消不调用。 */
  async function upload(hostId: string, dir: string, paths: string[], onDone?: (result: HarnessRemoteFileTransferResult) => void) {
    if (!hostId || !paths.length) return;
    const opId = begin(hostId, `上传 ${summary(baseName(paths[0]!), paths.length)}`, () => void upload(hostId, dir, paths, onDone));
    try {
      const result = await withOverwrite(paths, (list, overwrite) => run(opId, () => uploadToRemote(hostId, { dir, localPaths: list, overwrite: overwrite || undefined, opId })));
      if (!result) return;
      reportSkipped(result);
      if (result.done.length) toast.success(`已上传 ${result.done.length} 个文件`);
      finish(opId);
      onDone?.(result);
    } catch (error) {
      fail(opId, error, "上传失败");
    } finally {
      deps.refresh?.();
    }
  }

  /** 选好本机目录就开始下载；返回是否已开始（没选目录为假）。 */
  async function downloadTo(hostId: string, remotePaths: string[]) {
    if (!hostId || !remotePaths.length) return false;
    const localDir = await deps.pickDirectory?.();
    if (!localDir) return false;
    void download(hostId, remotePaths, localDir);
    return true;
  }

  async function download(hostId: string, remotePaths: string[], localDir: string) {
    const opId = begin(hostId, `下载 ${summary(baseName(remotePaths[0]!), remotePaths.length)}`, () => void download(hostId, remotePaths, localDir));
    try {
      const result = await withOverwrite(remotePaths, (list, overwrite) => run(opId, () => downloadFromRemote(hostId, { paths: list, localDir, overwrite: overwrite || undefined, opId })));
      if (!result) return;
      reportSkipped(result);
      if (result.done.length) toast.success(`已下载 ${result.done.length} 个文件`);
      finish(opId);
    } catch (error) {
      fail(opId, error, "下载失败");
    }
  }

  return { items, begin, run, finish, fail, dismiss, cancel, retry, upload, downloadTo };
}

export type FileTransfers = ReturnType<typeof useFileTransfers>;
