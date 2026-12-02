import * as vue from "vue";
import * as vueRouter from "vue-router";
import axios from "axios";
import * as i18n from "@coda/i18n/vue";
import * as modelIcons from "@coda/model-icons";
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

export async function loadInstalledModuleBundle<T>(options: {
  cssHref: string;
  jsHref: string;
  globalKey: "codaWorkbench" | "codaHarness" | "codaScience";
  errorMessage: string;
  validate(mod: T | undefined): boolean;
}): Promise<T> {
  const { elementPlus, ElFocusTrap } = await ensureElementPlus();
  const sharedHost = { vue, vueRouter, elementPlus, elementPlusFocusTrap: { ElFocusTrap }, axios, i18n, modelIcons };
  Object.assign(window, { codaWorkbenchHost: sharedHost, codaHarnessHost: sharedHost, codaScienceHost: sharedHost });
  const style = Object.assign(document.createElement("link"), { rel: "stylesheet", href: options.cssHref });
  const script = Object.assign(document.createElement("script"), { src: options.jsHref });
  try {
    await Promise.all([attach(style, options.errorMessage), attach(script, options.errorMessage)]);
    const mod = (window as unknown as Record<string, T | undefined>)[options.globalKey];
    if (!mod || !options.validate(mod)) throw new Error(options.errorMessage);
    return mod;
  } catch (error) {
    style.remove();
    script.remove();
    throw error;
  }
}
