import { readdir, readFile, realpath, statSync, type Dirent } from "@coda/file";
import ignore from "ignore";
import { basename, dirname, join, relative, sep } from "node:path";
import { parse } from "yaml";

export function parseFrontmatter(content: string): { frontmatter: Record<string, unknown>; body: string } {
  const text = content.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
  const end = text.startsWith("---") ? text.indexOf("\n---", 3) : -1;
  if (end < 0) return { frontmatter: {}, body: text };
  return { frontmatter: parse(text.slice(4, end)) ?? {}, body: text.slice(end + 4).trim() };
}

type ListedSkill = { name: string; description: string; filePath: string; baseDir: string; frontmatter: Record<string, unknown> };

// 管理介面、MCP 與匯出共用同一個已安裝技能目錄；讀取正文與修改仍走 files.ts 的路徑檢查。
export async function loadSkillsFromDir(root: string): Promise<ListedSkill[]> {
  const skills: ListedSkill[] = [];
  const matcher = ignore();
  const ancestors = new Set<string>();

  async function load(filePath: string) {
    try {
      const { frontmatter } = parseFrontmatter(await readFile(filePath, "utf8"));
      const { name, description } = frontmatter;
      if (typeof description !== "string" || !description.trim()) return;
      const baseDir = dirname(filePath);
      skills.push({ name: typeof name === "string" && name || basename(baseDir), description, filePath, baseDir, frontmatter });
    } catch { /* 與舊目錄一致：略過不可讀或 YAML 損壞的檔案。 */ }
  }

  async function walk(dir: string) {
    let actual: string;
    try { actual = await realpath(dir); }
    catch { return; }
    if (ancestors.has(actual)) return;
    ancestors.add(actual);
    try {
      const entries = await readdir(dir, { withFileTypes: true });
      const prefix = dir === root ? "" : `${relative(root, dir).split(sep).join("/")}/`;
      function kind(entry: Dirent) {
        if (!entry.isSymbolicLink()) return entry;
        try { return statSync(join(dir, entry.name)); }
        catch { /* 懸空連結不列入目錄。 */ }
      }
      for (const name of [".gitignore", ".ignore", ".fdignore"]) {
        const ruleFile = join(dir, name);
        try {
          if (!statSync(ruleFile, { throwIfNoEntry: false })?.isFile()) continue;
          const lines = (await readFile(ruleFile, "utf8")).split(/\r?\n/);
          matcher.add(lines.filter(line => line.trim() && !line.trim().startsWith("#")).map(line => {
            const negated = line.startsWith("!");
            const pattern = line.replace(/^(?:!|\\(?=!))/, "").replace(/^\//, "");
            return `${negated ? "!" : ""}${prefix}${pattern}`;
          }));
        } catch { /* 不可讀的排除規則不影響其餘目錄。 */ }
      }
      const manifest = entries.find(entry => entry.name === "SKILL.md");
      if (manifest && kind(manifest)?.isFile() && !matcher.ignores(`${prefix}SKILL.md`)) {
        await load(join(dir, manifest.name));
        return;
      }
      for (const entry of entries) {
        if (entry.name.startsWith(".") || entry.name === "node_modules") continue;
        const info = kind(entry);
        const child = join(dir, entry.name);
        if (info?.isDirectory()) {
          if (!matcher.ignores(`${prefix}${entry.name}/`)) await walk(child);
        } else if (dir === root && info?.isFile() && entry.name.endsWith(".md") && !matcher.ignores(entry.name)) {
          await load(child);
        }
      }
    } catch { /* 已移除或不可讀的子目錄不影響其他技能。 */ }
    finally { ancestors.delete(actual); }
  }

  await walk(root);
  return skills;
}
