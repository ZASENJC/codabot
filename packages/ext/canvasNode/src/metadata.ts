import type { ExtDefinition } from "@coda/ext-scaffold/runtime";

export default {
  id: "ext-canvasNode",
  displayName: "工作台节点",
  description: "在文档标签页中显示原工作台节点的上槽位、内容和下槽位，复用节点运行实例与生成状态。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  environments: ["desktop", "web"],
  icon: "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#a78bfa" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></svg>'),
  extensions: [],
  resourceKind: "canvasNode",
} satisfies Omit<ExtDefinition, "load">;
