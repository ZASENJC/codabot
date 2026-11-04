import { onBeforeUnmount, ref } from "vue";
import { mediaTransport, message, request } from "./api";
import { beginPending, finishPending, readPending } from "./pendingRequests";
import type { CloudMediaGenerationRequest, MediaType } from "@coda/media/types";

export default function useSubmission(userId: string, projectId: string, kind: "media" | "chat", accepted: () => void) {
  const pending = ref<ReturnType<typeof readPending>>(null);
  const error = ref("");
  const busy = ref(false);
  const storageFailed = ref(false);
  let disposed = false;
  try { pending.value = readPending(userId, projectId, kind); }
  catch (cause) { storageFailed.value = true; error.value = message(cause); }

  async function perform(action: () => Promise<void>) {
    if (busy.value || storageFailed.value) return;
    busy.value = true; error.value = "";
    try { await action(); } catch (cause) { if (!disposed) error.value = message(cause); }
    finally { busy.value = false; }
  }
  function finish() {
    finishPending(userId, projectId, kind, pending.value!.requestId);
    pending.value = null;
    if (!disposed) accepted();
  }
  async function send() {
    const record = pending.value!;
    if (kind === "media") await mediaTransport.submit(projectId, record.requestId, record.payload.mediaType as MediaType, record.payload.request as unknown as CloudMediaGenerationRequest, AbortSignal.timeout(30000));
    else await request("chat/send", { method: "POST", body: { ...record.payload, projectId, requestId: record.requestId } });
    finish();
  }
  function submit(payload: Record<string, unknown>) { return perform(async () => {
    pending.value = beginPending(userId, projectId, kind, payload);
    await send();
  }); }
  function confirm() { return perform(send); }
  function lookup() { return perform(async () => {
    if (kind === "media") {
      const results = await request<{ state?: string }[]>("tasks/status", { method: "POST", body: { projectId, requestIds: [pending.value!.requestId] } });
      if (!results[0]?.state) throw new Error("暂未查到原请求，可按原标识确认提交");
    } else await request(`chat/status?projectId=${projectId}&requestId=${pending.value!.requestId}`);
    finish();
  }); }
  onBeforeUnmount(() => { disposed = true; });
  return { pending, error, busy, storageFailed, submit, confirm, lookup };
}
