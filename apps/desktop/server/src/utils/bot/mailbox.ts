import { join } from "node:path";
import { existsSync, stat } from "@coda/file";
import { openHistory } from "@/agent/kernel/history";
import { getActiveAgentSession } from "@/agent/runtime/sessions";
import { getRuntimePlatform } from "@/lib/platform";
import { assertToolActive, getToolLifecycleSignal, loadTool, toolDataDirectory, toolsDirectory } from "@/utils/plugins/tools";
import { withWorkspaceFileLock } from "@/utils/workspace/files";
import { readBotRegistry } from "./registry";
import { isNativePluginsManaged } from "./botAuthority";

async function syncMailbox(home: string, file: string, abort: AbortSignal) {
  const meta = (await readBotRegistry(home)).bots[file];
  if (!getRuntimePlatform().local || !meta?.isDefault || meta.members) throw Object.assign(new Error("邮箱仅供本机主 Coda 私聊使用"), { status: 403 });
  const path = join(home, ".agent", "sessions", file);
  if (!(await stat(path)).isFile()) throw new Error("主 Coda 会话不存在");
  const lifecycle = getToolLifecycleSignal("mailbox");
  await assertToolActive("mailbox", lifecycle);
  const signal = AbortSignal.any([lifecycle, abort]);
  const { plugin } = await loadTool("mailbox");
  if (!plugin.manage) throw new Error("邮箱插件不可用");
  return plugin.manage("sync", {}, {
    mainMailbox: { file, deliver: async (mailId, label, suffix) => {
      signal.throwIfAborted();
      if (getActiveAgentSession(path)) throw Object.assign(new Error("主 Coda 会话正在回复"), { code: "EBUSY" });
      await withWorkspaceFileLock([path], () => {
        if (!existsSync(path)) throw new Error("主 Coda 会话不存在");
        const history = openHistory(home, path);
        if (!history.getEntries().some(entry => entry.type === "custom" && entry.customType === "codaNotice" && (entry.data as { mailId?: string })?.mailId === mailId)) {
          history.appendCustomEntry("codaNotice", { mailId, label: label.slice(0, 120), suffix: suffix.slice(0, 120) });
        }
      });
    } },
    config: {}, dataDirectory: await toolDataDirectory("mailbox"), signal,
    async saveConfig() { throw new Error("邮箱授权仅保存在本机私有目录"); },
  });
}

let nextPoll = 0;
let polling: AbortController | undefined;
export function pollMailbox(home: string, file?: string) {
  if (isNativePluginsManaged()) return;
  if (!file || !getRuntimePlatform().local || polling || Date.now() < nextPoll) return;
  nextPoll = Date.now() + 5 * 60000;
  if (!existsSync(join(toolsDirectory, "mailbox.tool.js")) || existsSync(join(toolsDirectory, "mailbox.disabled"))) return;
  const controller = polling = new AbortController();
  void syncMailbox(home, file, controller.signal).catch(error => {
    if (error.code === "EBUSY") nextPoll = 0;
    else if (!controller.signal.aborted) console.error("邮箱提醒检查失败", error instanceof Error ? error.name : "Error");
  }).finally(() => { if (polling === controller) polling = undefined; });
}
export function stopMailboxPolling() {
  polling?.abort();
  nextPoll = 0;
}
