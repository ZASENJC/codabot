import type { MediaType } from "@coda/media/types";

export const cloudAssetLimits = {
  defaultQuotaBytes: 1024 * 1024 * 1024,
  bytesByType: {
    image: 20 * 1024 * 1024,
    video: 200 * 1024 * 1024,
    audio: 200 * 1024 * 1024,
  } satisfies Record<MediaType, number>,
  maxAssetsPerUser: 10000,
  maxUploadsPerUser: 3,
  maxActiveUploads: 3,
  signedUrlSeconds: 600,
  unfinishedUploadMs: 24 * 60 * 60 * 1000,
  // 线上 Web 的参考素材与生成结果只在 R2 中继：页面写回本地文件夹后，服务端保留 24 小时再清理。
  relayRetentionMs: 24 * 60 * 60 * 1000,
};

export const cloudAiLimits = {
  // 参考素材总字节按引用次数计算（重复引用同样计入），同一素材只读取一次并复用同一份 Base64。
  maxReferenceBytes: 20 * 1024 * 1024,
  maxReferenceReadConcurrency: 3,
};

export function mediaTypeFromMime(mimeType: string): MediaType {
  const [type, subtype, ...rest] = mimeType.split("/");
  if (subtype && !rest.length && (type === "image" || type === "video" || type === "audio")) return type;
  throw Object.assign(new Error("只支持图片、视频和音频素材"), { status: 415 });
}
