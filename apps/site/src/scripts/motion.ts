// JS 动画只读 token，不另写曲线和时长（§9.4）；减弱动效时跳到终态（§9.5）。
const rootStyle = () => getComputedStyle(document.documentElement);

export function reducedMotion(): boolean {
  return matchMedia("(prefers-reduced-motion: reduce)").matches;
}

export function token(name: string): string {
  return rootStyle().getPropertyValue(name).trim();
}

export function tokenMs(name: string): number {
  return Number.parseFloat(token(name)) || 0;
}

// 被取消时返回 false，调用方据此停止后续步骤。
export function wait(ms: number, signal: AbortSignal): Promise<boolean> {
  if (signal.aborted) return Promise.resolve(false);
  if (reducedMotion()) return Promise.resolve(true);
  return new Promise(resolve => {
    const onAbort = () => {
      clearTimeout(timer);
      resolve(false);
    };
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve(true);
    }, ms);
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

// 元素第一次进入视口时回调一次。
export function onceVisible(element: Element, callback: () => void, threshold = 0.25): void {
  const observer = new IntersectionObserver(entries => {
    if (!entries.some(entry => entry.isIntersecting)) return;
    observer.disconnect();
    callback();
  }, { threshold });
  observer.observe(element);
}
