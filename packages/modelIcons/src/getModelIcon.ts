import aliases from "./modelAliases.json";
import { displayModelId } from "@coda/contracts/customModel";

const iconFiles = import.meta.glob<string>([
  "../node_modules/@lobehub/icons-static-svg/icons/*.svg",
  "!../node_modules/@lobehub/icons-static-svg/icons/*-text*.svg",
  "!../node_modules/@lobehub/icons-static-svg/icons/*-brand*.svg",
], {
  eager: true,
  import: "default",
  query: "?url&no-inline",
});

const icons = new Map<string, { src: string; monochrome: boolean }>();
for (const [path, src] of Object.entries(iconFiles)) {
  const file = path.split("/").pop()!.replace(/\.svg$/, "");
  const name = file.replace(/-color$/, "");
  if (name.includes("-")) continue;
  const monochrome = file === name;
  if (!icons.has(name) || !monochrome) icons.set(name, { src, monochrome });
}
// 全音品牌图标（同应用图标），供音乐生成模型界面统一显示。
for (const src of Object.values(import.meta.glob<string>("./quanyin.svg", { eager: true, import: "default", query: "?url&no-inline" }))) {
  icons.set("quanyin", { src, monochrome: false });
}

// 模型家族名与品牌图标不同的映射；同名品牌自动使用整个图标包中的资源。
const modelNames = [...icons.keys()].map(name => ({ prefix: name, brand: name }));
for (const [brand, names] of Object.entries(aliases)) {
  for (const prefix of names) modelNames.unshift({ prefix, brand });
}
modelNames.sort((left, right) => right.prefix.length - left.prefix.length);

export function getModelIcon(model: string) {
  // ACT: 无法凭任意名称可靠识别品牌；优先模型路径末段，未匹配再尝试服务商，最终由组件显示默认图标。
  const segments = displayModelId(model.trim()).toLowerCase().replace(/[_.\s]+/g, "-").split("/").reverse();
  for (const name of segments) {
    const match = modelNames.find(({ prefix }) => name.startsWith(prefix)
      && (!name[prefix.length] || /[-:@0-9]/.test(name[prefix.length]!)));
    if (match) return icons.get(match.brand);
  }
}
