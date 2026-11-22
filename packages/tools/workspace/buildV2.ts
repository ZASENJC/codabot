import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "workspace",
  displayName: "工作区文件",
  description: "读取、列出和编辑当前工作区内的文件，下载远程图片到工作区。",
  prompt: `Paths resolve against the current workspace. Never change files outside the workspace; global skill folders are read-only (skills and their bundled files).
Read the relevant part of an existing file before changing it so you do not overwrite the user's edits.
When an available skill matches the task, read its SKILL.md first and then only the local references it points to as needed; never load every skill at once or guess a skill's content from its name.`,
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  entry: "src/v2.ts",
  outDir: "../../../build/toolsV2",
  capabilities: {
    fs: [{ root: "workspace", access: ["read", "write", "remove"] }],
    network: { origins: [], requestOrigin: true },
  },
  configRules: [
    { type: "switch", field: "readOnly", title: "只读模式", value: false, info: "开启后只允许读取文件和列出目录。" },
  ],
}, import.meta.url);
