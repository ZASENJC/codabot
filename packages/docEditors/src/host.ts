import { inject, provide, type InjectionKey } from "vue";
import type { DocHost } from "./types";

const globalHostSymbol = Symbol.for("coda.docHostSingleton");
export const docHostKey: InjectionKey<DocHost> = Symbol.for("coda.docHost") as InjectionKey<DocHost>;

type GlobalWithDocHost = typeof globalThis & {
  [globalHostSymbol]?: DocHost | null;
};

function readGlobalHost(): DocHost | null {
  return (globalThis as GlobalWithDocHost)[globalHostSymbol] ?? null;
}

function writeGlobalHost(host: DocHost | null): void {
  (globalThis as GlobalWithDocHost)[globalHostSymbol] = host;
}

/** 由桌面宿主在加载 `@coda/doc-editors` 前调用，注入唯一传输、视口信号、TipTap 与提示能力。 */
export function installDocHost(host: DocHost): void {
  writeGlobalHost(host);
}

/** 在组件子树内显式覆盖或注入 `DocHost`。 */
export function provideDocHost(host: DocHost): void {
  writeGlobalHost(host);
  provide(docHostKey, host);
}

export function hasDocHost(): boolean {
  return readGlobalHost() !== null;
}

export function useDocHost(): DocHost {
  const provided = inject(docHostKey, null);
  const host = provided ?? readGlobalHost();
  if (!host) {
    throw new Error("DocHost 尚未由宿主注入，请先调用 installDocHost()");
  }
  return host;
}
