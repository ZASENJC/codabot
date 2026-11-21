import type { PhotonImage } from "@silvia-odwyer/photon-node";
import { imageOrientation } from "./orientation";

export type ResizeOptions = { maxWidth?: number; maxHeight?: number; maxBytes?: number; jpegQuality?: number };
export type ResizedImage = {
  data: string; mimeType: string; width: number; height: number;
  originalWidth: number; originalHeight: number; wasResized: boolean;
};

const encodedLength = (bytes: Uint8Array) => Math.ceil(bytes.byteLength / 3) * 4;

export async function resizeInProcess(input: Uint8Array, mimeType: string, options: ResizeOptions): Promise<ResizedImage | null> {
  const { maxWidth = 2000, maxHeight = 2000, maxBytes = 4.5 * 1024 * 1024, jpegQuality = 80 } = options;
  let image: PhotonImage | undefined;
  try {
    const { default: photon } = await import("@silvia-odwyer/photon-node");
    image = photon.PhotonImage.new_from_byteslice(input);
    const w = image.get_width(), h = image.get_height();
    const orientation = imageOrientation(input);
    const originalWidth = orientation < 5 ? w : h;
    const originalHeight = orientation < 5 ? h : w;
    let width = originalWidth, height = originalHeight;
    const result = (bytes: Uint8Array, type: string, wasResized: boolean): ResizedImage => ({
      data: Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength).toString("base64"),
      mimeType: type, width, height, originalWidth, originalHeight, wasResized,
    });
    if (width <= maxWidth && height <= maxHeight && encodedLength(input) < maxBytes) return result(input, mimeType || "image/png", false);

    if (orientation >= 5) {
      // 按完整 RGBA 像素做正交变换，不插值；Photon 的任意角度旋转不适用于 EXIF 的像素精确映射。
      const raw = image.get_raw_pixels();
      const pixels = new Uint32Array(raw.buffer, raw.byteOffset, w * h);
      const rotated = new Uint32Array(pixels.length);
      for (let y = 0; y < h; y++) {
        const dx = orientation === 5 || orientation === 8 ? y : h - 1 - y;
        for (let x = 0; x < w; x++) rotated[(orientation <= 6 ? x : w - 1 - x) * h + dx] = pixels[y * w + x]!;
      }
      const next = new photon.PhotonImage(new Uint8Array(rotated.buffer), h, w);
      image.free();
      image = next;
    } else {
      if (orientation === 2 || orientation === 3) photon.fliph(image);
      if (orientation === 3 || orientation === 4) photon.flipv(image);
    }
    if (width > maxWidth) { height = Math.round(height * maxWidth / width); width = maxWidth; }
    if (height > maxHeight) { width = Math.round(width * maxHeight / height); height = maxHeight; }
    const qualities = [...new Set([jpegQuality, 85, 70, 55, 40])];
    while (true) {
      const scaled = photon.resize(image, width, height, photon.SamplingFilter.Lanczos3);
      try {
        const png = scaled.get_bytes();
        const jpeg = scaled.get_bytes_jpeg(jpegQuality);
        const preferJpeg = encodedLength(jpeg) < encodedLength(png);
        const preferred = preferJpeg ? jpeg : png;
        if (encodedLength(preferred) < maxBytes) return result(preferred, preferJpeg ? "image/jpeg" : "image/png", true);
        for (const quality of qualities.slice(1)) {
          const smaller = scaled.get_bytes_jpeg(quality);
          if (encodedLength(smaller) < maxBytes) return result(smaller, "image/jpeg", true);
        }
      } finally { scaled.free(); }
      if (width === 1 && height === 1) return null;
      width = Math.max(1, Math.floor(width * 0.75));
      height = Math.max(1, Math.floor(height * 0.75));
    }
  } catch {
    return null;
  } finally { image?.free(); }
}
