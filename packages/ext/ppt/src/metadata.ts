import type { ExtDefinition } from "@coda/ext-scaffold/runtime";

export default {
  id: "ext-ppt",
  displayName: "PPT 演示编辑器",
  description: "基于 Coda 原生文档引擎的高保真 PowerPoint（.pptx 等）矢量编辑、187 种预设形状、缩略图排序、演讲者备注、全屏激光笔放映、导出 PDF 及局部写回保留原生动画与 SmartArt。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  license: "MIT",
  environments: ["desktop"],
  icon: "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#f59e0b" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 4h18"/><path d="M4 4v10a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V4"/><path d="M12 16v4"/><path d="M9 20h6"/><path d="M8 12l3-3 2 2 3-3"/></svg>'),
  configRules: [{ type: "switch", field: "defaultSidebarOpen", title: "默认展开左侧幻灯片缩略图栏", value: true }],
  extensions: ["pptx", "pptm", "ppsx", "ppsm", "potx", "ppt", "pps", "pot", "odp"],
  resourceKind: "file",
} satisfies Omit<ExtDefinition, "load">;
