import conf from "conf";
import { mkdirSync, readdirSync, realpathSync, rmSync } from "@coda/file";
import { resolve } from "node:path";
import type { RemoteTeam } from "@/utils/teams";
import type { A2aSettings } from "@/agent/a2a/settings";
import type { desktopUpdateAttempt } from "@coda/contracts/desktop";
import type { MobileLinkConfig } from "@/utils/mobileLink";
import { normalizeNodeMenu, serializeNodeMenu } from "@coda/contracts/nodeMenu";
import type { SavedMcpServer } from "@coda/mcp/client";

const dataDirectory = process.env.CODA_DATA_DIR ?? resolve(import.meta.dirname, "../../../../../../data");
mkdirSync(dataDirectory, { recursive: true });
const configDirectory = realpathSync(dataDirectory);
process.env.CODA_DATA_DIR = configDirectory;

const config = new conf<{ settings: Record<string, unknown>; disabledSkills: string[]; mcpServers: SavedMcpServer[]; mcpBundles: Record<string, string>; toolConfigs: Record<string, Record<string, unknown>>; nodeConfigs: Record<string, Record<string, unknown>>; extConfigs: Record<string, Record<string, unknown>>; remoteConnections: Record<string, RemoteTeam>; a2a: A2aSettings; desktopUpdateAttempt: desktopUpdateAttempt; mobileLink: MobileLinkConfig }>({
  cwd: configDirectory,
  configName: "settings",
  configFileMode: 0o600,
  watch: true,
});

export function removeLegacySettings(settings: Record<string, unknown>) {
  let changed = false;
  // ACT: 不可逆清理仅覆盖已废弃键和专用供应商目录，不读取或输出其中的凭据。
  for (const [record, key] of [
    [settings, "developerConfirmed"], [settings, "customProviders"], [settings, "mediaProviderConfigs"], [settings, "tide"],
    [settings.general, "systemPrompt"], [settings.stores, "coda.developer"],
  ] as const) {
    if (record && typeof record === "object" && !Array.isArray(record) && Object.hasOwn(record, key)) {
      Reflect.deleteProperty(record, key);
      changed = true;
    }
  }
  rmSync(resolve(configDirectory, "providers"), { recursive: true, force: true });
  return changed;
}

export function cleanNodeMenuSettings(settings: Record<string, unknown>) {
  const general = settings.general;
  if (!general || typeof general !== "object" || Array.isArray(general) || !Object.hasOwn(general, "nodeMenu")) return false;
  const record = general as Record<string, unknown>;
  const installedTypes = new Set<string>();
  try {
    // ACT: 仅扫描已安装文件名；禁用节点保留配置，菜单清理与同步存盘间不插入异步等待。
    for (const file of readdirSync(resolve(configDirectory, "nodes"), { withFileTypes: true })) {
      if (file.isFile() && /^[a-z][a-zA-Z0-9]*\.umd\.js$/.test(file.name)) installedTypes.add(`remote-${file.name.slice(0, -7)}`);
    }
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  const nodeMenu = serializeNodeMenu(normalizeNodeMenu(record.nodeMenu), installedTypes);
  if (!nodeMenu.length) {
    delete record.nodeMenu;
    return true;
  }
  if (JSON.stringify(record.nodeMenu) === JSON.stringify(nodeMenu)) return false;
  record.nodeMenu = nodeMenu;
  return true;
}

// 工作台开关（设置 → 独立模块）：只管 Work 界面。关闭后界面只剩 Coda，在 Work 中打开工程随之停用；已下载的工作台仍供 Coda 与对外 MCP 在后台操作。缺省为开启。
export function isWorkbenchEnabled() {
  return config.get("settings.workbench.enabled") !== false;
}

const settings = config.get("settings", {});
if (removeLegacySettings(settings)) config.set("settings", settings);

export default config;
