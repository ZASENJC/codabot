import { Router } from "express";
import { z } from "zod";
import { normalizeMediaMime } from "@coda/media/assets";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { cloudAssetLimits, mediaTypeFromMime } from "@/utils/cloud/limits";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  projectId: cloudIdSchema,
  name: z.string().min(1).max(255).refine(value => !/[\\/\u0000-\u001f\u007f]/.test(value), "文件名无效"),
  mimeType: z.string().regex(/^(image|video|audio)\/[a-z0-9.+-]+$/i),
  // 上传标识只用于重试幂等，不是授权；同标识重放必须名称、大小和 MIME 完全一致。
  clientRef: cloudIdSchema.optional(),
  kind: z.enum(["input", "export"]).default("input"),
});

export default Router().put("/", validateFields(schema.shape, "query"), async (req, res) => {
  const input = schema.parse(req.query);
  if (!req.is("application/octet-stream")) {
    throw Object.assign(new Error("请使用二进制文件上传"), { status: 415 });
  }
  const declaredBytes = Number(req.get("content-length"));
  if (!Number.isSafeInteger(declaredBytes) || declaredBytes <= 0) {
    throw Object.assign(new Error("上传必须包含有效的 Content-Length"), { status: 411 });
  }
  // 与协调器共用同一归一化：大小写和非标准别名在两层得到相同的类型与大小上限结论。
  const mimeType = normalizeMediaMime(input.mimeType);
  const limit = cloudAssetLimits.bytesByType[mediaTypeFromMime(mimeType)];
  if (declaredBytes > limit) {
    throw Object.assign(new Error("文件超过当前类型的大小限制"), { status: 413 });
  }
  const result = await u.cloud.runtime(req).assets.upload(
    u.cloud.session(req).userId,
    input.projectId,
    input.name,
    mimeType,
    req,
    declaredBytes,
    { kind: input.kind, clientRef: input.clientRef, access: u.cloud.access(req, "produce") },
  );
  res.status(201).json(success(result));
});
