import { join } from "node:path";
import { mkdir, stat } from "@coda/file";
import { botStoreId, defaultCodaName } from "@coda/bot";
import { createAgentConversation, renameAgentSession } from "@/agent";
import { forgetBot, pruneUnusedBotAvatars, readBotRegistry, updateBotRegistry, type BotRegistry } from "@/utils/bot/registry";
import { callNativeBot, isNativeBotManaged } from "@/utils/bot/botAuthority";

const sessionPath = (home: string, file: string) => join(home, ".agent", "sessions", file);
const defaultFile = (registry: BotRegistry) => Object.entries(registry.bots).find(([, meta]) => meta.isDefault)?.[0];
const exists = (path: string) => stat(path).then(() => true, (error: NodeJS.ErrnoException) => {
  if (error.code === "ENOENT") return false;
  throw error;
});

// 默认 Coda：每台设备唯一，首次使用时创建，无法删除（remove 接口拒绝）；默认绑定 @coda/bot 的角色原始设计（defaultCodaPersona）与固定开场推荐（defaultCodaIntro），不重复存进登记，已有设备无需迁移即自动生效。
// 登记里带 isDefault 标记；会话文件被外部删掉时按固定名称与默认设定重建，原登记与分组位置一并清除。
// 常规路径只读登记并查一次会话文件，不写盘；列表每 4 秒轮询一次，不能每次都改写 bots.json。
export async function ensureDefaultBot(home: string) {
  if (isNativeBotManaged()) return callNativeBot<string>("ensureDefaultBot");
  const known = defaultFile(await readBotRegistry(home));
  if (known && await exists(sessionPath(home, known))) {
    await mkdir(join(home, botStoreId(known)), { recursive: true });
    return known;
  }
  return updateBotRegistry(
    home,
    async registry => {
      const current = defaultFile(registry);
      if (current && await exists(sessionPath(home, current))) {
        await mkdir(join(home, botStoreId(current)), { recursive: true });
        return current;
      }
      const { file } = await createAgentConversation(home);
      await renameAgentSession(home, sessionPath(home, file), defaultCodaName);
      await mkdir(join(home, botStoreId(file)), { recursive: true });
      if (current) forgetBot(registry, current);
      registry.bots[file] = { isDefault: true, timers: [] };
      return file;
    },
    registry => pruneUnusedBotAvatars(home, registry),
  );
}
