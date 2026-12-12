import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "fileNode",
  displayName: "文件",
  description: "文档文件节点，展示 Word、Excel、PDF、PPT 等文档信息并提供 FILE 参考输出，双击在 Work 文件面板或系统默认应用中打开",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  environments: ["desktop"],
}, import.meta.url);
