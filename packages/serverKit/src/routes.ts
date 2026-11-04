import fg from "fast-glob";
import path from "node:path";
import { readFile, writeAtomic } from "@coda/file";

export interface RouterOutput {
  // 相对 sourceRoot 的生成文件
  file: string;
  // 参数为相对 routes/ 的路由文件路径，如 "cloud/projects/list.ts"
  include?: (routeKey: string) => boolean;
}

export function fileNameToRoutePath(fileName: string): string {
  let routePath = fileName.replace(/\.(ts)$/, "");
  routePath = routePath.split(path.sep).join("/");
  routePath = routePath.replace(/\[([^\]]+)\]/g, (_, p1: string) => (p1.startsWith("...") ? "*" : `:${p1}`));
  if (routePath === "index") return "/";
  routePath = routePath.replace(/\/index$/, "");
  routePath = "/" + routePath.replace(/\/+/g, "/").replace(/\/$/, "");
  return routePath;
}

const apiMountPaths = (routeKey: string) => [`/api${fileNameToRoutePath(routeKey)}`];

// 扫描 sourceRoot/routes，每个文件注册一个挂载点；默认挂在 /api 下，宿主可自定义地址规则。
export async function generateRouter({
  sourceRoot,
  outputs = [{ file: "router.ts" }],
  mountPaths = apiMountPaths,
}: {
  sourceRoot: string;
  outputs?: RouterOutput[];
  mountPaths?: (routeKey: string) => string[];
}): Promise<void> {
  const entries = (await fg(["routes/**/*.ts"], { cwd: sourceRoot })).sort((a, b) => a.localeCompare(b));
  for (const output of outputs) {
    const selected = entries.filter(entry => output.include?.(routeKeyOf(entry)) ?? true);
    await writeRouter(path.join(sourceRoot, output.file), selected, mountPaths);
  }
}

function routeKeyOf(entry: string): string {
  return path.relative("routes", entry).replace(/\\/g, "/");
}

async function writeRouter(routerPath: string, entries: string[], mountPaths: (routeKey: string) => string[]) {
  const importLines: string[] = [];
  const routeLines: string[] = [];

  entries.forEach((entry, i) => {
    const varName = `route${i + 1}`;
    let importPath = entry.replace(/\\/g, "/");
    if (!importPath.startsWith(".")) importPath = "./" + importPath;
    importPath = importPath.replace(/\.ts$/, "");
    importLines.push(`import ${varName} from "${importPath}";`);
    for (const mountPath of mountPaths(routeKeyOf(entry))) routeLines.push(`  app.use("${mountPath}", ${varName});`);
  });

  let content = `import type { Express } from "express";\n\n`;
  if (importLines.length) content += `${importLines.join("\n")}\n\n`;
  content += `export default (app: Express) => {\n${routeLines.join("\n")}\n};\n`;

  const current = await readFile(routerPath, "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return "";
    throw error;
  });
  // ACT: 比较完整产物，路由模板变化时也重新生成。
  if (current !== content) await writeAtomic(routerPath, content, { mode: 0o666 });
}
