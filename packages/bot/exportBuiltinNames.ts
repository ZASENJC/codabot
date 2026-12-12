// 在修改内置名称后显式运行。Cargo 只内嵌生成结果，不启动 JS 运行时。
import { writeFile } from "node:fs/promises";
import { reservedPluginNames } from "./src/index.ts";

const names = Object.fromEntries(
  Object.entries(reservedPluginNames).map(([kind, values]) => [kind, [...new Set(values)].sort()]),
);
await writeFile(new URL("./data/builtinNames.json", import.meta.url), JSON.stringify(names, null, 2) + "\n");
