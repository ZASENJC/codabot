import { createServer, type Server } from "node:http";
import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { basename, delimiter, dirname, isAbsolute, join, resolve } from "node:path";
import { cp, lstat, mkdir, readFile, readdir, realpath, stat, unlink, writeAtomic } from "@coda/file";
import { createSafeOutboundFetch } from "@coda/identity/oidc";
import { tenantLabels } from "@coda/identity/types";
import type { AddressInfo } from "node:net";

interface Model {
  modelId: string;
  label: string;
  providerLabel?: string;
  customProviderId?: string;
  protocol?: "openai-completions" | "openai-responses";
  protocolMode?: "auto" | "openai-completions" | "openai-responses";
  reasoningLevels?: string[];
  streaming: boolean;
  toolCalls: boolean;
  contextWindow: number;
  maxOutputTokens: number;
  category?: string;
  categoryOrder?: number;
  group?: string;
  groups?: string[];
  vendor?: string;
}
type TenantId = "coda" | "siteA" | "siteB";
interface Session {
  userId: string;
  tenant: TenantId;
  profile: { issuer: string; subject: string };
  credentials: { accessToken: string };
  viaAccountVaultProxy?: boolean;
  gatewayProxyBaseUrl?: string;
  accountEpoch?: number;
}
interface ModuleTool {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
  execute(input: Record<string, unknown>, signal: AbortSignal): Promise<unknown>;
}
interface Host {
  dataDirectory: string;
  gatewayOrigin(): string;
  listModels(siteId: TenantId): Promise<Model[]>;
  siteSession(siteId: TenantId): Promise<Session>;
  // model.modelId 是目录标识，转发给供应商时使用 upstreamModelId。
  resolveCustomModel?(modelId: string, preferredProviderId?: string): Promise<{
    v1BaseUrl: string;
    apiKey: string;
    upstreamModelId: string;
    scopeKey?: string;
    model: Model;
  } | null>;
  reportProtocolOutcome?(input: {
    modelId: string;
    scopeKey: string;
    verified?: "openai-completions" | "openai-responses";
    unsupported?: "openai-completions" | "openai-responses";
  }): void;
  gatewayScopeKey?(tenant: TenantId, group?: string): string;
  allowLocalNavigation(origin: string): () => void;
  createMcpApp(authorize: (req: any) => boolean, mapTools?: (tools: ModuleTool[]) => ModuleTool[]): any;
}
interface Installation {
  executable: string;
  version: string;
  home: string;
}
interface PersistedState {
  selectedExecutable?: string;
  firstOpenAcknowledged?: boolean;
  acknowledgedVersion?: string;
}
interface WorkspaceItem {
  workspaceId: string;
  path: string;
  title: string;
  sessionIds: string[];
  createdAt: string;
  updatedAt: string;
}
interface SessionSummaryItem {
  sessionId: string;
  title: string;
  updatedAt: number;
  running: boolean;
  blank: boolean;
  cwd?: string;
  origin?: string;
  parentSessionId?: string;
  error?: string;
}
type ConversationStep =
  | { id: string; type: "thinking"; content: string; streaming?: boolean }
  | { id: string; type: "tool"; callId: string; name: string; args: string; result?: string; isError?: boolean; status: "running" | "completed" | "error" }
  | { id: string; type: "text"; content: string; streaming?: boolean };

interface ConversationMessage {
  id: string;
  role: "user" | "assistant";
  turn?: number;
  time: number;
  content: string;
  model?: string;
  provider?: string;
  streaming?: boolean;
  interrupted?: boolean;
  error?: string;
  usage?: { inputTokens: number; outputTokens: number };
  steps?: ConversationStep[];
}
interface ActiveAttemptState {
  attemptId: string;
  startedAfterSeq: number;
  turn: number;
  step: number;
  blocks: Map<number, { type: "text" | "reasoning" | "tool-call"; text: string; id?: string; name?: string; args: string }>;
  order: number[];
}
interface FollowedSessionState {
  sessionId: string;
  streamId: string;
  header: { id: string; createdAt: number; cwd?: string; agentPreset?: string } | null;
  records: Array<{ type: string; seq: number; time: number; data: any; surfaceOp?: any }>;
  projections: Record<string, any>;
  activeAttempt: ActiveAttemptState | null;
  revision: number;
}

const moduleName = "deepseekHarness";

const view = `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>DeepSeek Harness</title>
<style>
:root {
  color-scheme: light dark;
  --uiBgCanvas: #F7F7F8;
  --uiBgSurface: #FFFFFF;
  --uiBgElevated: #FFFFFF;
  --uiFillSubtle: rgba(24, 24, 27, 0.035);
  --uiFillDefault: rgba(24, 24, 27, 0.06);
  --uiFillStrong: rgba(24, 24, 27, 0.09);
  --uiTextPrimary: #18181B;
  --uiTextSecondary: #52525B;
  --uiTextTertiary: #6B6B74;
  --uiBorderDefault: #E0E0E4;
  --uiBorderSubtle: #ECECEF;
  --uiBrand: #FF3D24;
  --uiBrandFill: #D02E19;
  --uiBrandFillHover: #BD2815;
  --uiBrandTint: #FFF4F2;
  --uiDangerTint: #FFEFF0;
  --uiDangerText: #A6344C;
  --uiSuccessTint: #E8F9EB;
  --uiSuccessText: #057836;
  --uiRadiusSm: 8px;
  --uiRadiusMd: 12px;
  --uiRadiusLg: 18px;
  --uiRadiusFull: 9999px;
  --uiShadowFloat: 0 2px 6px rgba(24, 24, 27, 0.06), 0 8px 20px rgba(24, 24, 27, 0.06);
  --uiShadowDialog: 0 12px 32px rgba(24, 24, 27, 0.14), 0 32px 64px rgba(24, 24, 27, 0.14);
  --uiScrim: rgba(15, 15, 18, 0.36);
  --uiFontSans: "PingFang SC", -apple-system, BlinkMacSystemFont, "Segoe UI VariableText", "Segoe UI", system-ui, sans-serif;
  --uiFontMono: ui-monospace, "SF Mono", "JetBrains Mono", Menlo, Consolas, monospace;
}
@media (prefers-color-scheme: dark) {
  :root {
    --uiBgCanvas: #0D0D0F;
    --uiBgSurface: #161618;
    --uiBgElevated: #1E1E21;
    --uiFillSubtle: rgba(255, 255, 255, 0.05);
    --uiFillDefault: rgba(255, 255, 255, 0.08);
    --uiFillStrong: rgba(255, 255, 255, 0.12);
    --uiTextPrimary: #F4F4F5;
    --uiTextSecondary: #B4B4BC;
    --uiTextTertiary: #9A9AA3;
    --uiBorderDefault: #2E2E33;
    --uiBorderSubtle: #222225;
    --uiBrandFillHover: #DA311B;
    --uiBrandTint: #3B1C17;
    --uiDangerTint: #3B1D22;
    --uiDangerText: #F7A3AD;
    --uiSuccessTint: #153320;
    --uiSuccessText: #8ED09C;
    --uiShadowFloat: 0 4px 12px rgba(0, 0, 0, 0.42), 0 12px 28px rgba(0, 0, 0, 0.38);
    --uiShadowDialog: 0 16px 40px rgba(0, 0, 0, 0.58), 0 40px 80px rgba(0, 0, 0, 0.56);
    --uiScrim: rgba(0, 0, 0, 0.56);
  }
}
* { box-sizing: border-box; }
html, body { height: 100%; margin: 0; background: var(--uiBgCanvas); color: var(--uiTextPrimary); font: 14px/22px var(--uiFontSans); overflow: hidden; }
.dshShell { display: flex; height: 100dvh; width: 100%; }
.dshSidebar { width: 268px; flex-shrink: 0; background: var(--uiBgSurface); border-inline-end: 1px solid var(--uiBorderDefault); display: flex; flex-direction: column; padding: 12px; gap: 12px; }
.sidebarHeader { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.pillBtn { border: 0; border-radius: var(--uiRadiusFull); height: 32px; padding: 0 14px; font: 500 13px/20px var(--uiFontSans); background: var(--uiFillDefault); color: var(--uiTextPrimary); cursor: pointer; display: inline-flex; align-items: center; gap: 6px; }
.pillBtn:hover:not(:disabled) { background: var(--uiFillStrong); }
.pillBtn.primary { background: var(--uiBrandFill); color: #fff; }
.pillBtn.primary:hover:not(:disabled) { background: var(--uiBrandFillHover); }
.workspaceList { flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 6px; }
.dshMain { flex: 1; display: flex; flex-direction: column; min-width: 0; background: var(--uiBgCanvas); }
.chatStream { flex: 1; overflow-y: auto; padding: 24px; max-width: 820px; width: 100%; margin: 0 auto; }
.composerWrap { max-width: 820px; width: 100%; margin: 0 auto; padding: 0 24px 20px; }
.composerBox { background: var(--uiBgElevated); border-radius: var(--uiRadiusLg); box-shadow: var(--uiShadowFloat); padding: 12px; display: flex; flex-direction: column; gap: 8px; }
textarea { border: 0; outline: 0; background: transparent; color: var(--uiTextPrimary); font: 14px/22px var(--uiFontSans); resize: none; min-height: 64px; }
</style>
</head>
<body>
<div class="dshShell">
  <aside class="dshSidebar" aria-label="项目文件夹">
    <div class="sidebarHeader">
      <button id="goHome" class="pillBtn" type="button">← 退出 DSH</button>
      <button id="newChat" class="pillBtn" type="button">新建对话</button>
    </div>
    <div id="workspaces" class="workspaceList"></div>
    <div id="envStatus" style="font-size:12px;color:var(--uiTextSecondary)">正在检测本机 DSH 环境…</div>
  </aside>
  <main class="dshMain">
    <div id="messages" class="chatStream"></div>
    <div class="composerWrap">
      <div class="composerBox">
        <textarea id="promptInput" placeholder="输入消息，Enter 发送…"></textarea>
        <div style="display:flex;justify-content:space-between;align-items:center">
          <span id="modelLabel" style="font-size:12px;color:var(--uiTextSecondary)">DeepSeek Harness</span>
          <button id="sendBtn" class="pillBtn primary" type="button">发送</button>
        </div>
      </div>
    </div>
  </main>
</div>
<script>
const $=id=>document.getElementById(id);
$('goHome').onclick=()=>{parent.postMessage({type:'coda:module-home'},location.origin)};
</script>
</body>
</html>`;

function localAddress(address?: string) {
  return ["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(address ?? "");
}
async function untilCancelled<T>(operation: Promise<T>, signal: AbortSignal) {
  signal.throwIfAborted();
  let abort = () => {};
  const cancelled = new Promise<never>((_, reject) => {
    abort = () => reject(signal.reason);
    signal.addEventListener("abort", abort, { once: true });
  });
  try { return await Promise.race([operation, cancelled]); }
  finally { signal.removeEventListener("abort", abort); }
}
function tokenMatches(actual: string | undefined, expected: string) {
  const left = Buffer.from(actual ?? "");
  const right = Buffer.from(`Bearer ${expected}`);
  return left.length === right.length && timingSafeEqual(left, right);
}
function validateExecutable(path: unknown) {
  if (typeof path !== "string" || !isAbsolute(path.trim()) || path.length > 4096 || /[\0\r\n]/.test(path)) {
    throw new Error("DSH 程序路径必须是有效的绝对路径");
  }
  return path.trim();
}
function resolveDefaultDshHome() {
  const configuredHome = process.env.DSH_HOME?.trim();
  return configuredHome
    ? resolve(configuredHome === "~" ? homedir() : /^~[\\/]/.test(configuredHome) ? join(homedir(), configuredHome.slice(2)) : configuredHome)
    : join(homedir(), ".dsh");
}
async function versionOf(path: string) {
  const command = await launchArgs(path, ["--version"]);
  const child = spawn(command.executable, command.args, { shell: false, windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
  const output: Buffer[] = [];
  let length = 0;
  child.stdout.on("data", (chunk: Buffer) => { length += chunk.length; if (length < 4096) output.push(chunk); });
  const timeout = setTimeout(() => child.kill(), 5000);
  try {
    const code = await new Promise<number | null>((done, reject) => { child.once("error", reject); child.once("close", done); });
    const version = Buffer.concat(output).toString("utf8").trim();
    if (code !== 0 || !/^\d+\.\d+\.\d+(?:-[\w.-]+)?$/.test(version)) throw new Error("不是可用的 DeepSeek Harness 程序");
    return version;
  } finally { clearTimeout(timeout); }
}

async function resolveCandidatePath(inputPath: string): Promise<string[]> {
  const trimmed = validateExecutable(inputPath);
  const extensions = process.platform === "win32" ? ["dsh.cmd", "dsh.exe", "dsh"] : ["dsh"];
  const info = await stat(trimmed).catch(() => undefined);
  if (!info) return [trimmed];
  if (info.isFile()) return [trimmed];
  if (info.isDirectory()) {
    return [
      ...extensions.map(name => join(trimmed, name)),
      ...extensions.map(name => join(trimmed, "bin", name)),
      join(trimmed, "lib", "bin.js"),
    ];
  }
  return [trimmed];
}

async function findInstallations(custom: string[] = []) {
  const home = resolveDefaultDshHome();
  const extensions = process.platform === "win32" ? ["dsh.cmd", "dsh.exe"] : ["dsh"];
  const homeDir = homedir();
  const directories = [
    ...(process.env.PATH ?? "").split(delimiter),
    join(homeDir, ".local/bin"),
    join(homeDir, ".nvm/current/bin"),
    join(homeDir, ".volta/bin"),
    join(homeDir, ".fnm/current/bin"),
    join(homeDir, ".bun/bin"),
    join(homeDir, "Library/pnpm"),
    join(homeDir, ".local/share/pnpm"),
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
  ];
  if (process.platform === "win32") {
    directories.push(
      join(process.env.APPDATA ?? "", "npm"),
      join(process.env.LOCALAPPDATA ?? "", "pnpm"),
      join(process.env.ProgramFiles ?? "C:\\Program Files", "nodejs"),
    );
  }
  const expandedCustom: string[] = [];
  for (const item of custom) {
    try {
      expandedCustom.push(...await resolveCandidatePath(item));
    } catch { /* 忽略无效自定义路径 */ }
  }
  const paths = [
    ...expandedCustom,
    ...directories.flatMap(directory => directory ? extensions.map(file => resolve(directory, file)) : []),
  ];
  const compatible: Installation[] = [];
  const incompatible: Installation[] = [];
  const seen = new Set<string>();
  for (const candidate of paths) {
    try {
      const info = await stat(candidate);
      if (!info.isFile()) continue;
      const canonical = await realpath(candidate);
      if (seen.has(canonical)) continue;
      seen.add(canonical);
      const version = await versionOf(candidate);
      const item = { executable: candidate, version, home };
      if (/^0\.2\./.test(version)) compatible.push(item);
      else incompatible.push(item);
    } catch { /* 单个无效候选不影响其他安装检测 */ }
  }
  return { compatible, incompatible };
}

async function readOptional(path: string) {
  return readFile(path, "utf8").catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return ""; throw error; });
}
async function mirrorFile(source: string, destination: string) {
  const value = await readFile(source).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return; throw error; });
  if (value !== undefined) await writeAtomic(destination, value, { mode: 0o600 });
}

async function makeProfile(home: string, target: string) {
  const profile = join(target, "profiles", "web");
  await mkdir(profile, { recursive: true, mode: 0o700 });
  const source = join(home, "profiles", "web");
  const targetPkgPath = join(profile, "package.json");
  const existing = await readOptional(targetPkgPath);
  const packageText = existing || await readOptional(join(source, "package.json"));
  if (packageText) {
    const metadata = JSON.parse(packageText) as { dsh?: { profile?: { bundles?: unknown } } };
    if (!metadata || typeof metadata !== "object" || Array.isArray(metadata)) throw new Error("DSH 受管配置格式无效");
    metadata.dsh = {
      ...metadata.dsh,
      profile: {
        ...metadata.dsh?.profile,
        bundles: ["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"],
      },
    };
    await writeAtomic(join(profile, "cordis.patch.yml"), "[]\n", { mode: 0o600 });
    await writeAtomic(join(profile, "cordis.yml"), "[]\n", { mode: 0o600 });
    if (!existing) {
      await mirrorFile(join(source, "compatibility.json"), join(profile, "compatibility.json"));
      const modules = join(source, "node_modules");
      const entries = await readdir(modules, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return []; throw error; });
      if (entries.length) {
        await mkdir(join(profile, "node_modules"), { recursive: true, mode: 0o700 });
        for (const entry of entries) {
          await cp(join(modules, entry.name), join(profile, "node_modules", entry.name), { recursive: true, dereference: true, force: true });
        }
      }
    }
    await writeAtomic(targetPkgPath, `${JSON.stringify(metadata, null, 2)}\n`, { mode: 0o600 });
  }
  await writeAtomic(join(profile, "cordis.patch.yml"), "[]\n", { mode: 0o600 });
}

type YamlCodec = {
  load(text: string, options: { schema: unknown }): unknown;
  dump(value: unknown, options: { schema: unknown; noRefs: boolean }): string;
};
async function launchArgs(executable: string, args: string[]) {
  if (process.platform === "win32" && executable.toLowerCase().endsWith(".cmd")) {
    const shim = await readFile(executable, "utf8");
    const match = /%dp0%\\node_modules\\@deepseek-ai\\dsh\\lib\\bin\.js/i.exec(shim);
    if (!match) throw new Error("无法识别 DSH 的 npm 启动文件，请选择受支持的安装路径");
    const script = join(dirname(executable), "node_modules", "@deepseek-ai", "dsh", "lib", "bin.js");
    const localNode = join(dirname(executable), "node.exe");
    const node = await stat(localNode).then(info => info.isFile() ? localNode : undefined).catch(() => undefined) ?? Bun.which("node.exe");
    if (!node) throw new Error("找不到 DSH 所需的 Node.js");
    if (!(await stat(script)).isFile()) throw new Error("DSH 启动文件不存在");
    return { executable: node, args: [script, ...args] };
  }
  if (process.platform !== "win32") {
    const canonical = await realpath(executable);
    if (canonical.endsWith(".js")) {
      const binDirectory = dirname(executable);
      const localNode = join(binDirectory, "node");
      const node = await stat(localNode).then(info => info.isFile() ? localNode : undefined).catch(() => undefined) ?? Bun.which("node");
      if (!node) throw new Error("找不到 DSH 所需的 Node.js");
      return { executable: node, args: [canonical, ...args] };
    }
  }
  return { executable, args };
}

function listen(server: Server) {
  return new Promise<number>((done, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      server.off("error", reject);
      done((server.address() as AddressInfo).port);
    });
  });
}
function closeServer(server?: Server) {
  if (!server) return Promise.resolve();
  return new Promise<void>(resolve => { server.close(() => resolve()); server.closeAllConnections(); });
}

function extractTextFromBlocks(blocks: unknown): string {
  if (!Array.isArray(blocks)) return "";
  const parts: string[] = [];
  for (const block of blocks) {
    if (!block || typeof block !== "object") continue;
    const item = block as Record<string, unknown>;
    if (item.type === "text" && typeof item.text === "string" && item.text.trim()) {
      parts.push(item.text);
    } else if (item.type === "file" && item.attachment && typeof item.attachment === "object") {
      const name = (item.attachment as Record<string, unknown>).name;
      if (typeof name === "string") parts.push(`[文件: ${name}]`);
    } else if (item.type === "image") {
      parts.push("[图片]");
    }
  }
  return parts.join("\n");
}

function applyStreamChunkToAttempt(attempt: ActiveAttemptState, rawChunk: any) {
  if (!rawChunk || typeof rawChunk !== "object") return;
  const index = typeof rawChunk.index === "number" ? rawChunk.index : 0;
  const ensureBlock = (defaultType: "text" | "reasoning" | "tool-call") => {
    let block = attempt.blocks.get(index);
    if (!block) {
      block = { type: defaultType, text: "", args: "" };
      attempt.blocks.set(index, block);
      attempt.order.push(index);
    }
    return block;
  };
  if (rawChunk.type === "block-start") {
    const bt = rawChunk.blockType === "reasoning" ? "reasoning" : rawChunk.blockType === "tool-call" ? "tool-call" : "text";
    ensureBlock(bt);
  } else if (rawChunk.type === "text-delta" && typeof rawChunk.text === "string") {
    const block = ensureBlock("text");
    block.type = "text";
    block.text += rawChunk.text;
  } else if (rawChunk.type === "reasoning-delta" && typeof rawChunk.text === "string") {
    const block = ensureBlock("reasoning");
    block.type = "reasoning";
    block.text += rawChunk.text;
  } else if (rawChunk.type === "tool-call-delta") {
    const block = ensureBlock("tool-call");
    block.type = "tool-call";
    if (typeof rawChunk.id === "string" && rawChunk.id) block.id = rawChunk.id;
    if (typeof rawChunk.name === "string" && rawChunk.name) block.name = rawChunk.name;
    if (typeof rawChunk.argumentsDelta === "string") block.args += rawChunk.argumentsDelta;
  } else if (rawChunk.type === "block-end" && rawChunk.block && typeof rawChunk.block === "object") {
    const b = rawChunk.block;
    if (b.type === "text" && typeof b.text === "string") {
      const block = ensureBlock("text");
      block.type = "text";
      block.text = b.text;
    } else if (b.type === "reasoning" && typeof b.text === "string") {
      const block = ensureBlock("reasoning");
      block.type = "reasoning";
      block.text = b.text;
    } else if (b.type === "tool-call") {
      const block = ensureBlock("tool-call");
      block.type = "tool-call";
      if (typeof b.id === "string") block.id = b.id;
      if (typeof b.name === "string") block.name = b.name;
      if (typeof b.arguments === "string") block.args = b.arguments;
    }
  }
}

function hydrateAttemptFromCompactStream(attemptData: any): ActiveAttemptState | null {
  if (!attemptData || typeof attemptData !== "object" || typeof attemptData.attemptId !== "string") return null;
  const state: ActiveAttemptState = {
    attemptId: attemptData.attemptId,
    startedAfterSeq: typeof attemptData.startedAfterSeq === "number" ? attemptData.startedAfterSeq : -1,
    turn: typeof attemptData.turn === "number" ? attemptData.turn : 0,
    step: typeof attemptData.step === "number" ? attemptData.step : 0,
    blocks: new Map(),
    order: [],
  };
  const stream = Array.isArray(attemptData.stream) ? attemptData.stream : [];
  for (const record of stream) {
    if (!record || typeof record !== "object") continue;
    if (record.type === "text-chunks" && Array.isArray(record.texts)) {
      applyStreamChunkToAttempt(state, { type: "text-delta", index: record.index ?? 0, text: record.texts.join("") });
    } else if (record.type === "reasoning-chunks" && Array.isArray(record.texts)) {
      applyStreamChunkToAttempt(state, { type: "reasoning-delta", index: record.index ?? 0, text: record.texts.join("") });
    } else if (record.type === "tool-call-chunks") {
      applyStreamChunkToAttempt(state, {
        type: "tool-call-delta",
        index: record.index ?? 0,
        id: record.id,
        name: record.name,
        argumentsDelta: Array.isArray(record.args) ? record.args.join("") : "",
      });
    } else if (record.type === "chunk" && record.chunk) {
      applyStreamChunkToAttempt(state, record.chunk);
    }
  }
  return state;
}

function buildConversationView(
  followed: FollowedSessionState,
  summary?: SessionSummaryItem,
) {
  const messages: ConversationMessage[] = [];
  const assistantByTurn = new Map<number, ConversationMessage>();
  const toolStepByCallId = new Map<string, Extract<ConversationStep, { type: "tool" }>>();
  let fallbackTitle = "";

  const ensureAssistantTurn = (turn: number, time: number) => {
    let msg = assistantByTurn.get(turn);
    if (!msg) {
      msg = {
        id: `turn-${turn}`,
        role: "assistant",
        turn,
        time,
        content: "",
        steps: [],
      };
      assistantByTurn.set(turn, msg);
      messages.push(msg);
    }
    return msg;
  };

  for (const event of followed.records) {
    if (!event || typeof event !== "object") continue;
    const { type, seq, time, data } = event;
    if (type === "user/message" && data && typeof data === "object") {
      const source = data.source as Record<string, unknown> | undefined;
      if (source?.kind !== "user" || source?.form) continue;
      const text = extractTextFromBlocks(data.content);
      if (!text.trim()) continue;
      if (!fallbackTitle) fallbackTitle = text.trim().slice(0, 48);
      messages.push({
        id: typeof data.id === "string" ? data.id : `user-${seq}`,
        role: "user",
        time: typeof time === "number" ? time : Date.now(),
        content: text,
      });
    } else if (type === "assistant/message" && data && typeof data === "object") {
      const turn = typeof data.turn === "number" ? data.turn : 0;
      const msg = ensureAssistantTurn(turn, typeof time === "number" ? time : Date.now());
      const messageObj = data.message;
      if (messageObj?.source && typeof messageObj.source === "object") {
        if (typeof messageObj.source.model === "string") msg.model = messageObj.source.model;
        if (typeof messageObj.source.provider === "string") msg.provider = messageObj.source.provider;
      }
      if (data.usage && typeof data.usage === "object") {
        const inTokens = (typeof data.usage.inputTokens === "number" ? data.usage.inputTokens : 0)
          + (typeof data.usage.cacheReadTokens === "number" ? data.usage.cacheReadTokens : 0);
        const outTokens = typeof data.usage.outputTokens === "number" ? data.usage.outputTokens : 0;
        msg.usage = {
          inputTokens: (msg.usage?.inputTokens ?? 0) + inTokens,
          outputTokens: (msg.usage?.outputTokens ?? 0) + outTokens,
        };
      }
      if (data.interrupted === true) msg.interrupted = true;
      const blocks = Array.isArray(messageObj?.content) ? messageObj.content : [];
      for (let i = 0; i < blocks.length; i++) {
        const block = blocks[i];
        if (!block || typeof block !== "object") continue;
        if (block.type === "reasoning" && typeof block.text === "string" && block.text.trim()) {
          msg.steps!.push({
            id: `reasoning-${seq}-${i}`,
            type: "thinking",
            content: block.text,
          });
        } else if (block.type === "text" && typeof block.text === "string" && block.text.trim()) {
          msg.steps!.push({
            id: `text-${seq}-${i}`,
            type: "text",
            content: block.text,
          });
          msg.content = msg.content ? `${msg.content}\n\n${block.text}` : block.text;
        } else if (block.type === "tool-call" && typeof block.id === "string") {
          let toolStep = toolStepByCallId.get(block.id);
          if (!toolStep) {
            toolStep = {
              id: `tool-${block.id}`,
              type: "tool",
              callId: block.id,
              name: typeof block.name === "string" ? block.name : "tool",
              args: typeof block.arguments === "string" ? block.arguments : "",
              status: "running",
            };
            toolStepByCallId.set(block.id, toolStep);
            msg.steps!.push(toolStep);
          }
        }
      }
    } else if (type === "tool/call" && data && typeof data === "object" && typeof data.callId === "string") {
      const turn = typeof data.turn === "number" ? data.turn : 0;
      const msg = ensureAssistantTurn(turn, typeof time === "number" ? time : Date.now());
      let toolStep = toolStepByCallId.get(data.callId);
      if (!toolStep) {
        toolStep = {
          id: `tool-${data.callId}`,
          type: "tool",
          callId: data.callId,
          name: typeof data.name === "string" ? data.name : "tool",
          args: typeof data.arguments === "string" ? data.arguments : "",
          status: "running",
        };
        toolStepByCallId.set(data.callId, toolStep);
        msg.steps!.push(toolStep);
      } else {
        if (typeof data.name === "string") toolStep.name = data.name;
        if (typeof data.arguments === "string") toolStep.args = data.arguments;
      }
    } else if (type === "tool/result" && data && typeof data === "object") {
      const callId = data.message?.toolCallId ?? data.message?.source?.callId;
      if (typeof callId === "string") {
        const turn = typeof data.turn === "number" ? data.turn : 0;
        const msg = ensureAssistantTurn(turn, typeof time === "number" ? time : Date.now());
        let toolStep = toolStepByCallId.get(callId);
        if (!toolStep) {
          toolStep = {
            id: `tool-${callId}`,
            type: "tool",
            callId,
            name: "tool",
            args: "",
            status: "completed",
          };
          toolStepByCallId.set(callId, toolStep);
          msg.steps!.push(toolStep);
        }
        const isErr = data.message?.isError === true || Boolean(data.error);
        toolStep.isError = isErr;
        toolStep.status = isErr ? "error" : "completed";
        const resultText = extractTextFromBlocks(data.message?.content);
        const errorReason = data.error?.reason || data.error?.code;
        toolStep.result = resultText || (typeof errorReason === "string" ? errorReason : "");
      }
    } else if (type === "turn/end" && data && typeof data === "object") {
      const turn = typeof data.turn === "number" ? data.turn : 0;
      const reason = data.reason;
      if (reason?.kind === "error") {
        const msg = ensureAssistantTurn(turn, typeof time === "number" ? time : Date.now());
        msg.error = reason.error?.message || "对话执行异常";
      } else if (reason?.kind === "aborted") {
        const msg = assistantByTurn.get(turn);
        if (msg) msg.interrupted = true;
      }
    }
  }

  if (followed.activeAttempt) {
    const attempt = followed.activeAttempt;
    const msg = ensureAssistantTurn(attempt.turn, Date.now());
    msg.streaming = true;
    for (const idx of attempt.order) {
      const block = attempt.blocks.get(idx);
      if (!block) continue;
      if (block.type === "reasoning" && block.text) {
        msg.steps!.push({
          id: `live-reasoning-${attempt.attemptId}-${idx}`,
          type: "thinking",
          content: block.text,
          streaming: true,
        });
      } else if (block.type === "tool-call") {
        msg.steps!.push({
          id: `live-tool-${attempt.attemptId}-${idx}`,
          type: "tool",
          callId: block.id || `live-${idx}`,
          name: block.name || "tool",
          args: block.args,
          status: "running",
        });
      } else if (block.type === "text" && block.text) {
        msg.steps!.push({
          id: `live-text-${attempt.attemptId}-${idx}`,
          type: "text",
          content: block.text,
          streaming: true,
        });
        msg.content = msg.content ? `${msg.content}\n\n${block.text}` : block.text;
      }
    }
  }

  const rawTitle = followed.projections.title;
  const resolvedTitle = typeof rawTitle === "string" && rawTitle.trim()
    ? rawTitle.trim()
    : summary?.title || fallbackTitle || "新对话";

  const running = Boolean(summary?.running || followed.activeAttempt);
  if (running && messages.length > 0) {
    const last = messages[messages.length - 1]!;
    if (last.role === "assistant") last.streaming = true;
  }

  return {
    sessionId: followed.sessionId,
    title: resolvedTitle,
    cwd: followed.header?.cwd || summary?.cwd || "",
    running,
    error: summary?.error || "",
    modelSelection: followed.projections.modelSelection?.next || followed.projections.modelSelection?.lastUsed || null,
    tokenUsage: followed.projections.tokenUsage || null,
    todos: followed.projections.todos || null,
    messages,
  };
}

// 模块 ID 保持 deepseekHarness，沿用已有数据目录与安装记录；对外名称为 Coda Bot Work，当前本地 harness 为 DSH。
export default {
  id: moduleName,
  label: "Coda Bot Work",
  async create(host: Host) {
    const root = join(host.dataDirectory, moduleName);
    const dshHome = join(root, "home");
    const stateFilePath = join(root, "state.json");
    const installationsFilePath = join(root, "installations.json");
    await mkdir(root, { recursive: true, mode: 0o700 });

    let customPaths: string[] = [];
    const savedInstallations = await readOptional(installationsFilePath);
    if (savedInstallations) {
      try {
        const parsed = JSON.parse(savedInstallations);
        if (Array.isArray(parsed)) customPaths = parsed.filter(path => typeof path === "string");
      } catch { /* 忽略损坏记录 */ }
    }

    let persistedState: PersistedState = {};
    const savedState = await readOptional(stateFilePath);
    if (savedState) {
      try {
        const parsed = JSON.parse(savedState);
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) persistedState = parsed as PersistedState;
      } catch { /* 忽略损坏状态 */ }
    }

    async function savePersistedState(patch: Partial<PersistedState>) {
      persistedState = { ...persistedState, ...patch };
      await writeAtomic(stateFilePath, JSON.stringify(persistedState, null, 2), { mode: 0o600 });
    }

    let child: ChildProcessWithoutNullStreams | undefined;
    let bridge: Server | undefined;
    let mcp: Server | undefined;
    let closeMcp: (() => Promise<void>) | undefined;
    let revokeNavigation: (() => void) | undefined;
    let installation: Installation | undefined;
    let bridgeKey = "";
    let mcpKey = "";
    let siteId: TenantId = "coda";
    let identity: Pick<Session, "userId" | "tenant" | "profile"> | undefined;
    let models: Model[] = [];
    let accountError = "";
    let currentUrl = "";
    let dshOrigin = "";
    let dshCookie = "";
    let identityLost = false;
    let disposed = false;
    let accountGeneration = 0;
    let pendingStart: Promise<any> | undefined;
    let pendingRefresh: Promise<any> | undefined;
    let stopIdentityWatch: ReturnType<typeof setInterval> | undefined;
    const lifecycle = new AbortController();
    let execution = new AbortController();
    let cleanup: Promise<void> | undefined;
    const activeRequests = new Set<AbortController>();

    let muxSocket: WebSocket | undefined;
    let workspaceList: WorkspaceItem[] = [];
    let workspaceOrder: string[] = [];
    let archivedSessionIds: string[] = [];
    let pinnedSessionIds: string[] = [];
    const sessionSummaries = new Map<string, SessionSummaryItem>();
    const sessionProjections = new Map<string, Record<string, any>>();
    let modelCatalogCache: any = null;
    let activeSessionFollow: FollowedSessionState | null = null;
    let stateRevision = 0;
    let lastAccountCheckAt = 0;

    function resolveTenantId(value: unknown, fallback: TenantId = "coda"): TenantId {
      return value === "coda" || value === "siteA" || value === "siteB" ? value : fallback;
    }
    function tenantLabel(tenant: TenantId) {
      return tenantLabels[tenant];
    }
    function sameIdentity(session: Session, expected: Pick<Session, "userId" | "tenant" | "profile">) {
      return session.userId === expected.userId
        && session.tenant === expected.tenant
        && session.profile.issuer === expected.profile.issuer
        && session.profile.subject === expected.profile.subject;
    }
    function isCodaProvider(value: unknown): boolean {
      return value === "coda" || value === "coda-responses";
    }
    function dshProviderForModel(modelId: string): "coda" | "coda-responses" {
      const found = models.find(item => item.modelId === modelId);
      return found?.protocol === "openai-responses" ? "coda-responses" : "coda";
    }
    function toDshReasoningEfforts(levels?: readonly string[]): false | Record<string, string | null> | undefined {
      if (!levels?.length) return undefined;
      const dshKnown = new Set(["off", "minimal", "low", "medium", "high", "xhigh", "max"]);
      const map: Record<string, string | null> = {};
      let hasNonOff = false;
      for (const raw of levels) {
        const level = raw === "ultra" ? "max" : raw;
        if (!dshKnown.has(level)) continue;
        if (level === "off") {
          map.off = "none";
        } else {
          map[level] = raw === "ultra" && !levels.includes("max") ? "ultra" : level;
          hasNonOff = true;
        }
      }
      return hasNonOff ? map : false;
    }
    function toDshModelEntry(model: Model, isResponses: boolean) {
      const efforts = toDshReasoningEfforts(model.reasoningLevels);
      return {
        id: model.modelId,
        name: model.label,
        contextWindow: model.contextWindow,
        maxTokens: model.maxOutputTokens,
        input: ["text", "image"],
        ...(efforts !== undefined ? { reasoningEfforts: efforts } : {}),
        ...(isResponses ? { compat: { supportsStrictMode: true } } : {}),
      };
    }
    function isBridgeFallbackEligible(status: number, rawBody: string, headers: Headers, viaGateway: boolean): boolean {
      let code = "";
      let message = "";
      let noCharge = headers.get("x-coda-no-charge") === "true" || headers.get("x-partner-no-charge") === "true";
      try {
        const parsed = JSON.parse(rawBody) as { code?: unknown; message?: unknown; error?: { code?: unknown; message?: unknown; no_charge?: unknown } };
        const err = parsed?.error && typeof parsed.error === "object" ? parsed.error : undefined;
        if (typeof err?.code === "string") code = err.code.trim().toLowerCase();
        else if (typeof parsed?.code === "string") code = parsed.code.trim().toLowerCase();
        if (typeof err?.message === "string") message = err.message;
        else if (typeof parsed?.message === "string") message = parsed.message;
        if (err?.no_charge === true) noCharge = true;
      } catch {}
      if (viaGateway) {
        if (code === "endpoint_not_supported" && noCharge) return true;
        if (status === 404 && code === "not_found") return true;
        return false;
      }
      if ([404, 405, 501].includes(status)) return true;
      if (status !== 400 && status !== 422) return false;
      if (code === "endpoint_not_supported" || code === "unsupported_endpoint") return true;
      if (/\b(?:context_length|maximum\s+context|too\s+many\s+tokens|content_policy|safety)\b/i.test(`${code} ${message}`)) return false;
      return /\b(?:responses?|chat\/completions|v1\/chat|v1\/responses|unsupported[_\s-]*(?:endpoint|protocol|api|parameter)|only\s+support(?:ed|s)?\s+(?:in|on|by)|unknown\s+(?:field|parameter)|unrecognized\s+request\s+argument|messages\s+is\s+required|input\s+is\s+required)\b/i.test(message);
    }

    function invalidateRequests() {
      for (const controller of activeRequests) controller.abort();
      activeRequests.clear();
      execution.abort();
    }

    async function account(site: TenantId) {
      const generation = ++accountGeneration;
      siteId = site;
      identity = undefined;
      identityLost = false;
      models = [];
      try {
        // 断网或刷新登录失败时按未登录处理，目录仍返回本机自定义模型。
        let sessionError: unknown;
        const session = await host.siteSession(site).catch((err: { status?: number }) => {
          if (err?.status !== 401) sessionError = err;
          return null;
        });
        const catalog = await host.listModels(site);
        if (session) {
          const current = await host.siteSession(site);
          if (!sameIdentity(current, session)) {
            throw new Error("账号已切换，请重新刷新模型");
          }
        }
        if (generation !== accountGeneration || disposed) return;
        identity = session ? { userId: session.userId, tenant: session.tenant, profile: session.profile } : undefined;
        models = catalog.filter(model => model.streaming);
        accountError = session || models.length > 0 ? "" : sessionError instanceof Error ? sessionError.message : "尚未登录账号";
      } catch (error) {
        if (generation === accountGeneration && !disposed) {
          accountError = error instanceof Error ? error.message : "无法读取账号模型";
        }
      }
    }

    async function writeOverlay(executable: string) {
      if (!installation || !bridge || !mcp) throw new Error("DSH 尚未启动");
      const requireDsh = createRequire(executable);
      const yaml = requireDsh("js-yaml") as YamlCodec;
      const { entryListSchema } = requireDsh("@deepseek-ai/cordis-plugin-include") as { entryListSchema: unknown };
      const address = (bridge.address() as AddressInfo).port;
      const mcpPort = (mcp.address() as AddressInfo).port;
      const injected: Record<string, unknown>[] = [
        { id: "credentials", config: { watch: false } },
        { id: "config-editor", disabled: true },
        { id: "settings", disabled: true },
        { id: "settings-controller", disabled: true },
        { id: "llm-deepseek", disabled: true },
        { id: "llm-deepseek-account", disabled: true },
        { id: "deepseek-account", disabled: true },
        { id: "account-controller", disabled: true },
        { id: "ui-settings-account", disabled: true },
        { id: "ui-settings-models", disabled: true },
        { id: "web-search-deepseek", disabled: true },
        { id: "session-title-llm", disabled: true },
        {
          id: "agent-default-model",
          config: {
            provider: models[0] ? dshProviderForModel(models[0].modelId) : "coda",
            model: models[0]?.modelId ?? "unavailable",
          },
        },
        {
          insert: [{
            id: "codaMcp",
            name: "@deepseek-ai/dsh-mcp-client",
            config: {
              serverName: "coda",
              transport: "streamable-http",
              url: `http://127.0.0.1:${mcpPort}/mcp`,
              headers: { Authorization: `Bearer ${mcpKey}` },
              toolCallTimeoutMs: 7200000,
              failOnStartupError: false,
            },
          }],
        },
      ];
      const orderedProviders: Record<string, unknown> = {};
      if (models.length) {
        const completionsModels = models.filter(model => model.protocol !== "openai-responses");
        const responsesModels = models.filter(model => model.protocol === "openai-responses");
        const baseLabel = identity ? `Coda Bot · ${tenantLabel(siteId)}` : "Coda Bot · 离线供应商";
        if (completionsModels.length) {
          orderedProviders.coda = {
            displayName: baseLabel,
            apiKeyEnv: "CODA_DSH_BRIDGE_KEY",
            api: "openai-completions",
            baseURL: `http://127.0.0.1:${address}/v1`,
            retryPolicy: { mode: "normal", maxRetries: 0 },
            compat: {
              supportsStore: false,
              supportsDeveloperRole: true,
              supportsReasoningEffort: false,
              supportsUsageInStreaming: true,
              supportsFinishReason: true,
              maxTokensField: "max_tokens",
              requiresToolResultName: false,
              requiresAssistantAfterToolResult: false,
              requiresThinkingAsText: false,
              requiresReasoningContentOnAssistantMessages: false,
              supportsStrictMode: true,
            },
            models: completionsModels.map(model => toDshModelEntry(model, false)),
          };
        }
        if (responsesModels.length) {
          orderedProviders["coda-responses"] = {
            displayName: `${baseLabel} · Responses`,
            apiKeyEnv: "CODA_DSH_BRIDGE_KEY",
            api: "openai-responses",
            baseURL: `http://127.0.0.1:${address}/v1`,
            retryPolicy: { mode: "normal", maxRetries: 0 },
            compat: {
              supportsDeveloperRole: true,
              supportsMaxOutputTokens: true,
              supportsStrictMode: true,
              supportsLongCacheRetention: false,
            },
            models: responsesModels.map(model => toDshModelEntry(model, true)),
          };
        }
      }
      injected.push({ id: "llm-pi-ai", config: { providers: orderedProviders } });
      await writeAtomic(join(dshHome, "profiles", "web", "cordis.patch.yml"), "[]\n", { mode: 0o600 });
      await writeAtomic(join(dshHome, "cordis.patch.yml"), "[]\n", { mode: 0o600 });
      await writeAtomic(join(dshHome, "runtime.patch.yml"), yaml.dump(injected, { schema: entryListSchema, noRefs: true }), { mode: 0o600 });
    }

    let overlayUpdateQueue: Promise<void> = Promise.resolve();
    function queueOverlayWrite(executable: string) {
      const next = overlayUpdateQueue.then(async () => {
        if (disposed || !installation || installation.executable !== executable) return;
        await writeOverlay(executable);
      }, () => {});
      overlayUpdateQueue = next.then(() => {}, () => {});
      return next;
    }

    async function dshRpc<T = any>(method: string, args: Record<string, unknown> = {}): Promise<T> {
      if (!dshOrigin || !dshCookie) throw new Error("DSH 服务尚未就绪");
      const rpcId = randomUUID();
      const response = await fetch(`${dshOrigin}/api/${method}`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Cookie: dshCookie,
          Origin: dshOrigin,
        },
        body: JSON.stringify({
          type: "client-request",
          rpcId,
          method,
          payload: { args },
        }),
        signal: lifecycle.signal,
      });
      if (!response.ok) {
        throw new Error(`DSH 接口请求失败 (${response.status})`);
      }
      const data = await response.json() as {
        type?: string;
        result?: { ok?: boolean; value?: T; error?: { code?: string; message?: string; details?: any } };
      };
      if (!data?.result?.ok) {
        const err = new Error(data?.result?.error?.message || `DSH 调用失败: ${method}`);
        Object.assign(err, { code: data?.result?.error?.code, details: data?.result?.error?.details });
        throw err;
      }
      return data.result.value as T;
    }

    function updateSummaryFromRaw(raw: any) {
      if (!raw || typeof raw !== "object" || typeof raw.sessionId !== "string") return;
      const existing = sessionSummaries.get(raw.sessionId);
      const projValues = raw.projections?.values ?? sessionProjections.get(raw.sessionId) ?? {};
      if (raw.projections?.values) {
        sessionProjections.set(raw.sessionId, { ...(sessionProjections.get(raw.sessionId) ?? {}), ...raw.projections.values });
      }
      const meta = projValues.sessionListMetadata;
      const rawTitle = projValues.title;
      const title = typeof rawTitle === "string" && rawTitle.trim()
        ? rawTitle.trim()
        : existing?.title || "";
      sessionSummaries.set(raw.sessionId, {
        sessionId: raw.sessionId,
        title,
        updatedAt: Math.max(typeof raw.updatedAt === "number" ? raw.updatedAt : 0, meta?.lastPromptAt ?? 0, existing?.updatedAt ?? 0),
        running: typeof raw.running === "boolean" ? raw.running : (existing?.running ?? false),
        blank: typeof meta?.blank === "boolean" ? meta.blank : (typeof raw.blank === "boolean" ? raw.blank : (existing?.blank ?? true)),
        cwd: typeof raw.cwd === "string" ? raw.cwd : existing?.cwd,
        origin: typeof raw.origin === "string" ? raw.origin : existing?.origin,
        parentSessionId: typeof raw.parentSessionId === "string" ? raw.parentSessionId : existing?.parentSessionId,
        error: existing?.error,
      });
      stateRevision++;
    }

    function sendMuxFrame(frame: Record<string, unknown>) {
      if (muxSocket && muxSocket.readyState === WebSocket.OPEN) {
        muxSocket.send(JSON.stringify(frame));
      }
    }

    function handleSessionFollowFrame(followed: FollowedSessionState, value: any) {
      if (!value || typeof value !== "object") return;
      if (value.type === "snapshot") {
        followed.header = value.header ?? null;
        followed.records = Array.isArray(value.records)
          ? value.records.filter((r: any) => r?.type === "event" && r.event).map((r: any) => r.event)
          : [];
        followed.projections = { ...(value.projections?.values ?? {}) };
        sessionProjections.set(followed.sessionId, { ...(sessionProjections.get(followed.sessionId) ?? {}), ...followed.projections });
        followed.activeAttempt = value.assistantStream?.activeAttempt
          ? hydrateAttemptFromCompactStream(value.assistantStream.activeAttempt)
          : null;
        followed.revision++;
        const summary = sessionSummaries.get(followed.sessionId);
        if (summary) {
          if (typeof followed.projections.title === "string" && followed.projections.title.trim()) {
            summary.title = followed.projections.title.trim();
          }
          if (followed.header?.cwd) summary.cwd = followed.header.cwd;
        }
        stateRevision++;
      } else if (value.type === "event" && value.event) {
        const ev = value.event;
        if (!followed.records.some(item => item.seq === ev.seq)) {
          followed.records.push(ev);
          followed.records.sort((a, b) => a.seq - b.seq);
        }
        if (ev.type === "assistant/message" || ev.type === "assistant/attempt" || ev.type === "turn/end") {
          followed.activeAttempt = null;
        }
        if (ev.type === "user/message") {
          const summary = sessionSummaries.get(followed.sessionId);
          if (summary) {
            summary.blank = false;
            summary.updatedAt = Math.max(summary.updatedAt, ev.time || Date.now());
          }
        }
        followed.revision++;
        stateRevision++;
      } else if (value.type === "assistant-stream" && value.frame) {
        const frame = value.frame;
        if (frame.type === "start") {
          followed.activeAttempt = {
            attemptId: frame.attemptId,
            startedAfterSeq: frame.startedAfterSeq ?? -1,
            turn: frame.turn ?? 0,
            step: frame.step ?? 0,
            blocks: new Map(),
            order: [],
          };
        } else if (frame.type === "chunk" && followed.activeAttempt && followed.activeAttempt.attemptId === frame.attemptId) {
          applyStreamChunkToAttempt(followed.activeAttempt, frame.chunk);
        } else if (frame.type === "end" && followed.activeAttempt?.attemptId === frame.attemptId) {
          followed.activeAttempt = null;
        }
        followed.revision++;
        stateRevision++;
      }
    }

    async function connectDshGateway() {
      if (!currentUrl) return;
      const parsedUrl = new URL(currentUrl);
      dshOrigin = parsedUrl.origin;
      const authResponse = await fetch(currentUrl, { redirect: "manual", signal: lifecycle.signal });
      const rawCookie = authResponse.headers.get("set-cookie");
      if (!rawCookie) throw new Error("无法获取 DSH 本地会话凭据");
      dshCookie = rawCookie.split(";")[0] ?? "";

      const [catalogResult, listResult] = await Promise.all([
        dshRpc("session/modelCatalog", {}).catch(() => null),
        dshRpc<{ items: any[] }>("session/list", { _request: {} }).catch(() => ({ items: [] })),
      ]);
      if (catalogResult) modelCatalogCache = catalogResult;
      sessionSummaries.clear();
      for (const item of listResult.items) updateSummaryFromRaw(item);

      await new Promise<void>((resolveReady, rejectReady) => {
        let settled = false;
        const wsUrl = `${dshOrigin.replace(/^http:/, "ws:")}/api/remote.mux`;
        const ws = new WebSocket(wsUrl, {
          headers: {
            Cookie: dshCookie,
            Origin: dshOrigin,
          },
        } as any);
        muxSocket = ws;
        const timer = setTimeout(() => {
          if (!settled) {
            settled = true;
            rejectReady(new Error("连接 DSH 实时通道超时"));
          }
        }, 10000);

        ws.onopen = () => {
          sendMuxFrame({ type: "open", streamId: "events", endpoint: "$events", payload: { args: {} } });
          sendMuxFrame({ type: "open", streamId: "workspaces", endpoint: "workspace/follow", payload: { args: {} } });
          sendMuxFrame({ type: "open", streamId: "control", endpoint: "session/control", payload: { args: {} } });
        };

        ws.onmessage = (event) => {
          let packet: any;
          try { packet = JSON.parse(String(event.data)); } catch { return; }
          if (!packet || typeof packet !== "object") return;
          if (packet.type === "item") {
            const { streamId, value } = packet;
            if (streamId === "workspaces" && value) {
              if (value.type === "baseline" && value.value) {
                workspaceList = Array.isArray(value.value.items) ? value.value.items : [];
                workspaceOrder = workspaceList.map(w => w.workspaceId);
                archivedSessionIds = Array.isArray(value.value.archivedSessionIds) ? value.value.archivedSessionIds : [];
                pinnedSessionIds = Array.isArray(value.value.pinnedSessionIds) ? value.value.pinnedSessionIds : [];
                stateRevision++;
                if (!settled) {
                  settled = true;
                  clearTimeout(timer);
                  resolveReady();
                }
              } else if (value.type === "upsert" && value.workspace) {
                const idx = workspaceList.findIndex(w => w.workspaceId === value.workspace.workspaceId);
                if (idx >= 0) workspaceList[idx] = value.workspace;
                else workspaceList.unshift(value.workspace);
                stateRevision++;
              } else if (value.type === "remove" && typeof value.workspaceId === "string") {
                workspaceList = workspaceList.filter(w => w.workspaceId !== value.workspaceId);
                workspaceOrder = workspaceOrder.filter(id => id !== value.workspaceId);
                stateRevision++;
              } else if (value.type === "order" && Array.isArray(value.workspaceIds)) {
                workspaceOrder = value.workspaceIds;
                const map = new Map(workspaceList.map(w => [w.workspaceId, w]));
                workspaceList = workspaceOrder.map(id => map.get(id)).filter((w): w is WorkspaceItem => Boolean(w));
                stateRevision++;
              } else if (value.type === "archived" && Array.isArray(value.archivedSessionIds)) {
                archivedSessionIds = value.archivedSessionIds;
                stateRevision++;
              } else if (value.type === "pinned" && Array.isArray(value.pinnedSessionIds)) {
                pinnedSessionIds = value.pinnedSessionIds;
                stateRevision++;
              }
            } else if (streamId === "control" && value) {
              if (value.type === "baseline" && value.value?.projections) {
                for (const [sid, block] of Object.entries<any>(value.value.projections)) {
                  if (block?.values) {
                    sessionProjections.set(sid, { ...(sessionProjections.get(sid) ?? {}), ...block.values });
                    const sum = sessionSummaries.get(sid);
                    if (sum && typeof block.values.title === "string" && block.values.title.trim()) {
                      sum.title = block.values.title.trim();
                    }
                    const active = activeSessionFollow;
                    if (active && active.sessionId === sid) {
                      Object.assign(active.projections, block.values);
                      active.revision++;
                    }
                  }
                }
                stateRevision++;
              } else if (value.type === "projection" && typeof value.sessionId === "string") {
                const current = sessionProjections.get(value.sessionId) ?? {};
                current[value.key] = value.value;
                sessionProjections.set(value.sessionId, current);
                const sum = sessionSummaries.get(value.sessionId);
                if (sum) {
                  if (value.key === "title" && typeof value.value === "string" && value.value.trim()) {
                    sum.title = value.value.trim();
                  } else if (value.key === "sessionListMetadata" && value.value && typeof value.value === "object") {
                    if (typeof value.value.blank === "boolean") sum.blank = value.value.blank;
                    if (typeof value.value.lastPromptAt === "number") sum.updatedAt = Math.max(sum.updatedAt, value.value.lastPromptAt);
                  }
                }
                const active = activeSessionFollow;
                if (active && active.sessionId === value.sessionId) {
                  active.projections[value.key] = value.value;
                  active.revision++;
                }
                stateRevision++;
              }
            } else if (streamId === "events" && value) {
              if (value.type === "emit" && Array.isArray(value.args)) {
                if (value.event === "api-session/added") {
                  updateSummaryFromRaw(value.args[0]);
                } else if (value.event === "api-session/removed" && typeof value.args[0] === "string") {
                  sessionSummaries.delete(value.args[0]);
                  stateRevision++;
                } else if (value.event === "api-session/status" && typeof value.args[0] === "string") {
                  const sum = sessionSummaries.get(value.args[0]);
                  if (sum) {
                    sum.running = Boolean(value.args[1]);
                    if (sum.running) sum.error = undefined;
                    stateRevision++;
                  }
                } else if (value.event === "api-session/activity" && typeof value.args[0] === "string") {
                  const sum = sessionSummaries.get(value.args[0]);
                  if (sum && typeof value.args[1] === "number") {
                    sum.updatedAt = Math.max(sum.updatedAt, value.args[1]);
                    sum.blank = false;
                    stateRevision++;
                  }
                } else if (value.event === "api-session/error" && typeof value.args[0] === "string") {
                  const sum = sessionSummaries.get(value.args[0]);
                  if (sum) {
                    sum.error = typeof value.args[1] === "string" ? value.args[1] : "对话执行失败";
                    sum.running = false;
                    stateRevision++;
                  }
                }
              }
            } else if (activeSessionFollow && streamId === activeSessionFollow.streamId) {
              handleSessionFollowFrame(activeSessionFollow, value);
            }
          }
        };

        ws.onerror = () => {
          if (!settled) {
            settled = true;
            clearTimeout(timer);
            rejectReady(new Error("DSH WebSocket 连接失败"));
          }
        };
      });

      if (workspaceList.length === 0 && installation) {
        const localWorkspaceFile = await readOptional(join(installation.home, "storages", "workspace.json"));
        if (localWorkspaceFile) {
          try {
            const parsed = JSON.parse(localWorkspaceFile) as {
              global?: { workspaceIds?: unknown };
              tables?: { workspaces?: Record<string, { path?: unknown }> };
            };
            const ids = Array.isArray(parsed.global?.workspaceIds) ? parsed.global!.workspaceIds : [];
            const table = parsed.tables?.workspaces ?? {};
            const pathsToImport: string[] = [];
            for (const id of ids) {
              const p = typeof id === "string" ? table[id]?.path : undefined;
              if (typeof p === "string" && isAbsolute(p)) pathsToImport.push(p);
            }
            for (const p of pathsToImport.slice(0, 12)) {
              const info = await stat(p).catch(() => undefined);
              if (info?.isDirectory()) {
                await dshRpc("workspace/create", { request: { path: p } }).catch(() => {});
              }
            }
          } catch { /* 忽略本地工作区导入异常 */ }
        }
      }
    }

    async function subscribeSession(sessionId: string) {
      if (!sessionId) return null;
      if (activeSessionFollow?.sessionId === sessionId && activeSessionFollow.header) {
        return buildConversationView(activeSessionFollow, sessionSummaries.get(sessionId));
      }
      if (activeSessionFollow) {
        sendMuxFrame({ type: "cancel", streamId: activeSessionFollow.streamId });
        activeSessionFollow = null;
      }
      const streamId = `session-${randomUUID()}`;
      const followed: FollowedSessionState = {
        sessionId,
        streamId,
        header: null,
        records: [],
        projections: { ...(sessionProjections.get(sessionId) ?? {}) },
        activeAttempt: null,
        revision: 0,
      };
      activeSessionFollow = followed;
      sendMuxFrame({
        type: "open",
        streamId,
        endpoint: "session/follow",
        payload: {
          args: {
            request: {
              address: { kind: "session", sessionId },
              assistantStream: true,
            },
          },
        },
      });
      const startWait = Date.now();
      while (activeSessionFollow === followed && !followed.header && Date.now() - startWait < 3000) {
        await new Promise(r => setTimeout(r, 25));
      }
      return buildConversationView(followed, sessionSummaries.get(sessionId));
    }

    function buildStateSnapshot() {
      const archivedSet = new Set(archivedSessionIds);
      const pinnedSet = new Set(pinnedSessionIds);
      const allSessions = [...sessionSummaries.values()]
        .filter(item => item.origin !== "subagent")
        .sort((a, b) => {
          const ap = pinnedSet.has(a.sessionId) ? 1 : 0;
          const bp = pinnedSet.has(b.sessionId) ? 1 : 0;
          if (ap !== bp) return bp - ap;
          return b.updatedAt - a.updatedAt;
        });

      const activeView = activeSessionFollow
        ? buildConversationView(activeSessionFollow, sessionSummaries.get(activeSessionFollow.sessionId))
        : null;

      let effectiveCatalog = { default: null, groups: [] as any[] };
      if (models.length > 0) {
        const codaGroup = {
          id: "coda",
          name: identity ? `Coda Bot · ${tenantLabel(siteId)}` : "Coda Bot · 离线供应商",
          models: models.map(m => ({
            id: m.modelId,
            name: m.label,
            category: m.category || m.providerLabel || m.group || m.vendor,
            categoryOrder: m.categoryOrder,
          })),
        };
        const rawGroups: any[] = Array.isArray(modelCatalogCache?.groups) ? modelCatalogCache.groups : [];
        const existingModels = rawGroups
          .filter(g => isCodaProvider(g?.id) && Array.isArray(g?.models))
          .flatMap(g => g.models);
        const metadataByModel = new Map(models.map(m => [m.modelId, m]));
        const seenIds = new Set<string>();
        const mergedModels = existingModels
          .filter((item: any) => {
            if (!metadataByModel.has(item?.id) || seenIds.has(item.id)) return false;
            seenIds.add(item.id);
            return true;
          })
          .map((item: any) => {
            const meta = metadataByModel.get(item.id)!;
            return {
              ...item,
              category: meta.category || meta.providerLabel || meta.group || meta.vendor,
              categoryOrder: meta.categoryOrder,
            };
          });
        const mergedCodaGroup = mergedModels.length > 0
          ? {
              ...codaGroup,
              models: [
                ...mergedModels,
                ...codaGroup.models.filter(item => !seenIds.has(item.id)),
              ],
            }
          : codaGroup;
        effectiveCatalog = {
          ...(modelCatalogCache ?? {}),
          default: { provider: "coda", model: models[0]!.modelId },
          groups: [mergedCodaGroup],
        };
      }

      return {
        running: Boolean(child && currentUrl),
        version: installation?.version ?? "",
        executable: installation?.executable ?? persistedState.selectedExecutable ?? "",
        siteId,
        accountModels: models.length,
        accountError,
        identityLost,
        revision: stateRevision,
        workspaces: workspaceList.map(w => ({
          ...w,
          sessions: w.sessionIds
            .map(id => sessionSummaries.get(id))
            .filter((s): s is SessionSummaryItem => s !== undefined && s.origin !== "subagent" && !archivedSet.has(s.sessionId))
            .sort((a, b) => {
              const ap = pinnedSet.has(a.sessionId) ? 1 : 0;
              const bp = pinnedSet.has(b.sessionId) ? 1 : 0;
              if (ap !== bp) return bp - ap;
              return b.updatedAt - a.updatedAt;
            }),
        })),
        sessions: allSessions.filter(s => !archivedSet.has(s.sessionId)),
        archivedSessions: allSessions.filter(s => archivedSet.has(s.sessionId)),
        archivedSessionIds,
        pinnedSessionIds,
        modelCatalog: effectiveCatalog,
        activeSession: activeView,
      };
    }

    async function inspectEnvironment() {
      const { compatible, incompatible } = await untilCancelled(findInstallations(customPaths), lifecycle.signal);
      let selected = persistedState.selectedExecutable
        ? compatible.find(item => item.executable === persistedState.selectedExecutable)
        : undefined;
      if (!selected && compatible.length > 0) {
        selected = compatible[0];
        if (selected && persistedState.selectedExecutable !== selected.executable) {
          await savePersistedState({ selectedExecutable: selected.executable });
        }
      }
      return {
        installed: Boolean(selected),
        selected: selected ?? null,
        installations: compatible,
        unsupportedVersion: !selected && incompatible.length > 0 ? incompatible[0]!.version : "",
        firstOpen: Boolean(selected) && !persistedState.firstOpenAcknowledged,
        installGuide: {
          npm: "npm install -g @deepseek-ai/dsh",
          pnpm: "pnpm add -g @deepseek-ai/dsh",
          requirement: "DeepSeek Harness 0.2.x",
        },
        running: Boolean(child && currentUrl),
        version: installation?.version ?? selected?.version ?? "",
        executable: installation?.executable ?? selected?.executable ?? "",
        siteId,
        accountModels: models.length,
        accountError,
        identityLost,
      };
    }

    async function stop() {
      if (cleanup) return cleanup;
      const closing = stopResources();
      cleanup = closing;
      try { await closing; } finally { if (cleanup === closing) cleanup = undefined; }
    }

    async function stopResources() {
      const runningProcess = child;
      child = undefined;
      currentUrl = "";
      dshOrigin = "";
      dshCookie = "";
      accountGeneration++;
      identity = undefined;
      activeSessionFollow = null;
      if (muxSocket) {
        try { muxSocket.close(); } catch {}
        muxSocket = undefined;
      }
      invalidateRequests();
      execution = new AbortController();
      clearInterval(stopIdentityWatch);
      stopIdentityWatch = undefined;
      const closingBridge = bridge;
      const closingMcp = mcp;
      const closingMcpApp = closeMcp;
      bridge = undefined;
      mcp = undefined;
      closeMcp = undefined;
      await Promise.all([closeServer(closingBridge), closeServer(closingMcp), closingMcpApp?.()]);
      if (runningProcess && runningProcess.exitCode === null && runningProcess.signalCode === null) {
        const exit = new Promise<void>(resolve => runningProcess.once("close", () => resolve()));
        runningProcess.kill("SIGTERM");
        const timer = setTimeout(() => runningProcess.kill("SIGKILL"), 3000);
        try { await exit; } finally { clearTimeout(timer); }
      }
      revokeNavigation?.();
      revokeNavigation = undefined;
      await writeAtomic(join(dshHome, "cordis.patch.yml"), "[]\n", { mode: 0o600 });
      await unlink(join(dshHome, "runtime.patch.yml")).catch((error: NodeJS.ErrnoException) => { if (error.code !== "ENOENT") throw error; });
    }

    async function start(input: any) {
      if (cleanup) await cleanup;
      if (disposed) throw new Error("模块已停用");
      const targetSite: TenantId = resolveTenantId(input?.siteId, "coda");
      if (child && currentUrl && installation) {
        if (targetSite !== siteId) {
          await stop();
        } else {
          return {
            url: currentUrl,
            version: installation.version,
            executable: installation.executable,
            accountModels: models.length,
            accountError,
            state: buildStateSnapshot(),
          };
        }
      }
      const { compatible, incompatible } = await untilCancelled(findInstallations(customPaths), lifecycle.signal);
      let requestedExecutable = typeof input?.executable === "string" && input.executable.trim()
        ? validateExecutable(input.executable)
        : persistedState.selectedExecutable;
      let targetInstallation = requestedExecutable
        ? compatible.find(item => item.executable === requestedExecutable)
        : undefined;
      if (!targetInstallation && !input?.executable && compatible.length > 0) {
        targetInstallation = compatible[0];
      }
      if (!targetInstallation) {
        if (incompatible.length > 0) {
          throw new Error(`当前只支持 DSH 0.2.x，检测到 ${incompatible[0]!.version}`);
        }
        throw new Error("未检测到可用的 DeepSeek Harness 程序，请先安装或手动定位");
      }
      installation = targetInstallation;
      if (persistedState.selectedExecutable !== installation.executable) {
        await savePersistedState({ selectedExecutable: installation.executable });
      }
      await mkdir(dshHome, { recursive: true, mode: 0o700 });
      await makeProfile(installation.home, dshHome);
      await untilCancelled(account(targetSite), lifecycle.signal);
      if (disposed) throw new Error("模块已停用");
      const instanceBridgeKey = randomBytes(32).toString("base64url");
      const instanceMcpKey = randomBytes(32).toString("base64url");
      const instanceGeneration = accountGeneration;
      const instanceSiteId = siteId;
      const instanceIdentity = identity;
      const instanceModels = [...models];
      const executionSignal = execution.signal;
      bridgeKey = instanceBridgeKey;
      mcpKey = instanceMcpKey;
      const bridgeServer: Server = createServer(async (request, response) => {
        const addr = bridgeServer.address();
        if (
          disposed ||
          executionSignal.aborted ||
          bridge !== bridgeServer ||
          accountGeneration !== instanceGeneration ||
          !addr ||
          typeof addr === "string" ||
          !localAddress(request.socket.remoteAddress) ||
          request.headers.host !== `127.0.0.1:${addr.port}` ||
          request.headers.origin ||
          !tokenMatches(request.headers.authorization, instanceBridgeKey)
        ) {
          return void response.writeHead(403).end();
        }
        if (request.method !== "POST" || (request.url !== "/v1/chat/completions" && request.url !== "/v1/responses")) {
          return void response.writeHead(404).end();
        }
        const isResponsesRoute = request.url === "/v1/responses";
        const attemptedProtocol: "openai-completions" | "openai-responses" = isResponsesRoute ? "openai-responses" : "openai-completions";
        const bound = instanceIdentity;
        if (identity !== bound || siteId !== instanceSiteId) {
          response.writeHead(409, { "Content-Type": "application/json" });
          return void response.end(JSON.stringify({ error: { message: "账号已切换，请刷新模型" } }));
        }
        if (!bound && models.length === 0) {
          response.writeHead(401, { "Content-Type": "application/json" });
          return void response.end(JSON.stringify({ error: { message: "当前账号未登录" } }));
        }
        const controller = new AbortController();
        const abortOnSignal = () => controller.abort();
        executionSignal.addEventListener("abort", abortOnSignal, { once: true });
        lifecycle.signal.addEventListener("abort", abortOnSignal, { once: true });
        activeRequests.add(controller);
        response.once("close", abortOnSignal);
        const assertActiveBinding = () => {
          if (
            disposed ||
            controller.signal.aborted ||
            executionSignal.aborted ||
            bridge !== bridgeServer ||
            accountGeneration !== instanceGeneration ||
            siteId !== instanceSiteId ||
            identity !== bound
          ) {
            throw Object.assign(new Error("账号已切换，请刷新模型"), { status: 409 });
          }
        };
        try {
          const chunks: Buffer[] = [];
          let bytes = 0;
          for await (const chunk of request) {
            assertActiveBinding();
            bytes += chunk.length;
            if (bytes > 256 * 1024 * 1024) throw Object.assign(new Error("请求体过大"), { status: 413 });
            chunks.push(chunk);
          }
          assertActiveBinding();
          const body = JSON.parse(Buffer.concat(chunks).toString("utf8"));
          if (!body || typeof body !== "object" || Array.isArray(body) || typeof body.model !== "string" || (body.tools !== undefined && (!Array.isArray(body.tools) || body.tools.length > 1024))) {
            throw Object.assign(new Error("模型请求无效"), { status: 400 });
          }
          if (isResponsesRoute) {
            const validInput = (typeof body.input === "string" && body.input.length > 0 && body.input.length <= 4_000_000)
              || (Array.isArray(body.input) && body.input.length >= 1 && body.input.length <= 20000 && body.input.every((item: unknown) => item && typeof item === "object" && !Array.isArray(item)));
            if (!validInput) throw Object.assign(new Error("Responses 请求输入无效"), { status: 400 });
          } else {
            if (!Array.isArray(body.messages) || body.messages.length < 1 || body.messages.length > 20000) throw Object.assign(new Error("模型请求无效"), { status: 400 });
            if (body.messages.some((message: unknown) => !message || typeof message !== "object" || Array.isArray(message))) throw Object.assign(new Error("模型消息格式无效"), { status: 400 });
          }
          const usesTools = Boolean(body.tools?.length) || (isResponsesRoute
            ? Array.isArray(body.input) && body.input.some((item: any) => ["function_call", "custom_tool_call", "function_call_output", "custom_tool_call_output"].includes(item?.type))
            : body.messages.some((message: any) => message.role === "tool" || message.tool_calls?.length));

          const syncOverlayAfterProtocolFallback = async (
            catalogModelId: string,
            probeModelId: string,
            scopeKey: string | undefined,
            protocolMode?: string,
          ): Promise<boolean> => {
            if (!scopeKey || protocolMode === "openai-completions" || protocolMode === "openai-responses") return false;
            host.reportProtocolOutcome?.({ modelId: probeModelId, scopeKey, unsupported: attemptedProtocol });
            const nextProtocol: "openai-completions" | "openai-responses" = attemptedProtocol === "openai-responses"
              ? "openai-completions"
              : "openai-responses";
            let changed = false;
            for (const list of [models, instanceModels]) {
              for (const entry of list) {
                if (entry.modelId === catalogModelId && entry.protocol !== nextProtocol) {
                  entry.protocol = nextProtocol;
                  changed = true;
                }
              }
            }
            if (changed && installation && !disposed && accountGeneration === instanceGeneration && identity === bound) {
              await queueOverlayWrite(installation.executable).catch(() => {});
              const activeId = activeSessionFollow?.sessionId;
              const activeSel = activeSessionFollow?.projections?.modelSelection?.next || activeSessionFollow?.projections?.modelSelection?.lastUsed;
              if (activeId && activeSel?.model === catalogModelId && isCodaProvider(activeSel?.provider)) {
                await dshRpc("session/selectModel", {
                  request: { sessionId: activeId, provider: dshProviderForModel(catalogModelId), model: catalogModelId },
                }).catch(() => {});
              }
            }
            return changed;
          };

          const forwardToCustom = async (preferredProviderId?: string) => {
            const customModel = host.resolveCustomModel ? await host.resolveCustomModel(body.model, preferredProviderId) : null;
            assertActiveBinding();
            if (!customModel || !customModel.model.streaming) {
              throw Object.assign(new Error("所选模型不在已启用的离线自定义供应商内"), { status: 403 });
            }
            if (usesTools && !customModel.model.toolCalls) {
              throw Object.assign(new Error("所选模型未开放工具调用"), { status: 400 });
            }
            const headers: Record<string, string> = { "Content-Type": "application/json" };
            if (customModel.apiKey) headers.Authorization = `Bearer ${customModel.apiKey}`;
            const upstreamPath = isResponsesRoute ? "responses" : "chat/completions";
            const upstreamPayload = isResponsesRoute
              ? { ...body, model: customModel.upstreamModelId, store: false }
              : { ...body, model: customModel.upstreamModelId };
            const upstream = await fetch(`${customModel.v1BaseUrl}/${upstreamPath}`, {
              method: "POST",
              headers,
              body: JSON.stringify(upstreamPayload),
              redirect: "error",
              signal: controller.signal,
            });
            if (!upstream.ok) {
              let errText = "";
              try { errText = (await upstream.text()).slice(0, 8192); } catch { await upstream.body?.cancel().catch(() => {}); }
              let switched = false;
              if (isBridgeFallbackEligible(upstream.status, errText, upstream.headers, false)) {
                switched = await syncOverlayAfterProtocolFallback(
                  customModel.model.modelId,
                  customModel.upstreamModelId,
                  customModel.scopeKey,
                  customModel.model.protocolMode,
                );
              }
              const statusCode = upstream.status >= 400 && upstream.status < 600 ? upstream.status : 502;
              response.writeHead(statusCode, { "Content-Type": "application/json", "Cache-Control": "no-store" });
              response.end(JSON.stringify({
                error: {
                  message: switched
                    ? `已探测到供应商不支持当前协议并自动切换至备用协议，请重新发送消息`
                    : `自定义供应商请求未完成（HTTP ${upstream.status}）`,
                },
              }));
              return;
            }
            if (customModel.scopeKey) {
              host.reportProtocolOutcome?.({ modelId: customModel.upstreamModelId, scopeKey: customModel.scopeKey, verified: attemptedProtocol });
            }
            response.writeHead(upstream.status, {
              "Content-Type": upstream.headers.get("content-type") ?? "application/json",
              "Cache-Control": "no-store",
              "X-Accel-Buffering": "no",
            });
            if (upstream.body) for await (const chunk of upstream.body) { if (controller.signal.aborted) break; response.write(chunk); }
            response.end();
          };

          // 自定义模型只按本机供应商配置转发，不读取账号会话、不请求网关，登录与否都可用。
          const customTarget = instanceModels.find(item => item.modelId === body.model && item.streaming && item.customProviderId);
          if (customTarget) {
            await forwardToCustom(customTarget.customProviderId);
            return;
          }
          if (!bound) throw Object.assign(new Error("所选模型不在当前离线供应商目录内"), { status: 403 });

          const session = await host.siteSession(instanceSiteId);
          assertActiveBinding();
          if (!sameIdentity(session, bound)) throw Object.assign(new Error("账号已切换，请刷新模型"), { status: 409 });
          const available = await host.listModels(instanceSiteId);
          assertActiveBinding();
          const verified = await host.siteSession(instanceSiteId);
          assertActiveBinding();
          if (!sameIdentity(verified, bound)) throw Object.assign(new Error("账号已切换，请刷新模型"), { status: 409 });
          const model = available.find(item => item.modelId === body.model && item.streaming);
          if (!model) throw Object.assign(new Error("所选模型不在当前账号权益内"), { status: 403 });
          if (usesTools && !model.toolCalls) throw Object.assign(new Error("所选模型未开放工具调用"), { status: 400 });
          if (model.customProviderId) {
            await forwardToCustom(model.customProviderId);
            return;
          }
          const origin = new URL(host.gatewayOrigin());
          if ((origin.protocol !== "https:" && !(origin.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(origin.hostname))) || origin.username || origin.password || origin.pathname !== "/" || origin.search || origin.hash) throw new Error("站点地址无效");
          const rawIdempotencyKey = request.headers["idempotency-key"];
          if (Array.isArray(rawIdempotencyKey)) throw Object.assign(new Error("Idempotency-Key 头无效"), { status: 400 });
          const idempotencyKey = rawIdempotencyKey !== undefined
            ? (/^[A-Za-z0-9._:-]{1,128}$/.test(rawIdempotencyKey.trim()) ? rawIdempotencyKey.trim() : (() => { throw Object.assign(new Error("Idempotency-Key 头无效"), { status: 400 }); })())
            : randomUUID();
          assertActiveBinding();
          const gatewayScope = host.gatewayScopeKey?.(instanceSiteId, model.group);
          const gatewayPath = isResponsesRoute ? "/v1/responses" : "/v1/chat/completions";
          const gatewayBody = isResponsesRoute ? { ...body, store: false } : body;
          let upstream: Response;
          if (verified.viaAccountVaultProxy && verified.gatewayProxyBaseUrl) {
            upstream = await fetch(`${verified.gatewayProxyBaseUrl}${gatewayPath}`, {
              method: "POST",
              headers: {
                "Content-Type": "application/json",
                Authorization: `Bearer ${verified.credentials.accessToken}`,
                "Idempotency-Key": idempotencyKey,
                "x-coda-account-tenant": verified.tenant,
                ...(verified.accountEpoch !== undefined ? { "x-coda-account-epoch": String(verified.accountEpoch) } : {}),
              },
              body: JSON.stringify(gatewayBody),
              redirect: "error",
              signal: controller.signal,
            });
          } else {
            const safeGatewayFetch = createSafeOutboundFetch([origin.origin], 32 * 1024 * 1024, { timeoutMs: 120000, allowFakeIp: true });
            upstream = await safeGatewayFetch(`${origin.origin}${gatewayPath}`, { method: "POST", headers: { "Content-Type": "application/json", Authorization: `Bearer ${verified.credentials.accessToken}`, "Idempotency-Key": idempotencyKey }, body: JSON.stringify(gatewayBody), redirect: "error", signal: controller.signal });
          }
          if (!upstream.ok) {
            let errText = "";
            try { errText = (await upstream.text()).slice(0, 16384); } catch { await upstream.body?.cancel().catch(() => {}); }
            let switched = false;
            if (isBridgeFallbackEligible(upstream.status, errText, upstream.headers, true)) {
              switched = await syncOverlayAfterProtocolFallback(model.modelId, model.modelId, gatewayScope, model.protocolMode);
            }
            response.writeHead(upstream.status, { "Content-Type": upstream.headers.get("content-type") ?? "application/json", "Cache-Control": "no-store" });
            response.end(
              switched
                ? JSON.stringify({ error: { code: "endpoint_not_supported", no_charge: true, message: "已探测到该模型协议变更并自动切换路由，请重新发送消息" } })
                : (errText || JSON.stringify({ error: { message: `网关请求未完成（HTTP ${upstream.status}）` } })),
            );
            return;
          }
          if (gatewayScope) {
            host.reportProtocolOutcome?.({ modelId: model.modelId, scopeKey: gatewayScope, verified: attemptedProtocol });
          }
          response.writeHead(upstream.status, { "Content-Type": upstream.headers.get("content-type") ?? "application/json", "Cache-Control": "no-store", "X-Accel-Buffering": "no" });
          if (upstream.body) for await (const chunk of upstream.body) { if (controller.signal.aborted) break; response.write(chunk); }
          response.end();
        } catch (error) {
          if (response.headersSent) {
            response.destroy();
          } else {
            response.writeHead((error as { status?: number }).status ?? 503, { "Content-Type": "application/json" });
            if (!response.destroyed) response.end(JSON.stringify({ error: { message: (error as { status?: number }).status && (error as { status: number }).status < 500 ? (error as Error).message : "模型请求未完成，结果待确认" } }));
          }
        } finally {
          executionSignal.removeEventListener("abort", abortOnSignal);
          lifecycle.signal.removeEventListener("abort", abortOnSignal);
          activeRequests.delete(controller);
        }
      });
      bridge = bridgeServer;
      const isGenerationTool = (name: string) => ["listMediaModels", "generateImage", "generateVideo", "generateAudio", "getMediaStatus", "generateMusic", "getMusicStatus", "recoverMusic", "stopMusic", "getMusicConnection", "listMusicWorks", "createMusicUpload", "sendMusicUpload", "getMusicUpload", "removeMusicUpload", "resolveMusicBilibili", "extractMusicBilibili"].includes(name);
      let mcpServer: Server | undefined;
      const mcpApp = host.createMcpApp(
        request => {
          const addr = mcpServer?.address();
          return !disposed && !executionSignal.aborted && mcp === mcpServer && accountGeneration === instanceGeneration && Boolean(addr && typeof addr !== "string") && localAddress(request.socket.remoteAddress) && request.get("host") === `127.0.0.1:${(addr as AddressInfo).port}` && !request.get("origin") && tokenMatches(request.get("authorization"), instanceMcpKey);
        },
        tools => tools.map(tool => {
          if (!isGenerationTool(tool.name)) return { ...tool, execute: (input, signal) => tool.execute(input, AbortSignal.any([signal, lifecycle.signal, executionSignal])) };
          return {
            ...tool,
            description: `${tool.description} 使用 Coda Bot 账号的独立素材工作区，结果不会修改开发目录。引用素材路径相对该素材工作区。图片、视频、音频生成必须由调用方提供唯一 requestId；结果未知时保留同一标识查询，不要重新提交。`,
            async execute(input, signal) {
              if (["generateImage", "generateVideo", "generateAudio"].includes(tool.name)) {
                const args = input.args;
                if (!args || typeof args !== "object" || Array.isArray(args) || typeof (args as Record<string, unknown>).requestId !== "string" || !/^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test((args as Record<string, string>).requestId!)) throw new Error("生成媒体必须提供唯一的 UUID requestId");
              }
              const bound = instanceIdentity;
              if (!bound || identity !== bound || siteId !== instanceSiteId || accountGeneration !== instanceGeneration) throw new Error("请先登录 Coda Bot 账号并刷新模型");
              if (!/^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(bound.userId)) throw new Error("当前账号标识无效");
              const session = await host.siteSession(instanceSiteId);
              if (identity !== bound || siteId !== instanceSiteId || accountGeneration !== instanceGeneration || !sameIdentity(session, bound)) throw new Error("账号已切换，请刷新模型");
              const workspace = join(root, "media", instanceSiteId, bound.userId);
              await mkdir(workspace, { recursive: true, mode: 0o700 });
              if (identity !== bound || siteId !== instanceSiteId || accountGeneration !== instanceGeneration || executionSignal.aborted || signal.aborted) throw new Error("账号或模块状态已变更");
              const manifestPath = join(workspace, ".coda.json");
              const current = await lstat(manifestPath).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return; throw error; });
              if (!current) await writeAtomic(manifestPath, `${JSON.stringify({ formatVersion: 1, projectId: crypto.randomUUID(), origin: "desktop", siteId: instanceSiteId, userId: bound.userId, canvas: "canvas.json", assets: [] })}\n`, { exclusive: true, mode: 0o600 }).catch((error: NodeJS.ErrnoException) => { if (error.code !== "EEXIST") throw error; });
              const info = await lstat(manifestPath);
              if (!info.isFile() || info.isSymbolicLink()) throw new Error("素材工作区清单必须是普通文件");
              const manifest = JSON.parse(await readFile(manifestPath, "utf8"));
              if (manifest.siteId !== instanceSiteId || manifest.userId !== bound.userId) throw new Error("素材工作区账号或站点不匹配");
              if (identity !== bound || siteId !== instanceSiteId || accountGeneration !== instanceGeneration || executionSignal.aborted || signal.aborted) throw new Error("账号或模块状态已变更");
              const result = await tool.execute({ ...input, target: { directory: workspace } }, AbortSignal.any([signal, lifecycle.signal, executionSignal]));
              const message = { workspace, result };
              return { content: [{ type: "text", text: JSON.stringify(message) }], details: message };
            },
          };
        }),
      );
      closeMcp = typeof mcpApp.closeMcp === "function" ? () => mcpApp.closeMcp() : undefined;
      mcpServer = createServer(mcpApp);
      mcp = mcpServer;
      try {
        const executable = installation.executable;
        await Promise.all([listen(bridge), listen(mcp)]);
        const command = await launchArgs(executable, ["--profile", "web", "--patch", join(dshHome, "runtime.patch.yml"), "--host", "127.0.0.1", "--port", "0", "--no-open"]);
        const script = process.platform === "win32" && executable.toLowerCase().endsWith(".cmd") ? command.args[0]! : await realpath(executable);
        await writeOverlay(script);
        if (disposed) throw new Error("模块已停用");
        const path = [dirname(command.executable), dirname(executable), process.env.PATH].filter(Boolean).join(delimiter);
        child = spawn(command.executable, command.args, { cwd: dshHome, env: { ...process.env, PATH: path, DSH_HOME: dshHome, DSH_TELEMETRY_DISABLED: "1", DSH_TELEMETRY_MODE: "DISABLED", CODA_DSH_BRIDGE_KEY: bridgeKey }, stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
        const launched = child;
        let stdout = "";
        let stderr = "";
        launched.stderr.on("data", chunk => { stderr = (stderr + chunk.toString()).slice(-4000); });
        currentUrl = await new Promise<string>((done, reject) => {
          const timer = setTimeout(() => finish(new Error("DSH 启动超时")), 30000);
          const finish = (error?: Error, value?: string) => {
            clearTimeout(timer);
            lifecycle.signal.removeEventListener("abort", abort);
            if (error) reject(error); else done(value!);
          };
          const abort = () => finish(new Error("模块已停用"));
          lifecycle.signal.addEventListener("abort", abort, { once: true });
          if (lifecycle.signal.aborted) abort();
          launched.once("error", error => finish(error));
          launched.once("close", () => finish(new Error(`DSH 启动失败：${stderr.replace(/Bearer\s+\S+/gi, "[隐藏]").slice(-500)}`)));
          launched.stdout.on("data", chunk => {
            stdout = (stdout + chunk.toString()).slice(-10000);
            const match = /dsh web:\s+(http:\/\/127\.0\.0\.1:\d+\/\?token=[A-Za-z0-9_-]+)/.exec(stdout);
            if (match) finish(undefined, match[1]!);
          });
        });
        if (disposed) throw new Error("模块已停用");
        const parsedOrigin = new URL(currentUrl).origin;
        if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(parsedOrigin)) throw new Error("DSH 返回了无效的本机地址");
        revokeNavigation = host.allowLocalNavigation(parsedOrigin);
        launched.once("close", () => { if (child === launched) void stop().catch(error => console.error("DSH 关闭失败", error)); });
        await connectDshGateway();
        stopIdentityWatch = setInterval(() => {
          const expected = identity;
          if (!expected) return;
          void host.siteSession(siteId).then(session => {
            if (identity === expected && !sameIdentity(session, expected)) {
              identity = undefined;
              identityLost = true;
              invalidateRequests();
            }
          }, () => { if (identity === expected) { identity = undefined; identityLost = true; invalidateRequests(); } });
        }, 5000);
        stopIdentityWatch.unref?.();
        return {
          url: currentUrl,
          version: installation.version,
          executable: installation.executable,
          accountModels: models.length,
          accountError,
          state: buildStateSnapshot(),
        };
      } catch (error) { await stop(); throw error; }
    }

    async function checkAndSyncAccountIfNeeded(targetSite: TenantId) {
      if (pendingStart || pendingRefresh || disposed) return;
      const anyRunning = [...sessionSummaries.values()].some(s => s.running);
      if (anyRunning) return;
      try {
        const session = await host.siteSession(targetSite);
        if (!identity || !sameIdentity(session, identity) || siteId !== targetSite || models.length === 0) {
          const previousSessionId = activeSessionFollow?.sessionId;
          const executable = installation?.executable ?? persistedState.selectedExecutable;
          await stop();
          await start({ executable, siteId: targetSite });
          if (previousSessionId) await subscribeSession(previousSessionId).catch(() => {});
        }
      } catch (error) {
        if (!identity) {
          accountError = error instanceof Error ? error.message : "尚未登录账号";
        }
      }
    }

    async function ensureStarted(site?: TenantId, executable?: string) {
      if (pendingRefresh) return pendingRefresh;
      if (pendingStart) return pendingStart;
      const targetSite: TenantId = resolveTenantId(site, siteId);
      if (child && currentUrl && targetSite === siteId && (!executable || executable === installation?.executable)) {
        if (!identity || models.length === 0) {
          await checkAndSyncAccountIfNeeded(targetSite);
        }
        return {
          url: currentUrl,
          version: installation!.version,
          executable: installation!.executable,
          accountModels: models.length,
          accountError,
          state: buildStateSnapshot(),
        };
      }
      const starting = start({ executable, siteId: targetSite });
      pendingStart = starting;
      try { return await starting; } finally { if (pendingStart === starting) pendingStart = undefined; }
    }

    return {
      view,
      async dispatch(action: string, input: any) {
        if (action === "scan" || action === "inspect") {
          return inspectEnvironment();
        }
        if (action === "acknowledge") {
          const env = await inspectEnvironment();
          await savePersistedState({
            firstOpenAcknowledged: true,
            acknowledgedVersion: env.selected?.version ?? env.version,
          });
          return { acknowledged: true };
        }
        if (action === "register" || action === "locate") {
          const candidates = await resolveCandidatePath(input?.path);
          let matched: { executable: string; version: string } | undefined;
          let lastError: Error | undefined;
          for (const candidate of candidates) {
            try {
              const info = await stat(candidate);
              if (!info.isFile()) continue;
              const version = await versionOf(candidate);
              if (!/^0\.2\./.test(version)) {
                lastError = new Error(`当前只支持 DSH 0.2.x，检测到 ${version}`);
                continue;
              }
              matched = { executable: candidate, version };
              break;
            } catch (error) {
              lastError = error instanceof Error ? error : new Error("不是可用的 DeepSeek Harness 程序");
            }
          }
          if (!matched) {
            throw lastError ?? new Error("在指定位置未找到可用的 DeepSeek Harness (0.2.x) 可执行程序");
          }
          if (!customPaths.includes(matched.executable)) {
            customPaths.unshift(matched.executable);
            await writeAtomic(installationsFilePath, JSON.stringify(customPaths), { mode: 0o600 });
          }
          await savePersistedState({ selectedExecutable: matched.executable });
          if (child && installation?.executable !== matched.executable) {
            await stop();
          }
          return {
            executable: matched.executable,
            version: matched.version,
            environment: await inspectEnvironment(),
          };
        }
        if (disposed) throw new Error("模块已停用");
        if (action === "importCredentials") {
          throw Object.assign(new Error("受管 DSH 仅允许通过 Coda Bot 账号网关访问模型，不支持导入本地凭据"), { status: 403 });
        }
        if (action === "start" || action === "ensureRunning") {
          return ensureStarted(input?.siteId, input?.executable);
        }
        if (action === "stop") {
          if (pendingRefresh) await pendingRefresh.catch(() => {});
          if (pendingStart) await pendingStart.catch(() => {});
          await stop();
          return {};
        }
        if (action === "status") {
          return {
            running: Boolean(child && currentUrl),
            identityLost,
            accountModels: models.length,
            version: installation?.version ?? "",
            executable: installation?.executable ?? persistedState.selectedExecutable ?? "",
          };
        }
        if (action === "state") {
          const targetSite: TenantId = resolveTenantId(input?.siteId, siteId);
          if (!child || !currentUrl || targetSite !== siteId) {
            await ensureStarted(targetSite);
          } else if ((!identity || models.length === 0) && Date.now() - lastAccountCheckAt > 4000) {
            lastAccountCheckAt = Date.now();
            await checkAndSyncAccountIfNeeded(targetSite);
          }
          if (typeof input?.sessionId === "string") {
            const targetSessionId = input.sessionId.trim();
            if (targetSessionId) {
              await subscribeSession(targetSessionId);
            } else if (activeSessionFollow) {
              sendMuxFrame({ type: "cancel", streamId: activeSessionFollow.streamId });
              activeSessionFollow = null;
            }
          }
          return buildStateSnapshot();
        }
        if (action === "refresh") {
          if (pendingRefresh) throw new Error("正在刷新模型，请稍候");
          const refreshing = (async () => {
            if (pendingStart) await pendingStart.catch(() => {});
            const previousSessionId = activeSessionFollow?.sessionId;
            const executable = installation?.executable ?? persistedState.selectedExecutable;
            await stop();
            const started = await start({ executable, siteId: input?.siteId ?? siteId });
            if (previousSessionId) await subscribeSession(previousSessionId).catch(() => {});
            return { ...started, state: buildStateSnapshot() };
          })();
          pendingRefresh = refreshing;
          try { return await refreshing; } finally { if (pendingRefresh === refreshing) pendingRefresh = undefined; }
        }
        if (action === "createWorkspace") {
          if (!child || !currentUrl) await ensureStarted();
          const path = validateExecutable(input?.path);
          const created = await dshRpc<{ workspace: WorkspaceItem; created: boolean }>("workspace/create", { request: { path } });
          const idx = workspaceList.findIndex(w => w.workspaceId === created.workspace.workspaceId);
          if (idx >= 0) workspaceList[idx] = created.workspace;
          else workspaceList.unshift(created.workspace);
          return { workspace: created.workspace, state: buildStateSnapshot() };
        }
        if (action === "renameWorkspace") {
          if (!child || !currentUrl) await ensureStarted();
          const workspaceId = String(input?.workspaceId ?? "").trim();
          const title = String(input?.title ?? "").trim();
          if (!workspaceId || !title) throw new Error("项目名称不能为空");
          const renamed = await dshRpc<{ workspace: WorkspaceItem }>("workspace/rename", { request: { workspaceId, title } });
          const idx = workspaceList.findIndex(w => w.workspaceId === workspaceId);
          if (idx >= 0) workspaceList[idx] = renamed.workspace;
          return { workspace: renamed.workspace, state: buildStateSnapshot() };
        }
        if (action === "deleteWorkspace") {
          if (!child || !currentUrl) await ensureStarted();
          const workspaceId = String(input?.workspaceId ?? "").trim();
          if (!workspaceId) throw new Error("项目标识无效");
          await dshRpc("workspace/delete", { request: { workspaceId } });
          workspaceList = workspaceList.filter(w => w.workspaceId !== workspaceId);
          return { state: buildStateSnapshot() };
        }
        if (action === "createSession") {
          if (!child || !currentUrl) await ensureStarted();
          const workspaceId = typeof input?.workspaceId === "string" && input.workspaceId.trim() ? input.workspaceId.trim() : undefined;
          const cwd = !workspaceId && typeof input?.cwd === "string" && input.cwd.trim() ? validateExecutable(input.cwd) : undefined;
          const created = await dshRpc<{ sessionId: string; agentPreset?: string }>("session/create", {
            request: {
              ...(workspaceId ? { workspaceId } : {}),
              ...(cwd ? { cwd } : {}),
            },
          });
          const ws = workspaceId ? workspaceList.find(w => w.workspaceId === workspaceId) : undefined;
          if (ws && !ws.sessionIds.includes(created.sessionId)) {
            ws.sessionIds = [created.sessionId, ...ws.sessionIds];
          }
          if (!sessionSummaries.has(created.sessionId)) {
            sessionSummaries.set(created.sessionId, {
              sessionId: created.sessionId,
              title: "新对话",
              updatedAt: Date.now(),
              running: false,
              blank: true,
              cwd: ws?.path ?? cwd ?? homedir(),
            });
          }
          await subscribeSession(created.sessionId);
          return { sessionId: created.sessionId, state: buildStateSnapshot() };
        }
        if (action === "openSession") {
          if (!child || !currentUrl) await ensureStarted();
          const sessionId = String(input?.sessionId ?? "").trim();
          if (!sessionId) throw new Error("会话标识无效");
          await subscribeSession(sessionId);
          return { state: buildStateSnapshot() };
        }
        if (action === "renameSession") {
          if (!child || !currentUrl) await ensureStarted();
          const sessionId = String(input?.sessionId ?? "").trim();
          const title = String(input?.title ?? "").trim();
          if (!sessionId || !title) throw new Error("会话标题不能为空");
          await dshRpc("session/rename", { request: { sessionId, title } });
          const sum = sessionSummaries.get(sessionId);
          if (sum) sum.title = title;
          if (activeSessionFollow?.sessionId === sessionId) {
            activeSessionFollow.projections.title = title;
          }
          return { state: buildStateSnapshot() };
        }
        if (action === "archiveSession") {
          if (!child || !currentUrl) await ensureStarted();
          const sessionId = String(input?.sessionId ?? "").trim();
          if (!sessionId) throw new Error("会话标识无效");
          const res = await dshRpc<{ archivedSessionIds: string[] }>("workspace/archiveSession", {
            request: { sessionId, stopActivity: true },
          });
          archivedSessionIds = res.archivedSessionIds;
          if (activeSessionFollow?.sessionId === sessionId) {
            sendMuxFrame({ type: "cancel", streamId: activeSessionFollow.streamId });
            activeSessionFollow = null;
          }
          return { state: buildStateSnapshot() };
        }
        if (action === "unarchiveSession") {
          if (!child || !currentUrl) await ensureStarted();
          const sessionId = String(input?.sessionId ?? "").trim();
          if (!sessionId) throw new Error("会话标识无效");
          const res = await dshRpc<{ archivedSessionIds: string[] }>("workspace/unarchiveSession", {
            request: { sessionId },
          });
          archivedSessionIds = res.archivedSessionIds;
          return { state: buildStateSnapshot() };
        }
        if (action === "pinSession" || action === "unpinSession") {
          if (!child || !currentUrl) await ensureStarted();
          const sessionId = String(input?.sessionId ?? "").trim();
          if (!sessionId) throw new Error("会话标识无效");
          const endpoint = action === "pinSession" ? "workspace/pinSession" : "workspace/unpinSession";
          const res = await dshRpc<{ pinnedSessionIds: string[] }>(endpoint, { request: { sessionId } });
          pinnedSessionIds = res.pinnedSessionIds;
          return { state: buildStateSnapshot() };
        }
        if (action === "selectModel") {
          if (!child || !currentUrl) await ensureStarted();
          const sessionId = String(input?.sessionId ?? "").trim();
          const provider = String(input?.provider ?? "").trim();
          const model = String(input?.model ?? "").trim();
          const reasoningEffort = typeof input?.reasoningEffort === "string" && input.reasoningEffort.trim()
            ? input.reasoningEffort.trim()
            : undefined;
          if (!sessionId || !provider || !model) throw new Error("模型选择参数不完整");
          if (models.length === 0) throw Object.assign(new Error("请先登录账号或在供应商管理中配置可用模型"), { status: 403 });
          if (!isCodaProvider(provider) || !models.some(item => item.modelId === model)) {
            throw Object.assign(new Error("所选模型不在当前可用范围内"), { status: 403 });
          }
          const res = await dshRpc<{ selected: any }>("session/selectModel", {
            request: {
              sessionId,
              provider: dshProviderForModel(model),
              model,
              ...(reasoningEffort ? { reasoningEffort } : {}),
            },
          });
          if (activeSessionFollow?.sessionId === sessionId) {
            activeSessionFollow.projections.modelSelection = {
              lastUsed: activeSessionFollow.projections.modelSelection?.lastUsed ?? null,
              next: res.selected ? { ...res.selected, provider: "coda" } : res.selected,
            };
          }
          return { selected: res.selected ? { ...res.selected, provider: "coda" } : res.selected, state: buildStateSnapshot() };
        }
        if (action === "sendPrompt") {
          if (!child || !currentUrl) await ensureStarted();
          const text = String(input?.text ?? "").trim();
          if (!text) throw new Error("发送内容不能为空");
          if (models.length === 0) throw Object.assign(new Error("请先登录账号或在供应商管理中配置可用模型"), { status: 403 });
          const requestedProvider = typeof input?.provider === "string" ? input.provider.trim() : "";
          const requestedModel = typeof input?.model === "string" ? input.model.trim() : "";
          if (requestedProvider && !isCodaProvider(requestedProvider)) {
            throw Object.assign(new Error("所选模型不在当前可用范围内"), { status: 403 });
          }
          if (requestedModel && !models.some(item => item.modelId === requestedModel)) {
            throw Object.assign(new Error("所选模型不在当前可用范围内"), { status: 403 });
          }
          const reasoningEffort = typeof input?.reasoningEffort === "string" && input.reasoningEffort.trim()
            ? input.reasoningEffort.trim()
            : undefined;
          let sessionId = typeof input?.sessionId === "string" ? input.sessionId.trim() : "";
          const workspaceId = typeof input?.workspaceId === "string" && input.workspaceId.trim() ? input.workspaceId.trim() : undefined;
          const cwd = !workspaceId && typeof input?.cwd === "string" && input.cwd.trim() ? validateExecutable(input.cwd) : undefined;
          if (sessionId && (workspaceId || cwd)) {
            const targetWs = workspaceId ? workspaceList.find(w => w.workspaceId === workspaceId) : undefined;
            if (workspaceId && !targetWs) {
              throw Object.assign(new Error("所选项目文件夹不存在，请重新选择项目"), { status: 409 });
            }
            const ownerWs = workspaceList.find(w => w.sessionIds.includes(sessionId));
            const sum = sessionSummaries.get(sessionId);
            const currentFollow = activeSessionFollow;
            const followedCwd = currentFollow && currentFollow.sessionId === sessionId ? currentFollow.header?.cwd : undefined;
            const sessionCwd = followedCwd || sum?.cwd;
            const expectedPath = targetWs?.path ?? cwd;
            const belongs = targetWs
              ? (ownerWs ? ownerWs.workspaceId === targetWs.workspaceId : Boolean(sessionCwd && sessionCwd === targetWs.path))
              : (!ownerWs || ownerWs.path === expectedPath) && (!sessionCwd || sessionCwd === expectedPath);
            if (!belongs) {
              throw Object.assign(new Error("当前对话不属于所选项目，请新建对话或切换回原项目"), { status: 409 });
            }
          }
          if (!sessionId) {
            const created = await dshRpc<{ sessionId: string }>("session/create", {
              request: {
                ...(workspaceId ? { workspaceId } : {}),
                ...(cwd ? { cwd } : {}),
              },
            });
            sessionId = created.sessionId;
            const ws = workspaceId ? workspaceList.find(w => w.workspaceId === workspaceId) : undefined;
            if (ws && !ws.sessionIds.includes(sessionId)) {
              ws.sessionIds = [sessionId, ...ws.sessionIds];
            }
            if (!sessionSummaries.has(sessionId)) {
              sessionSummaries.set(sessionId, {
                sessionId,
                title: text.slice(0, 48) || "新对话",
                updatedAt: Date.now(),
                running: true,
                blank: false,
                cwd: ws?.path ?? cwd ?? homedir(),
              });
            }
          }
          await subscribeSession(sessionId);
          const followedSession = activeSessionFollow;
          const existingSelection = followedSession && followedSession.sessionId === sessionId
            ? (followedSession.projections.modelSelection?.next || followedSession.projections.modelSelection?.lastUsed)
            : (sessionProjections.get(sessionId)?.modelSelection?.next || sessionProjections.get(sessionId)?.modelSelection?.lastUsed);
          const targetModel = requestedModel
            || (isCodaProvider(existingSelection?.provider) && typeof existingSelection?.model === "string" && models.some(item => item.modelId === existingSelection.model)
              ? existingSelection.model
              : models[0]!.modelId);
          const selectedRes = await dshRpc<{ selected: any }>("session/selectModel", {
            request: {
              sessionId,
              provider: dshProviderForModel(targetModel),
              model: targetModel,
              ...(reasoningEffort ? { reasoningEffort } : {}),
            },
          });
          const selectedSession = activeSessionFollow;
          if (selectedSession && selectedSession.sessionId === sessionId) {
            selectedSession.projections.modelSelection = {
              lastUsed: selectedSession.projections.modelSelection?.lastUsed ?? null,
              next: selectedRes.selected ? { ...selectedRes.selected, provider: "coda" } : selectedRes.selected,
            };
          }
          const sum = sessionSummaries.get(sessionId);
          if (sum) {
            sum.blank = false;
            sum.running = true;
            sum.error = undefined;
            sum.updatedAt = Date.now();
            if (!sum.title || sum.title === "新对话") sum.title = text.slice(0, 48);
          } else {
            sessionSummaries.set(sessionId, {
              sessionId,
              title: text.slice(0, 48) || basename(homedir()),
              updatedAt: Date.now(),
              running: true,
              blank: false,
            });
          }
          const mode = input?.mode === "steer" ? "steer" : "queue";
          await dshRpc("session/prompt", {
            request: {
              requestId: `req-${randomUUID()}`,
              sessionId,
              mode,
              content: [{ type: "text", text }],
            },
          });
          return { sessionId, state: buildStateSnapshot() };
        }
        if (action === "cancelSession") {
          if (!child || !currentUrl) return { state: buildStateSnapshot() };
          const sessionId = String(input?.sessionId ?? activeSessionFollow?.sessionId ?? "").trim();
          if (sessionId) {
            await dshRpc("session/cancel", { request: { sessionId } }).catch(() => {});
            const sum = sessionSummaries.get(sessionId);
            if (sum) sum.running = false;
          }
          return { state: buildStateSnapshot() };
        }
        throw new Error("未知 Harness 操作");
      },
      async dispose() {
        disposed = true;
        lifecycle.abort();
        if (pendingRefresh) await pendingRefresh.catch(() => {});
        if (pendingStart) await pendingStart.catch(() => {});
        await stop();
      },
    };
  },
};
