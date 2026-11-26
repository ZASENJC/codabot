import type { NodeTypesObject } from "@vue-flow/core";
import { shallowReactive, type Component } from "vue";

type NodeComponent = Exclude<NodeTypesObject[string], string>;

const components = shallowReactive(new Map<string, NodeComponent>());
const requests = new Map<string, Promise<NodeComponent>>();
const obsoleteScripts = new WeakSet<Element>();
const rebuildMessage = "节点使用了已移除的 AI 接口，请改用 useNode().ai.generate() 并用新版节点脚手架重新构建";

export function rejectObsoleteNodeAi(): never {
  if (document.currentScript) obsoleteScripts.add(document.currentScript);
  throw new Error(rebuildMessage);
}

export function getNodeIcon(type?: string): Component | undefined {
  if (!type?.startsWith("remote-")) return;
  return (components.get(type.slice(7)) as { icon?: Component } | undefined)?.icon;
}

export function loadNodeComponent(name: string, url: string, force = false): Promise<NodeComponent> {
  const pending = requests.get(name);
  if (pending) return pending;
  const nodeWindow = window as typeof window & { codaNodes?: NodeTypesObject };
  const cached = components.get(name) ?? (Object.hasOwn(nodeWindow.codaNodes ?? {}, name) ? nodeWindow.codaNodes?.[name] : undefined);
  if (!force && cached && (typeof cached === "object" || typeof cached === "function")) {
    components.set(name, cached);
    return Promise.resolve(cached);
  }
  components.delete(name);
  // ACT: 同名节点只加载一份脚本，所有工作台共享进行中的重载，避免互相清除全局导出。
  const request = (async () => {
    const scriptUrl = force ? `${url}${url.includes("?") ? "&" : "?"}reload=${crypto.randomUUID()}` : url;
    const response = await fetch(scriptUrl);
    if (!response.ok) throw new Error(`节点脚本加载失败（HTTP ${response.status}）`);
    const code = await response.text();
    if (code.includes("codaTiptapHost")) await import("../../../tiptapHost");
    return new Promise<NodeComponent>((resolve, reject) => {
      delete nodeWindow.codaNodes?.[name];
      const script = document.createElement("script");
      script.src = scriptUrl;
      script.onload = () => {
        script.remove();
        // 外部脚本求值抛错仍会触发 load，按实际读取旧接口的脚本给出重建提示。
        if (obsoleteScripts.has(script)) {
          reject(new Error(rebuildMessage));
          return;
        }
        const component = nodeWindow.codaNodes?.[name];
        if (!Object.hasOwn(nodeWindow.codaNodes ?? {}, name) || !component || (typeof component !== "object" && typeof component !== "function")) {
          reject(new Error(`节点脚本未导出 ${name} 组件`));
          return;
        }
        resolve(component);
      };
      script.onerror = () => {
        script.remove();
        delete nodeWindow.codaNodes?.[name];
        reject(new Error("节点脚本加载失败"));
      };
      document.head.append(script);
    });
  })().then(component => {
    components.set(name, component);
    return component;
  }).finally(() => requests.delete(name));
  requests.set(name, request);
  return request;
}
