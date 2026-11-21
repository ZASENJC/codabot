import { Worker } from "node:worker_threads";
import { resizeInProcess, type ResizedImage, type ResizeOptions } from "./codec";

export async function resizeImage(input: Uint8Array, mimeType: string, options: ResizeOptions = {}): Promise<ResizedImage | null> {
  let worker: Worker | undefined;
  try {
    const copy = new Uint8Array(input);
    const entry = new URL(import.meta.url.endsWith(".ts") ? "./imageWorker.ts" : "./imageWorker.cjs", import.meta.url);
    worker = new Worker(entry, { workerData: { input: copy, mimeType, options }, transferList: [copy.buffer] });
    const thread = worker;
    return await new Promise<ResizedImage | null>((resolve, reject) => {
      thread.on("message", message => { if (message?.type === "coda:imageResize") resolve(message.result); });
      thread.once("error", reject);
      thread.once("exit", code => reject(new Error(`图片处理线程已退出（${code}）`)));
    });
  } catch {
    // 无法启动线程的宿主仍可读取附件；解码失败本身直接返回 null，不重复解码。
    return resizeInProcess(input, mimeType, options);
  } finally { void worker?.terminate().catch(() => {}); }
}

export function formatDimensionNote(image: ResizedImage) {
  if (!image.wasResized) return;
  const scale = (image.originalWidth / image.width).toFixed(2);
  return `[Image: original ${image.originalWidth}x${image.originalHeight}, displayed at ${image.width}x${image.height}. Multiply coordinates by ${scale} to map to original image.]`;
}
