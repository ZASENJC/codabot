import { realpath, stat } from "@coda/file";
import { isAbsolute } from "node:path";
import conf from "@/utils/conf";

// 本机最近项目：由本机页面登记，接力页面据此列出并打开本机项目；云端接力只能访问这些项目目录与设备互联共享目录。
export type KnownProject = { directory: string; name: string; projectId?: string; lastOpenedAt: number };
const maxProjects = 200;

export function getKnownProjects(): KnownProject[] {
  const value = conf.get("knownProjects", []) as unknown;
  return Array.isArray(value) ? value as KnownProject[] : [];
}

export async function saveKnownProjects(items: KnownProject[]) {
  const projects: KnownProject[] = [];
  const seen = new Set<string>();
  for (const item of [...items].sort((left, right) => right.lastOpenedAt - left.lastOpenedAt).slice(0, maxProjects)) {
    if (!isAbsolute(item.directory)) continue;
    // 已移动或删除的目录不登记，接力端看不到失效项目。
    const directory = await realpath(item.directory).catch(() => "");
    if (!directory || seen.has(directory) || !(await stat(directory).then(info => info.isDirectory(), () => false))) continue;
    seen.add(directory);
    projects.push({ directory, name: item.name, ...(item.projectId ? { projectId: item.projectId } : {}), lastOpenedAt: item.lastOpenedAt });
  }
  conf.set("knownProjects", projects);
  return projects;
}
