import { createHash, randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { mkdir, readFile, readdir, rm, stat, writeAtomic } from "@coda/file";
import { parseWorkbenchReleasePayload, workbenchFileNames, workbenchHostVersion, type workbenchFileName, type workbenchReleasePayload } from "@coda/contracts/desktop";
import conf, { isWorkbenchEnabled } from "@/utils/conf";
import { getRuntimePlatform } from "@/lib/platform";
import { readSignature, verifySignedPayload } from "@/utils/desktop/updateRelease";
import { getKnownProjects } from "@/utils/workspace/projects";

// Tauri 安装版按需从更新源下载签名工作台，桌面开发模式随页面打包，手机没有 Work。
// 安装目录 <数据目录>/workbench/<版本>-<uuid>/，current.json 指向当前版本，切换只改这一个文件；removed 表示主人删除过，不再自动下载。
export type WorkbenchState = {
  source: "bundled" | "installed" | "unavailable";
  installed: boolean;
  version?: string;
  hostVersion?: number;
  revision?: string;
  downloading: boolean;
  error?: string;
};
type Installed = { directory: string; payload: workbenchReleasePayload; revision: string };

const fileExtensions: Record<workbenchFileName, string> = { "workbench.js": "js", "workbench.css": "css" };
const directoryPattern = /^[0-9A-Za-z][0-9A-Za-z.-]*$/;
let appVersion = "";
let cachedPointer: string | undefined;
let installed: Promise<Installed | undefined> | undefined;
let download: Promise<void> | undefined;
let lastError: string | undefined;
let maintaining: Promise<void> | undefined;
let removing = false;
let onChange: () => Promise<unknown> = async () => {};

export function invalidateWorkbenchCache() {
  cachedPointer = undefined;
  installed = undefined;
}

const root = () => join(dirname(conf.path), "workbench");
const pointerPath = () => join(root(), "current.json");
const removedPath = () => join(root(), "removed");
const failure = (message: string, status: number, cause?: unknown) => Object.assign(new Error(message, { cause }), { status });

// 由 createApp 在装配时提供应用版本；onChange 在安装或删除后刷新对外 MCP 的工具列表。
export function configureWorkbench(options: { appVersion: string; onChange?: () => Promise<unknown> }) {
  appVersion = options.appVersion;
  if (options.onChange) onChange = options.onChange;
}

export function workbenchSource(): WorkbenchState["source"] {
  if (getRuntimePlatform().mobile) return "unavailable";
  return process.env.codaWorkbenchSource === "installed" ? "installed" : "bundled";
}

const sha256 = (content: Uint8Array) => createHash("sha256").update(content).digest("hex");
const matches = (current: Installed | undefined): current is Installed =>
  !!current && current.payload.version === appVersion && current.payload.hostVersion === workbenchHostVersion;

async function exists(path: string) {
  return stat(path).then(() => true, (error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return false;
    throw error;
  });
}

// 读取磁盘 current.json 指向的目录名；磁盘文件是工作台安装状态的唯一事实源（桌面端由 Rust 原生写入）。
async function readPointerDirectory(): Promise<string | undefined> {
  let pointer: { directory?: unknown };
  try {
    pointer = JSON.parse(await readFile(pointerPath(), "utf8"));
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
  if (typeof pointer?.directory !== "string" || !directoryPattern.test(pointer.directory)) throw new Error("工作台安装记录无效");
  return pointer.directory;
}

// 首次或指针目录变化时重新验签并核对文件哈希；文件缺失或被改动时视为未安装，由主人重新下载。
async function verifyInstalledDirectory(directoryName: string): Promise<Installed> {
  const directory = join(root(), directoryName);
  const payload = parseWorkbenchReleasePayload(verifySignedPayload(JSON.parse(await readFile(join(directory, "workbench.sig.json"), "utf8"))));
  for (const name of workbenchFileNames) {
    const content = await readFile(join(directory, name));
    if (content.byteLength !== payload.files[name].size || sha256(content) !== payload.files[name].sha256) throw new Error(`工作台文件已损坏：${name}`);
  }
  return { directory, payload, revision: payload.files["workbench.js"].sha256.slice(0, 16) };
}

async function readInstalled(): Promise<Installed | undefined> {
  let pointerDir: string | undefined;
  try {
    pointerDir = await readPointerDirectory();
  } catch (error) {
    console.error("已安装的工作台校验失败", error);
    cachedPointer = undefined;
    installed = undefined;
    return undefined;
  }
  if (!pointerDir) {
    cachedPointer = undefined;
    installed = undefined;
    return undefined;
  }
  if (cachedPointer !== pointerDir || !installed) {
    cachedPointer = pointerDir;
    installed = verifyInstalledDirectory(pointerDir).catch(error => {
      console.error("已安装的工作台校验失败", error);
      return undefined;
    });
  }
  return installed;
}

// 工作台能力是否可用：页面带工作台，或本机已安装与本版本一致的工作台；与开关无关。Coda 与对外 MCP 的工作台、文档工具看这里。
export async function isWorkbenchInstalled() {
  const source = workbenchSource();
  if (source !== "installed") return source === "bundled";
  return matches(await readInstalled());
}

// Work 界面是否可用：工作台可用且开关开启。关闭开关只隐藏 Work 界面，在 Work 中打开工程等界面能力看这里。
export async function isWorkbenchAvailable() {
  return isWorkbenchEnabled() && await isWorkbenchInstalled();
}

export async function getWorkbenchState(): Promise<WorkbenchState> {
  const source = workbenchSource();
  if (source !== "installed") return { source, installed: false, downloading: false };
  // 等自动下载的判定做完再读状态：需要下载时这次就报告 downloading，页面据此轮询到下载结束。
  await maintain();
  const current = await readInstalled();
  return {
    source, installed: matches(current), version: current?.payload.version, hostVersion: current?.payload.hostVersion,
    revision: current?.revision, downloading: Boolean(download), error: lastError,
  };
}

// 当前安装的文件路径；未安装或与本版本不一致时返回 undefined。
export async function installedWorkbenchFile(name: workbenchFileName) {
  const current = await readInstalled();
  return matches(current) ? join(current.directory, name) : undefined;
}

// 每个进程检查一次：已安装但与本版本不一致时更新（开关关着也更新，Coda 仍在后台用它）；没装过、没删除过、开关开着且主人用过 Work（有最近工程或首次选了 Work）时自动下载。
// 失败只记在状态里，主人可在设置里重试，下次启动也会再试。返回的是判定过程，下载本身在后台进行。
function maintain() {
  return maintaining ??= (async () => {
    const current = await readInstalled();
    if (matches(current)) return;
    if (!current && (!isWorkbenchEnabled() || await exists(removedPath()) || !usedWork())) return;
    void startWorkbenchDownload();
  })().catch(error => console.error("工作台自动下载失败", error));
}

function usedWork() {
  return getKnownProjects().length > 0 || conf.get("settings", {}).botModeChoice === "harness";
}

// 开始下载当前版本的工作台；已在下载时返回同一个任务。失败原因记在状态里，不抛给调用方。
export function startWorkbenchDownload() {
  if (workbenchSource() !== "installed") throw failure("此版本的工作台随应用提供，无需下载", 409);
  if (removing) throw failure("工作台正在删除，请稍后再下载", 409);
  download ??= (async () => {
    lastError = undefined;
    try {
      await installRelease();
    } catch (error) {
      lastError = error instanceof Error ? error.message : String(error);
      console.error("工作台下载失败", error);
    } finally {
      download = undefined;
    }
  })();
  return download;
}

async function installRelease() {
  if (!appVersion) throw new Error("应用版本未知，无法下载工作台");
  const { getWorkbenchSourceUrls } = await import("@/utils/desktop");
  const urls = getWorkbenchSourceUrls();
  if (!urls.length) throw new Error("没有可用的更新源，无法下载工作台");
  const errors: string[] = [];
  for (const baseUrl of urls) {
    try {
      await installFrom(baseUrl.endsWith("/") ? baseUrl : `${baseUrl}/`);
      return;
    } catch (error) {
      errors.push(`${new URL(baseUrl).host}：${error instanceof Error ? error.message : String(error)}`);
    }
  }
  throw new Error(`工作台下载失败：${errors.join("；")}`);
}

async function installFrom(baseUrl: string) {
  const name = `workbench-${appVersion}`;
  const document = await readSignature(new URL(`${name}.sig.json`, baseUrl));
  const payload = parseWorkbenchReleasePayload(verifySignedPayload(document));
  if (payload.version !== appVersion || payload.hostVersion !== workbenchHostVersion) throw failure("工作台版本与 Coda 不一致，已拒绝该更新源", 409);
  const contents = new Map<workbenchFileName, Uint8Array>();
  for (const file of workbenchFileNames) {
    const content = await fetchFile(new URL(`${name}.${fileExtensions[file]}`, baseUrl), payload.files[file].size);
    if (sha256(content) !== payload.files[file].sha256) throw failure(`工作台文件校验失败：${file}`, 409);
    contents.set(file, content);
  }
  // 先写入新的版本目录，最后切换 current.json；中途失败只删除新目录，原有安装不受影响。
  const directoryName = `${appVersion}-${randomUUID()}`;
  const directory = join(root(), directoryName);
  await mkdir(directory, { recursive: true });
  try {
    for (const [file, content] of contents) await writeAtomic(join(directory, file), content, { exclusive: true, mode: 0o644 });
    await writeAtomic(join(directory, "workbench.sig.json"), JSON.stringify(document), { exclusive: true, mode: 0o644 });
    await writeAtomic(pointerPath(), JSON.stringify({ directory: directoryName }), { mode: 0o644 });
  } catch (error) {
    await rm(directory, { recursive: true, force: true });
    throw error;
  }
  invalidateWorkbenchCache();
  await rm(removedPath(), { force: true });
  await removeOtherVersions(directoryName);
  await onChange();
}

async function fetchFile(url: URL, size: number) {
  let response: Response;
  try {
    response = await fetch(url, { redirect: "error", signal: AbortSignal.timeout(5 * 60 * 1000) });
  } catch (cause) {
    throw failure("下载工作台失败，请检查网络后重试", 503, cause);
  }
  if (!response.ok) throw failure(`下载工作台失败：HTTP ${response.status}`, response.status >= 500 ? 503 : 502);
  const chunks: Uint8Array[] = [];
  let received = 0;
  try {
    if (response.body) for await (const chunk of response.body) {
      received += chunk.byteLength;
      if (received > size) throw failure("工作台文件大小与签名不一致", 409);
      chunks.push(chunk);
    }
  } catch (cause) {
    if (typeof (cause as { status?: unknown })?.status === "number") throw cause;
    throw failure("下载工作台连接中断", 503, cause);
  }
  if (received !== size) throw failure("工作台文件大小与签名不一致", 409);
  return Buffer.concat(chunks, received);
}

// 删除当前版本以外的安装目录；失败只记录，下次安装或删除时再清。
async function removeOtherVersions(keep?: string) {
  const entries = await readdir(root(), { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return [];
    throw error;
  });
  for (const entry of entries) {
    if (!entry.isDirectory() || entry.name === keep || !directoryPattern.test(entry.name)) continue;
    await rm(join(root(), entry.name), { recursive: true, force: true }).catch(error => console.error("清理旧工作台失败", error));
  }
}

// 主人删除工作台：留下 removed 标记，之后不再自动下载，主人在设置里下载时清除。
export async function removeWorkbench() {
  if (workbenchSource() !== "installed") throw failure("此版本的工作台随应用提供，不能删除", 409);
  if (download) throw failure("工作台正在下载，请稍后再删除", 409);
  if (removing) throw failure("工作台正在删除", 409);
  // 删除期间拒绝新的下载，避免清理目录时删掉刚写好的新版本。
  removing = true;
  try {
    await mkdir(root(), { recursive: true });
    await writeAtomic(removedPath(), "", { mode: 0o600 });
    await rm(pointerPath(), { force: true });
    invalidateWorkbenchCache();
    await removeOtherVersions();
  } finally {
    removing = false;
  }
  await onChange();
}
