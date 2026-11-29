type NativeBotBridgeConfig = {
  proxyUrl: string;
  proxyToken: string;
};

let bridge: NativeBotBridgeConfig | undefined;
let nativePluginsManaged = false;

export function attachNativeBotAuthority(config: NativeBotBridgeConfig): void {
  bridge = config;
}

export function isNativeBotManaged(): boolean {
  return bridge !== undefined;
}

export function setNativePluginsManaged(enabled: boolean): void {
  nativePluginsManaged = enabled;
}

export function isNativePluginsManaged(): boolean {
  return nativePluginsManaged;
}

export async function callNativeBot<T>(
  action: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  const current = bridge;
  if (!current) {
    throw Object.assign(new Error("桌面原生 Coda 管理服务未就绪"), { status: 503 });
  }
  const response = await fetch(`${current.proxyUrl}/_control/native/bot`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-coda-vault-proxy-token": current.proxyToken,
    },
    body: JSON.stringify({ action, args }),
    redirect: "error",
  }).catch(cause => {
    throw Object.assign(new Error("桌面原生 Coda 管理服务暂时不可用"), { status: 503, cause });
  });
  if (!response.ok) {
    throw Object.assign(new Error("桌面原生 Coda 管理服务暂时不可用"), {
      status: response.status >= 400 ? response.status : 503,
    });
  }
  const envelope = await response.json() as {
    ok?: boolean;
    value?: T;
    status?: number;
    code?: string;
    message?: string;
  };
  if (envelope.ok === true) {
    return envelope.value as T;
  }
  throw Object.assign(new Error(envelope.message || "Coda 管理操作未完成"), {
    status: typeof envelope.status === "number" ? envelope.status : 503,
    ...(envelope.code ? { code: envelope.code } : {}),
  });
}
