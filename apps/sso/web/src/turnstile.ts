export type Turnstile = {
  render: (node: HTMLElement, options: Record<string, unknown>) => string;
  remove: (id: string) => void;
};

const scriptLoadTimeoutMs = 15_000;
// 页面间切换只复用加载，不移除其他组件正在等待的脚本。
let scriptPromise: Promise<Turnstile> | null = null;

export function ensureTurnstileScript(): Promise<Turnstile> {
  if (scriptPromise) return scriptPromise;
  const win = window as Window & { turnstile?: Turnstile };
  scriptPromise = new Promise<Turnstile>((resolve, reject) => {
    const script = document.createElement("script");
    let settled = false;
    const finish = (api?: Turnstile, message?: string) => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timeout);
      script.onload = null;
      script.onerror = null;
      if (api) resolve(api);
      else {
        script.remove();
        reject(new Error(message));
      }
    };
    const timeout = window.setTimeout(() => finish(undefined,
      "人机验证加载超时，请检查网络或代理是否允许 challenges.cloudflare.com 后重试"), scriptLoadTimeoutMs);
    const onLoad = () => {
      const api = win.turnstile;
      if (!api) {
        finish(undefined, "人机验证组件初始化失败，请重试");
        return;
      }
      finish(api);
    };
    if (win.turnstile) {
      onLoad();
      return;
    }
    script.src = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";
    script.async = true;
    script.dataset.codaTurnstile = "1";
    script.onload = onLoad;
    script.onerror = () => finish(undefined,
      "无法连接人机验证服务，请检查网络或代理是否允许 challenges.cloudflare.com 后重试");
    document.head.append(script);
  }).catch(error => {
    scriptPromise = null;
    throw error;
  });
  return scriptPromise;
}
