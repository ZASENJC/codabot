import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "assetOperator",
  entry: "src/v2.ts",
  outDir: "../../../build/toolsV2",
  capabilities: { services: ["assets"] },
  displayName: "全局资产管理",
  description: "查询、读取和维护全局素材库，将素材导入工作区或将生成结果归档入库。",
  prompt: `Query and manage the global asset library with assetOperator; it is separate from the current workspace assets folder.
Query and read relevant assets before maintaining them as requested. Reuse authorization already given in this session; ask only when a delete or overwrite is outside it.
Use sourcePath to archive workspace results into the library. Before using a global asset in the workbench or as a generation reference, import it into the current workspace and use the returned real path.`,
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  configRules: [
    { type: "switch", field: "readOnly", title: "只读模式", value: false, info: "开启后禁止修改全局素材库；仍可查询、读取，以及复制素材到当前工作区。" },
  ],
}, import.meta.url);
