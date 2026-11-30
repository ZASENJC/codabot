import { createInterface } from "node:readline";
import { homedir } from "node:os";
import { isAbsolute, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { accessSync, constants, existsSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { attachHostControl } from "@coda/host/control";
import { attachAccountVaultAuthority } from "@coda/server/desktopAccountVault";
import { attachFileQueueAuthority } from "@coda/server/fileQueue";
import { attachSettingsAuthority } from "@coda/server/settingsAuthority";
import { attachLanTlsAuthority } from "@coda/server/lanTls";
import { setRuntimeHost } from "@coda/server/platform";
import { attachPluginHostBridges } from "@coda/server/pluginHostBridges";
import { attachProviderVaultAuthority } from "@coda/server/providerVault";
import { attachWorkspaceLeaseControl } from "@coda/server/workspaceLease";
import { t } from "@coda/server-kit/i18n";
import { nativeRoutes } from "./nativeRoutes";
import { clipboardPipe } from "./clipboard";
import { parseProtocolUrl } from "./protocol";
import saveFile, { selectSaveFile } from "./saveFile";
import { bindApplyResponse, updaterPipe } from "./updater";
import type { DesktopProtocolRequest, DesktopRuntime } from "@coda/contracts/desktop";
import type createDesktopConnection from "./connection";

const fromSource = import.meta.path.endsWith(".ts");
const install = process.argv[2];
if (!install || !isAbsolute(install)) throw new Error("缺少桌面安裝目錄");
const assets = fromSource ? resolve(install, "build") : import.meta.dir;
let data = process.env.CODA_DATA_DIR;
if (!data) {
  data = resolve(install, "data");
  if (process.platform === "linux") {
    try { accessSync(existsSync(data) ? data : install, constants.W_OK); }
    catch { data = resolve(process.env.XDG_DATA_HOME || resolve(homedir(), ".local/share"), "coda-bot/data"); }
  }
}
process.env.CODA_DATA_DIR = data;
if (process.platform === "win32") process.env.CODA_BOT_HOME ??= resolve(data, "coda");
if (!fromSource && (process.platform === "win32" || process.env.CODA_TAURI_SHELL_GROUPS)) {
  process.env.CODA_SHELL_JOB = resolve(assets, process.platform === "win32" ? "shellJob.exe" : "shellJob");
}
process.env.CODA_LYRICS_ROOT = fromSource ? resolve(install, "packages/music/assets/lyrics") : resolve(assets, "lyrics");
process.env.CODA_SIFENG_ENABLED ??= "1";
process.env.CODA_MAIL_OUTLOOK_CLIENT_ID ??= process.env.codaMailOutlookClientId ?? "";
process.env.CODA_MAIL_GMAIL_CLIENT_ID ??= process.env.codaMailGmailClientId ?? "";
process.env.CODA_MAIL_GMAIL_CLIENT_SECRET ??= process.env.codaMailGmailClientSecret ?? "";
setRuntimeHost("desktop");

const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
const messages = input[Symbol.asyncIterator]();
const boot = await messages.next();
if (boot.done) process.exit(1);
const {
  type,
  key,
  pluginHost,
  workspaceLease,
  fileQueue,
  providerVault,
  accountVault,
  relayAgent,
  lanTls,
  nativeLink,
  nativeMedia,
  nativeBot,
  nativePlugins,
  providerProxyUrl,
  providerProxyToken,
  internalAuthToken,
  relayControlToken,
  gatewayPort,
  legacyTool,
} = JSON.parse(boot.value);
// 桌面外壳在私有启动握手中交付本代工具桥标识。
const legacyToolGeneration = typeof legacyTool === "string"
  && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(legacyTool) ? legacyTool : undefined;
if (
  type !== "boot"
  || typeof key !== "string"
  || !/^[0-9a-f-]{36}$/.test(key)
  || !legacyToolGeneration
  || workspaceLease !== 1
  || fileQueue !== 1
  || providerVault !== 1
  || (accountVault !== undefined && accountVault !== 0 && accountVault !== 1)
  || (relayAgent !== undefined && relayAgent !== 0 && relayAgent !== 1)
  || (lanTls !== 0 && lanTls !== 1)
  || (nativeLink !== undefined && nativeLink !== 0 && nativeLink !== 1)
  || (nativeMedia !== undefined && nativeMedia !== 0 && nativeMedia !== 1)
  || (nativeBot !== undefined && nativeBot !== 0 && nativeBot !== 1)
  || (nativePlugins !== undefined && nativePlugins !== 0 && nativePlugins !== 1)
  || typeof providerProxyUrl !== "string"
  || typeof providerProxyToken !== "string"
  || typeof internalAuthToken !== "string" || internalAuthToken.length < 32
  || typeof relayControlToken !== "string" || relayControlToken.length < 32
  || (fromSource && (!Number.isInteger(gatewayPort) || gatewayPort < 1 || gatewayPort > 65535))
) {
  throw new Error("桌面啟動握手無效");
}
const accountVaultEnabled = accountVault === 1;
const relayAgentEnabled = relayAgent === 1;
const lanTlsEnabled = lanTls === 1;
const nativeLinkEnabled = nativeLink === 1;
const nativeMediaEnabled = nativeMedia === 1;
const nativeBotEnabled = nativeBot === 1;
const nativePluginsEnabled = nativePlugins === 1;
const send = (message: object) => process.stdout.write(`${key} ${JSON.stringify(message)}\n`);
const control = pluginHost === 1 ? attachHostControl(send) : undefined;
const bridges = pluginHost === 1 ? attachPluginHostBridges(send) : undefined;
const leaseControl = attachWorkspaceLeaseControl(send);
const fileQueueControl = attachFileQueueAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken });
const settingsControl = attachSettingsAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken });
const providerVaultControl = attachProviderVaultAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken });
const accountVaultControl = accountVaultEnabled
  ? attachAccountVaultAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken, relayAgent: relayAgentEnabled })
  : undefined;
const lanTlsControl = lanTlsEnabled
  ? attachLanTlsAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken })
  : undefined;
const updates = updaterPipe(send);
const clipboard = clipboardPipe(send);

let closing = false;
let reportingReady = false;
let legacyToolBridge: { receive(command: unknown): boolean; close(): void } | undefined;
let connection: Awaited<ReturnType<typeof createDesktopConnection>> | undefined;
let cleanup: (() => Promise<void>) | undefined;
const pending = new Map<string, DesktopProtocolRequest>();
function dispatch(request: DesktopProtocolRequest) {
  const { action, ...detail } = request;
  send({ type: "dispatch", action, detail });
}
function openUrl(url: string) {
  const request = parseProtocolUrl(url);
  if (reportingReady) { dispatch(request); return; }
  const identity = JSON.stringify(request);
  if (!pending.has(identity) && pending.size >= 20) throw new Error("待處理的桌面連結過多");
  pending.set(identity, request);
}
void (async () => {
  try {
    for await (const line of messages) {
      const command = JSON.parse(line);
      if (legacyToolBridge?.receive(command)) continue;
      // 挂接前（应用尚未创建）收到的工具桥帧直接丢弃。
      if (command?.type === "legacyTool") continue;
      if (command.type === "ping" && (typeof command.id === "number" || typeof command.id === "string")) {
        send({ type: "pong", id: command.id });
        continue;
      }
      updates.receive(command);
      if (bridges?.receive(command)) {
        continue;
      }
      if (command.type === "pluginHost") {
        control?.receive(command);
        continue;
      }
      if (command.type === "workspaceLease") {
        leaseControl.receive(command);
        continue;
      }
      if (command.type === "clipboard") {
        clipboard.receive(command);
        continue;
      }
      if (command.type === "loading") reportingReady = false;
      if (command.type === "protocol" && typeof command.url === "string") {
        try { openUrl(command.url); } catch { console.error("無效的 Coda 協議連結"); }
      }
    }
  } finally {
    closing = true;
    legacyToolBridge?.close();
    bridges?.close();
    control?.close();
    leaseControl.close();
    fileQueueControl.close();
    settingsControl.close();
    providerVaultControl.close();
    accountVaultControl?.close();
    lanTlsControl?.close();
    updates.close();
    clipboard.close();
    if (!cleanup) process.exit(1);
    try { await cleanup(); } catch { console.error("桌面服務未完成收尾"); process.exit(1); }
    process.exit(0);
  }
})();

const info = fromSource ? {
  identifier: "local.coda.desktop.dev", version: process.env.appVersion, channel: "dev", hash: "dev", baseUrl: "", updateTrack: "tauri",
} : await file(resolve(assets, "../version.json")).json();
if (typeof info.hash !== "string" || !info.hash || typeof info.version !== "string" || !info.version) {
  throw new Error("缺少桌面建置識別");
}
const { createApp } = await import("@coda/server/app");
if (nativeLinkEnabled) {
  const { setNativeLinkManaged } = await import("@coda/server/mobileLink");
  setNativeLinkManaged(true);
}
if (nativeMediaEnabled) {
  const { attachNativeMediaAuthority } = await import("@coda/server/mediaAuthority");
  attachNativeMediaAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken });
}
{
  const { attachNativeA2aAuthority } = await import("@coda/server/a2aAuthority");
  attachNativeA2aAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken });
}
if (nativeBotEnabled || nativePluginsEnabled) {
  const { attachNativeBotAuthority, attachNativePluginsAuthority } = await import("@coda/server/botAuthority");
  if (nativeBotEnabled) {
    attachNativeBotAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken });
  }
  if (nativePluginsEnabled) {
    attachNativePluginsAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken });
  }
}
const app = await createApp({
  nativeRoutes: nativeRoutes(providerProxyUrl, providerProxyToken, relayControlToken),
  dataDirectory: data, appVersion: info.version, pluginRevision: info.hash, webRoot: resolve(assets, "web"),
  toolsRoot: resolve(assets, "tools"), nodesRoot: resolve(assets, "nodes"), extRoot: resolve(assets, "ext"),
  skillsRoot: fromSource ? resolve(install, "packages/skills") : resolve(assets, "skills"),
  agentsRoot: resolve(assets, "agents"), modulesRoot: resolve(assets, "modules"),
});
// 工具依赖应用配置，须在 createApp 之后挂接；通道已关闭时不再挂接。
if (legacyToolGeneration && !closing) {
  const { attachLegacyToolBridge } = await import("@coda/server/legacyToolBridge");
  if (!closing) legacyToolBridge = attachLegacyToolBridge(send, legacyToolGeneration);
}
const { startBotScheduler, stopBotScheduler } = await import("@coda/server/bot");
const { browserRuntime } = await import("@coda/server/browser");
browserRuntime.useManagedProcesses();
// 开发期开关：N3-C 原生注册直接由 Rust 提供对外 `/mcp` 与页面控制，不再启动 Bun 工具来源；
// 仅开 N3-B 时仍经 `attachNativeMcp` 提供 Bun 工具来源。须在连接层启动 MCP 之前登记。
const nativeRegistry = fromSource && process.env.CODA_N3_NATIVE_REGISTRY === "1";
if (nativeRegistry) {
  const { attachNativePageControlAuthority } = await import("@coda/server/pageControlAuthority");
  attachNativePageControlAuthority({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken });
}
const nativeMcp = nativeRegistry
  ? (await import("@coda/server/nativeMcp")).attachNativeMcpListenerOnly({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken })
  : fromSource && process.env.CODA_N3_NATIVE_MCP === "1"
    ? await (await import("@coda/server/nativeMcp")).attachNativeMcp({ proxyUrl: providerProxyUrl, proxyToken: providerProxyToken })
    : undefined;
const { default: connect } = await import("./connection");
const navigate = (port: number, remote: boolean) => {
  reportingReady = false;
  send({ type: "navigate", port, remote, open: t`打开 Coda Bot`, quit: t`退出 Coda Bot` });
};
// 开发中间件按运行时文件 URL 加载，发布 sidecar 不打包 Vite 或开发机路径。
const frontendModule: typeof import("../../web/desktopDev") | undefined = fromSource
  ? await import(pathToFileURL(resolve(install, "apps/desktop/web/desktopDev.ts")).href) : undefined;
const frontend = await frontendModule?.createDesktopFrontend(gatewayPort);
const mcpEntry = fromSource ? resolve(install, "packages/mcp/src/stdio.ts") : resolve(assets, "mcp/stdio.js");
connection = await connect(app, data, mcpEntry, navigate, error => {
  console.error("設備連線切換失敗", error);
  process.exit(1);
}, bindApplyResponse, internalAuthToken, frontend?.middleware, async () => {
  const reply = await fetch(`${providerProxyUrl}/_control/native/switching`, {
    method: "POST", headers: { "x-coda-vault-proxy-token": providerProxyToken }, redirect: "error",
  });
  if (!reply.ok) throw new Error("桌面连接切换失败");
});
cleanup = async () => {
  stopBotScheduler();
  nativeMcp?.close();
  const results = await Promise.allSettled([connection?.close(), browserRuntime.closeAll(true), frontend?.close()]);
  if (results.some(result => result.status === "rejected")) throw new Error("桌面服務未完成收尾");
};
if (closing) { await cleanup(); process.exit(); }
const runtime = {
  openUrl,
  updater: await updates.connect(info),
  activateWindow() { send({ type: "activate" }); },
  selectSaveFile,
  saveFile,
  readClipboardText: clipboard.readText,
  writeClipboardText: clipboard.writeText,
  async ready(failed = false) {
    reportingReady = !failed && !connection!.remote;
    send({ type: "ready", failed: failed && !connection!.remote });
    if (reportingReady) {
      for (const request of pending.values()) dispatch(request);
      pending.clear();
    }
  },
} satisfies Partial<DesktopRuntime>;
app.locals.desktop = runtime;
app.locals.desktopVaultBridge = {
  proxyUrl: providerProxyUrl,
  proxyToken: providerProxyToken,
  accountVault: accountVaultEnabled,
  relayAgent: relayAgentEnabled,
  lanTls: lanTlsEnabled,
};
startBotScheduler();
navigate(connection.port, connection.remote);
