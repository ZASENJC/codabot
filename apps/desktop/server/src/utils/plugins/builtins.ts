import { AsyncLocalStorage } from "node:async_hooks";
import { basename, dirname, join, resolve } from "node:path";
import { existsSync, readFile, realpath } from "@coda/file";
import {
  builtinExtPlugins,
  builtinNodePlugins,
  builtinSkillPlugins,
  builtinTeamPlugins,
  builtinToolPlugins,
  coreBotToolPlugins,
  isStaticBuiltinPlugin,
  type BuiltinPluginKind,
} from "@coda/bot";
import conf from "@/utils/conf";

export const optionalBundledTools = new Set<string>();
export const retiredBundledTools = new Set<string>(["qqOnebot"]);

const agentPluginGuardStorage = new AsyncLocalStorage<boolean>();

const kindLabels: Record<BuiltinPluginKind, string> = {
  tool: "工具插件",
  node: "节点插件",
  ext: "文件扩展",
  skill: "技能",
  agent: "团队",
};

type RuntimeBuiltinSets = Partial<Record<BuiltinPluginKind, ReadonlySet<string>>>;
type RuntimePluginRoots = Partial<Record<BuiltinPluginKind, string | undefined>>;

let runtimeBuiltinLower: Record<BuiltinPluginKind, Set<string>> = {
  tool: new Set(),
  node: new Set(),
  ext: new Set(),
  skill: new Set(),
  agent: new Set(),
};
let runtimeBuiltinCanonical: Record<BuiltinPluginKind, Set<string>> = {
  tool: new Set(),
  node: new Set(),
  ext: new Set(),
  skill: new Set(),
  agent: new Set(),
};
let runtimeRoots: RuntimePluginRoots = {};

function dataPluginDirectory(kind: "tool" | "node" | "ext" | "skill" | "agent"): string {
  const root = dirname(conf.path);
  const folder = kind === "tool" ? "tools" : kind === "node" ? "nodes" : kind === "ext" ? "ext" : kind === "skill" ? "skills" : "agents";
  return resolve(root, folder);
}

export function setRuntimeBuiltinPlugins(sets: RuntimeBuiltinSets, roots: RuntimePluginRoots = {}): void {
  const nextLower: Record<BuiltinPluginKind, Set<string>> = {
    tool: new Set(),
    node: new Set(),
    ext: new Set(),
    skill: new Set(),
    agent: new Set(),
  };
  const nextCanonical: Record<BuiltinPluginKind, Set<string>> = {
    tool: new Set(),
    node: new Set(),
    ext: new Set(),
    skill: new Set(),
    agent: new Set(),
  };
  for (const kind of ["tool", "node", "ext", "skill", "agent"] as const) {
    for (const item of sets[kind] ?? []) {
      const trimmed = item.trim();
      if (!trimmed) continue;
      nextCanonical[kind].add(trimmed);
      nextLower[kind].add(trimmed.toLowerCase());
    }
  }
  runtimeBuiltinLower = nextLower;
  runtimeBuiltinCanonical = nextCanonical;
  runtimeRoots = { ...roots };
}

export function runWithAgentPluginGuard<T>(operation: () => T): T {
  return agentPluginGuardStorage.run(true, operation);
}

export function isAgentPluginGuardActive(): boolean {
  return agentPluginGuardStorage.getStore() === true;
}

export function isKnownBuiltinPlugin(kind: BuiltinPluginKind, name: string): boolean {
  const normalized = name.trim().toLowerCase();
  if (!normalized) return false;
  if (isStaticBuiltinPlugin(kind, normalized)) return true;
  if (runtimeBuiltinLower[kind].has(normalized)) return true;
  if (kind === "tool") {
    for (const item of optionalBundledTools) if (item.toLowerCase() === normalized) return true;
    for (const item of retiredBundledTools) if (item.toLowerCase() === normalized) return true;
  }
  return false;
}

async function readBundledJsonKeys(directory: string): Promise<string[]> {
  const raw = await readFile(resolve(directory, "bundled.json"), "utf8").catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return "";
    throw err;
  });
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw) as unknown;
    return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? Object.keys(parsed) : [];
  } catch {
    return [];
  }
}

export async function listBuiltinPluginNames(kind: BuiltinPluginKind): Promise<Set<string>> {
  const staticNames = kind === "tool"
    ? [...Object.keys(builtinToolPlugins), ...optionalBundledTools, ...retiredBundledTools]
    : kind === "node"
      ? [...builtinNodePlugins]
      : kind === "ext"
        ? [...builtinExtPlugins]
        : kind === "skill"
          ? [...builtinSkillPlugins]
          : [...builtinTeamPlugins];
  const merged = new Set<string>([...staticNames, ...runtimeBuiltinCanonical[kind]]);
  if (kind === "tool" || kind === "node" || kind === "ext") {
    for (const key of await readBundledJsonKeys(dataPluginDirectory(kind))) {
      if (key.trim()) merged.add(key.trim());
    }
  }
  return merged;
}

export async function isBuiltinPlugin(kind: BuiltinPluginKind, name: string): Promise<boolean> {
  const normalized = name.trim().toLowerCase();
  if (!normalized) return false;
  if (isKnownBuiltinPlugin(kind, normalized)) return true;
  if (kind === "tool" || kind === "node" || kind === "ext") {
    const keys = await readBundledJsonKeys(dataPluginDirectory(kind));
    return keys.some(item => item.toLowerCase() === normalized);
  }
  return false;
}

export async function assertNotBuiltinPlugin(kind: BuiltinPluginKind, name: string, action = "改动或覆盖"): Promise<void> {
  if (await isBuiltinPlugin(kind, name)) {
    throw Object.assign(
      new Error(`禁止${action}系统内置${kindLabels[kind]}“${name}”；如需定制或扩展，请使用新的小驼峰名称创建独立插件`),
      { status: 403 },
    );
  }
}

export async function assertAgentCanMutatePlugin(kind: BuiltinPluginKind, name: string, action = "改动或卸载"): Promise<void> {
  if (!isAgentPluginGuardActive()) return;
  await assertNotBuiltinPlugin(kind, name, action);
}

export function assertAgentCanToggleCoreTool(name: string, enabled: boolean): void {
  if (!isAgentPluginGuardActive() || enabled) return;
  const normalized = name.trim().toLowerCase();
  if ((coreBotToolPlugins as readonly string[]).some(core => core.toLowerCase() === normalized)) {
    throw Object.assign(new Error(`禁止停用 Coda 核心基础工具插件“${name}”`), { status: 403 });
  }
}

function inferMonorepoPackagesDir(): string | undefined {
  const candidates = [
    runtimeRoots.tool ? resolve(runtimeRoots.tool, "../../packages") : undefined,
    runtimeRoots.skill ? resolve(runtimeRoots.skill, "..") : undefined,
    resolve(dirname(conf.path), "../packages"),
  ];
  for (const candidate of candidates) {
    if (candidate && existsSync(join(candidate, "toolScaffold")) && existsSync(join(candidate, "tools"))) {
      return candidate;
    }
  }
  return undefined;
}

export async function getBuiltinPluginProtectedPaths(botHome?: string): Promise<string[]> {
  const toolsDir = dataPluginDirectory("tool");
  const nodesDir = dataPluginDirectory("node");
  const extDir = dataPluginDirectory("ext");
  const skillsDir = dataPluginDirectory("skill");
  const agentsDir = dataPluginDirectory("agent");
  const [tools, nodes, exts, skills, agents] = await Promise.all([
    listBuiltinPluginNames("tool"),
    listBuiltinPluginNames("node"),
    listBuiltinPluginNames("ext"),
    listBuiltinPluginNames("skill"),
    listBuiltinPluginNames("agent"),
  ]);

  const rawPaths = new Set<string>([
    resolve(toolsDir, "bundled.json"),
    resolve(nodesDir, "bundled.json"),
    resolve(extDir, "bundled.json"),
  ]);

  for (const name of tools) {
    rawPaths.add(resolve(toolsDir, `${name}.tool.js`));
    rawPaths.add(resolve(toolsDir, `${name}.removed`));
  }
  for (const core of coreBotToolPlugins) {
    rawPaths.add(resolve(toolsDir, `${core}.disabled`));
  }
  for (const name of nodes) {
    rawPaths.add(resolve(nodesDir, `${name}.umd.js`));
    rawPaths.add(resolve(nodesDir, `${name}.removed`));
  }
  for (const name of exts) {
    rawPaths.add(resolve(extDir, `${name}.umd.js`));
    rawPaths.add(resolve(extDir, `${name}.removed`));
  }
  for (const name of skills) {
    rawPaths.add(resolve(skillsDir, name));
    if (botHome) rawPaths.add(resolve(botHome, "skill", name));
  }
  for (const name of agents) {
    rawPaths.add(resolve(agentsDir, name));
  }

  for (const root of Object.values(runtimeRoots)) {
    if (root) rawPaths.add(resolve(root));
  }

  const packagesDir = inferMonorepoPackagesDir();
  if (packagesDir) {
    for (const scaffold of ["toolScaffold", "nodeScaffold", "extScaffold", "teamScaffold"]) {
      rawPaths.add(resolve(packagesDir, scaffold));
    }
    for (const name of tools) rawPaths.add(resolve(packagesDir, "tools", name));
    for (const name of nodes) rawPaths.add(resolve(packagesDir, "nodes", name));
    for (const name of exts) {
      rawPaths.add(resolve(packagesDir, "ext", name.startsWith("ext-") ? name.slice(4) : name));
    }
    for (const name of skills) rawPaths.add(resolve(packagesDir, "skills", name));
    for (const name of agents) rawPaths.add(resolve(packagesDir, "teams", name));
  }

  const expanded = new Set<string>();
  const addWithMacAlias = (target: string) => {
    expanded.add(target);
    if (process.platform === "darwin") {
      if (/^\/private\/(?:var|tmp)(?:\/|$)/.test(target)) {
        expanded.add(target.slice("/private".length));
      } else if (/^\/(?:var|tmp)(?:\/|$)/.test(target)) {
        expanded.add(`/private${target}`);
      }
    }
  };
  for (const item of rawPaths) {
    addWithMacAlias(item);
    const real = await realpath(item).catch(async () => {
      const parentReal = await realpath(dirname(item)).catch(() => undefined);
      return parentReal ? join(parentReal, basename(item)) : undefined;
    });
    if (real) addWithMacAlias(real);
  }
  return [...expanded];
}
