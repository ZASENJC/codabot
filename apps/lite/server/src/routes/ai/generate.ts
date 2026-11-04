import { Router } from "express";
import { z } from "zod";
import { aiContextSchema, aiReferenceSchema } from "@coda/server-kit/ai";
import { validateFields } from "@/lib/middleware";
import { streamCloudAi } from "@/utils/cloud/aiStream";
import u from "@/utils";

// 线上 Web 工作台文本生成：工程在浏览器本地文件夹，directory 是工程 ID。
// 图片与视频参考是页面先上传的 R2 中继素材 ID，在这里读出后内联；纯文本参考文档由页面在本地读出后以文本提交。
const inputSchema = z.strictObject({
  projectId: z.uuid(), requestId: z.uuid(), modelId: z.string().min(1).max(256),
  context: aiContextSchema,
  directory: z.string().min(1).max(4096),
  references: z.array(aiReferenceSchema).max(32).optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res, next) => {
  const input = inputSchema.parse(req.body);
  if (input.directory !== input.projectId) throw Object.assign(new Error("工程标识不一致"), { status: 400 });
  const { assets } = u.cloud.runtime(req);
  const storage = assets.storage(u.cloud.session(req).userId, input.projectId, u.cloud.access(req, "read"));
  const references = await Promise.all((input.references ?? []).map(async item => {
    if (item.dataType === "STRING") return item;
    if (item.dataType === "FILE") throw Object.assign(new Error("参考文档需在本地读取后以文本提交"), { status: 400 });
    const media = await storage.read({ path: item.value.url, mimeType: item.value.mimeType }, item.dataType === "IMAGE" ? "image" : "video");
    if (media.type !== "binary") throw Object.assign(new Error("参考素材读取失败"), { status: 409 });
    return { dataType: item.dataType, value: `data:${media.mimeType};base64,${Buffer.from(media.data).toString("base64")}` };
  }));
  await streamCloudAi(req, res, next, {
    projectId: input.projectId, requestId: input.requestId, modelId: input.modelId, context: input.context, references,
  } as Parameters<typeof streamCloudAi>[3]);
});
