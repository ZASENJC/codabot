import { t } from "@/lib/i18n";
import { existsSync, mkdir, readFile, realpath, realpathSync, stat } from "@coda/file";
import { basename, dirname, join, relative, sep } from "node:path";
import { loadSkills } from "@earendil-works/pi-coding-agent";
import { parseFrontmatter } from "@/utils/skills/catalog";
import type { SkillContext, SkillLocation, SkillScope } from "@coda/tools-scaffold/runtime";
import conf from "@/utils/conf";
import { assertNotBuiltinPlugin, isKnownBuiltinPlugin } from "@/utils/plugins/builtins";
import { directory, isEnabled } from "@/utils/skills/files";
import { isWithin, lockWorkspaceFiles, resolveWorkspacePath, writeWorkspaceFile } from "@/utils/workspace/files";

export function loadAgentSkills(cwd: string, scope?: SkillScope) {
  if (scope !== undefined && scope !== "workspace" && scope !== "global") throw new Error("技能范围无效");
  const agentDir = join(cwd, ".agent");
  const wsSkillDir = join(cwd, "skill");
  const globalRoot = directory();

  const wsLoaded = scope !== "global" && existsSync(wsSkillDir)
    ? loadSkills({ cwd, agentDir, includeDefaults: false, skillPaths: [wsSkillDir] })
    : { skills: [], diagnostics: [] };
  const workspaceRoot = scope !== "global" ? (() => { try { return realpathSync(cwd); } catch { return undefined; } })() : undefined;
  const wsFiltered = wsLoaded.skills.filter(skill => {
    if (isKnownBuiltinPlugin("skill", skill.name)) return false;
    if (!workspaceRoot) return false;
    try { return isWithin(workspaceRoot, realpathSync(skill.filePath)); }
    catch { return false; }
  });

  const globalLoaded = scope !== "workspace" && existsSync(globalRoot)
    ? loadSkills({ cwd, agentDir, includeDefaults: false, skillPaths: [globalRoot] })
    : { skills: [], diagnostics: [] };
  const globalFiltered = globalLoaded.skills.filter(skill => isEnabled(skill.name));

  // 自定义技能保持工作区优先；系统内置技能不会被工作区同名文件覆盖或屏蔽。
  const seen = new Set<string>();
  const merged = [];
  for (const skill of [...wsFiltered, ...globalFiltered]) {
    if (seen.has(skill.name)) continue;
    seen.add(skill.name);
    merged.push(skill);
  }
  return {
    skills: merged,
    diagnostics: [...wsLoaded.diagnostics, ...globalLoaded.diagnostics],
  };
}

export function createSkillContext(cwd: string): SkillContext {
  const skillScope = (filePath: string): SkillScope => isWithin(join(cwd, "skill"), filePath) ? "workspace" : "global";

  async function locate(request: SkillLocation, create = false) {
    const scope = create ? request.scope ?? "workspace" : request.scope;
    const skill = loadAgentSkills(cwd, scope).skills.find(skill => skill.name === request.name);
    if (!skill && !create) throw new Error(t`技能不存在：${request.name}`);
    if (!skill && (request.name.length > 64 || !/^[a-z][a-zA-Z0-9]*$/.test(request.name))) throw new Error("新技能名称必须为不超过 64 字符的小驼峰");
    const targetScope = scope ?? skillScope(skill!.filePath);
    const root = await realpath(targetScope === "workspace" ? cwd : dirname(conf.path));
    const { path: scopeDirectory } = await resolveWorkspacePath(root, targetScope === "workspace" ? "skill" : "skills", true);
    const baseDirectory = skill?.baseDir ?? join(scopeDirectory, request.name);
    if (!isWithin(scopeDirectory, baseDirectory)) throw new Error("技能目录超出指定范围");
    const { path: skillDirectory } = await resolveWorkspacePath(scopeDirectory, relative(scopeDirectory, baseDirectory), true);
    const path = request.path ?? (skill ? basename(skill.filePath) : "SKILL.md");
    const { path: target } = await resolveWorkspacePath(skillDirectory, path, true);
    const filePath = relative(skillDirectory, target).split(sep).join("/");
    if (!skill && filePath !== "SKILL.md") throw new Error("请先创建技能的 SKILL.md，再添加参考资料");
    return { name: request.name, scope: targetScope, path: filePath, target, manifest: basename(target).toLowerCase() === "skill.md" || target === skill?.filePath };
  }

  async function write(request: SkillLocation & { content: string }, create: boolean, signal?: AbortSignal) {
    signal?.throwIfAborted();
    await assertNotBuiltinPlugin("skill", request.name, "修改或同名覆盖");
    const { target, manifest, ...document } = await locate(request, create);
    if (manifest) {
      const { frontmatter } = parseFrontmatter(request.content);
      if (frontmatter.name !== request.name || typeof frontmatter.description !== "string" || !frontmatter.description.trim()) {
        throw new Error("SKILL.md 必须包含匹配的 name 和非空 description");
      }
    }
    const release = lockWorkspaceFiles([target]);
    try {
      if (!create && !(await stat(target)).isFile()) throw new Error("只能修改已有的普通文件");
      signal?.throwIfAborted();
      if (create) await mkdir(dirname(target), { recursive: true });
      signal?.throwIfAborted();
      await writeWorkspaceFile(target, request.content, create);
      return document;
    } finally { release(); }
  }

  return {
    list: scope => loadAgentSkills(cwd, scope).skills.map(({ name, description, filePath, disableModelInvocation }) => ({
      name, description, filePath, disableModelInvocation, scope: skillScope(filePath),
    })),
    async read(request, signal) {
      signal?.throwIfAborted();
      const { target, manifest, ...document } = await locate(request);
      if (!(await stat(target)).isFile()) throw new Error("只能读取普通文件");
      return { ...document, content: await readFile(target, { encoding: "utf8", signal }) };
    },
    create: (request, signal) => write(request, true, signal),
    update: (request, signal) => write(request, false, signal),
  };
}
