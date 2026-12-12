import * as vue from "vue";
import * as vueRouter from "vue-router";
import axios from "axios";
import * as i18n from "@coda/i18n/vue";
import * as modelIcons from "@coda/model-icons";
import { ensureDocEditors } from "@/lib/docHost";
import { ensureElementPlus } from "@/lib/elementPlus";

// 桌面客户端按需加载模块包时，复用同一全局桥提供与宿主共享的外部模块，避免包内重复打包。
function attach(element: HTMLLinkElement | HTMLScriptElement, errorMessage: string) {
  return new Promise<void>((resolve, reject) => {
    element.addEventListener("load", () => resolve(), { once: true });
    element.addEventListener("error", () => {
      element.remove();
      reject(new Error(errorMessage));
    }, { once: true });
    document.head.append(element);
  });
}

const loadingBundles = new Map<string, Promise<unknown>>();
// 分屏可并行挂载多个模块。Harness 不请求文档引擎，不能清空其他模块已取得的编辑器。
const sharedHost = { vue, vueRouter, axios, i18n, modelIcons };

export function loadInstalledModuleBundle<T>(options: {
  cssHref: string;
  jsHref: string;
  globalKey: "codaWorkbench" | "codaHarness" | "codaScience";
  errorMessage: string;
  validate(mod: T | undefined): boolean;
}): Promise<T> {
  const cacheKey = `${options.globalKey}:${options.cssHref}:${options.jsHref}`;
  const existing = loadingBundles.get(cacheKey);
  if (existing) return existing as Promise<T>;

  const task = (async () => {
    // 样式表不依赖宿主全局桥，先与 ensureElementPlus() 并行拉取；脚本仍严格在挂载全局桥后再注入执行。
    const style = Object.assign(document.createElement("link"), { rel: "stylesheet", href: options.cssHref });
    let styleFailed = false;
    const styleReady = attach(style, options.errorMessage);
    styleReady.catch(() => { styleFailed = true; });
    let script: HTMLScriptElement | undefined;
    try {
      const [{ elementPlus, ElFocusTrap }, docEditors] = await Promise.all([
        ensureElementPlus(),
        options.globalKey === "codaWorkbench" || options.globalKey === "codaScience"
          ? ensureDocEditors().catch(() => undefined)
          : Promise.resolve(undefined),
      ]);
      if (styleFailed) await styleReady;
      Object.assign(sharedHost, { elementPlus, elementPlusFocusTrap: { ElFocusTrap } });
      if (docEditors) Object.assign(sharedHost, { docEditors });
      Object.assign(window, { codaWorkbenchHost: sharedHost, codaHarnessHost: sharedHost, codaScienceHost: sharedHost });
      script = Object.assign(document.createElement("script"), { src: options.jsHref });
      await Promise.all([styleReady, attach(script, options.errorMessage)]);
      const mod = (window as unknown as Record<string, T | undefined>)[options.globalKey];
      if (!mod || !options.validate(mod)) throw new Error(options.errorMessage);
      return mod;
    } catch (error) {
      style.remove();
      script?.remove();
      throw error;
    }
  })().catch(error => {
    if (loadingBundles.get(cacheKey) === task) loadingBundles.delete(cacheKey);
    throw error;
  });

  loadingBundles.set(cacheKey, task);
  return task;
}
