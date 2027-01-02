import { createMediaClient } from "@coda/canvas/mediaHost";
import { api, ApiError, request } from "./api";
import type { Account, Kind, Model, Parameters, Task } from "./types";

type TaskRef = { requestId: string; modelId?: string; recover?: boolean };
type Generation = { params: Parameters; files: Blob[]; kind: Kind };

export function webMediaClient(account: Account) {
  async function follow({ requestId, modelId, recover = false }: TaskRef, signal: AbortSignal) {
    while (true) {
      const task = await api<Task>("media/status", account, { requestId, modelId, recover }, signal);
      recover = false;
      if (task.requestId !== requestId) throw new Error("生成任务编号不匹配");
      if (task.state !== "running") {
        const outputs: Blob[] = [];
        if (task.state === "done") {
          for (let index = 0; index < (task.count ?? 0); index++) {
            const response = await request("media/asset", account, { requestId, index }, signal);
            outputs.push(await response.blob());
          }
        }
        return { task, outputs };
      }
      await new Promise(resolve => window.setTimeout(resolve, document.hidden ? 12000 : 3000));
      signal.throwIfAborted();
    }
  }

  const client = createMediaClient({
    listModels: signal => api<Model[]>("media/models", account, undefined, signal),
    async submit({ requestId }: TaskRef, { params, files, kind }: Generation, signal) {
      const payload = { requestId, params, kind };
      let body: FormData | typeof payload = payload;
      if (files.length) {
        body = new FormData();
        body.append("payload", JSON.stringify(payload));
        for (const blob of files) body.append("reference", blob, "reference");
      }
      try {
        const result = await api<Task>("media/generate", account, body, signal);
        if (result.requestId !== requestId) throw new Error("生成任务编号不匹配");
      } catch (cause) {
        if (!(cause instanceof ApiError) || ![400, 401, 403, 413, 429].includes(cause.status)) throw cause;
        const task: Task = { requestId, state: "failed", message: cause.message };
        return { task, outputs: [] };
      }
      return follow({ requestId, modelId: params.modelId }, signal);
    },
    resume: follow,
  });
  return { ...client, listLinkedModels: () => api<Model[]>("media/models?linked", account) };
}

export type WebMediaClient = ReturnType<typeof webMediaClient>;
