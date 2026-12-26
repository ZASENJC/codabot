// 逐包执行插件工作区或全仓工作区脚本（packages/nodes、packages/ext、packages/teams 或 --allWorkspaces），
// 规避 Linux 大小写敏感文件系统下 `bun run --filter` 无法匹配含大写字母小驼峰目录的问题。
import { spawnSync } from "node:child_process";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { existsSync, readdirSync, readFileSync, rmSync } from "@coda/file";

type PluginGroup = "nodes" | "ext" | "teams";
function isPluginGroup(value: string): value is PluginGroup {
  return value === "nodes" || value === "ext" || value === "teams";
}

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    script: { type: "string", default: "build" },
    nodeEnv: { type: "string" },
    clean: { type: "boolean", default: false },
    allWorkspaces: { type: "boolean", default: false },
    scopePrefix: { type: "string" },
  },
});

if (!values.allWorkspaces && !positionals.length) {
  throw new Error("用法：runPluginWorkspace.ts [--script <name>] [--nodeEnv <env>] [--clean] [--allWorkspaces --scopePrefix @coda/] [<nodes|ext|teams>...]");
}

const scriptName = values.script?.trim() || "build";
const projectDir = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
const childEnv: NodeJS.ProcessEnv = {
  ...process.env,
  ...(values.nodeEnv ? { NODE_ENV: values.nodeEnv } : {}),
};

if (process.platform !== "linux") {
  let filterArgs: string[];
  if (values.allWorkspaces) {
    filterArgs = ["--filter", `${values.scopePrefix ?? ""}*`];
  } else {
    const groups: PluginGroup[] = [];
    for (const rawGroup of positionals) {
      if (!isPluginGroup(rawGroup)) {
        throw new Error(`不支持的插件工作区组：${rawGroup}（仅允许 nodes、ext、teams）`);
      }
      groups.push(rawGroup);
    }
    if (values.clean) {
      for (const group of groups) {
        const outputDir = group === "teams" ? "agents" : group;
        rmSync(resolve(projectDir, "build", outputDir), { recursive: true, force: true });
      }
    }
    filterArgs = groups.flatMap(group => ["--filter", `./packages/${group}/*`]);
  }
  const result = spawnSync(process.execPath, ["run", ...filterArgs, scriptName], {
    cwd: projectDir,
    env: childEnv,
    stdio: "inherit",
  });
  if (result.error) {
    throw new Error(`执行 ${scriptName} 失败：${result.error.message}`, { cause: result.error });
  }
  if (result.signal) {
    throw new Error(`执行 ${scriptName} 被信号中止：${result.signal}`);
  }
  process.exit(result.status ?? 0);
}

function runPackageScript(packageDir: string, label: string) {
  const packageJsonPath = join(packageDir, "package.json");
  // 只构建含 package.json 的子目录：已删除插件被忽略的残留（如 node_modules）检出后仍在，否则 bun run 会向上落到根脚本。
  if (!existsSync(packageJsonPath)) return;
  const manifest = JSON.parse(readFileSync(packageJsonPath, "utf8")) as {
    name?: unknown;
    scripts?: Record<string, unknown>;
  };
  if (values.scopePrefix && (typeof manifest.name !== "string" || !manifest.name.startsWith(values.scopePrefix))) {
    return;
  }
  if (typeof manifest.scripts?.[scriptName] !== "string") return;

  const result = spawnSync(process.execPath, ["run", "--cwd", packageDir, scriptName], {
    cwd: projectDir,
    env: childEnv,
    stdio: "inherit",
  });
  if (result.error) {
    throw new Error(`执行 ${label} 的 ${scriptName} 失败：${result.error.message}`, { cause: result.error });
  }
  if (result.signal) {
    throw new Error(`执行 ${label} 的 ${scriptName} 被信号中止：${result.signal}`);
  }
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}

if (values.allWorkspaces) {
  const rootManifest = JSON.parse(readFileSync(join(projectDir, "package.json"), "utf8")) as {
    workspaces?: string[];
  };
  const seen = new Set<string>();
  const packageDirs: string[] = [];
  for (const pattern of rootManifest.workspaces ?? []) {
    if (pattern.endsWith("/*")) {
      const parentDir = resolve(projectDir, pattern.slice(0, -2));
      if (!existsSync(parentDir)) continue;
      const entries = readdirSync(parentDir, { withFileTypes: true })
        .filter(entry => entry.isDirectory())
        .sort((left, right) => left.name.localeCompare(right.name));
      for (const entry of entries) {
        const candidate = join(parentDir, entry.name);
        if (!seen.has(candidate)) {
          seen.add(candidate);
          packageDirs.push(candidate);
        }
      }
    } else {
      const candidate = resolve(projectDir, pattern);
      if (existsSync(candidate) && !seen.has(candidate)) {
        seen.add(candidate);
        packageDirs.push(candidate);
      }
    }
  }
  for (const packageDir of packageDirs) {
    runPackageScript(packageDir, relative(projectDir, packageDir));
  }
} else {
  const groups: PluginGroup[] = [];
  for (const rawGroup of positionals) {
    if (!isPluginGroup(rawGroup)) {
      throw new Error(`不支持的插件工作区组：${rawGroup}（仅允许 nodes、ext、teams）`);
    }
    groups.push(rawGroup);
  }

  for (const group of groups) {
    if (values.clean) {
      const outputDir = group === "teams" ? "agents" : group;
      rmSync(join(projectDir, "build", outputDir), { recursive: true, force: true });
    }
    const groupDir = join(projectDir, "packages", group);
    if (!existsSync(groupDir)) {
      throw new Error(`插件工作区目录不存在：${groupDir}`);
    }
    const entries = readdirSync(groupDir, { withFileTypes: true })
      .filter(entry => entry.isDirectory())
      .sort((left, right) => left.name.localeCompare(right.name));

    for (const entry of entries) {
      runPackageScript(join(groupDir, entry.name), `${group}/${entry.name}`);
    }
  }
}
