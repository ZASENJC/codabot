import type { ObjectDirective } from "vue";

const pending = new WeakMap<HTMLElement, () => void>();
const alphabet = "01/<>+*{}#%?=ABCDEF";

// 只测量首屏字位，不拆分 Markdown 节点，保留链接、选区和读屏文本。
function visibleCells(element: HTMLElement, box: DOMRect, height: number) {
  const cells: Array<{ x: number; y: number; width: number; height: number }> = [];
  const range = document.createRange();
  const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode;
    const text = node.textContent ?? "";
    let offset = 0;
    for (const char of text) {
      const start = offset;
      offset += char.length;
      if (!char.trim()) continue;
      range.setStart(node, start);
      range.setEnd(node, offset);
      const rect = range.getBoundingClientRect();
      const y = rect.top - box.top;
      if (y >= height || cells.length >= 1600) return cells;
      if (!rect.width || !rect.height) continue;
      cells.push({ x: rect.left - box.left, y, width: rect.width, height: rect.height });
    }
  }
  return cells;
}

export const vAsciiReveal: ObjectDirective<HTMLElement, number | false> = {
  mounted(element, { value }) {
    if (value === false || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const content = element.firstElementChild;
    if (!(content instanceof HTMLElement)) return;
    const canvas = document.createElement("canvas");
    const context = canvas.getContext("2d");
    if (!context) return;
    const start = performance.now() + value;
    let frame = 0;
    const finish = () => {
      cancelAnimationFrame(frame);
      canvas.remove();
      content.style.removeProperty("mask-image");
      pending.delete(element);
    };
    pending.set(element, finish);

    // 等待阅读器排版和异步 Markdown 挂载，空内容最多等待到揭示开始。
    const prepare = () => {
      const box = element.getBoundingClientRect();
      const bottom = element.closest(".readerScroll")?.getBoundingClientRect().bottom ?? innerHeight;
      const height = Math.min(box.height, bottom - box.top);
      if (!box.width || height <= 0 || !element.textContent?.trim()) {
        if (performance.now() < start) frame = requestAnimationFrame(prepare);
        else finish();
        return;
      }
      const cells = visibleCells(element, box, height);
      if (!cells.length) return finish();
      const scale = Math.min(devicePixelRatio, 2);
      canvas.width = Math.ceil(box.width * scale);
      canvas.height = Math.ceil(height * scale);
      canvas.setAttribute("aria-hidden", "true");
      canvas.style.cssText = `position:absolute;top:0;left:0;width:100%;height:${height}px;pointer-events:none;z-index:1`;
      element.append(canvas);
      const style = getComputedStyle(element);

      context.scale(scale, scale);
      context.font = `${parseFloat(style.fontSize) * 0.9}px monospace`;
      context.textAlign = "center";
      context.textBaseline = "middle";
      const duration = Math.min(620, height * 1.1);
      // 用同一斜向时间轴控制文字遮罩和 ASCII，保留半透明阅读栏的真实底色。
      const dx = 80 / box.width;
      const dy = duration / height;
      const angle = Math.atan2(dx, -dy);
      const speed = 1 / Math.hypot(dx, dy);
      const draw = (now: number) => {
        const elapsed = now - start;
        if (elapsed > duration + 290 || !element.isConnected) return finish();
        const edge = (elapsed - 210) * speed;
        content.style.maskImage = `linear-gradient(${angle}rad, black ${edge}px, transparent ${edge + 90 * speed}px)`;
        context.clearRect(0, 0, box.width, height);
        for (const [index, cell] of cells.entries()) {
          const { x, y, width, height: h } = cell;
          const age = elapsed - y * dy - x * dx;
          if (age < 0 || age >= 210) continue;
          // 先遮住原字，逐行从左往右跳码，再在同一字位交叉淡入原文。
          const cover = Math.min(1, (210 - age) / 90);
          context.globalAlpha = Math.min(1, age / 45) * cover * 0.8;
          context.fillStyle = style.color;
          const code = (index * 7 + Math.floor(age / 38) * 11) % alphabet.length;
          context.fillText(alphabet[code]!, x + width / 2, y + h / 2, width);
        }
        frame = requestAnimationFrame(draw);
      };
      draw(performance.now());
    };
    frame = requestAnimationFrame(prepare);
  },
  beforeUnmount(element) {
    pending.get(element)?.();
  },
};
