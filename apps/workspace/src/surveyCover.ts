// 调研头图（顶图）：存在调研的 introJson.cover.dataUrl 里，不新增表、不占附件归属类型，
// 本地 / 在线、归档导入导出与离线缓存都随调研行一起走；公开页通过 GET /f/:slug/cover 单独取图。
// 只收 PNG / JPEG / WebP / GIF 的 base64 data URL（不收 SVG，免得图里带脚本），解码后不超过 512 KiB；
// 与 crates/codaWork/src/localStore.rs 的 validateSurveyIntroJson 同一规则。

import { ApiError, safeJsonParse, safeJsonStringify } from "./http";

export const maxSurveyCoverBytes = 512 * 1024;

const coverMimes = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);
const dataUrlPattern = /^data:(image\/[a-z]+);base64,([A-Za-z0-9+/]+={0,2})$/;

export interface SurveyCover {
  mime: string;
  base64: string;
  bytes: number;
}

function decodedLength(base64: string): number {
  const padding = base64.endsWith("==") ? 2 : base64.endsWith("=") ? 1 : 0;
  return (base64.length / 4) * 3 - padding;
}

/** 解析并校验 data URL；不合规返回 null。 */
export function parseCoverDataUrl(value: unknown): SurveyCover | null {
  if (typeof value !== "string") return null;
  const match = dataUrlPattern.exec(value);
  if (!match) return null;
  const mime = match[1]!;
  const base64 = match[2]!;
  if (!coverMimes.has(mime) || base64.length % 4 !== 0) return null;
  const bytes = decodedLength(base64);
  if (bytes <= 0 || bytes > maxSurveyCoverBytes) return null;
  return { mime, base64, bytes };
}

/** 从调研行的 introJson 文本里取出合规头图；没有或不合规都返回 null（公开页据此决定是否显示）。 */
export function readSurveyCover(introJson: string | null | undefined): SurveyCover | null {
  const parsed = safeJsonParse<Record<string, unknown> | null>(introJson ?? "", null);
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
  const cover = parsed.cover;
  if (!cover || typeof cover !== "object" || Array.isArray(cover)) return null;
  return parseCoverDataUrl((cover as Record<string, unknown>).dataUrl);
}

/** 建改调研时校验 introJson：必须是对象；带 cover 时只保留合规的 { dataUrl }，否则 400。 */
export function normalizeSurveyIntroJson(input: unknown): string {
  let raw = input;
  if (typeof raw === "string") {
    raw = safeJsonParse<unknown>(raw, null);
  }
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) {
    throw new ApiError(400, "introJson 必须是 JSON 对象");
  }
  const next: Record<string, unknown> = { ...(raw as Record<string, unknown>) };
  if (next.cover === null || next.cover === undefined) {
    delete next.cover;
  } else {
    const cover = next.cover;
    const dataUrl = typeof cover === "object" && !Array.isArray(cover) ? (cover as Record<string, unknown>).dataUrl : undefined;
    if (!parseCoverDataUrl(dataUrl)) {
      throw new ApiError(400, "头图须为 PNG / JPEG / WebP / GIF 的 base64 data URL，且不超过 512 KiB");
    }
    next.cover = { dataUrl };
  }
  return safeJsonStringify(next, "{}");
}

export function decodeCoverBytes(cover: SurveyCover): ArrayBuffer {
  const binary = atob(cover.base64);
  const buffer = new ArrayBuffer(binary.length);
  const bytes = new Uint8Array(buffer);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return buffer;
}
