import { Router } from "express";
import { z } from "zod";
import { audioGenerationSchema, imageGenerationSchema, videoGenerationSchema } from "@coda/media/validation";
import type { MediaGenerationRequest, MusicGenerationRequest } from "@coda/media/types";
import { musicInputSchema } from "@coda/music";
import { TaskNotCreatedError } from "@/utils/cloud/tasks";
import { validateFields } from "@/lib/middleware";
import { error, success } from "@/lib/responseFormat";
import { translateMessage, validationOptions } from "@/lib/i18n";
import u from "@/utils";

// 线上 Web 工作台只走异步任务：工程在浏览器本地文件夹，directory 是工程 ID；参考素材是页面先上传的 R2 中继素材 ID，
// 结果也存为中继素材，由页面下载写回本地。中继素材保留 24 小时。
export default Router().post("/", validateFields({
  directory: z.string().min(1).max(4096), mediaType: z.enum(["image", "video", "audio"]), taskId: z.uuid(),
}), async (req, res) => {
  const { directory, mediaType, taskId, ...body } = req.body;
  let request: MediaGenerationRequest | MusicGenerationRequest;
  if (body.kind === "music") {
    const music = z.strictObject({ kind: z.literal("music"), input: musicInputSchema, requestId: z.uuid() }).parse(body);
    if (mediaType !== "audio" || taskId !== music.requestId) throw Object.assign(new Error("音乐任务标识或媒体类型不匹配"), { status: 400 });
    request = music as MusicGenerationRequest;
  } else {
    const schema = mediaType === "image" ? imageGenerationSchema : mediaType === "video" ? videoGenerationSchema : audioGenerationSchema;
    const parsed = schema.safeParse(body, validationOptions());
    if (!parsed.success) {
      res.status(400).json(error("参数错误", parsed.error.issues.map(issue => ({ ...issue, message: translateMessage(issue.message) })), 400));
      return;
    }
    request = parsed.data as MediaGenerationRequest;
  }
  try {
    await u.cloud.runtime(req).tasks.submit(u.cloud.session(req), directory, taskId, mediaType, request, u.cloud.access(req, "produce"));
    res.set("Cache-Control", "no-store").json(success({ taskId }));
  } catch (cause) {
    if (!(cause instanceof TaskNotCreatedError)) throw cause;
    res.status(cause.status).json(error(cause.message, { requestId: cause.requestId, taskNotCreated: true }, cause.status));
  }
});
