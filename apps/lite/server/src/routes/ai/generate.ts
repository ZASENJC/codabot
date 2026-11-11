import { Router } from "express";
import { z } from "zod";
import { aiContextSchema, aiReferenceSchema } from "@coda/server-kit/ai";
import { isSupportedMediaMime } from "@coda/media/assets";
import { validateFields } from "@/lib/middleware";
import { streamCloudAi } from "@/utils/cloud/aiStream";
import { cloudAiLimits } from "@/utils/cloud/limits";
import type { CloudAsset } from "@/utils/cloud/types";
import u from "@/utils";

// 线上 Web 工作台文本生成：工程在浏览器本地文件夹，directory 是工程 ID。
// 图片与视频参考是页面先上传的 R2 中继素材 ID，在这里读出后内联；纯文本参考文档由页面在本地读出后以文本提交。
const inputSchema = z.strictObject({
  projectId: z.uuid(), requestId: z.uuid(), modelId: z.string().min(1).max(256),
  context: aiContextSchema,
  directory: z.string().min(1).max(4096),
  references: z.array(aiReferenceSchema).max(32).optional(),
});

// 固定并发读取；首错立即取消其他读取，不再取新条目，等待在途清理后抛出原始错误。
async function mapLimit<T, R>(items: T[], limit: number, worker: (item: T, index: number) => Promise<R>, controller: AbortController): Promise<R[]> {
  const results = new Array<R>(items.length);
  let cursor = 0;
  let failed = false;
  let failure: unknown;
  const runners = Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (!failed) {
      const index = cursor++;
      if (index >= items.length) return;
      try {
        results[index] = await worker(items[index]!, index);
      } catch (error) {
        if (!failed) {
          failed = true;
          failure = error;
          controller.abort(error);
        }
        throw error;
      }
    }
  });
  await Promise.allSettled(runners);
  if (failed) throw failure;
  return results;
}

export default Router().post("/", validateFields(inputSchema.shape), async (req, res, next) => {
  const input = inputSchema.parse(req.body);
  if (input.directory !== input.projectId) throw Object.assign(new Error("工程标识不一致"), { status: 400 });
  const runtime = u.cloud.runtime(req);
  const currentSession = u.cloud.session(req);
  const references = input.references ?? [];
  const hasMedia = references.some(item => item.dataType === "IMAGE" || item.dataType === "VIDEO");

  // 参考素材要整块读入内存并转 Base64，客户端断开时必须立即取消读取；监听在预检之前注册，覆盖鉴权期间断开。
  const controller = new AbortController();
  let clientClosed = false;
  const abort = () => {
    clientClosed = true;
    controller.abort(new Error("客户端已断开"));
  };
  res.once("close", abort);
  req.once("aborted", abort);
  req.socket.once("close", abort);
  try {
    if (hasMedia) {
      // 读取前先验功能开关与模型权益，未授权请求不消耗素材读取内存；start 落库前仍会重新核验。
      await runtime.ai.authorize(currentSession, input, u.cloud.access(req, "produce"));
      controller.signal.throwIfAborted();
    }
    const readAccess = u.cloud.access(req, "read");
    const media = new Map<string, { asset: CloudAsset; mediaType: "image" | "video" }>();
    let totalBytes = 0;
    for (const item of references) {
      if (item.dataType === "STRING") continue;
      if (item.dataType === "FILE") throw Object.assign(new Error("参考文档需在本地读取后以文本提交"), { status: 400 });
      const mediaType = item.dataType === "IMAGE" ? "image" as const : "video" as const;
      let entry = media.get(item.value.url);
      if (!entry) {
        const asset = runtime.assets.get(currentSession.userId, input.projectId, item.value.url, readAccess);
        if (!isSupportedMediaMime(asset.mimeType, mediaType)) throw Object.assign(new Error("参考素材类型不匹配"), { status: 400 });
        entry = { asset, mediaType };
        media.set(item.value.url, entry);
      } else if (!isSupportedMediaMime(entry.asset.mimeType, mediaType)) {
        throw Object.assign(new Error("参考素材类型不匹配"), { status: 400 });
      }
      // 同一素材只读取一次，但最终请求体会为每次引用各带一份 Base64，因此重复引用同样计入总字节。
      totalBytes += entry.asset.size;
      if (totalBytes > cloudAiLimits.maxReferenceBytes) {
        throw Object.assign(new Error("参考素材总大小超过上限，请减少或压缩素材后重试"), { status: 413 });
      }
    }

    controller.signal.throwIfAborted();
    const storage = runtime.assets.storage(currentSession.userId, input.projectId, readAccess);
    const dataUris = new Map<string, string>();
    await mapLimit([...media.entries()], cloudAiLimits.maxReferenceReadConcurrency, async ([id, entry]) => {
      const mediaData = await storage.read({ path: id, mimeType: entry.asset.mimeType }, entry.mediaType, controller.signal);
      if (mediaData.type !== "binary") throw Object.assign(new Error("参考素材读取失败"), { status: 409 });
      controller.signal.throwIfAborted();
      // 同一素材重复引用时复用同一个 data URI，避免重复占用内存。
      dataUris.set(id, `data:${mediaData.mimeType};base64,${Buffer.from(mediaData.data).toString("base64")}`);
    }, controller);

    const resolved = references.map(item => {
      if (item.dataType === "STRING") return item;
      if (item.dataType === "FILE") throw Object.assign(new Error("参考文档需在本地读取后以文本提交"), { status: 400 });
      const value = dataUris.get(item.value.url);
      if (!value) throw Object.assign(new Error("参考素材读取失败"), { status: 409 });
      return { dataType: item.dataType, value };
    });
    await streamCloudAi(req, res, next, {
      projectId: input.projectId, requestId: input.requestId, modelId: input.modelId, context: input.context, references: resolved,
    } as Parameters<typeof streamCloudAi>[3]);
  } catch (error) {
    // 客户端已断开时不再进入 Express 错误处理（连接已不可写），读取失败由上面的取消信号负责。
    if (clientClosed) return;
    throw error;
  } finally {
    res.off("close", abort);
    req.off("aborted", abort);
    req.socket.off("close", abort);
  }
});
