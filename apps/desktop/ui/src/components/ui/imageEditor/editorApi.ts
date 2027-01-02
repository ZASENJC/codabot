import type { CatalogEntry } from "@coda/contracts/modelCatalog";
import { effectiveCloudSite } from "@/stores/settings";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { buildInpaintPrompt } from "./editorPresets";

export type EditorMediaModel = CatalogEntry & {
  modelId: string;
  type: "image" | "video" | "audio";
  imageSizes?: string[];
  imageRatios?: string[];
};

export type GeneratedImageItem = {
  path: string;
  mimeType: string;
  mediaType?: string;
};

const apiHeaders = () => ({
  "Content-Type": "application/json",
  "x-coda-desktop": "1",
  "x-coda-workspace": "1",
});

function parseKeepaliveJson(raw: string): { code?: number; data?: unknown; message?: string } {
  const trimmed = raw.trim();
  if (!trimmed) throw new Error("服务端未返回有效结果");
  return JSON.parse(trimmed) as { code?: number; data?: unknown; message?: string };
}

/** `partial` 表示还有关联站点没读到，过一会儿再取就有它们的模型。 */
export async function fetchImageModels(signal?: AbortSignal): Promise<{ models: EditorMediaModel[]; partial: boolean }> {
  const siteId = effectiveCloudSite();
  const query = siteId ? `?siteId=${encodeURIComponent(siteId)}` : "";
  const response = await fetch(`/api/ai/media/models${query}`, {
    headers: { "x-coda-desktop": "1", "x-coda-workspace": "1" },
    signal,
  });
  const payload = await response.json().catch(() => null) as { code?: number; data?: unknown; message?: string } | null;
  if (!response.ok || payload?.code !== 200 || !Array.isArray(payload.data)) {
    throw new Error(payload?.message || `模型列表读取失败（HTTP ${response.status}）`);
  }
  const models = (payload.data as EditorMediaModel[]).filter(item => item && item.type === "image" && typeof item.modelId === "string");
  return { models, partial: response.headers.get("x-coda-linked-models") === "pending" };
}

export function pickNearestRatio(aspectRatio: number, available?: readonly string[]): string {
  const candidates = available?.length ? available : ["1:1", "3:4", "4:3", "16:9", "9:16"];
  if (!Number.isFinite(aspectRatio) || aspectRatio <= 0) return candidates[0]!;
  let best = candidates[0]!;
  let bestDiff = Infinity;
  for (const ratio of candidates) {
    const parts = ratio.split(":").map(Number);
    if (parts.length !== 2 || !parts[0] || !parts[1]) continue;
    const numeric = parts[0] / parts[1];
    const diff = Math.abs(Math.log(numeric / aspectRatio));
    if (diff < bestDiff) {
      bestDiff = diff;
      best = ratio;
    }
  }
  return best;
}

export function pickDefaultSize(available?: readonly string[]): string {
  if (!available?.length) return "2K";
  const sorted = [...available].sort((left, right) => (Number.parseFloat(left) || Infinity) - (Number.parseFloat(right) || Infinity));
  return sorted[0]!;
}

export async function loadImageElement(src: string): Promise<HTMLImageElement> {
  const img = new Image();
  if (!src.startsWith("blob:") && !src.startsWith("data:")) {
    img.crossOrigin = "anonymous";
  }
  img.src = src;
  await img.decode();
  return img;
}

export function canvasToPngBlob(canvas: HTMLCanvasElement): Promise<Blob> {
  return new Promise((resolve, reject) => {
    canvas.toBlob(
      blob => (blob ? resolve(blob) : reject(new Error("图片编码失败"))),
      "image/png",
    );
  });
}

export async function srcToPngBlob(src: string): Promise<Blob> {
  if (src.startsWith("blob:") || src.startsWith("data:")) {
    const res = await fetch(src);
    const blob = await res.blob();
    if (blob.type === "image/png") return blob;
  }
  const img = await loadImageElement(src);
  const canvas = document.createElement("canvas");
  canvas.width = img.naturalWidth;
  canvas.height = img.naturalHeight;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("无法创建图片画布");
  ctx.drawImage(img, 0, 0);
  try {
    return await canvasToPngBlob(canvas);
  } finally {
    canvas.width = canvas.height = 0;
  }
}

export async function saveBlobToWorkspace(
  directory: string,
  blob: Blob,
  subDir = "assets/edited",
  filePrefix = "edited",
  signal?: AbortSignal,
): Promise<string> {
  const files = useWorkspaceFiles(directory);
  const ext = blob.type === "image/jpeg" ? "jpg" : blob.type === "image/webp" ? "webp" : "png";
  const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
  const target = `${subDir}/${filePrefix}-${stamp}-${crypto.randomUUID().slice(0, 6)}.${ext}`;
  await files.mkdir(subDir, true);
  signal?.throwIfAborted();
  await files.write(target, blob, false, signal);
  return target;
}

async function requestMediaGenerate(
  body: Record<string, unknown>,
  signal: AbortSignal,
): Promise<GeneratedImageItem[]> {
  signal.throwIfAborted();
  const response = await fetch("/api/ai/media/generate", {
    method: "POST",
    headers: apiHeaders(),
    body: JSON.stringify(body),
    signal,
  });
  const text = await response.text();
  signal.throwIfAborted();
  const payload = parseKeepaliveJson(text);
  if (!response.ok || payload.code !== 200 || !Array.isArray(payload.data)) {
    throw new Error(payload.message || `图片生成失败（HTTP ${response.status}）`);
  }
  const items = (payload.data as GeneratedImageItem[]).filter(item => item && typeof item.path === "string" && item.path);
  if (!items.length) throw new Error("模型未返回生成图片");
  return items;
}

export async function generateEditedImage(options: {
  directory: string;
  sourceBlob: Blob;
  modelId: string;
  prompt: string;
  ratio?: string;
  size?: string;
  signal: AbortSignal;
}): Promise<{ path: string; mimeType: string; blob: Blob }> {
  const { directory, sourceBlob, modelId, prompt, ratio, size, signal } = options;
  const files = useWorkspaceFiles(directory);
  const tempId = crypto.randomUUID();
  const tempDir = `assets/edited/.tmp-${tempId}`;
  const sourcePath = `${tempDir}/source.png`;
  try {
    await files.mkdir(tempDir, true);
    signal.throwIfAborted();
    await files.write(sourcePath, sourceBlob, false, signal);
    signal.throwIfAborted();
    const results = await requestMediaGenerate({
      directory,
      mediaType: "image",
      modelId,
      prompt: prompt.trim(),
      images: [{ path: sourcePath, mimeType: sourceBlob.type || "image/png" }],
      ...(ratio ? { ratio } : {}),
      ...(size ? { size } : {}),
      outputDirectory: "assets/edited",
    }, signal);
    const first = results[0]!;
    const buffer = await files.read(first.path);
    signal.throwIfAborted();
    const mimeType = first.mimeType || "image/png";
    return {
      path: first.path,
      mimeType,
      blob: new Blob([buffer], { type: mimeType }),
    };
  } finally {
    await files.remove(tempDir, true).catch(() => {});
  }
}

// 对齐 plugins/nodes/imageNode/src/imageInpaint.ts：
// 上传原图与红色涂抹引导图，调用图片模型后再用本地蒙版严格保留区域外原像素。
export async function generateInpaintImage(options: {
  directory: string;
  sourceImage: HTMLImageElement;
  maskCanvas: HTMLCanvasElement;
  modelId: string;
  prompt: string;
  ratio?: string;
  size?: string;
  signal: AbortSignal;
}): Promise<{ path: string; mimeType: string; blob: Blob }> {
  const { directory, sourceImage, maskCanvas, modelId, prompt, ratio, size, signal } = options;
  const files = useWorkspaceFiles(directory);
  const tempId = crypto.randomUUID();
  const tempDir = `assets/edited/.inpaint-${tempId}`;
  const workCanvas = document.createElement("canvas");
  workCanvas.width = sourceImage.naturalWidth;
  workCanvas.height = sourceImage.naturalHeight;
  const ctx = workCanvas.getContext("2d");
  if (!ctx) throw new Error("无法创建局部重绘画布");

  const urls: string[] = [];
  try {
    ctx.drawImage(sourceImage, 0, 0);
    const originalBlob = await canvasToPngBlob(workCanvas);
    signal.throwIfAborted();

    ctx.globalAlpha = 0.55;
    ctx.drawImage(maskCanvas, 0, 0, workCanvas.width, workCanvas.height);
    ctx.globalAlpha = 1;
    const guideBlob = await canvasToPngBlob(workCanvas);
    signal.throwIfAborted();

    await files.mkdir(tempDir, true);
    const originalPath = `${tempDir}/original.png`;
    const guidePath = `${tempDir}/guide.png`;
    await files.write(originalPath, originalBlob, false, signal);
    await files.write(guidePath, guideBlob, false, signal);
    signal.throwIfAborted();

    const results = await requestMediaGenerate({
      directory,
      mediaType: "image",
      modelId,
      prompt: buildInpaintPrompt(prompt),
      images: [
        { path: originalPath, mimeType: "image/png" },
        { path: guidePath, mimeType: "image/png" },
      ],
      ...(ratio ? { ratio } : {}),
      ...(size ? { size } : {}),
      outputDirectory: tempDir,
    }, signal);
    const generated = results[0]!;
    const rawBuf = await files.read(generated.path);
    signal.throwIfAborted();

    const genUrl = URL.createObjectURL(new Blob([rawBuf], { type: generated.mimeType || "image/png" }));
    urls.push(genUrl);
    const genImg = await loadImageElement(genUrl);
    signal.throwIfAborted();

    ctx.clearRect(0, 0, workCanvas.width, workCanvas.height);
    ctx.globalCompositeOperation = "source-over";
    ctx.drawImage(genImg, 0, 0, workCanvas.width, workCanvas.height);
    ctx.globalCompositeOperation = "destination-in";
    ctx.drawImage(maskCanvas, 0, 0, workCanvas.width, workCanvas.height);
    ctx.globalCompositeOperation = "destination-over";
    ctx.drawImage(sourceImage, 0, 0);
    ctx.globalCompositeOperation = "source-over";

    const compositedBlob = await canvasToPngBlob(workCanvas);
    signal.throwIfAborted();
    const savedPath = await saveBlobToWorkspace(directory, compositedBlob, "assets/edited", "inpaint", signal);
    return { path: savedPath, mimeType: "image/png", blob: compositedBlob };
  } finally {
    urls.forEach(url => URL.revokeObjectURL(url));
    workCanvas.width = workCanvas.height = 0;
    await files.remove(tempDir, true).catch(() => {});
  }
}

export async function splitImageIntoGrid(
  sourceImage: HTMLImageElement,
  rows: number,
  columns: number,
  signal?: AbortSignal,
): Promise<{ row: number; column: number; blob: Blob; width: number; height: number }[]> {
  const { naturalWidth: width, naturalHeight: height } = sourceImage;
  if (width < columns || height < rows) {
    throw new Error("图片尺寸小于切分行列数");
  }
  const canvas = document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("无法创建图片画布");
  const tiles: { row: number; column: number; blob: Blob; width: number; height: number }[] = [];
  try {
    for (let row = 0; row < rows; row++) {
      for (let column = 0; column < columns; column++) {
        signal?.throwIfAborted();
        const left = Math.floor(column * width / columns);
        const top = Math.floor(row * height / rows);
        const tileW = Math.floor((column + 1) * width / columns) - left;
        const tileH = Math.floor((row + 1) * height / rows) - top;
        canvas.width = tileW;
        canvas.height = tileH;
        ctx.drawImage(sourceImage, left, top, tileW, tileH, 0, 0, tileW, tileH);
        const blob = await canvasToPngBlob(canvas);
        signal?.throwIfAborted();
        tiles.push({ row: row + 1, column: column + 1, blob, width: tileW, height: tileH });
      }
    }
    return tiles;
  } finally {
    canvas.width = canvas.height = 0;
  }
}
