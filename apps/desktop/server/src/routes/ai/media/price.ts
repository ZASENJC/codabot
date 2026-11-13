import { Router } from "express";
import { z } from "zod";
import { estimateMediaPrice } from "@coda/media/types";
import { audioGenerationSchema, imageGenerationSchema, videoGenerationSchema } from "@coda/media/validation";
import { validateFields } from "@/lib/middleware";
import { success, error } from "@/lib/responseFormat";
import { translateMessage, validationOptions } from "@/lib/i18n";
import u from "@/utils";
import { readDesktopManifest } from "@/utils/desktop/manifest";
import { listDesktopMediaModels } from "@/utils/desktop/media";

export default Router().post("/", validateFields({
  directory: z.string().min(1).max(4096).optional(),
  siteId: z.enum(["coda", "siteA", "siteB"]).optional(),
  mediaType: z.enum(["image", "video", "audio"]),
}), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { directory, siteId, mediaType, ...request } = req.body;
  const parsed = mediaType === "image"
    ? imageGenerationSchema.extend({ prompt: z.string().trim().max(100000) }).safeParse(request, validationOptions())
    : mediaType === "video"
    ? videoGenerationSchema.extend({ prompt: z.string().trim().max(100000) }).safeParse(request, validationOptions())
    : audioGenerationSchema.extend({ prompt: z.string().trim().max(100000) }).safeParse(request, validationOptions());
  if (!parsed.success) {
    res.status(400).json(error("参数错误", parsed.error.issues.map(issue => ({ ...issue, message: translateMessage(issue.message) })), 400));
    return;
  }
  let targetSiteId: "coda" | "siteA" | "siteB" = siteId === "siteB" ? "siteB" : siteId === "siteA" ? "siteA" : "coda";
  if (directory) {
    const cwd = await u.workspace.resolveWorkspace(req, directory);
    const bound = await readDesktopManifest(cwd).catch(() => null);
    if (bound?.origin === "cloud" && bound.siteId) targetSiteId = bound.siteId;
  }
  const models = await listDesktopMediaModels(targetSiteId).catch(() => []);
  const model = models.find(item => item.modelId === parsed.data.modelId && item.type === mediaType);
  // 视频分支已由 videoGenerationSchema 校验，时长与分辨率只用于按用量计价的预计费用。
  const video = mediaType === "video" ? parsed.data as { duration?: number; resolution?: string } : undefined;
  const usageRequest = video ? { duration: video.duration, resolution: video.resolution } : undefined;
  res.set("Cache-Control", "no-store").json(success(estimateMediaPrice(model?.pricing, usageRequest)));
});
