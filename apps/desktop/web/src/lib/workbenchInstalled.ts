import * as vue from "vue";
import * as vueRouter from "vue-router";
import axios from "axios";
import * as i18n from "@coda/i18n/vue";
import * as modelIcons from "@coda/model-icons";
import { ensureElementPlus } from "@/lib/elementPlus";
import { workbenchInstalled, workbenchState } from "@/lib/workbenchState";

// 桌面客户端构建中替换 workbenchSource.ts：工作台不随安装包，从本机安装目录加载服务端已验签的脚本与样式。
// 工作台要与本页共用的模块经 window.codaWorkbenchHost 提供，名单与 packages/workbench/vite.config.ts 的 sharedModules 一致。
type WorkbenchModule = typeof import("@coda/workbench");
let loading: Promise<WorkbenchModule> | undefined;

function attach(element: HTMLLinkElement | HTMLScriptElement) {
  return new Promise<void>((resolve, reject) => {
    element.addEventListener("load", () => resolve(), { once: true });
    element.addEventListener("error", () => {
      element.remove();
      reject(new Error("工作台加载失败，请在「设置 → 独立模块」重新下载"));
    }, { once: true });
    document.head.append(element);
  });
}

export function loadWorkbenchModule(): Promise<WorkbenchModule> {
  return loading ??= (async () => {
    const revision = workbenchState.value?.revision;
    if (!workbenchInstalled.value || !revision) throw new Error("工作台尚未下载或与当前版本不一致，请在「设置 → 独立模块」下载");
    const { elementPlus, ElFocusTrap } = await ensureElementPlus();
    Object.assign(window, { codaWorkbenchHost: { vue, vueRouter, elementPlus, elementPlusFocusTrap: { ElFocusTrap }, axios, i18n, modelIcons } });
    const query = `revision=${encodeURIComponent(revision)}`;
    const style = Object.assign(document.createElement("link"), { rel: "stylesheet", href: `/api/workbench/files?name=workbench.css&${query}` });
    const script = Object.assign(document.createElement("script"), { src: `/api/workbench/files?name=workbench.js&${query}` });
    await Promise.all([attach(style), attach(script)]);
    const module = (window as typeof window & { codaWorkbench?: WorkbenchModule }).codaWorkbench;
    if (!module?.installWorkbench) throw new Error("工作台加载失败，请在「设置 → 独立模块」重新下载");
    return module;
  })().catch(error => {
    loading = undefined;
    throw error;
  });
}
