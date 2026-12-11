import type { ExtDefinition } from "@coda/ext-scaffold/runtime";

export default {
  id: "ext-excel",
  displayName: "Excel 电子表格编辑器",
  description: "基于 Coda 原生文档与公式引擎的 HiDPI Canvas 表格编辑器，支持 .xlsx/.xlsm/.xltx 按行局部写回、100 个 P0 Excel 公式增量重算、.csv/.tsv 表格与纯文本双视图及 .xls/.xlsb/.ods 只读预览与升级导出。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  license: "MIT",
  environments: ["desktop"],
  icon: "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#16a34a" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3v4a1 1 0 0 0 1 1h4"/><path d="M17 21H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7l5 5v11a2 2 0 0 1-2 2z"/><path d="M8 11h8"/><path d="M8 15h8"/><path d="M12 11v7"/></svg>'),
  configRules: [],
  extensions: ["xlsx", "xlsm", "xltx", "xlsb", "xls", "ods", "csv", "tsv"],
  resourceKind: "file",
} satisfies Omit<ExtDefinition, "load">;
