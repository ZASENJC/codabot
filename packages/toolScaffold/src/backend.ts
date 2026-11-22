import { open } from "@coda/file";
import { scanBackend } from "@coda/host/source";
import { dirname, extname, resolve } from "node:path";

export async function bundleBackend(entry: string) {
  entry = resolve(entry);
  const files = new Map<string, { contents: string; loader: "ts" | "js" }>();
  const resolved = new Map<string, string>();
  let bytes = 0;
  async function visit(path: string) {
    if (files.has(path)) return;
    const ext = extname(path);
    if (![".js", ".mjs", ".ts", ".mts"].includes(ext)) throw new Error(`v2 僅支援 JavaScript/TypeScript ESM：${ext}`);
    const handle = await open(path, "r");
    let contents: string;
    try {
      const stat = await handle.stat();
      if (!stat.isFile() || files.size >= 256 || stat.size > 4 * 1024 * 1024 || (bytes += stat.size) > 16 * 1024 * 1024) throw new Error("v2 依賴圖超出限制");
      const buffer = Buffer.alloc(stat.size + 1);
      let count = 0;
      while (count < buffer.length) {
        const { bytesRead } = await handle.read(buffer, count, buffer.length - count);
        if (!bytesRead) break;
        count += bytesRead;
      }
      if (count !== stat.size) throw new Error("v2 依賴在建置時已改變");
      contents = buffer.toString("utf8", 0, count);
    } finally { await handle.close(); }
    const loader = ext.endsWith("ts") ? "ts" : "js";
    files.set(path, { contents, loader });
    for (const spec of scanBackend(contents, true, loader === "ts")) {
      if (spec === "@coda/host") continue;
      const target = Bun.resolveSync(spec, dirname(path));
      resolved.set(`${path}\0${spec}`, target);
      await visit(target);
    }
  }
  await visit(entry);
  const result = await Bun.build({
    entrypoints: [entry], target: "browser", format: "esm", minify: true, splitting: false,
    plugins: [{ name: "restrictedEsm", setup(build) {
      build.onResolve({ filter: /.*/ }, ({ path, importer }) => {
        if (path === "@coda/host") return { path, external: true };
        const target = !importer && path === entry ? entry : resolved.get(`${importer}\0${path}`);
        if (!target || !files.has(target)) throw new Error("未經檢查的 v2 依賴");
        return { path: target };
      });
      build.onLoad({ filter: /.*/ }, ({ path }) => files.get(path));
    } }],
  });
  if (!result.success || result.outputs.length !== 1) throw new AggregateError(result.logs, "v2 需要單一 ESM 產物");
  const code = await result.outputs[0].text();
  scanBackend(code);
  return code;
}
