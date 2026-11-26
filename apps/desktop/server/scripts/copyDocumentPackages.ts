import { cp, readFile, realpath, rm } from "@coda/file";
import { dirname, resolve } from "node:path";

async function isLinuxMusl() {
  if (process.platform !== "linux") return false;
  const report = process.report?.getReport?.() as { header?: { glibcVersionRuntime?: string }; sharedObjects?: string[] } | undefined;
  if (report?.header?.glibcVersionRuntime) return false;
  if (report?.sharedObjects?.some(entry => entry.includes("libc.musl-") || entry.includes("ld-musl-"))) return true;
  try {
    return (await readFile("/usr/bin/ldd", "utf8")).includes("musl");
  } catch {
    return false;
  }
}

export default async function copyDocumentPackages(nodeModulesDirectory: string, includeNative = true) {
  const serverDirectory = resolve(import.meta.dir, "..");
  const nativeDirectory = dirname(await realpath(Bun.resolveSync("@firecrawl/anydoc", serverDirectory)));
  const metadata = JSON.parse(await readFile(resolve(nativeDirectory, "package.json"), "utf8")) as {
    optionalDependencies?: Record<string, string>;
  };
  const optionalDependencies = includeNative ? metadata.optionalDependencies ?? {} : {};
  const musl = includeNative && await isLinuxMusl();
  const targetPrefix = `@firecrawl/anydoc-${process.platform}-${process.arch}`;
  // ACT: 只保留当前平台、架构与 C 标准库匹配的原生包（Linux 区分 gnu/musl），缺少目标平台二进制时由运行时回退到独立 WASM 包。
  for (const packageName of ["@firecrawl/anydoc", "@firecrawl/anydoc-wasm", ...Object.keys(optionalDependencies)]) {
    const destination = resolve(nodeModulesDirectory, packageName);
    await rm(destination, { recursive: true, force: true });
    if (packageName in optionalDependencies) {
      const matchesTarget = process.platform === "linux"
        ? packageName === `${targetPrefix}-${musl ? "musl" : "gnu"}`
        : packageName === targetPrefix || packageName.startsWith(`${targetPrefix}-`);
      if (!matchesTarget) continue;
    }
    let entrypoint: string;
    try {
      entrypoint = Bun.resolveSync(packageName, packageName in optionalDependencies ? nativeDirectory : serverDirectory);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (!(packageName in optionalDependencies) || !["ERR_MODULE_NOT_FOUND", "MODULE_NOT_FOUND"].includes(code ?? "")) throw error;
      continue;
    }
    await cp(dirname(await realpath(entrypoint)), destination, { recursive: true, dereference: true });
  }
}
