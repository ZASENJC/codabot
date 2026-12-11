import { inject, provide, type InjectionKey } from "vue";
import type { DocHost } from "./types";

export const docHostKey: InjectionKey<DocHost> = Symbol("codaDocHost");

let activeHost: DocHost | null = null;

/** 由桌面宿主在加载 `@coda/doc-editors` 前调用，注入唯一传输、视口信号、TipTap 与提示能力。 */
export function installDocHost(host: DocHost): void {
  activeHost = host;
}

/** 在组件子树内显式覆盖或注入 `DocHost`。 */
export function provideDocHost(host: DocHost): void {
  activeHost = host;
  provide(docHostKey, host);
}

export function hasDocHost(): boolean {
  return activeHost !== null;
}

export function useDocHost(): DocHost {
  const provided = inject(docHostKey, null);
  const host = provided ?? activeHost;
  if (!host) {
    throw new Error("DocHost 尚未由宿主注入，请先调用 installDocHost()");
  }
  return host;
}
