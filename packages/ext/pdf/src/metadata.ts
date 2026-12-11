import type { ExtDefinition } from "@coda/ext-scaffold/runtime";

export default {
  id: "ext-pdf",
  displayName: "PDF 编辑器",
  description: "基于 Coda 原生文档引擎的高保真 PDF 预览、批注、表单填写、页面旋转重排删提拆合、水印、书签大纲与增量保存。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  license: "MIT",
  environments: ["desktop"],
  icon: "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ef4444" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3v4a1 1 0 0 0 1 1h4"/><path d="M17 21H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7l5 5v11a2 2 0 0 1-2 2z"/><path d="M9 13h6"/><path d="M9 17h4"/></svg>'),
  configRules: [{ type: "switch", field: "defaultSidebarOpen", title: "默认展开页面管理与大纲栏", value: true }],
  extensions: ["pdf"],
  resourceKind: "file",
} satisfies Omit<ExtDefinition, "load">;
