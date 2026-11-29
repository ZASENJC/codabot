import conf from "conf";
import { mkdirSync, readdirSync, realpathSync, rmSync } from "@coda/file";
import { resolve } from "node:path";
import type { RemoteTeam } from "@/utils/teams";
import type { A2aSettings } from "@/agent/a2a/settings";
import type { desktopUpdateAttempt } from "@coda/contracts/desktop";
import type { MobileLinkConfig } from "@/utils/mobileLink";
import { normalizeNodeMenu, serializeNodeMenu } from "@coda/contracts/nodeMenu";
import type { SavedMcpServer } from "@coda/mcp/client";
import { isSettingsAuthorityExpected, mutateSettingsSync } from "./settingsAuthority";

const dataDirectory = process.env.CODA_DATA_DIR ?? resolve(import.meta.dirname, "../../../../../../data");
mkdirSync(dataDirectory, { recursive: true });
const configDirectory = realpathSync(dataDirectory);
process.env.CODA_DATA_DIR = configDirectory;

const desktopAuthority = isSettingsAuthorityExpected();

const config = new conf<{ settings: Record<string, unknown>; disabledSkills: string[]; mcpServers: SavedMcpServer[]; mcpBundles: Record<string, string>; toolConfigs: Record<string, Record<string, unknown>>; nodeConfigs: Record<string, Record<string, unknown>>; extConfigs: Record<string, Record<string, unknown>>; remoteConnections: Record<string, RemoteTeam>; a2a: A2aSettings; desktopUpdateAttempt: desktopUpdateAttempt; mobileLink: MobileLinkConfig }>({
  cwd: configDirectory,
  configName: "settings",
  configFileMode: 0o600,
  // 桌面端由 Rust `SettingsStore` 独占写盘并经控制通道通知变更；关闭 `conf` 自带 watch，防止文件异常时 `conf._watch()` 直接落盘 `{}`。
  watch: !desktopAuthority,
});

// Tauri 桌面构建上 `settings.json` 的唯一写者是 Rust `SettingsStore`（在 `WriteQueue` 内原子读改写）。
// `conf` 本身不缓存整份存储（每次 `get` 都读盘），因此读继续直接读最新原子落盘的快照；
// 所有写操作（`set`/`delete`/`clear`）均经由 `settingsAuthority` 同步转发给 Rust（且 Rust 拒绝直接改写 `settings`/`audioTranscription`），
// 禁止整份 `store=` 覆盖；写成功后触发本地 `change` 事件以保持 `onDidChange` 监听语义，故障直接报错绝不降级回本地直写。
// Android（不调用 `attachSettingsAuthority`）保持原有本机 `conf` 行为不变。
if (desktopAuthority) {
  const forbiddenTypes = new Set(["function", "symbol"]);
  const checkKeyValue = (key: string, value: unknown) => {
    if (value === undefined) throw new TypeError("Use `delete()` to clear values");
    if (forbiddenTypes.has(typeof value)) {
      throw new TypeError(`Setting a value of type \`${typeof value}\` for key \`${key}\` is not allowed as it's not supported by JSON`);
    }
  };
  const notify = () => { config.events.dispatchEvent(new Event("change")); };

  Reflect.set(config, "set", (key: string | Record<string, unknown>, value?: unknown) => {
    if (typeof key !== "string" && (typeof key !== "object" || key === null)) {
      throw new TypeError(`Expected \`key\` to be of type \`string\` or \`object\`, got ${typeof key}`);
    }
    const entries: Record<string, unknown> = {};
    if (typeof key === "object") {
      for (const [entryKey, entryValue] of Object.entries(key)) {
        checkKeyValue(entryKey, entryValue);
        entries[entryKey] = entryValue;
      }
    } else {
      checkKeyValue(key, value);
      entries[key] = value;
    }
    mutateSettingsSync({ op: "set", entries });
    notify();
  });

  Reflect.set(config, "delete", (key: string) => {
    mutateSettingsSync({ op: "delete", key });
    notify();
  });

  Reflect.set(config, "clear", () => {
    mutateSettingsSync({ op: "clear" });
    notify();
  });

  const storeDescriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(config), "store");
  if (storeDescriptor?.get) {
    Object.defineProperty(config, "store", {
      configurable: true,
      enumerable: storeDescriptor.enumerable,
      get: storeDescriptor.get,
      set() {
        throw Object.assign(new Error("桌面端不允许整份覆盖 settings.json，请按顶层键写入"), { status: 403, code: "FORBIDDEN" });
      },
    });
  }
}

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

// 节点卸载后清理 `settings.general.nodeMenu`：桌面端经 Rust 写队列锁内窄入口完成，避免无锁读改写 `settings`；Android 保持原实现。
export function pruneNodeMenuSettings() {
  if (desktopAuthority) {
    mutateSettingsSync({ op: "cleanNodeMenu" });
    config.events.dispatchEvent(new Event("change"));
    return;
  }
  const settings = config.get("settings", {});
  if (cleanNodeMenuSettings(settings)) config.set("settings", settings);
}

// 工作台开关（设置 → 独立模块）：只管 Work 界面。关闭后界面只剩 Coda，在 Work 中打开工程随之停用；已下载的工作台仍供 Coda 与对外 MCP 在后台操作。缺省为开启。
export function isWorkbenchEnabled() {
  return config.get("settings.workbench.enabled") !== false;
}

// 桌面端由 Rust `SettingsStore::prepareOnStartup()` 在启动首个 sidecar 前完成废弃项清理，这里不再直接改写 `settings`。
if (!desktopAuthority) {
  const settings = config.get("settings", {});
  if (removeLegacySettings(settings)) config.set("settings", settings);
}

export default config;
