import type { ExtDefinition } from "@coda/ext-scaffold/runtime";

export default {
  id: "ext-word",
  displayName: "Word 文档编辑器",
  description: "基于 Coda 原生文档引擎的 Word 文档编辑与预览扩展，支持 .docx 局部写回、修订追踪、嵌套批注及 .doc/.rtf/.odt 兼容查看与升级导出。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  license: "MIT",
  environments: ["desktop"],
  icon: "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#2563eb" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3v4a1 1 0 0 0 1 1h4"/><path d="M17 21H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7l5 5v11a2 2 0 0 1-2 2z"/><path d="M8.5 11.5l1.2 5 1.8-4 1.8 4 1.2-5"/></svg>'),
  configRules: [
    { type: "switch", field: "defaultPaperMode", title: "默认使用页面纸张视图", value: true },
    { type: "switch", field: "defaultSidebarOpen", title: "默认展开大纲与审阅侧栏", value: false },
  ],
  extensions: ["docx", "docm", "dotx", "doc", "rtf", "odt"],
  resourceKind: "file",
} satisfies Omit<ExtDefinition, "load">;
