import { mkdir } from "@coda/file";
import { resolve } from "node:path";

const directory = resolve(import.meta.dir, "../../build/modules");
await mkdir(directory, { recursive: true });
const result = await Bun.build({
  entrypoints: [resolve(import.meta.dir, "src/index.ts")],
  outdir: directory,
  target: "bun",
  format: "esm",
  naming: "deepseekHarness.module.js",
});
if (!result.success) throw new AggregateError(result.logs, "DeepSeek Harness 模块构建失败");
