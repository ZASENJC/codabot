import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { dirname, join, resolve } from "node:path";
import { promisify } from "node:util";
import { lstat, mkdir, mkdtemp, readFile, rename, rm, writeAtomic } from "@coda/file";
import { unzipSync } from "fflate";

const runtimeVersion = "v4.18.42";
const archiveDigest = "77397ac38d66f46383e48f08f35d5f9d37ec575c22069f62d6c600e73b4521ed";
const archiveUrl = `https://github.com/NapNeko/NapCatQQ/releases/download/${runtimeVersion}/NapCat.Shell.Windows.Node.zip`;
const maxArchiveBytes = 150 * 1024 * 1024;
const requiredFiles = ["node.exe", "index.js", "wrapper.node", "package.json", "config.json", "napcat/napcat.mjs"];
const execFileAsync = promisify(execFile);

export interface QqRuntimeInstallation {
  directory: string;
  executable: string;
  entry: string;
}

async function systemDownloadProxy(url: string, signal: AbortSignal): Promise<string | undefined> {
  if (process.platform !== "win32" || ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"].some(name => process.env[name])) return;
  try {
    const { stdout } = await execFileAsync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command",
      `$ErrorActionPreference = 'Stop'; $target = [Uri]'${url.replaceAll("'", "''")}'; $proxy = [System.Net.WebRequest]::GetSystemWebProxy(); if (!$proxy.IsBypassed($target)) { $proxy.GetProxy($target).AbsoluteUri }`,
    ], { signal, timeout: 10000, windowsHide: true, maxBuffer: 16384 });
    const address = stdout.trim();
    if (!address || address === url) return;
    const proxy = new URL(address);
    if (!["http:", "https:"].includes(proxy.protocol)) throw new Error("系统下载代理协议不受支持");
    return proxy.href;
  } catch (cause) {
    signal.throwIfAborted();
    throw new Error("无法读取 Windows 系统下载代理，请检查系统代理设置", { cause });
  }
}

async function downloadArchive(signal: AbortSignal): Promise<Uint8Array> {
  let url = archiveUrl;
  let response: Response | undefined;
  for (let redirects = 0; redirects <= 4; redirects++) {
    const parsed = new URL(url);
    if (parsed.protocol !== "https:" || !["github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"].includes(parsed.hostname)) {
      throw new Error("扫码运行时下载跳转地址无效");
    }
    const proxy = await systemDownloadProxy(url, signal);
    response = await fetch(url, { redirect: "manual", signal, ...(proxy ? { proxy } : {}) });
    if (response.status < 300 || response.status >= 400) break;
    const location = response.headers.get("location");
    await response.body?.cancel();
    if (!location || redirects === 4) throw new Error("扫码运行时下载跳转次数过多");
    url = new URL(location, url).href;
  }
  if (!response?.ok || !response.body) throw new Error(`扫码运行时下载失败（HTTP ${response?.status ?? "unknown"}）`);
  if (Number(response.headers.get("content-length")) > maxArchiveBytes) {
    await response.body.cancel();
    throw new Error("扫码运行时安装包超过大小限制");
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      signal.throwIfAborted();
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > maxArchiveBytes) throw new Error("扫码运行时安装包超过大小限制");
      chunks.push(value);
    }
    return Buffer.concat(chunks, size);
  } catch (error) {
    await reader.cancel().catch(() => {});
    throw error;
  } finally {
    reader.releaseLock();
  }
}

function validateEntry(name: string): void {
  if (name.length > 1024 || /[\\\x00-\x1f]/.test(name) || name.startsWith("/") || name.split("/").filter(Boolean).some(part =>
    part === "." || part === ".." || /[:<>"|?*]|[. ]$/.test(part) || /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(part))) {
    throw new Error("扫码运行时安装包包含非法文件路径");
  }
}

async function isInstalled(directory: string): Promise<boolean> {
  const marker = await readFile(join(directory, "installed.json"), "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (!marker) return false;
  const metadata = JSON.parse(marker) as { version?: string; sha256?: string };
  if (metadata.version !== runtimeVersion || metadata.sha256 !== archiveDigest) throw new Error("扫码运行时安装记录无效");
  for (const name of requiredFiles) {
    const info = await lstat(join(directory, name));
    if (!info.isFile() || info.isSymbolicLink() || !info.size) throw new Error("扫码运行时安装不完整，请重新准备运行环境");
  }
  return true;
}

export async function prepareQqRuntime(dataDirectory: string, signal: AbortSignal, report: (message: string) => void): Promise<QqRuntimeInstallation> {
  if (process.platform !== "win32" || process.arch !== "x64") {
    throw new Error("扫码运行时目前支持 Windows x64；当前系统可使用 WebSocket 连接");
  }
  const root = resolve(dataDirectory);
  await mkdir(root, { recursive: true });
  if ((await lstat(root)).isSymbolicLink()) throw new Error("插件运行目录不能是符号链接");
  const directory = join(root, "runtime", runtimeVersion);
  const installation = { directory, executable: join(directory, "node.exe"), entry: join(directory, "index.js") };
  if (await isInstalled(directory)) return installation;
  report("正在下载并校验扫码运行时，首次使用需要准备约 119 MiB 安装包");
  let archive: Uint8Array;
  try {
    archive = await downloadArchive(AbortSignal.any([signal, AbortSignal.timeout(5 * 60 * 1000)]));
  } catch (error) {
    signal.throwIfAborted();
    const code = error && typeof error === "object" && "code" in error ? String(error.code) : "NETWORK_ERROR";
    throw new Error(`扫码运行时下载失败（${code}），请检查与 GitHub 下载站的连接后重试`, { cause: error });
  }
  if (createHash("sha256").update(archive).digest("hex") !== archiveDigest) throw new Error("扫码运行时安装包校验失败，未执行安装");
  signal.throwIfAborted();
  report("正在准备独立的扫码运行环境");
  let totalSize = 0;
  const names = new Set<string>();
  const entries = unzipSync(archive, { filter: entry => {
    validateEntry(entry.name);
    const key = entry.name.toLowerCase().replace(/\/$/, "");
    if (names.has(key)) throw new Error("扫码运行时安装包包含重名文件");
    names.add(key);
    totalSize += entry.originalSize;
    if (names.size > 20000 || entry.originalSize > 512 * 1024 * 1024 || totalSize > 1024 * 1024 * 1024) {
      throw new Error("扫码运行时解压大小超过限制");
    }
    return !entry.name.endsWith("/") && !/(?:^|\/)\.env$/.test(entry.name);
  } });
  const roots = Object.keys(entries).filter(name => name === "node.exe" || name.endsWith("/node.exe"))
    .map(name => name.slice(0, -"node.exe".length))
    .filter(prefix => requiredFiles.every(name => entries[prefix + name]?.byteLength));
  if (roots.length !== 1) throw new Error("扫码运行时安装包缺少可验证的 Windows 启动入口");
  const prefix = roots[0]!;
  await mkdir(dirname(directory), { recursive: true });
  const staging = await mkdtemp(join(dirname(directory), "prepare"));
  try {
    for (const [name, bytes] of Object.entries(entries)) {
      signal.throwIfAborted();
      if (!name.startsWith(prefix)) continue;
      const relativePath = name.slice(prefix.length);
      const target = join(staging, relativePath);
      await mkdir(dirname(target), { recursive: true });
      await writeAtomic(target, bytes, { exclusive: true });
    }
    await writeAtomic(join(staging, "installed.json"), JSON.stringify({ version: runtimeVersion, sha256: archiveDigest }), { exclusive: true });
    signal.throwIfAborted();
    await rename(staging, directory);
    report("扫码运行环境已准备好");
    return installation;
  } finally {
    await rm(staging, { recursive: true, force: true });
  }
}
