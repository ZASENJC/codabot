import type { CloudMediaGenerationRequest, GeneratedMedia, MediaGenerationRequest, MediaType, MusicGenerationRequest, MusicTaskPayload } from "./types";

export type MediaTaskResult = { code: number; data: GeneratedMedia[] | null; message: string };
export type MusicTaskResult = { code: number; data: MusicTaskPayload | null; message: string };
type PendingMediaTask = { scope: string; detach: boolean; failedAt?: number; finish: (result: MediaTaskResult) => void; fail: (error: unknown) => void };
// detach：等待方中止只停止跟踪，不取消服务端任务；之后可凭同一任务标识 resume。显式停止仍调用 cancel。
export type MediaTaskOptions = { taskId?: string; detach?: boolean };

export interface MediaTaskTransport<TRequest = MediaGenerationRequest> {
  submit(scope: string, taskId: string, mediaType: MediaType, request: TRequest, signal: AbortSignal): Promise<{ taskId: string }>;
  status(scope: string, taskIds: string[], signal: AbortSignal): Promise<{ taskId: string; state?: string; result?: MediaTaskResult }[]>;
  cancel(scope: string, taskIds: string[], signal: AbortSignal): Promise<void>;
}

// scope 由传输适配器解释；任务客户端不读取工作台、节点、Pinia 或本地文件系统。
export function createMediaClient<TRequest = MediaGenerationRequest>(transport: MediaTaskTransport<TRequest> = createWorkspaceMediaTransport() as MediaTaskTransport<TRequest>) {
  const pending = new Map<string, PendingMediaTask>();
  const cancellations = new Map<string, Set<string>>();
  const submitting = new Map<string, Promise<void>>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let polling = false;

  function schedule(delay = 1000) {
    if (polling || timer !== undefined || (!pending.size && !cancellations.size)) return;
    timer = setTimeout(poll, delay);
  }

  function cancel(scope: string, taskId: string) {
    // 提交尚未返回时服务端还没有登记任务，等提交收尾后再取消。
    const pendingSubmit = submitting.get(taskId);
    if (pendingSubmit) return void pendingSubmit.then(() => cancel(scope, taskId));
    const ids = cancellations.get(scope) ?? new Set<string>();
    ids.add(taskId);
    cancellations.set(scope, ids);
    schedule(0);
  }

  async function poll() {
    timer = undefined;
    polling = true;
    try {
      for (const [scope, ids] of cancellations) {
        cancellations.delete(scope);
        const taskIds = [...ids];
        for (let offset = 0; offset < taskIds.length; offset += 100) {
          // 取消失败由服务端无心跳过期兜底，不重新提交生成请求。
          await transport.cancel(scope, taskIds.slice(offset, offset + 100), AbortSignal.timeout(10000)).catch(() => {});
        }
      }
      const scopes = new Set([...pending.values()].map(task => task.scope));
      for (const scope of scopes) {
        const taskIds = [...pending].filter(([, task]) => task.scope === scope).map(([id]) => id);
        for (let offset = 0; offset < taskIds.length; offset += 100) {
          const batch = taskIds.slice(offset, offset + 100).filter(id => pending.has(id));
          if (!batch.length) continue;
          try {
            const results = await transport.status(scope, batch, AbortSignal.timeout(10000));
            const byId = new Map(results.map(result => [result.taskId, result]));
            for (const id of batch) {
              const task = pending.get(id);
              if (!task) continue;
              const item = byId.get(id);
              if (!item) throw new Error("生成任务响应不完整，请重试");
              task.failedAt = undefined;
              // 结果待确认时由调用方决定稍后续查，不在此处无限轮询。
              if (item.state === "unknown") task.fail(Object.assign(new Error(item.result?.message || "生成结果待确认，请勿重复提交"), { resultUnknown: true, taskId: id }));
              else if (item.result) task.finish(item.result);
            }
          } catch (error) {
            for (const id of batch) {
              const task = pending.get(id);
              if (!task) continue;
              // ACT: 状态查询允许 90 秒临时断线，不因几次快速失败取消已经提交的生成。
              task.failedAt ??= Date.now();
              if (task.failedAt + 90000 <= Date.now()) {
                const detach = task.detach;
                task.fail(detach ? Object.assign(new Error("生成状态暂时不可用，结果待确认"), { cause: error, resultUnknown: true, taskId: id }) : error);
                if (!detach) cancel(scope, id);
              }
            }
          }
        }
      }
    } finally {
      polling = false;
      schedule();
    }
  }

  function wait(scope: string, taskId: string, signal: AbortSignal, detach = false) {
    signal.throwIfAborted();
    return new Promise<GeneratedMedia[]>((resolve, reject) => {
      const cleanup = () => {
        pending.delete(taskId);
        signal.removeEventListener("abort", abort);
        if (!pending.size && !cancellations.size) { clearTimeout(timer); timer = undefined; }
      };
      const abort = () => { cleanup(); if (!detach) cancel(scope, taskId); reject(signal.reason); };
      pending.set(taskId, {
        scope,
        detach,
        finish(result) {
          cleanup();
          if (result?.code === 200 && result.data) resolve(result.data);
          else reject(new Error(result?.message || "媒体生成失败"));
        },
        fail(error) { cleanup(); reject(error); },
      });
      signal.addEventListener("abort", abort, { once: true });
      schedule();
    });
  }

  async function submitAndWait(scope: string, mediaType: MediaType, request: TRequest, taskId: string, signal: AbortSignal | undefined, detach: boolean) {
    const waitingSignal = signal ?? new AbortController().signal;
    waitingSignal.throwIfAborted();
    // 提交只发起一次；取消先结束等待，提交收尾后再取消，避免先取消后登记。
    const submitted = transport.submit(scope, taskId, mediaType, request, AbortSignal.timeout(30000));
    const settled = submitted.then(() => {}, () => {});
    submitting.set(taskId, settled);
    void settled.then(() => { if (submitting.get(taskId) === settled) submitting.delete(taskId); });
    let abort = () => {};
    try {
      const started = await Promise.race([submitted, new Promise<never>((_resolve, reject) => {
        abort = () => reject(waitingSignal.reason);
        waitingSignal.addEventListener("abort", abort, { once: true });
      })]);
      waitingSignal.throwIfAborted();
      if (started.taskId !== taskId) throw new Error("生成任务响应无效，请确认服务端已更新");
    } catch (error) {
      if (!detach || !waitingSignal.aborted) cancel(scope, taskId);
      throw error;
    } finally {
      waitingSignal.removeEventListener("abort", abort);
    }
    return await wait(scope, taskId, waitingSignal, detach);
  }

  async function generate<T extends MediaType>(scope: string, mediaType: T, request: TRequest, signal?: AbortSignal, options: MediaTaskOptions = {}) {
    if (typeof request === "object" && request !== null && "kind" in request && request.kind === "music") throw new Error("音乐请求须使用音乐客户端");
    const result = await submitAndWait(scope, mediaType, request, options.taskId ?? crypto.randomUUID(), signal, options.detach === true);
    if (!Array.isArray(result)) throw new Error("媒体任务结果类型无效");
    return result as (GeneratedMedia & { mediaType: T })[];
  }

  // 只查询已提交的任务，不重新提交；中止只停止跟踪。
  async function resume<T extends MediaType>(scope: string, _mediaType: T, taskId: string, signal: AbortSignal) {
    const result = await wait(scope, taskId, signal, true);
    if (!Array.isArray(result)) throw new Error("媒体任务结果类型无效");
    return result as (GeneratedMedia & { mediaType: T })[];
  }

  return { generate, resume, cancel };
}

async function readResult<T>(response: Response): Promise<T> {
  const result = await response.json().catch(() => null) as { code?: number; message?: string; data: T } | null;
  if (!response.ok || !result || result.code !== 200) {
    const data: unknown = result?.data;
    const evidence = data && typeof data === "object" && "requestId" in data && typeof data.requestId === "string" && data.requestId.length > 0 && "taskNotCreated" in data && data.taskNotCreated === true
      ? { requestId: data.requestId, taskNotCreated: true as const } : undefined;
    throw Object.assign(new Error(result?.message || `AI 请求失败（HTTP ${response.status}）`), evidence ? { data: evidence } : {});
  }
  return result.data;
}

export function createWorkspaceMediaTransport(fetchRequest: typeof fetch = fetch): MediaTaskTransport {
  const headers = { "Content-Type": "application/json", "x-coda-workspace": "1" };
  return {
    async submit(directory, taskId, mediaType, request, signal) {
      return readResult<{ taskId: string }>(await fetchRequest("/api/ai/media/generate", {
        method: "POST", headers, body: JSON.stringify({ ...request, directory, mediaType, taskId }), signal,
      }));
    },
    async status(directory, taskIds, signal) {
      return readResult<{ taskId: string; result?: MediaTaskResult }[]>(await fetchRequest("/api/ai/media/tasks/status", {
        method: "POST", headers, body: JSON.stringify({ directory, taskIds }), signal,
      }));
    },
    async cancel(directory, taskIds, signal) {
      await readResult(await fetchRequest("/api/ai/media/tasks/cancel", {
        method: "POST", headers, body: JSON.stringify({ directory, taskIds }), signal,
      }));
    },
  };
}

export interface MusicTaskTransport {
  submit(scope: string, request: MusicGenerationRequest, signal: AbortSignal): Promise<{ taskId: string }>;
  status(scope: string, taskId: string, signal: AbortSignal): Promise<{ taskId: string; state?: string; result?: MusicTaskResult }>;
  recover(scope: string, taskId: string, signal: AbortSignal): Promise<{ taskId: string }>;
}

export function createMusicClient(transport: MusicTaskTransport) {
  async function wait(scope: string, taskId: string, signal?: AbortSignal): Promise<MusicTaskPayload> {
    const waitingSignal = signal ?? new AbortController().signal;
    let failedAt: number | undefined;
    while (true) {
      waitingSignal.throwIfAborted();
      try {
        const item = await transport.status(scope, taskId, AbortSignal.any([waitingSignal, AbortSignal.timeout(10000)]));
        if (item.taskId !== taskId) throw new Error("音乐任务响应标识无效");
        failedAt = undefined;
        if (item.state === "unknown") throw Object.assign(new Error(item.result?.message || "音乐任务结果待确认，请查询原任务"), { terminal: true, taskId, recoveryAfter: true });
        if (item.result) {
          if (item.result.code === 200 && item.result.data) return Array.isArray(item.result.data) ? { kind: "media", assets: item.result.data } : item.result.data;
          const terminalState = item.state === "failed" || item.state === "cancelled" ? item.state : undefined;
          throw Object.assign(
            new Error(item.result.message || (terminalState === "cancelled" ? "音乐任务已取消" : "音乐生成失败")),
            { terminal: true, taskId, ...(terminalState ? { state: terminalState } : {}) },
          );
        }
        if (item.state === "failed" || item.state === "cancelled") {
          throw Object.assign(
            new Error(item.state === "cancelled" ? "音乐任务已取消" : "音乐生成失败"),
            { terminal: true, taskId, state: item.state },
          );
        }
      } catch (error) {
        waitingSignal.throwIfAborted();
        if ((error as { terminal?: boolean })?.terminal) throw error;
        failedAt ??= Date.now();
        if (Date.now() - failedAt >= 90000) throw Object.assign(new Error("音乐任务状态暂时不可用，请查询原任务"), { cause: error, taskId, recoveryAfter: true });
      }
      await new Promise<void>((resolve, reject) => {
        const abort = () => { clearTimeout(timer); reject(waitingSignal.reason); };
        const timer = setTimeout(() => { waitingSignal.removeEventListener("abort", abort); resolve(); }, 1000);
        waitingSignal.addEventListener("abort", abort, { once: true });
        if (waitingSignal.aborted) abort();
      });
    }
  }

  async function generate(scope: string, request: MusicGenerationRequest, signal?: AbortSignal) {
    signal?.throwIfAborted();
    const started = await transport.submit(scope, request, signal ? AbortSignal.any([signal, AbortSignal.timeout(30000)]) : AbortSignal.timeout(30000));
    if (started.taskId !== request.requestId) throw new Error("音乐任务响应标识无效");
    return wait(scope, request.requestId, signal);
  }

  async function recover(scope: string, taskId: string, signal?: AbortSignal) {
    signal?.throwIfAborted();
    const result = await transport.recover(scope, taskId, signal ? AbortSignal.any([signal, AbortSignal.timeout(30000)]) : AbortSignal.timeout(30000));
    if (result.taskId !== taskId) throw new Error("音乐任务响应标识无效");
    return result;
  }

  return { generate, wait, recover };
}

export function createWorkspaceMusicTransport(fetchRequest: typeof fetch = fetch): MusicTaskTransport {
  const headers = { "Content-Type": "application/json", "x-coda-workspace": "1" };
  return {
    async submit(directory, request, signal) {
      return readResult<{ taskId: string }>(await fetchRequest("/api/ai/media/generate", {
        method: "POST", headers, body: JSON.stringify({ directory, mediaType: "audio", taskId: request.requestId, kind: request.kind, input: request.input, requestId: request.requestId }), signal,
      }));
    },
    async status(directory, taskId, signal) {
      const items = await readResult<{ taskId: string; state?: string; result?: MusicTaskResult }[]>(await fetchRequest("/api/ai/media/tasks/status", {
        method: "POST", headers, body: JSON.stringify({ directory, taskIds: [taskId], kind: "music" }), signal,
      }));
      const item = items.find(value => value.taskId === taskId);
      if (!item) throw new Error("音乐任务响应不完整");
      return item;
    },
    async recover(directory, taskId, signal) {
      return readResult<{ taskId: string }>(await fetchRequest("/api/ai/media/tasks/recover", {
        method: "POST", headers, body: JSON.stringify({ directory, taskId }), signal,
      }));
    },
  };
}

export function createCloudMusicTransport(fetchRequest: typeof fetch = fetch): MusicTaskTransport {
  const headers = { "Content-Type": "application/json" };
  return {
    async submit(projectId, request, signal) {
      return readResult<{ taskId: string }>(await fetchRequest("/api/cloud/tasks/generate", {
        method: "POST", headers, body: JSON.stringify({ projectId, requestId: request.requestId, mediaType: "audio", modelId: request.input.modelId, input: request.input, kind: "music" }), signal,
      }));
    },
    async status(projectId, taskId, signal) {
      const items = await readResult<{ taskId: string; state?: string; result?: MusicTaskResult }[]>(await fetchRequest("/api/cloud/tasks/status", {
        method: "POST", headers, body: JSON.stringify({ projectId, requestIds: [taskId] }), signal,
      }));
      const item = items.find(value => value.taskId === taskId);
      if (!item) throw new Error("音乐任务响应不完整");
      return item;
    },
    async recover(projectId, taskId, signal) {
      return readResult<{ taskId: string }>(await fetchRequest("/api/cloud/tasks/recover", {
        method: "POST", headers, body: JSON.stringify({ projectId, requestId: taskId }), signal,
      }));
    },
  };
}

export function createCloudMediaTransport(fetchRequest: typeof fetch = fetch): MediaTaskTransport<CloudMediaGenerationRequest> {
  const headers = { "Content-Type": "application/json" };
  return {
    async submit(projectId, requestId, mediaType, request, signal) {
      if ("kind" in request && request.kind === "music") throw new Error("音乐请求须使用音乐客户端");
      const { modelId, ...input } = request;
      return readResult<{ taskId: string }>(await fetchRequest("/api/cloud/tasks/generate", {
        method: "POST", headers, body: JSON.stringify({ projectId, requestId, mediaType, modelId, input }), signal,
      }));
    },
    async status(projectId, requestIds, signal) {
      return readResult<{ taskId: string; result?: MediaTaskResult }[]>(await fetchRequest("/api/cloud/tasks/status", {
        method: "POST", headers, body: JSON.stringify({ projectId, requestIds }), signal,
      }));
    },
    async cancel(projectId, requestIds, signal) {
      await readResult(await fetchRequest("/api/cloud/tasks/cancel", {
        method: "POST", headers, body: JSON.stringify({ projectId, requestIds }), signal,
      }));
    },
  };
}
