import { initCanvas } from "./canvas";
import { initChat } from "./chat";
import { reducedMotion, token, tokenMs } from "./motion";
import GlyphTide from "../vendor/glyphTide.js";

const maxStaggered = 12;
const staggerMs = 40;

// 字符潮汐用产品默认参数（stores/settings.ts 的 defaultTideSettings）。挂在首屏根元素上，指针事件从两半冒泡上来，涟漪和拖尾照常响应。
function initTide(): void {
  const hero = document.querySelector(".hero");
  if (!hero) return;
  const glyphSize = 6.5;
  GlyphTide.mount(hero, {
    rest: 0, windSpeed: 112, gustSize: 120, peak: 0.32, flick: 1, friction: 1, ripple: 1,
    cell: glyphSize, size: (glyphSize * 9) / 6.5, budget: 8, fps: 0,
  });
}

// 头像视线跟随指针（§11.6）：离得越远越接近看向边缘，400px 外到达极限。
function initGaze(): void {
  if (reducedMotion()) return;
  let frame = 0;
  window.addEventListener("pointermove", event => {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      for (const face of document.querySelectorAll<HTMLElement>(".neutralFace.follow")) {
        const rect = face.getBoundingClientRect();
        if (rect.bottom < 0 || rect.top > innerHeight) continue;
        const deltaX = event.clientX - (rect.left + rect.width / 2);
        const deltaY = event.clientY - (rect.top + rect.height / 2);
        const reach = Math.min(1, Math.hypot(deltaX, deltaY) / 400);
        const angle = Math.atan2(deltaY, deltaX);
        face.style.setProperty("--gazeX", (Math.cos(angle) * reach).toFixed(3));
        face.style.setProperty("--gazeY", (Math.sin(angle) * reach).toFixed(3));
      }
    });
  }, { passive: true });
}

// 进入视口时错峰淡入（§9.3）。只隐藏还在视口以下的元素，避免已看到的内容闪一下；脚本没跑时内容照常可见。
function initReveal(): void {
  if (reducedMotion()) return;
  const pending = [...document.querySelectorAll<HTMLElement>("[data-reveal]")].filter(element => element.getBoundingClientRect().top > innerHeight);
  const observer = new IntersectionObserver(entries => {
    const arriving = entries.filter(entry => entry.isIntersecting);
    arriving.forEach((entry, index) => {
      const element = entry.target as HTMLElement;
      element.style.setProperty("--revealDelay", `${Math.min(index, maxStaggered) * staggerMs}ms`);
      element.dataset.reveal = "shown";
      observer.unobserve(element);
    });
  }, { rootMargin: "0px 0px -8% 0px" });
  for (const element of pending) {
    element.dataset.reveal = "pending";
    observer.observe(element);
  }
}

// 模式跳转的圆形揭开（§9.4）：新画面以点击处为圆心展开，半径到视口最远角。浏览器不支持 View Transition 时退回普通锚点。
function initModeJump(): void {
  for (const link of document.querySelectorAll<HTMLAnchorElement>("[data-mode-jump]")) {
    link.addEventListener("click", event => {
      const target = document.querySelector(link.getAttribute("href") ?? "");
      if (!target || reducedMotion() || !document.startViewTransition) return;
      event.preventDefault();
      const { clientX, clientY } = event;
      const radius = Math.hypot(Math.max(clientX, innerWidth - clientX), Math.max(clientY, innerHeight - clientY));
      const transition = document.startViewTransition(() => {
        target.scrollIntoView({ behavior: "instant", block: "start" });
        history.pushState(null, "", link.getAttribute("href"));
      });
      void transition.ready.then(() => {
        document.documentElement.animate(
          { clipPath: [`circle(0 at ${clientX}px ${clientY}px)`, `circle(${radius}px at ${clientX}px ${clientY}px)`] },
          { duration: tokenMs("--uiDurationSpring"), easing: token("--uiEaseOutExpo"), pseudoElement: "::view-transition-new(root)" },
        );
      });
    });
  }
}

initTide();
initGaze();
initReveal();
initModeJump();
initChat();
initCanvas();
