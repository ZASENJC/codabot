import { computed, ref } from "vue";
import type { HarnessRemoteFileTransferResult } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorMessage } from "../remoteApi";
import type { RemoteSession } from "../remoteSession";
import { downloadFromRemote, uploadToRemote } from "./filesApi";
import { baseName, isUnder } from "./filesFormat";

const doneKeepMs = 3000;

export type TransferItem = { opId: string; label: string; percent: number; status: "running" | "done" | "failed"; error?: string };

type Deps = {
  hostId: () => string;
  /** 传输结束后刷新当前目录。 */
  refresh: () => void;
  /** 目标已有同名项时询问是否覆盖。 */
  askOverwrite: (count: number, names: string[]) => Promise<boolean>;
  /** 选择本机目录（「下载到…」）；取消返回 null。 */
  pickDirectory: () => Promise<string | null>;
};

// 文件栏的上传 / 下载 / 暂存：每次操作分配 opId，进度来自事件流 `files.progress`，结果与冲突在这里统一处理。
export function useFileTransfers(session: RemoteSession, deps: Deps) {
  const { toast } = useHost();
  const labels = ref<Record<string, string>>({});
  const failures = ref<Record<string, string>>({});

  const items = computed<TransferItem[]>(() => Object.entries(labels.value).map(([opId, label]) => {
    const progress = session.fileProgress.value[opId];
    const percent = progress && progress.total > 0 ? Math.min(100, Math.round((progress.done / progress.total) * 100)) : 0;
    const error = failures.value[opId] ?? (progress?.status === "failed" ? progress.error : undefined);
    return { opId, label, percent, status: error ? "failed" : progress?.status ?? "running", error };
  }));

  function begin(label: string) {
    const opId = crypto.randomUUID();
    labels.value = { ...labels.value, [opId]: label };
    return opId;
  }

  function dismiss(opId: string) {
    const { [opId]: _label, ...rest } = labels.value;
    const { [opId]: _failure, ...restFailures } = failures.value;
    labels.value = rest;
    failures.value = restFailures;
    session.forgetFileProgress(opId);
  }

  function finish(opId: string, error?: string) {
    if (error) failures.value = { ...failures.value, [opId]: error };
    else setTimeout(() => dismiss(opId), doneKeepMs);
  }

  const summary = (name: string, count: number) => (count > 1 ? `${name} 等 ${count} 项` : name);

  // 同名项确认后只重发含冲突的顶层路径，并带 `overwrite: true`。
  async function withOverwrite(paths: string[], result: HarnessRemoteFileTransferResult, send: (paths: string[], overwrite: boolean) => Promise<HarnessRemoteFileTransferResult>) {
    const exists = result.skipped.filter(item => item.reason === "exists");
    if (!exists.length || !(await deps.askOverwrite(exists.length, exists.map(item => baseName(item.path))))) return result;
    const again = paths.filter(path => exists.some(item => isUnder(item.path, path)));
    const second = await send(again, true);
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

  async function upload(dir: string, paths: string[]) {
    const hostId = deps.hostId();
    if (!hostId || !paths.length) return;
    const opId = begin(`上传 ${summary(baseName(paths[0]!), paths.length)}`);
    try {
      const send = (list: string[], overwrite: boolean) => uploadToRemote(hostId, { dir, localPaths: list, overwrite: overwrite || undefined, opId });
      const result = await withOverwrite(paths, await send(paths, false), send);
      reportSkipped(result);
      if (result.done.length) toast.success(`已上传 ${result.done.length} 个文件`);
      finish(opId);
    } catch (error) {
      finish(opId, errorMessage(error, "上传失败"));
    } finally {
      deps.refresh();
    }
  }

  async function downloadTo(remotePaths: string[]) {
    const hostId = deps.hostId();
    if (!hostId || !remotePaths.length) return;
    const localDir = await deps.pickDirectory();
    if (!localDir) return;
    const opId = begin(`下载 ${summary(baseName(remotePaths[0]!), remotePaths.length)}`);
    try {
      const send = (list: string[], overwrite: boolean) => downloadFromRemote(hostId, { paths: list, localDir, overwrite: overwrite || undefined, opId });
      const result = await withOverwrite(remotePaths, await send(remotePaths, false), send);
      reportSkipped(result);
      if (result.done.length) toast.success(`已下载 ${result.done.length} 个文件`);
      finish(opId);
    } catch (error) {
      finish(opId, errorMessage(error, "下载失败"));
    }
  }

  return { items, begin, finish, dismiss, upload, downloadTo };
}

export type FileTransfers = ReturnType<typeof useFileTransfers>;
