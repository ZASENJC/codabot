import type { MusicAudioClient, MusicAudioClientOptions, MusicAudioProgress, MusicAudioRequest, MusicAudioResult } from "./types";
import type { MusicAudioWorkerResponse } from "./worker/protocol";
import AudioWorker from "./worker/index.ts?worker&inline";

async function cleanup(folder: string) {
  if (!navigator.storage?.getDirectory || !navigator.locks) throw new Error("无法清理音频缓存：浏览器存储不可用。");
  await navigator.locks.request(`coda-audio-cache-${folder}`, async () => {
    let directory: FileSystemDirectoryHandle;
    try {
      directory = await (await navigator.storage.getDirectory()).getDirectoryHandle("coda-audio-temporary");
    } catch (error) {
      if (error instanceof DOMException && error.name === "NotFoundError") return;
      throw error;
    }
    for (let attempt = 0; ; attempt++) {
      try {
        await directory.removeEntry(folder, { recursive: true });
        return;
      } catch (error) {
        if (error instanceof DOMException && error.name === "NotFoundError") return;
        if (attempt >= 9) throw new Error("无法清理音频临时缓存。", { cause: error });
        await new Promise(resolve => setTimeout(resolve, 100));
      }
    }
  });
}

export function createMusicAudioClient(options: MusicAudioClientOptions = {}): MusicAudioClient {
  const storage = options.storage ?? "opfs";
  if (storage !== "opfs" && storage !== "memory") throw new Error("音频存储模式无效。");
  let worker: Worker | undefined;
  let folder: string | undefined;
  let nextId = 0;
  let disposed = false;
  let cleaning: Promise<void> = Promise.resolve();
  let active: { id: number; reject: (error: unknown) => void; detach: () => void } | undefined;

  function stop(error: unknown): Promise<void> {
    const pending = active;
    const oldFolder = folder;
    active = undefined;
    folder = undefined;
    worker?.terminate();
    worker = undefined;
    pending?.detach();
    const result = cleaning.then(() => oldFolder && storage === "opfs" ? cleanup(oldFolder) : undefined);
    cleaning = result.catch(() => {});
    void result.then(() => pending?.reject(error), cleanupError => {
      if (error instanceof Error) Object.defineProperty(error, "cleanupError", { value: cleanupError, configurable: true });
      pending?.reject(error);
    });
    return result;
  }

  return {
    async run(request: MusicAudioRequest, onProgress?: (progress: MusicAudioProgress) => void, signal?: AbortSignal): Promise<MusicAudioResult> {
      await cleaning;
      if (disposed) throw new Error("音频工具已关闭。");
      if (active) throw new Error("音频工具正在处理其他任务。");
      if (signal?.aborted) throw new DOMException("操作已取消。", "AbortError");
      return new Promise((resolve, reject) => {
        const id = ++nextId;
        try {
          // ACT: 内联会增大单文件包体，但保持节点插件的单文件分发，计算仍在用户选择后启动。
          worker ??= new AudioWorker();
          const currentWorker = worker;
          folder = `worker-${crypto.randomUUID()}`;
          const abort = () => { void stop(new DOMException("操作已取消。", "AbortError")).catch(() => {}); };
          const detach = () => signal?.removeEventListener("abort", abort);
          active = { id, reject, detach };
          signal?.addEventListener("abort", abort, { once: true });
          currentWorker.onmessage = (event: MessageEvent<MusicAudioWorkerResponse>) => {
            const response = event.data;
            if (active?.id !== id || response.id !== id || worker !== currentWorker) return;
            if (response.kind === "progress") { onProgress?.(response.progress); return; }
            if (response.kind === "error") {
              void stop(new Error(response.message)).catch(() => {});
              return;
            }
            active = undefined;
            folder = undefined;
            currentWorker.terminate();
            worker = undefined;
            detach();
            resolve(response.result);
          };
          currentWorker.onerror = () => { void stop(new Error("音频工具已停止。")).catch(() => {}); };
          currentWorker.onmessageerror = () => { void stop(new Error("音频工具响应无效。")).catch(() => {}); };
          currentWorker.postMessage({ kind: "run", id, request, storage, folder });
          if (signal?.aborted) abort();
        } catch (error) {
          void stop(error).catch(() => {});
          reject(error);
        }
      });
    },
    async dispose() {
      if (!disposed) {
        disposed = true;
        await stop(new DOMException("操作已取消。", "AbortError"));
      } else await cleaning;
    },
  };
}
