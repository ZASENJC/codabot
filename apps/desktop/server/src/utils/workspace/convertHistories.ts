import { isAbsolute, join, relative } from "node:path";
import { lstat, readdir, realpath } from "@coda/file";
import { convertHistoryFile } from "@/agent/kernel/historyStorage";
import { botHomeDirectory } from "@/utils/workspace";
import { readBotRegistry } from "@/utils/bot/registry";
import { getCloudRelayConfig } from "@/utils/mobileLink/cloudRelay";
import { getMobileLinkConfig } from "@/utils/mobileLink";
import { getKnownProjects } from "./projects";
import { withWorkspaceFileLock } from "./locks";
import { assertLease } from "./lease";
import { pendingHistory, recoverPending } from "@/agent/kernel/pendingHistory";

type Status = "converted" | "current" | "readonly" | "conflict" | "failed";
type Item = { workspace: string; file: string; status: Status; reason?: string };
let converting = false;

function failure(workspace: string, file: string, cause: unknown): Item {
  const error = cause as NodeJS.ErrnoException & { reason?: string; status?: number };
  if (error.code === "HISTORY_READONLY") return { workspace, file, status: "readonly", reason: error.reason };
  if (["EBUSY", "ESTALE", "EEXIST"].includes(error.code ?? "") || error.status === 409) {
    return { workspace, file, status: "conflict", reason: "会话正在使用或版本已变化" };
  }
  return { workspace, file, status: "failed", reason: error.code || "无法读取或保存会话" };
}

async function scan(workspace: string, subdir: string, items: Item[], bot: boolean) {
  const dir = join(workspace, ".agent", "sessions", subdir);
  try {
    if (!(await lstat(dir)).isDirectory() || relative(dir, await realpath(dir))) throw new Error("会话目录不能经由链接");
    for (const entry of await readdir(dir, { withFileTypes: true })) {
      const file = subdir ? `${subdir}/${entry.name}` : entry.name;
      if (bot && entry.isDirectory() && (!subdir && ["devices", "groups", "qq"].includes(entry.name)
        || ["groups", "qq"].includes(subdir) && /^[\w-]+$/.test(entry.name))) {
        await scan(workspace, file, items, bot);
        continue;
      }
      if (!/^[\w-]+\.jsonl$/.test(entry.name)) continue;
      const path = join(dir, entry.name);
      try {
        const { converted } = await withWorkspaceFileLock([path], async () => {
          await assertLease(workspace, undefined);
          const journal = pendingHistory(path);
          if (journal) recoverPending(workspace, path, journal);
          return convertHistoryFile(workspace, path);
        });
        items.push({ workspace, file, status: converted ? "converted" : "current" });
      } catch (error) { items.push(failure(workspace, file, error)); }
    }
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") items.push(failure(workspace, subdir || ".agent/sessions", error));
  }
}

// 不从请求或历史头取路径。工程、主工作区、Bot 绑定的工作区均来自服务端登记。
export async function convertKnownHistories(): Promise<{ items: Item[] }> {
  if (converting) throw Object.assign(new Error("会话转换正在进行"), { status: 409, code: "EBUSY" });
  converting = true;
  try {
    const items: Item[] = [];
    const home = botHomeDirectory();
    const roots = new Set([home, ...getKnownProjects().map(item => item.directory), getCloudRelayConfig().primaryDirectory,
      ...getMobileLinkConfig().directories]);
    try {
      const registry = await readBotRegistry(home);
      for (const bot of Object.values(registry.bots)) if (bot.workspace) roots.add(bot.workspace);
    } catch (error) { items.push(failure(home, "bots.json", error)); }
    const seen = new Set<string>();
    for (const root of roots) {
      if (!root || !isAbsolute(root)) continue;
      try {
        const workspace = await realpath(root);
        if (seen.has(workspace)) continue;
        seen.add(workspace);
        await scan(workspace, "", items, root === home);
      } catch (error) {
        if (root !== home || (error as NodeJS.ErrnoException).code !== "ENOENT") items.push(failure(root, ".agent/sessions", error));
      }
    }
    return { items };
  } finally { converting = false; }
}
