import { glyphRamp, loadGlyphFigure, sampleGlyphFigure } from "@/lib/glyphFigure";
import type { ReceiptPair, ReceiptView } from "./receiptView";

// 分享用的小票长图：背景是主页同款的 Coda 字符线稿，顶部是推特头图同款的圆形线稿 LOGO 加 Coda Bot 字样，中间是白色小票。
// 照 usageReceipt 的版式用 2D 画布重画，不截 DOM（WebKit 里 SVG foreignObject 截图会污染画布、导不出图片）；颜色与字体读小票元素上的 token（固定白纸，不随主题变）。
const pixelRatio = 2;
const imageWidth = 640;
const paperWidth = 360;
const paperInset = { top: 26, side: 22, bottom: 22 };
const tooth = 6;
const contentWidth = paperWidth - paperInset.side * 2;
const itemIndent = 12;
const brand = { top: 56, size: 64, gap: 16, label: "Coda Bot" };
const glyphCell = { width: 8, height: 16, font: 12 };
const noiseChars = [...".:-=+*<>/\\|~^#%&$"];
const barcodeBars = [[0, 2], [3, 4], [7, 10], [11, 12]] as const;

type Palette = {
  canvas: string; paper: string; ink: string; inkSecondary: string; inkTertiary: string; inkFaint: string;
  rule: string; shadow: string; mono: string; sans: string;
};
type Font = { size: number; line: number; weight?: number };
type Align = "left" | "center" | "right";
type Draw = (context: CanvasRenderingContext2D, left: number, top: number) => void;
const body: Font = { size: 13, line: 20 };
const bodyBold: Font = { ...body, weight: 600 };
const caption: Font = { size: 11, line: 16 };
const heading: Font = { size: 16, line: 24, weight: 600 };
const due: Font = { size: 17, line: 26, weight: 600 };

function readPalette(element: Element): Palette {
  const style = getComputedStyle(element);
  const token = (name: string) => style.getPropertyValue(name).trim();
  return {
    canvas: token("--uiBgCanvas"), paper: token("--uiBgFixedWhite"), ink: token("--uiTextPrimary"),
    inkSecondary: token("--uiTextSecondary"), inkTertiary: token("--uiTextTertiary"), inkFaint: token("--uiTextDisabled"),
    rule: token("--uiBorderControl"), shadow: token("--uiFillStrong"), mono: token("--uiFontMono"), sans: token("--uiFontSans"),
  };
}

function fillText(context: CanvasRenderingContext2D, text: string, align: Align, left: number, y: number, width: number, spacing = 0) {
  const chars = [...text];
  const textWidth = spacing
    ? chars.reduce((sum, char) => sum + context.measureText(char).width, 0) + spacing * (chars.length - 1)
    : context.measureText(text).width;
  let x = align === "center" ? left + (width - textWidth) / 2 : align === "right" ? left + width - textWidth : left;
  context.textAlign = "left";
  context.textBaseline = "middle";
  if (!spacing) return context.fillText(text, x, y);
  for (const char of chars) {
    context.fillText(char, x, y);
    x += context.measureText(char).width + spacing;
  }
}

// 先在量尺画布上排版、记下每行的位置，算出小票总高后再一次画出。
class PaperLayout {
  y = 0;
  readonly draws: Draw[] = [];
  constructor(private readonly measure: CanvasRenderingContext2D, private readonly palette: Palette) {}

  private font(font: Font) {
    return `${font.weight ?? 400} ${font.size}px ${this.palette.mono}`;
  }

  // 中文按字、数字与英文按词折行；单个词比一行还宽时再按字拆开。
  private wrap(text: string, font: Font, width: number) {
    this.measure.font = this.font(font);
    const tokens = (text.match(/[\u2E80-\u9FFF\uFF00-\uFFEF]|[^\s\u2E80-\u9FFF\uFF00-\uFFEF]+|\s+/g) ?? [])
      .flatMap(token => this.measure.measureText(token).width > width ? [...token] : [token]);
    const lines: string[] = [];
    let line = "";
    for (const token of tokens) {
      if (!line.trim() && !token.trim()) continue;
      if (!line || this.measure.measureText(line + token).width <= width) {
        line += token;
        continue;
      }
      lines.push(line.trimEnd());
      line = token.trim() ? token : "";
    }
    if (line.trim()) lines.push(line.trimEnd());
    return lines;
  }

  gap(size: number) {
    this.y += size;
  }

  text(text: string, font: Font, color: string, { indent = 0, align = "left" as Align, spacing = 0 } = {}) {
    for (const line of this.wrap(text, font, contentWidth - indent)) {
      const y = this.y + font.line / 2;
      this.draws.push((context, left, top) => {
        context.font = this.font(font);
        context.fillStyle = color;
        fillText(context, line, align, left + indent, top + y, contentWidth - indent, spacing);
      });
      this.y += font.line;
    }
  }

  // 左边标签可折行，右边数值靠右对齐在第一行。
  pair([label, value]: ReceiptPair, font: Font, [labelColor, valueColor]: [string, string], { indent = 0, valueFont = font } = {}) {
    this.measure.font = this.font(valueFont);
    const valueWidth = this.measure.measureText(value).width;
    const line = Math.max(font.line, valueFont.line);
    const lines = this.wrap(label, font, contentWidth - indent - valueWidth - 8);
    const y = this.y + line / 2;
    this.draws.push((context, left, top) => {
      context.font = this.font(valueFont);
      context.fillStyle = valueColor;
      fillText(context, value, "right", left, top + y, contentWidth);
      context.font = this.font(font);
      context.fillStyle = labelColor;
      lines.forEach((text, index) => fillText(context, text, "left", left + indent, top + y + index * font.line, contentWidth - indent));
    });
    this.y += line + (lines.length - 1) * font.line;
  }

  rule(kind: "dashed" | "double") {
    const y = this.y;
    this.draws.push((context, left, top) => {
      context.strokeStyle = this.palette.rule;
      context.lineWidth = 1;
      context.setLineDash(kind === "dashed" ? [3, 3] : []);
      for (const offset of kind === "double" ? [0.5, 2.5] : [0.5]) {
        context.beginPath();
        context.moveTo(left, top + y + offset);
        context.lineTo(left + contentWidth, top + y + offset);
        context.stroke();
      }
      context.setLineDash([]);
    });
    this.y += kind === "double" ? 3 : 1;
  }

  barcode(height: number) {
    const y = this.y;
    const width = Math.round(contentWidth * 0.72);
    this.draws.push((context, left, top) => {
      context.fillStyle = this.palette.ink;
      const start = left + (contentWidth - width) / 2;
      for (let x = 0; x < width; x += 15) {
        for (const [from, to] of barcodeBars) {
          const bar = Math.min(to, width - x) - from;
          if (bar > 0) context.fillRect(start + x + from, top + y, bar, height);
        }
      }
    });
    this.y += height;
  }
}

function layoutPaper(view: ReceiptView, measure: CanvasRenderingContext2D, palette: Palette) {
  const layout = new PaperLayout(measure, palette);
  const { ink, inkSecondary, inkTertiary } = palette;
  layout.text(view.store, caption, inkSecondary, { align: "center", spacing: 3.3 });
  layout.gap(4);
  layout.text(view.title, heading, ink, { align: "center", spacing: 1.6 });
  layout.gap(10);
  for (const pair of view.meta) layout.pair(pair, body, [inkSecondary, inkSecondary]);
  layout.gap(12);
  layout.rule("dashed");
  layout.gap(6);
  layout.pair(view.columns, body, [inkTertiary, inkTertiary]);
  layout.gap(6);
  for (const vendor of view.vendors) {
    layout.rule("dashed");
    layout.gap(8);
    layout.text(vendor.name, bodyBold, ink);
    for (const item of vendor.items) {
      layout.gap(6);
      layout.text(item.name, body, ink);
      layout.pair([item.quantity, item.amount], body, [inkSecondary, ink], { indent: itemIndent });
      if (item.detail) layout.text(item.detail, caption, inkTertiary, { indent: itemIndent });
    }
    layout.gap(6);
    layout.pair(vendor.subtotal, body, [inkSecondary, inkSecondary]);
    layout.gap(8);
  }
  layout.rule("dashed");
  layout.gap(8);
  for (const pair of view.totals) layout.pair(pair, body, [inkSecondary, ink]);
  layout.gap(8);
  layout.rule("double");
  layout.gap(8);
  layout.pair(view.due, body, [ink, ink], { valueFont: due });
  layout.gap(6);
  for (const note of view.notes) layout.text(note, caption, inkTertiary);
  layout.gap(6);
  layout.text(view.pointsNote, caption, inkTertiary, { align: "right" });
  layout.gap(12);
  layout.rule("dashed");
  layout.gap(12);
  layout.text(view.thanks, body, ink, { align: "center", spacing: 1.3 });
  layout.gap(8);
  layout.barcode(40);
  layout.gap(8);
  layout.text(view.serial, caption, inkTertiary, { align: "center", spacing: 1.6 });
  return layout;
}

// 背景：线稿按格采样成字符铺满画面（线条越深字符越密），线稿外零星撒一些字符，和主页的字符潮汐一个味道。
function drawBackdrop(context: CanvasRenderingContext2D, figure: HTMLImageElement, palette: Palette, width: number, height: number) {
  context.fillStyle = palette.canvas;
  context.fillRect(0, 0, width, height);
  const cols = Math.floor(width / glyphCell.width);
  const rows = Math.floor(height / glyphCell.height);
  const left = (width - cols * glyphCell.width) / 2;
  const top = (height - rows * glyphCell.height) / 2;
  const covers = new Float32Array(cols * rows);
  for (const cell of sampleGlyphFigure(figure, cols, rows, (cols * glyphCell.width) / (rows * glyphCell.height))) covers[cell.row * cols + cell.col] = cell.cover;
  context.font = `${glyphCell.font}px ${palette.mono}`;
  context.textAlign = "center";
  context.textBaseline = "middle";
  context.fillStyle = palette.inkFaint;
  for (let row = 0; row < rows; row++) {
    for (let col = 0; col < cols; col++) {
      const cover = covers[row * cols + col]!;
      if (!cover && Math.random() >= 0.08) continue;
      context.globalAlpha = cover ? 0.3 + cover * 0.5 : 0.22;
      const char = cover
        ? glyphRamp[Math.min(glyphRamp.length - 1, Math.floor(cover * glyphRamp.length))]!
        : noiseChars[Math.floor(Math.random() * noiseChars.length)]!;
      context.fillText(char, left + (col + 0.5) * glyphCell.width, top + (row + 0.5) * glyphCell.height);
    }
  }
  context.globalAlpha = 1;
}

// 顶部：与推特头图一致，白底圆形里放线稿，外圈一道墨线，右边是 Coda Bot 字样，整组居中。
function drawBrand(context: CanvasRenderingContext2D, figure: HTMLImageElement, palette: Palette, width: number) {
  const radius = brand.size / 2;
  context.font = `600 ${Math.round(brand.size * 0.56)}px ${palette.sans}`;
  const left = (width - brand.size - brand.gap - context.measureText(brand.label).width) / 2;
  const centerY = brand.top + radius;
  context.save();
  context.beginPath();
  context.arc(left + radius, centerY, radius, 0, Math.PI * 2);
  context.fillStyle = palette.paper;
  context.fill();
  context.clip();
  context.drawImage(figure, left, brand.top, brand.size, brand.size);
  context.restore();
  context.beginPath();
  context.arc(left + radius, centerY, radius - 1.5, 0, Math.PI * 2);
  context.lineWidth = 3;
  context.strokeStyle = palette.ink;
  context.stroke();
  context.fillStyle = palette.ink;
  context.textAlign = "left";
  context.textBaseline = "middle";
  context.fillText(brand.label, left + brand.size + brand.gap, centerY + 1);
}

// 小票纸：上下两边都是撕纸锯齿，落一层浅阴影。
function drawPaper(context: CanvasRenderingContext2D, palette: Palette, left: number, top: number, height: number) {
  const right = left + paperWidth;
  const bottom = top + height;
  context.beginPath();
  context.moveTo(left, top);
  for (let x = left; x < right; x += tooth * 2) {
    context.lineTo(x + tooth, top - tooth);
    context.lineTo(x + tooth * 2, top);
  }
  context.lineTo(right, bottom);
  for (let x = right; x > left; x -= tooth * 2) {
    context.lineTo(x - tooth, bottom + tooth);
    context.lineTo(x - tooth * 2, bottom);
  }
  context.closePath();
  context.save();
  context.shadowColor = palette.shadow;
  context.shadowBlur = 28;
  context.shadowOffsetY = 10;
  context.fillStyle = palette.paper;
  context.fill();
  context.restore();
}

export async function renderReceiptImage(view: ReceiptView, paperElement: Element): Promise<Blob> {
  const palette = readPalette(paperElement);
  const figure = await loadGlyphFigure();
  const measure = document.createElement("canvas").getContext("2d");
  const canvas = document.createElement("canvas");
  const context = canvas.getContext("2d");
  if (!measure || !context) throw new Error("当前环境无法生成图片");
  const layout = layoutPaper(view, measure, palette);
  const paperTop = brand.top + brand.size + 40 + tooth;
  const paperHeight = paperInset.top + layout.y + paperInset.bottom;
  const height = Math.ceil(paperTop + paperHeight + tooth + 64);
  canvas.width = imageWidth * pixelRatio;
  canvas.height = height * pixelRatio;
  context.scale(pixelRatio, pixelRatio);
  drawBackdrop(context, figure, palette, imageWidth, height);
  drawBrand(context, figure, palette, imageWidth);
  const paperLeft = (imageWidth - paperWidth) / 2;
  drawPaper(context, palette, paperLeft, paperTop, paperHeight);
  for (const draw of layout.draws) draw(context, paperLeft + paperInset.side, paperTop + paperInset.top);
  return new Promise((resolve, reject) => canvas.toBlob(blob => blob ? resolve(blob) : reject(new Error("生成小票图片失败")), "image/png"));
}
