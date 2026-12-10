import { initCanvas } from "./canvas";
import { initChat } from "./chat";
import { initDownloads } from "./downloads";
import { currentLocale, initLangSwitch } from "./locale";

const copiedMs = 1600;

const copyFeedback = {
  zh: { ok: "已复制", fail: "请手动复制" },
  en: { ok: "Copied", fail: "Copy manually" },
} as const;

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
initCopy();
initDownloads();
initChat();
initCanvas();
