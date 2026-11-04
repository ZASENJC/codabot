import { Router } from "express";
import { z } from "zod";
import { estimateMediaPrice } from "@coda/media/types";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

export default Router().post("/", validateFields({ mediaType: z.enum(["image", "video", "audio"]), modelId: z.string().min(1).max(256) }), async (req, res) => {
  const models = await u.cloud.runtime(req).musicRuntime.ordinaryModels(u.cloud.session(req)).catch(() => []);
  const model = models.find(item => item.modelId === req.body.modelId && item.type === req.body.mediaType);
  res.set("Cache-Control", "no-store").json(success(estimateMediaPrice(model?.pricing)));
});
