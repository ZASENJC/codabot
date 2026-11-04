import type { useNodeAi } from "@coda/nodes-scaffold/nodeAi";

export type PendingMediaTask = { requestId: string; directory: string; modelId: string; prompt: string };
type PendingMediaData = { pendingTask?: PendingMediaTask };

// 进行中的生成任务标识保存在节点数据里：切出画布或退出软件只停止跟踪，重新打开节点后续查原任务，不重新提交。
export function usePendingMediaTask(mediaType: "image" | "video" | "audio", data: () => PendingMediaData, ai: ReturnType<typeof useNodeAi>) {
  function begin(directory: string, modelId: string, prompt: string) {
    const task = { requestId: crypto.randomUUID(), directory, modelId, prompt: prompt.slice(0, 4000) };
    data().pendingTask = task;
    return task;
  }

  // 成功或确定失败后清除；停止跟踪或结果待确认时保留，供下次打开节点续查。
  // 图片没有可恢复的上游异步任务，服务端重启后待确认的图片不再续查。
  async function track<T>(task: PendingMediaTask, signal: AbortSignal, execute: () => Promise<T>) {
    try {
      const result = await execute();
      if (data().pendingTask?.requestId === task.requestId) delete data().pendingTask;
      return result;
    } catch (error) {
      const keep = signal.aborted || (mediaType !== "image" && (error as { resultUnknown?: boolean })?.resultUnknown === true);
      if (!keep && data().pendingTask?.requestId === task.requestId) delete data().pendingTask;
      throw error;
    }
  }

  // 用户显式停止：取消服务端任务并放弃续查。
  function stop() {
    const task = data().pendingTask;
    if (!task) return;
    delete data().pendingTask;
    ai.cancelMedia(task.directory, task.requestId);
  }

  return { begin, track, stop, current: () => data().pendingTask };
}
