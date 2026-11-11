import { Router } from "express";
import { withBackgroundActivity } from "@/utils/backgroundActivity";
import { z } from "zod";
import { audioGenerationSchema, imageGenerationSchema, videoGenerationSchema } from "@coda/media/validation";
import { validateFields } from "@/lib/middleware";
import { success, error, errorFromCause } from "@/lib/responseFormat";
import u from "@/utils";
import { translateMessage, validationOptions } from "@/lib/i18n";
import { generateDesktopMedia, submitDesktopMedia, submitDesktopMusic, type DesktopMediaRequest } from "@/utils/desktop/media";
import { musicInputSchema } from "@coda/music";
import type { MusicGenerationRequest } from "@coda/media/types";

export default Router().post("/", validateFields({
  directory: z.string().min(1).max(4096), mediaType: z.enum(["image", "video", "audio"]), taskId: z.uuid().optional(),
}), withBackgroundActivity(async (req, res) => {
  const { directory, mediaType, taskId, ...request } = req.body;
  if (request.kind === "music") {
    const music = z.strictObject({ kind: z.literal("music"), input: musicInputSchema, requestId: z.uuid() }).parse(request);
    if (mediaType !== "audio" || taskId !== music.requestId) throw Object.assign(new Error("音乐任务标识或媒体类型不匹配"), { status: 400 });
    const cwd = await u.workspace.resolveWorkspace(req, directory);
    try {
      const result = await submitDesktopMusic(cwd, music as MusicGenerationRequest, AbortSignal.timeout(30000));
      res.set("Cache-Control", "no-store").json(success(result));
    } catch (cause) {
      const evidence = z.object({ requestId: z.uuid(), taskNotCreated: z.literal(true) }).safeParse((cause as { data?: unknown })?.data);
      if (!evidence.success || evidence.data.requestId !== music.requestId) throw cause;
      const failure = errorFromCause(cause);
      res.status(failure.code).set("Cache-Control", "no-store").json(error(failure.message, evidence.data, failure.code));
    }
    return;
  }
  const parsed = mediaType === "image"
    ? imageGenerationSchema.safeParse(request, validationOptions())
    : mediaType === "video"
    ? videoGenerationSchema.safeParse(request, validationOptions())
    : audioGenerationSchema.safeParse(request, validationOptions());
  if (!parsed.success) {
    res.status(400).json(error("参数错误", parsed.error.issues.map(issue => ({ ...issue, message: translateMessage(issue.message) })), 400));
    return;
  }
  const cwd = await u.workspace.resolveWorkspace(req, directory);
  if (taskId) {
    if (req.aborted || res.destroyed) return;
    const controller = new AbortController();
    const close = () => controller.abort();
    res.once("close", close);
    req.once("aborted", close);
    req.socket.once("close", close);
    try {
      await submitDesktopMedia(cwd, taskId, mediaType, parsed.data as DesktopMediaRequest, controller.signal);
      if (!res.destroyed) res.set("Cache-Control", "no-store").json(success({ taskId }));
    } catch (cause) {
      const evidence = z.object({ requestId: z.uuid(), taskNotCreated: z.literal(true) }).safeParse((cause as { data?: unknown })?.data);
      if (!evidence.success || evidence.data.requestId !== taskId) throw cause;
      const failure = errorFromCause(cause);
      if (!res.destroyed) res.status(failure.code).set("Cache-Control", "no-store").json(error(failure.message, evidence.data, failure.code));
    } finally {
      res.off("close", close);
      req.off("aborted", close);
      req.socket.off("close", close);
    }
    return;
  }
  const controller = new AbortController();
  let heartbeat: ReturnType<typeof setInterval> | undefined;
  const close = () => { clearInterval(heartbeat); controller.abort(); };
  res.once("close", close);
  req.once("aborted", close);
  req.socket.once("close", close);
  try {
    res.set({ "Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-cache, no-transform", "X-Accel-Buffering": "no" });
    res.flushHeaders();
    // ACT: JSON 允许前导空白，保活时保留现有 response.json() 契约。
    heartbeat = setInterval(() => { if (!res.destroyed && !res.writableEnded && !res.writableNeedDrain) res.write("\n"); }, 20000);
    const files = await generateDesktopMedia(cwd, mediaType, parsed.data as DesktopMediaRequest, controller.signal);
    if (!res.destroyed) res.write(JSON.stringify(success(files)));
  } catch (err) {
    if (!res.destroyed) res.write(JSON.stringify(errorFromCause(err)));
  } finally {
    clearInterval(heartbeat);
    res.off("close", close);
    req.off("aborted", close);
    req.socket.off("close", close);
    res.end();
  }
}));
