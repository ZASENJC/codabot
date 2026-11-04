import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

const inputSchema = z.strictObject({
  projectId: z.uuid(), requestId: z.uuid(), modelId: z.string().min(1).max(256),
  context: u.ai.aiContextSchema,
  directory: z.string().min(1).max(4096),
  references: z.array(u.ai.aiReferenceSchema).max(32).optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res, next) => {
  const input = inputSchema.parse(req.body);
  u.desktopAccount.guard(req);
  const controller = new AbortController();
  let streaming = false;
  const close = () => controller.abort();
  res.once("close", close);
  req.once("aborted", close);
  req.socket.once("close", close);
  try {
    const directory = await u.workspace.resolveWorkspace(req, input.directory);
    const references = await u.ai.readAiReferences(directory, input.references ?? [], controller.signal);
    const upstream = await u.desktopAi.fetchDesktopAi({
      directory, projectId: input.projectId, requestId: input.requestId, modelId: input.modelId,
      context: input.context, references, signal: controller.signal,
    });
    res.set({ "Content-Type": "text/event-stream; charset=utf-8", "Cache-Control": "no-cache, no-transform", "X-Accel-Buffering": "no" });
    res.flushHeaders();
    streaming = true;
    const reader = upstream.body!.getReader();
    try {
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        if (!res.destroyed && !res.writableEnded) res.write(Buffer.from(value));
      }
    } finally {
      await reader.cancel().catch(() => {});
      reader.releaseLock();
    }
    if (!res.destroyed && !res.writableEnded) res.end();
  } catch (error) {
    if (!streaming) { next(error); return; }
    if (!res.destroyed && !res.writableEnded) {
      res.write(`data: ${JSON.stringify({ type: "error", message: "云端文本数据流中断，结果待确认；请勿重放原请求" })}\n\n`);
      res.end();
    }
  } finally {
    controller.abort();
    res.off("close", close);
    req.off("aborted", close);
    req.socket.off("close", close);
  }
});
