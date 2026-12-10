import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { error } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  projectId: cloudIdSchema, requestId: cloudIdSchema, mediaType: z.enum(["image", "video", "audio"]),
  modelId: z.string().min(1).max(256).regex(/^[^,\s]+$/), input: z.record(z.string(), z.json()), kind: z.literal("music").optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  u.cloud.runtime(req);
  u.cloud.session(req);
  // ACT: Rust 网关 MVP 仅开放文本模型，图片、视频、语音与音乐生成待第二期补齐。
  res.status(501).json(error("当前线上账号暂未开放图片、视频、语音与音乐生成", undefined, 501));
});
