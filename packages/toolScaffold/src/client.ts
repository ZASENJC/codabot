/// <reference types="vite/client" />
import * as vueRuntime from "vue";
import axios from "axios";
import type { Component } from "vue";
import type * as elementPlusRuntime from "element-plus";
import type formCreateRuntime from "@form-create/element-ui";

export { createBrowserAsr, isBrowserAsrSupported, isBrowserAudioAsrSupported, transcribeBrowserAudio } from "@coda/asr";
export type { BrowserAsrState, BrowserAsrResult, BrowserAsrError, BrowserAsrOptions, BrowserAudioAsrOptions } from "@coda/asr";

type ToolRenderer = { name: string; tools: string[]; configComponent?: boolean; url: string };
const toolWindow = window as typeof window & {
  ensureCodaElementPlus?: () => Promise<{ elementPlus: typeof elementPlusRuntime }>;
  codaToolHost?: {
    vue: typeof vueRuntime;
    elementPlus: typeof elementPlusRuntime;
    axios: typeof axios;
    formCreate: typeof formCreateRuntime;
  };
  codaToolViews?: Record<string, Record<string, Component>>;
};
const componentLoads = new Map<string, Promise<Record<string, Component>>>();
let rendererRequest: Promise<ToolRenderer[]> | undefined;
let hostReady: Promise<void> | undefined;

async function ensureToolHost(): Promise<void> {
  if (toolWindow.codaToolHost) return;
  hostReady ??= (async () => {
    const [elementPlus, { default: formCreate }] = await Promise.all([
      toolWindow.ensureCodaElementPlus
        ? toolWindow.ensureCodaElementPlus().then(({ elementPlus }) => elementPlus)
        : Promise.all([
            import("element-plus"),
            import("element-plus/dist/index.css"),
            import("element-plus/theme-chalk/dark/css-vars.css"),
          ]).then(([module]) => module),
      import("@form-create/element-ui"),
    ]);
    toolWindow.codaToolHost = { vue: vueRuntime, elementPlus, axios, formCreate };
  })().catch(error => {
    hostReady = undefined;
    throw error;
  });
  await hostReady;
}

async function getRenderers() {
  rendererRequest ??= axios.get<{ code: number; data: ToolRenderer[]; message?: string }>("/api/tools/renderers")
    .then(({ data }) => {
      if (data.code !== 200 || !Array.isArray(data.data)) throw new Error(data.message || "工具界面列表无效");
      return data.data;
    }).finally(() => { rendererRequest = undefined; });
  return rendererRequest;
}

export async function getCustomRendererToolNames(): Promise<ReadonlySet<string>> {
  const renderers = await getRenderers();
  return new Set(renderers.flatMap(item => (Array.isArray(item?.tools) ? item.tools : [])));
}

export async function loadToolComponent(toolName: string): Promise<Component | undefined> {
  const matches = (await getRenderers()).filter(item => Array.isArray(item?.tools) && item.tools.includes(toolName));
  if (matches.length > 1) throw new Error(`工具界面名称重复：${toolName}`);
  if (!matches[0]) return;
  return loadComponent(matches[0], toolName);
}

export async function loadToolConfigComponent(pluginName: string): Promise<Component | undefined> {
  const renderer = (await getRenderers()).find(item => item.name === pluginName && item.configComponent);
  if (!renderer) return;
  return loadComponent(renderer, "config");
}

async function loadComponent(renderer: ToolRenderer, toolName: string): Promise<Component> {
  if (!/^[a-z][a-zA-Z0-9]*$/.test(renderer.name) ||
    !new RegExp(`^/api/tools/client\\?name=${renderer.name}&version=[a-f0-9]{64}$`).test(renderer.url)) {
    throw new Error("工具界面地址无效");
  }
  await ensureToolHost();
  let pending = componentLoads.get(renderer.url);
  if (!pending) {
    pending = new Promise<Record<string, Component>>((resolve, reject) => {
      const script = document.createElement("script");
      script.src = renderer.url;
      script.onload = () => {
        script.remove();
        const components = toolWindow.codaToolViews?.[renderer.name];
        if (!components || typeof components !== "object") reject(new Error(`工具包未导出界面：${renderer.name}`));
        else resolve(components);
      };
      script.onerror = () => { script.remove(); reject(new Error("工具界面脚本加载失败")); };
      document.head.append(script);
    }).catch(error => { componentLoads.delete(renderer.url); throw error; });
    componentLoads.set(renderer.url, pending);
  }
  const components = await pending;
  const component = Object.hasOwn(components, toolName) ? components[toolName] : undefined;
  if (!component || (typeof component !== "object" && typeof component !== "function")) {
    throw new Error(`工具包未导出 ${toolName} 组件`);
  }
  return vueRuntime.markRaw(component);
}
