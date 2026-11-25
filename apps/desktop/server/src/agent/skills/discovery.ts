import { readdirSync, readFileSync, realpathSync, statSync, type Dirent } from "@coda/file";
import { isWithin } from "@coda/server-kit/files";
import ignore from "ignore";
import { basename, dirname, join, relative, resolve, sep } from "node:path";
import { parseFrontmatter } from "@/utils/skills/catalog";

export type AgentSkill = {
  name: string;
  description: string;
  filePath: string;
  baseDir: string;
  disableModelInvocation: boolean;
  sourceInfo: { path: string; source: "local"; scope: "temporary"; origin: "top-level"; baseDir: string };
};

type SkillDiagnostic = {
  type: "warning" | "collision";
  path: string;
  message: string;
  collision?: { resourceType: "skill"; name: string; winnerPath: string; loserPath: string };
};

function realPath(path: string) {
  try { return realpathSync(path); }
  catch { return undefined; }
}

function entryKind(dir: string, entry: Dirent) {
  if (!entry.isSymbolicLink()) return entry;
  try { return statSync(join(dir, entry.name)); }
  catch { return undefined; } // 悬空链接不参与发现。
}

function readSkill(filePath: string, actualPath: string, diagnostics: SkillDiagnostic[]): AgentSkill | undefined {
  const declared = basename(filePath) === "SKILL.md";
  const warn = (message: string) => diagnostics.push({ type: "warning", path: filePath, message });
  let content: string;
  try { content = readFileSync(actualPath, "utf8"); }
  catch (error) { warn(error instanceof Error ? error.message : "failed to read skill file"); return; }
  let frontmatter: Record<string, unknown>;
  try { ({ frontmatter } = parseFrontmatter(content)); }
  catch (error) {
    if (declared) warn(error instanceof Error ? error.message : "failed to parse skill file");
    return;
  }
  const description = frontmatter.description;
  const hasDescription = typeof description === "string" && !!description.trim();
  if (!declared && !hasDescription) return;
  if (!hasDescription) warn("description is required");
  else if (description.length > 1024) warn(`description exceeds 1024 characters (${description.length})`);
  const baseDir = dirname(filePath);
  const name = typeof frontmatter.name === "string" && frontmatter.name || basename(baseDir);
  if (name.length > 64) warn(`name exceeds 64 characters (${name.length})`);
  if (!/^[a-z0-9-]+$/.test(name)) warn("name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)");
  if (name.startsWith("-") || name.endsWith("-")) warn("name must not start or end with a hyphen");
  if (name.includes("--")) warn("name must not contain consecutive hyphens");
  if (!hasDescription) return;
  return {
    name, description, filePath, baseDir,
    disableModelInvocation: frontmatter["disable-model-invocation"] === true,
    sourceInfo: { path: filePath, source: "local", scope: "temporary", origin: "top-level", baseDir },
  };
}

// 工具的 list 和会话提示词同步读取技能。只扫描调用方指定的目录，不发现默认配置。
export function loadSkillsFromDir(directory: string, workspace?: string) {
  const root = resolve(directory);
  const workspaceRoot = workspace && realPath(workspace);
  const allowed = (path: string) => workspace === undefined || !!workspaceRoot && isWithin(workspaceRoot, path);
  const skills = new Map<string, AgentSkill>();
  const diagnostics: SkillDiagnostic[] = [];
  const collisions: SkillDiagnostic[] = [];
  const files = new Set<string>();
  const ancestors = new Set<string>();
  const matcher = ignore();

  function load(filePath: string) {
    const actual = realPath(filePath);
    if (!actual || !allowed(actual)) return;
    const skill = readSkill(filePath, actual, diagnostics);
    if (!skill) return;
    const key = process.platform === "win32" ? actual.toLowerCase() : actual;
    if (files.has(key)) return;
    const winner = skills.get(skill.name);
    if (winner) {
      collisions.push({
        type: "collision", message: `name "${skill.name}" collision`, path: filePath,
        collision: { resourceType: "skill", name: skill.name, winnerPath: winner.filePath, loserPath: filePath },
      });
      return;
    }
    skills.set(skill.name, skill);
    files.add(key);
  }

  function walk(dir: string) {
    const actual = realPath(dir);
    if (!actual || !allowed(actual) || ancestors.has(actual)) return;
    const prefix = dir === root ? "" : `${relative(root, dir).split(sep).join("/")}/`;
    let entries: Dirent[];
    try { entries = readdirSync(actual, { withFileTypes: true }); }
    catch (error) {
      if (dir === root && (error as NodeJS.ErrnoException).code === "ENOTDIR") {
        diagnostics.push({ type: "warning", path: root, message: "skill path is not a markdown file" });
      }
      return;
    }
    for (const name of [".gitignore", ".ignore", ".fdignore"]) {
      const path = join(dir, name);
      const target = realPath(path);
      if (!target || !allowed(target)) continue;
      try {
        if (!statSync(target).isFile()) continue;
        const lines = readFileSync(target, "utf8").split(/\r?\n/);
        matcher.add(lines.filter(line => line.trim() && !line.trim().startsWith("#")).map(line => {
          const pattern = line.replace(/^(?:!|\\(?=!))/, "").replace(/^\//, "");
          return `${line.startsWith("!") ? "!" : ""}${prefix}${pattern}`;
        }));
      } catch { /* 不可读的忽略规则不影响其余技能。 */ }
    }
    const manifest = entries.find(entry => entry.name === "SKILL.md");
    if (manifest && entryKind(dir, manifest)?.isFile() && !matcher.ignores(`${prefix}SKILL.md`)) {
      load(join(dir, manifest.name));
      return;
    }
    ancestors.add(actual);
    for (const entry of entries) {
      if (entry.name.startsWith(".") || entry.name === "node_modules") continue;
      const kind = entryKind(dir, entry);
      const child = join(dir, entry.name);
      if (kind?.isDirectory()) {
        if (!matcher.ignores(`${prefix}${entry.name}/`)) walk(child);
      } else if (dir === root && kind?.isFile() && entry.name.endsWith(".md") && !matcher.ignores(entry.name)) {
        load(child);
      }
    }
    ancestors.delete(actual);
  }

  walk(root);
  return { skills: [...skills.values()], diagnostics: [...diagnostics, ...collisions] };
}
