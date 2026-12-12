import type { ObjectDirective } from "vue";

const pending = new WeakMap<HTMLElement, number>();
const alphabet = "01/<>+*{}#%?=ABCDEF";

// 只在首屏文字上方绘制短暂的解码层，保留 Markdown 排版、链接、选区和读屏文本。
export const vAsciiReveal: ObjectDirective<HTMLElement, number | false> = {
  mounted(element, { value }) {
    if (value === false || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const box = element.getBoundingClientRect();
    const height = Math.min(box.height, innerHeight);
    if (!box.width || !height) return;

    const canvas = document.createElement("canvas");
    const context = canvas.getContext("2d");
    if (!context) return;
    const scale = Math.min(devicePixelRatio, 2);
    canvas.width = Math.ceil(box.width * scale);
    canvas.height = Math.ceil(height * scale);
    context.scale(scale, scale);
    canvas.setAttribute("aria-hidden", "true");
    canvas.style.cssText = `position:absolute;inset:0 auto auto 0;width:100%;height:${height}px;pointer-events:none`;
    const style = getComputedStyle(element);
    const paper = style.getPropertyValue("--uiBgElevated").trim();
    const size = parseFloat(style.fontSize);
    context.font = `${size * 0.85}px monospace`;
    context.textBaseline = "middle";
    const advance = context.measureText("0").width;
    const range = document.createRange();
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    const lines: DOMRect[] = [];
    while (walker.nextNode()) {
      range.selectNodeContents(walker.currentNode);
      const rects = range.getClientRects();
      if (rects[0] && rects[0].top >= box.top + height) break;
      for (const rect of rects) {
        if (rect.top >= box.top + height) break;
        if (rect.width) lines.push(rect);
      }
    }
    if (!lines.length) return;
    element.append(canvas);
    const start = performance.now() + value;
    const duration = Math.min(520, 200 + height * 0.55);
    const band = size * 3;
    function draw(now: number) {
      const progress = Math.max(0, (now - start) / duration);
      if (progress >= 1) {
        canvas.remove();
        pending.delete(element);
        return;
      }
      const edge = (height + band) * progress - band;
      const fade = context!.createLinearGradient(0, edge, 0, edge + size);
      fade.addColorStop(0, "transparent");
      fade.addColorStop(1, paper);
      context!.clearRect(0, 0, box.width, height);
      context!.fillStyle = fade;
      context!.fillRect(0, 0, box.width, height);
      context!.fillStyle = style.color;
      for (const line of lines) {
        const y = line.top - box.top + line.height / 2;
        const phase = (y - edge) / band;
        if (phase <= 0 || phase >= 1) continue;
        context!.globalAlpha = Math.sin(phase * Math.PI) * 0.68;
        const count = Math.floor(line.width / advance);
        let text = "";
        for (let i = 0; i < count; i++) {
          text += alphabet[(i * 7 + Math.floor(y + now / 36)) % alphabet.length];
        }
        context!.fillText(text, line.left - box.left, y);
      }
      context!.globalAlpha = 1;
      pending.set(element, requestAnimationFrame(draw));
    }
    draw(performance.now());
  },
  beforeUnmount(element) {
    const frame = pending.get(element);
    if (frame !== undefined) cancelAnimationFrame(frame);
    pending.delete(element);
  },
};
