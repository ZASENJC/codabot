import { join } from "node:path";
import { stat } from "@coda/file";
import { defaultCodaIntro, defaultCodaName } from "@coda/bot";
import { createAgentConversation, renameAgentSession } from "@/agent";
import { forgetBot, readBotRegistry, updateBotRegistry, type BotRegistry } from "@/utils/bot/registry";

const sessionPath = (home: string, file: string) => join(home, ".agent", "sessions", file);
const defaultFile = (registry: BotRegistry) => Object.entries(registry.bots).find(([, meta]) => meta.isDefault)?.[0];
const exists = (path: string) => stat(path).then(() => true, (error: NodeJS.ErrnoException) => {
  if (error.code === "ENOENT") return false;
  throw error;
});

// 默认 Coda：每台设备唯一，首次使用时创建并预置开场白，无法删除（remove 接口拒绝）。
// 登记里带 isDefault 标记；会话文件被外部删掉时按固定名称与开场白重建，原登记与分组位置一并清除。
// 常规路径只读登记并查一次会话文件，不写盘；列表每 4 秒轮询一次，不能每次都改写 bots.json。
export async function ensureDefaultBot(home: string) {
  const known = defaultFile(await readBotRegistry(home));
  if (known && await exists(sessionPath(home, known))) return known;
  return updateBotRegistry(home, async registry => {
    const current = defaultFile(registry);
    if (current && await exists(sessionPath(home, current))) return current;
    const { file } = await createAgentConversation(home);
    await renameAgentSession(home, sessionPath(home, file), defaultCodaName);
    if (current) forgetBot(registry, current);
    registry.bots[file] = { isDefault: true, intro: defaultCodaIntro, timers: [] };
    return file;
  });
}
