export type CaptchaAction = "login" | "register" | "resetPassword";

export type SsoPublicCaptcha =
  | {
      provider: "turnstile";
      siteKey: string;
    }
  | {
      provider: "cap";
      origin: string;
      siteKeys: Record<CaptchaAction, string>;
    };

export type Turnstile = {
  render: (node: HTMLElement, options: Record<string, unknown>) => string;
  remove: (id: string) => void;
};

type CapGlobalsWindow = Window & {
  turnstile?: Turnstile;
  CAP_CSP_ORIGIN?: string;
  CAP_SCRIPT_NONCE?: string;
  CAP_CUSTOM_WASM_URL?: string;
  CAP_CUSTOM_HASHWX_URL?: string;
  CAP_PAKO_URL?: string;
};

const scriptLoadTimeoutMs = 15_000;
// 页面间切换只复用加载，不移除其他组件正在等待的脚本。
let scriptPromise: Promise<Turnstile> | null = null;
let capScriptOrigin = "";
let capScriptPromise: Promise<void> | null = null;

export function resolveActiveCaptcha(
  options?: { turnstileSiteKey?: string; captcha?: SsoPublicCaptcha } | null,
): SsoPublicCaptcha | null {
  if (options?.captcha) return options.captcha;
  const legacyKey = options?.turnstileSiteKey?.trim();
  if (legacyKey) return { provider: "turnstile", siteKey: legacyKey };
  return null;
}

export function captchaIdentityKey(captcha: SsoPublicCaptcha, action: CaptchaAction): string {
  if (captcha.provider === "cap") {
    return `cap:${captcha.origin}:${action}:${captcha.siteKeys[action]}`;
  }
  return `turnstile:${action}:${captcha.siteKey}`;
}

export function ensureTurnstileScript(): Promise<Turnstile> {
  if (scriptPromise) return scriptPromise;
  const win = window as CapGlobalsWindow;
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

export function ensureCapWidgetScript(capOrigin: string): Promise<void> {
  const origin = capOrigin.trim().replace(/\/+$/, "");
  const win = window as CapGlobalsWindow;
  const nonce = win.CAP_SCRIPT_NONCE;
  if (
    !nonce ||
    win.CAP_CSP_ORIGIN !== origin ||
    (capScriptOrigin !== "" && capScriptOrigin !== origin)
  ) {
    return Promise.reject(Object.assign(
      new Error("人机验证配置已更新，请刷新页面后重试"),
      { reloadRequired: true },
    ));
  }
  win.CAP_CUSTOM_WASM_URL = `${origin}/assets/cap_wasm_bg.wasm`;
  win.CAP_CUSTOM_HASHWX_URL = `${origin}/assets/hashwx.wasm`;
  win.CAP_PAKO_URL = `${origin}/assets/pakoInflate.js`;
  if (customElements.get("cap-widget")) {
    if (capScriptOrigin !== origin) {
      return Promise.reject(Object.assign(
        new Error("人机验证配置已更新，请刷新页面后重试"),
        { reloadRequired: true },
      ));
    }
    return Promise.resolve();
  }
  if (capScriptPromise) return capScriptPromise;
  capScriptOrigin = origin;
  capScriptPromise = new Promise<void>((resolve, reject) => {
    const script = document.createElement("script");
    let settled = false;
    const finish = (errorMessage?: string) => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timeout);
      script.onload = null;
      script.onerror = null;
      if (!errorMessage) resolve();
      else {
        script.remove();
        reject(new Error(errorMessage));
      }
    };
    const timeout = window.setTimeout(
      () => finish("人机验证加载超时，请检查网络连接后重试"),
      scriptLoadTimeoutMs,
    );
    const waitDefined = () => {
      customElements.whenDefined("cap-widget")
        .then(() => finish())
        .catch(() => finish("人机验证组件初始化失败，请重试"));
    };
    if (customElements.get("cap-widget")) {
      waitDefined();
      return;
    }
    script.src = `${origin}/assets/widget.js`;
    script.async = true;
    script.nonce = nonce;
    script.dataset.codaCapWidget = "1";
    script.onload = waitDefined;
    script.onerror = () => finish("无法连接人机验证服务，请稍后点击重试");
    document.head.append(script);
  }).catch(error => {
    capScriptPromise = null;
    throw error;
  });
  return capScriptPromise;
}
