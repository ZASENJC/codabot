import { initCanvas } from "./canvas";
import { initChat } from "./chat";
import { initDownloads } from "./downloads";
import { currentLocale, initLangSwitch } from "./locale";
import GlyphTide from "../vendor/glyphTide.js";

const copiedMs = 1600;

const copyFeedback = {
  zh: { ok: "已复制", fail: "请手动复制" },
  en: { ok: "Copied", fail: "Copy manually" },
} as const;

// 字符潮汐用产品默认参数（stores/settings.ts 的 defaultTideSettings），在首屏标题周围留出安静区；
// 右边的形象由潮汐用字符画出（figure），跟着潮汐变换，鼠标附近 figureHover 内换回固定字符；
// 画上以后原图隐藏，浏览器不支持 WebGL2 时原图照常显示，窄屏不展示形象。
function initTide(): void {
  const hero = document.querySelector(".hero");
  if (!hero) return;
  const glyphSize = 6.5;
  GlyphTide.mount(hero, {
    rest: 0, windSpeed: 112, gustSize: 120, peak: 0.32, flick: 1, friction: 1, ripple: 1,
    cell: glyphSize, size: (glyphSize * 9) / 6.5, budget: 8, fps: 0, calm: ".heroCopy", figure: ".heroFigure", figureHover: 120,
  });
}

// 复制按钮：成功后按钮文字短暂改成“已复制”，失败时提示手动复制，不吞掉错误。
function initCopy(): void {
  const feedback = copyFeedback[currentLocale];
  for (const button of document.querySelectorAll<HTMLButtonElement>("[data-copy]")) {
    const label = button.querySelector<HTMLElement>("[data-copy-label]");
    if (!label) continue;
    const idle = label.textContent;
    let timer: ReturnType<typeof setTimeout> | undefined;
    button.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(button.dataset.copy ?? "");
        label.textContent = feedback.ok;
      } catch {
        label.textContent = feedback.fail;
      }
      clearTimeout(timer);
      timer = setTimeout(() => { label.textContent = idle; }, copiedMs);
    });
  }
}

initLangSwitch();
initTide();
initCopy();
initDownloads();
initChat();
initCanvas();
