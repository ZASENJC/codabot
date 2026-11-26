import { dirname, join, resolve } from "node:path";

const entry = join(import.meta.dir, "policyAdapter.js");
const sources = new Set([
  "index.ts", "characterCard.ts", "intent.ts", "intro.ts", "memory.ts", "shell.ts",
].map(name => join(import.meta.dir, "src", name)));
const outdir = process.argv[2];
if (!outdir) throw new Error("需要 Cargo 提供的输出目录");

// 只把受信入口及相对静态依赖编入包。目标机既不解析 TS，也不读取策略目录。
await Bun.build({
  entrypoints: [entry],
  format: "esm",
  target: "browser",
  naming: "botPolicy.js",
  outdir,
  plugins: [{
    name: "builtinBotPolicy",
    setup(build) {
      build.onResolve({ filter: /.*/ }, args => {
        if (!args.importer && resolve(args.path) === entry) return { path: entry };
        const path = resolve(dirname(args.importer), args.path);
        if (args.kind !== "import-statement" || !args.path.startsWith("./") || !sources.has(path)) {
          throw new Error(`内置策略只允许静态导入已登记的本包文件：${args.path}`);
        }
        return { path };
      });
    },
  }],
});
