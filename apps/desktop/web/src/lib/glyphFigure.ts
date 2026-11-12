// Coda 线稿字符画的采样（与官网 glyphTide 的 figure 规则一致）：把 logoMark 线稿按格重采样（每格 4×4 取平均），
// 只留深色线条的覆盖率 cover（0–1），剪影的白底与线稿外不出格。手机「关于」页与用量小票分享图共用。
export const glyphRamp = [...".:-=+*#%@"];
export type GlyphCell = { col: number; row: number; cover: number };

export async function loadGlyphFigure(): Promise<HTMLImageElement> {
  const image = new Image();
  image.src = `${import.meta.env.BASE_URL}logoMark.svg`;
  await image.decode();
  return image;
}

// aspect 为画面宽高比时按 cover 裁切线稿、居中铺满；不传时把整张线稿拉伸到格阵。
export function sampleGlyphFigure(figure: HTMLImageElement, cols: number, rows: number, aspect?: number): GlyphCell[] {
  const scale = 4;
  const source = document.createElement("canvas");
  source.width = cols * scale;
  source.height = rows * scale;
  const context = source.getContext("2d", { willReadFrequently: true });
  if (!context) return [];
  context.imageSmoothingQuality = "high";
  const width = figure.naturalWidth;
  const height = figure.naturalHeight;
  const crop = !aspect ? { width, height } : width / height > aspect ? { width: height * aspect, height } : { width, height: width / aspect };
  context.drawImage(figure, (width - crop.width) / 2, (height - crop.height) / 2, crop.width, crop.height, 0, 0, source.width, source.height);
  const pixels = context.getImageData(0, 0, source.width, source.height).data;
  const cells: GlyphCell[] = [];
  for (let row = 0; row < rows; row++) {
    for (let col = 0; col < cols; col++) {
      let line = 0;
      for (let sy = 0; sy < scale; sy++) {
        for (let sx = 0; sx < scale; sx++) {
          const index = ((row * scale + sy) * source.width + col * scale + sx) * 4;
          const alpha = pixels[index + 3]! / 255;
          const luminance = (0.2126 * pixels[index]! + 0.7152 * pixels[index + 1]! + 0.0722 * pixels[index + 2]!) / 255;
          line += alpha * (1 - luminance);
        }
      }
      const cover = Math.min(1, Math.max(0, (line / (scale * scale) - 0.06) / 0.5));
      if (cover >= 0.08) cells.push({ col, row, cover });
    }
  }
  return cells;
}
