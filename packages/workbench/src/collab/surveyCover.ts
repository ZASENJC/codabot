// 调研头图：存在调研 introJson.cover.dataUrl 里，公网表单从 Worker 的 /f/<slug>/cover 取图。
// 规则与 apps/workspace/src/surveyCover.ts、crates/codaWork/src/localStore.rs 一致：
// 只收 PNG / JPEG / WebP / GIF（不收 SVG），解码后不超过 512 KiB。大图在本机先缩到最宽 1600px 再压缩。

import type { WorkspaceSurvey } from "./api";

export const maxSurveyCoverBytes = 512 * 1024;
const coverMimes = ["image/png", "image/jpeg", "image/webp", "image/gif"];
const maxCoverWidth = 1600;

export function surveyCoverDataUrl(survey: Pick<WorkspaceSurvey, "introJson"> | null | undefined): string {
  const cover = survey?.introJson?.cover;
  if (!cover || typeof cover !== "object") return "";
  const dataUrl = (cover as Record<string, unknown>).dataUrl;
  return typeof dataUrl === "string" && dataUrl.startsWith("data:image/") ? dataUrl : "";
}

function readAsDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error ?? new Error("读取图片失败"));
    reader.readAsDataURL(blob);
  });
}

function loadImage(file: File): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(file);
    const img = new Image();
    img.onload = () => {
      URL.revokeObjectURL(url);
      resolve(img);
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error("无法读取这张图片"));
    };
    img.src = url;
  });
}

function canvasToBlob(canvas: HTMLCanvasElement, type: string, quality: number): Promise<Blob | null> {
  return new Promise(resolve => canvas.toBlob(resolve, type, quality));
}

/** 把用户选的图片变成可保存的头图 data URL；小图原样保留（GIF 动画、PNG 透明不丢），大图缩放压缩。 */
export async function prepareSurveyCover(file: File): Promise<string> {
  if (!coverMimes.includes(file.type)) {
    throw new Error("头图只支持 PNG、JPEG、WebP 或 GIF 图片");
  }
  const img = await loadImage(file);
  if (file.size <= maxSurveyCoverBytes && img.naturalWidth <= maxCoverWidth) {
    return readAsDataUrl(file);
  }

  let width = Math.min(maxCoverWidth, img.naturalWidth);
  for (let attempt = 0; attempt < 4; attempt += 1) {
    const height = Math.max(1, Math.round((img.naturalHeight * width) / img.naturalWidth));
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("当前环境无法处理图片");
    ctx.drawImage(img, 0, 0, width, height);
    for (const quality of [0.86, 0.78, 0.68, 0.58]) {
      let blob = await canvasToBlob(canvas, "image/webp", quality);
      if (!blob || blob.type !== "image/webp") {
        // 不支持 WebP 编码的内核（部分 WebKit）改出 JPEG，透明处先铺白底。
        const flat = document.createElement("canvas");
        flat.width = width;
        flat.height = height;
        const flatCtx = flat.getContext("2d");
        if (!flatCtx) throw new Error("当前环境无法处理图片");
        flatCtx.fillStyle = "#ffffff";
        flatCtx.fillRect(0, 0, width, height);
        flatCtx.drawImage(canvas, 0, 0);
        blob = await canvasToBlob(flat, "image/jpeg", quality);
      }
      if (blob && blob.size <= maxSurveyCoverBytes) return readAsDataUrl(blob);
    }
    width = Math.max(320, Math.round(width * 0.75));
  }
  throw new Error("图片压缩后仍超过 512 KiB，请换一张更小的图片");
}
