// 构建、打包、签名 Coda Harness CLI（codacli 终端二进制）并生成待发布的 npm 包目录树。
// 用法：
//   bun apps/desktop/shell/scripts/packCli.ts build [--outDir <目录>] [--target <macArm64|windowsX64|linuxX64>] [--appVersion <版本>] [--targetDir <目录>] [--offline] [--noReuse]
//   bun apps/desktop/shell/scripts/packCli.ts pack [--outDir <目录>] [--npmDir <目录>] [--appVersion <版本>] [--mergeSig <路径或URL>] [--publishNpm] <归档或目录...>
import { execFileSync } from "node:child_process";
import { createHash, createPublicKey } from "node:crypto";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { crc32, deflateRawSync, inflateRawSync } from "node:zlib";
import {
  chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeAtomicSync,
} from "@coda/file";
import {
  cliArchiveName, cliSignatureName, cliTargetNames, cliTargets, isCliTarget, parseCliReleasePayload, readKernelInfo, resolveCliNpmConfig, verifyCliSignature,
  type CliPlatformEntry, type CliTargetName, type cliReleasePayload, type KernelInfo,
} from "./cliRelease";
import officialKeys from "../updateKeys.json";
import desktopConfig from "./desktopConfig";
import { buildEnvironment, desktopTarget, parseVersion, projectDir, sha256File } from "./releaseShared";
import { loadSigningKey, signPayload } from "./updateSigning";
import { assertWindowsSigned, signWindowsFiles, windowsSigningConfigured } from "./windowsSigning";

// 从本机 Cargo git 缓存定位与 Cargo.lock 锁定提交一致的 NoHumanCode 源码目录。
function findCachedKernelSource(kernel: KernelInfo): string | undefined {
  const cargoHome = process.env.CARGO_HOME?.trim() || join(homedir(), ".cargo");
  const checkoutsRoot = join(cargoHome, "git", "checkouts");
  if (!existsSync(checkoutsRoot)) return undefined;
  for (const repoEntry of readdirSync(checkoutsRoot, { withFileTypes: true })) {
    if (!repoEntry.isDirectory()) continue;
    const repoDir = join(checkoutsRoot, repoEntry.name);
    for (const revEntry of readdirSync(repoDir, { withFileTypes: true })) {
      if (!revEntry.isDirectory()) continue;
      const candidate = join(repoDir, revEntry.name);
      if (!existsSync(join(candidate, ".cargo-ok")) || !existsSync(join(candidate, "Cargo.toml"))) continue;
      try {
        const head = execFileSync("git", ["-C", candidate, "rev-parse", "HEAD"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim().toLowerCase();
        if (head !== kernel.commit) continue;
        const manifest = Bun.TOML.parse(readFileSync(join(candidate, "Cargo.toml"), "utf8")) as { package?: { name?: unknown; version?: unknown } };
        if (manifest?.package?.name === kernel.name && manifest?.package?.version === kernel.version) {
          return candidate;
        }
      } catch {
        // 忽略损坏或非 Git 目录的缓存条目，继续扫描。
      }
    }
  }
  return undefined;
}

function checkoutKernelSource(kernel: KernelInfo, dir: string) {
  execFileSync("git", ["init", "-q", dir], { stdio: "inherit" });
  try {
    execFileSync("git", ["-C", dir, "fetch", "--depth", "1", kernel.repoUrl, kernel.commit], { stdio: "inherit" });
  } catch {
    execFileSync("git", ["-C", dir, "fetch", kernel.repoUrl], { stdio: "inherit" });
  }
  execFileSync("git", ["-C", dir, "checkout", "--detach", kernel.commit], { stdio: "inherit" });
  const head = execFileSync("git", ["-C", dir, "rev-parse", "HEAD"], { encoding: "utf8" }).trim().toLowerCase();
  if (head !== kernel.commit) {
    throw new Error(`检出的 codacli 提交（${head}）与 Cargo.lock 锁定提交（${kernel.commit}）不一致。`);
  }
  const manifest = Bun.TOML.parse(readFileSync(join(dir, "Cargo.toml"), "utf8")) as { package?: { name?: unknown; version?: unknown } };
  if (manifest?.package?.name !== kernel.name || manifest?.package?.version !== kernel.version) {
    throw new Error(`检出的 Cargo.toml 包信息（${String(manifest?.package?.name)}@${String(manifest?.package?.version)}）与预期 ${kernel.name}@${kernel.version} 不符。`);
  }
}

// 生成包含单个可执行文件的标准 ZIP（Deflate + CRC-32），不依赖外部压缩命令行。
function createSingleFileZip(entryName: string, content: Buffer): Buffer {
  if (content.byteLength >= 0xffff_ffff) throw new Error("ZIP 条目超过 4 GiB 上限");
  const nameBytes = Buffer.from(entryName, "utf8");
  const compressed = deflateRawSync(content);
  const useStore = compressed.byteLength >= content.byteLength;
  const payload = useStore ? content : compressed;
  const method = useStore ? 0 : 8;
  const crc = crc32(content) >>> 0;
  // 固定 DOS 时间戳 2026-01-01 00:00:00，保证同输入构建可复现。
  const dosTime = 0;
  const dosDate = ((2026 - 1980) << 9) | (1 << 5) | 1;
  const utf8Flag = 0x0800;

  const localHeader = Buffer.alloc(30 + nameBytes.length);
  localHeader.writeUInt32LE(0x0403_4b50, 0);
  localHeader.writeUInt16LE(20, 4);
  localHeader.writeUInt16LE(utf8Flag, 6);
  localHeader.writeUInt16LE(method, 8);
  localHeader.writeUInt16LE(dosTime, 10);
  localHeader.writeUInt16LE(dosDate, 12);
  localHeader.writeUInt32LE(crc, 14);
  localHeader.writeUInt32LE(payload.byteLength, 18);
  localHeader.writeUInt32LE(content.byteLength, 22);
  localHeader.writeUInt16LE(nameBytes.length, 26);
  localHeader.writeUInt16LE(0, 28);
  nameBytes.copy(localHeader, 30);

  const centralHeader = Buffer.alloc(46 + nameBytes.length);
  centralHeader.writeUInt32LE(0x0201_4b50, 0);
  centralHeader.writeUInt16LE((3 << 8) | 20, 4);
  centralHeader.writeUInt16LE(20, 6);
  centralHeader.writeUInt16LE(utf8Flag, 8);
  centralHeader.writeUInt16LE(method, 10);
  centralHeader.writeUInt16LE(dosTime, 12);
  centralHeader.writeUInt16LE(dosDate, 14);
  centralHeader.writeUInt32LE(crc, 16);
  centralHeader.writeUInt32LE(payload.byteLength, 20);
  centralHeader.writeUInt32LE(content.byteLength, 24);
  centralHeader.writeUInt16LE(nameBytes.length, 28);
  centralHeader.writeUInt16LE(0, 30);
  centralHeader.writeUInt16LE(0, 32);
  centralHeader.writeUInt16LE(0, 34);
  centralHeader.writeUInt16LE(0, 36);
  centralHeader.writeUInt32LE((0o100755 << 16) >>> 0, 38);
  centralHeader.writeUInt32LE(0, 42);
  nameBytes.copy(centralHeader, 46);

  const centralOffset = localHeader.byteLength + payload.byteLength;
  const endRecord = Buffer.alloc(22);
  endRecord.writeUInt32LE(0x0605_4b50, 0);
  endRecord.writeUInt16LE(0, 4);
  endRecord.writeUInt16LE(0, 6);
  endRecord.writeUInt16LE(1, 8);
  endRecord.writeUInt16LE(1, 10);
  endRecord.writeUInt32LE(centralHeader.byteLength, 12);
  endRecord.writeUInt32LE(centralOffset, 16);
  endRecord.writeUInt16LE(0, 20);

  return Buffer.concat([localHeader, payload, centralHeader, endRecord]);
}

const maxZipEntryBytes = 256 * 1024 * 1024;
const maxRemoteSigBytes = 65_536;

// 从 ZIP 读取指定单文件并校验路径、解压大小与 CRC-32。
function extractFileFromZip(archive: Buffer, expectedEntry: string): Buffer {
  const minOffset = Math.max(0, archive.byteLength - 65_557);
  let eocdOffset = -1;
  for (let offset = archive.byteLength - 22; offset >= minOffset; offset--) {
    if (archive.readUInt32LE(offset) !== 0x0605_4b50) continue;
    const commentLength = archive.readUInt16LE(offset + 20);
    if (offset + 22 + commentLength === archive.byteLength) {
      eocdOffset = offset;
      break;
    }
  }
  if (eocdOffset < 0) throw new Error("ZIP 归档格式无效：缺少中央目录结束标记");
  const totalEntries = archive.readUInt16LE(eocdOffset + 10);
  const centralSize = archive.readUInt32LE(eocdOffset + 12);
  const centralOffset = archive.readUInt32LE(eocdOffset + 16);
  if (centralOffset + centralSize > eocdOffset) throw new Error("ZIP 中央目录范围无效");

  let cursor = centralOffset;
  for (let index = 0; index < totalEntries; index++) {
    if (cursor + 46 > eocdOffset || archive.readUInt32LE(cursor) !== 0x0201_4b50) {
      throw new Error("ZIP 中央目录条目损坏");
    }
    const method = archive.readUInt16LE(cursor + 10);
    const expectedCrc = archive.readUInt32LE(cursor + 16);
    const compressedSize = archive.readUInt32LE(cursor + 20);
    const uncompressedSize = archive.readUInt32LE(cursor + 24);
    const nameLength = archive.readUInt16LE(cursor + 28);
    const extraLength = archive.readUInt16LE(cursor + 30);
    const commentLength = archive.readUInt16LE(cursor + 32);
    const localHeaderOffset = archive.readUInt32LE(cursor + 42);
    const entryName = archive.subarray(cursor + 46, cursor + 46 + nameLength).toString("utf8");
    cursor += 46 + nameLength + extraLength + commentLength;

    if (entryName.includes("..") || entryName.includes("\\") || entryName.startsWith("/")) {
      throw new Error(`ZIP 归档包含不安全路径：${entryName}`);
    }
    if (entryName !== expectedEntry) continue;

    if (compressedSize > maxZipEntryBytes || uncompressedSize > maxZipEntryBytes) {
      throw new Error(`ZIP 条目 ${entryName} 大小超过 256 MiB 上限`);
    }
    if (localHeaderOffset + 30 > centralOffset || archive.readUInt32LE(localHeaderOffset) !== 0x0403_4b50) {
      throw new Error("ZIP 本地文件头损坏");
    }
    const localNameLength = archive.readUInt16LE(localHeaderOffset + 26);
    const localExtraLength = archive.readUInt16LE(localHeaderOffset + 28);
    const dataStart = localHeaderOffset + 30 + localNameLength + localExtraLength;
    const dataEnd = dataStart + compressedSize;
    if (dataEnd > centralOffset) throw new Error("ZIP 条目数据越界");
    const compressedSlice = archive.subarray(dataStart, dataEnd);
    const extracted = method === 0
      ? Buffer.from(compressedSlice)
      : method === 8
        ? inflateRawSync(compressedSlice, { maxOutputLength: maxZipEntryBytes })
        : undefined;
    if (!extracted) throw new Error(`不支持的 ZIP 压缩方法：${method}`);
    if (extracted.byteLength > maxZipEntryBytes) throw new Error(`ZIP 条目 ${entryName} 解压后超过 256 MiB 上限`);
    if (extracted.byteLength !== uncompressedSize) throw new Error(`ZIP 条目 ${entryName} 解压大小不符`);
    if ((crc32(extracted) >>> 0) !== expectedCrc) throw new Error(`ZIP 条目 ${entryName} CRC-32 校验失败`);
    return extracted;
  }
  throw new Error(`ZIP 归档中未找到二进制文件：${expectedEntry}`);
}

function extractBinaryFromArchive(archivePath: string, target: CliTargetName): Buffer {
  const spec = cliTargets[target];
  if (spec.archiveExt === "zip") {
    return extractFileFromZip(readFileSync(archivePath), spec.binaryName);
  }
  const unpackDir = mkdtempSync(join(tmpdir(), "codaCliUnpack-"));
  try {
    const tar = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32/tar.exe") : "tar";
    const tarFlags = process.platform === "linux" ? ["--warning=no-unknown-keyword"] : [];
    execFileSync(tar, [...tarFlags, "-xzf", archivePath, "-C", unpackDir, spec.binaryName], { stdio: "inherit" });
    const extractedPath = join(unpackDir, spec.binaryName);
    if (!existsSync(extractedPath) || !lstatSync(extractedPath).isFile()) {
      throw new Error(`归档 ${basename(archivePath)} 中缺少有效二进制 ${spec.binaryName}`);
    }
    return readFileSync(extractedPath);
  } finally {
    rmSync(unpackDir, { recursive: true, force: true });
  }
}

const sha256Hex = (content: Buffer) => createHash("sha256").update(content).digest("hex");

// 内核提交没变时 CLI 二进制与已发布的相同：先从主更新源取线上签名声明（cli-<版本>.sig.json），核对它由受信更新密钥签名、
// 记录的内核提交与本次一致，再下载该平台归档，核对归档与内部二进制的大小和 SHA-256、平台代码签名，并实际运行 --version；
// 全部通过才复用，省掉一次完整的内核 release 编译与平台签名。取不到或任何一项不符都返回 false，由调用方照旧原生构建。
async function reusePublishedArchive(target: CliTargetName, kernel: KernelInfo, outDir: string): Promise<boolean> {
  const baseUrl = (process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop").trim().replace(/\/+$/, "");
  if (!baseUrl) return false;
  const spec = cliTargets[target];
  const archiveName = cliArchiveName(target, kernel.version);
  const workDir = mkdtempSync(join(tmpdir(), "codaCliReuse-"));
  const skip = (reason: string) => {
    console.log(`不复用线上 CLI 归档（${reason}），改为原生构建。`);
    return false;
  };
  try {
    const trustedKeys = `${officialKeys},${process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? ""}`.split(",").map(key => key.trim()).filter(Boolean);
    const signed = await loadRemoteOrLocalSig(`${baseUrl}/${cliSignatureName(kernel.version)}`, trustedKeys);
    const entry = signed?.platforms[target];
    if (!signed || !entry) return skip(`线上没有 ${kernel.version} 的 ${spec.label} 签名条目`);
    if (signed.version !== kernel.version || signed.commit !== kernel.commit) {
      return skip(`线上签名的内核提交 ${signed.commit.slice(0, 8)} 与本次 ${kernel.shortCommit} 不同`);
    }
    const response = await fetch(`${baseUrl}/${archiveName}?t=${Date.now()}`, { signal: AbortSignal.timeout(300_000), redirect: "error" });
    if (!response.ok) return skip(`下载 ${archiveName} 返回 HTTP ${response.status}`);
    const declaredLength = Number(response.headers.get("content-length"));
    if (Number.isFinite(declaredLength) && declaredLength > entry.archive.size) return skip("线上归档大小与签名不符");
    const archive = Buffer.from(await response.arrayBuffer());
    if (archive.byteLength !== entry.archive.size || sha256Hex(archive) !== entry.archive.sha256) return skip("线上归档与签名的 SHA-256 不符");
    const downloaded = join(workDir, archiveName);
    writeAtomicSync(downloaded, archive);
    const binary = extractBinaryFromArchive(downloaded, target);
    if (binary.byteLength !== entry.binary.size || sha256Hex(binary) !== entry.binary.sha256) return skip("归档内二进制与签名的 SHA-256 不符");
    const stagedBinary = join(workDir, spec.binaryName);
    writeAtomicSync(stagedBinary, binary, { mode: 0o755 });
    if (process.platform !== "win32") chmodSync(stagedBinary, 0o755);
    // 与原生构建同样的平台签名要求：发布环境要求签名时，复用的二进制也必须带有效代码签名。
    if (target === "windowsX64" && windowsSigningConfigured()) {
      assertWindowsSigned(stagedBinary);
    } else if (target === "macArm64" && process.env.macCodesign === "1" && process.env.APPLE_SIGNING_IDENTITY && process.env.APPLE_SIGNING_IDENTITY !== "-") {
      execFileSync("codesign", ["--verify", "--strict", stagedBinary], { stdio: "inherit" });
    }
    const versionOutput = execFileSync(stagedBinary, ["--version"], { encoding: "utf8", env: buildEnvironment() }).trim();
    if (!versionOutput.includes(kernel.version)) return skip(`coda --version 输出异常：${versionOutput || "（空）"}`);
    mkdirSync(outDir, { recursive: true });
    writeAtomicSync(join(outDir, archiveName), archive, { mode: 0o644 });
    console.log(`内核提交未变（${kernel.shortCommit}），复用线上 CLI 归档：${join(outDir, archiveName)}（${archive.byteLength} 字节，sha256=${entry.archive.sha256}；${versionOutput}）`);
    return true;
  } catch (error) {
    return skip(error instanceof Error ? error.message : String(error));
  } finally {
    rmSync(workDir, { recursive: true, force: true });
  }
}

async function runBuild(args: string[]) {
  const { values } = parseArgs({
    args,
    options: {
      outDir: { type: "string" },
      target: { type: "string" },
      appVersion: { type: "string" },
      targetDir: { type: "string" },
      offline: { type: "boolean" },
      noReuse: { type: "boolean" },
    },
  });
  const hostTarget = desktopTarget();
  const target = (values.target ?? hostTarget) as string;
  if (!isCliTarget(target)) throw new Error(`不支持的 CLI 目标平台：${target}`);
  if (target !== hostTarget) throw new Error(`CLI 原生构建必须在对应宿主机执行：当前为 ${hostTarget}，请求目标为 ${target}`);

  const appVersion = parseVersion(values.appVersion ?? desktopConfig.app.version);
  const kernel = readKernelInfo();
  const spec = cliTargets[target];
  const outDir = values.outDir ? resolve(values.outDir) : join(projectDir, "build/desktop/releases", target, appVersion);
  const cargoTargetDir = values.targetDir
    ? resolve(values.targetDir)
    : process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(projectDir, "build/desktop/cliTarget");
  if (!values.offline && !values.noReuse && await reusePublishedArchive(target, kernel, outDir)) return;

  let tempSourceDir: string | undefined;
  const stageDir = mkdtempSync(join(tmpdir(), "codaCliBuild-"));
  try {
    let sourceDir = findCachedKernelSource(kernel);
    if (sourceDir) {
      console.log(`使用本机 Cargo git 缓存源码：${sourceDir}（${kernel.name} ${kernel.version} @ ${kernel.shortCommit}）`);
    } else {
      if (values.offline || process.env.CARGO_NET_OFFLINE === "true") {
        throw new Error(`离线模式下未在本机 Cargo 缓存中找到 ${kernel.name}（${kernel.commit}）；请先联机拉取依赖。`);
      }
      tempSourceDir = mkdtempSync(join(tmpdir(), "codaCliSrc-"));
      console.log(`未命中本机缓存，检出 ${kernel.repoUrl} @ ${kernel.shortCommit}...`);
      checkoutKernelSource(kernel, tempSourceDir);
      sourceDir = tempSourceDir;
    }

    const cargoEnv: NodeJS.ProcessEnv = {
      ...buildEnvironment(),
      CARGO_TARGET_DIR: cargoTargetDir,
      ...(values.offline ? { CARGO_NET_OFFLINE: "true" } : {}),
    };
    const cargoArgs = [
      "build", "--locked", "--release", "--bin", "coda", "--features", "standalone",
      ...(values.offline ? ["--offline"] : []),
    ];
    execFileSync("cargo", cargoArgs, { cwd: sourceDir, env: cargoEnv, stdio: "inherit" });

    const builtBinary = join(cargoTargetDir, "release", spec.binaryName);
    if (!existsSync(builtBinary) || statSync(builtBinary).size <= 0) {
      throw new Error(`Cargo 构建未产出非空二进制：${builtBinary}`);
    }
    const stagedBinary = join(stageDir, spec.binaryName);
    writeAtomicSync(stagedBinary, readFileSync(builtBinary), { mode: 0o755 });
    if (process.platform !== "win32") chmodSync(stagedBinary, 0o755);

    if (target === "windowsX64" && windowsSigningConfigured()) {
      signWindowsFiles([stagedBinary]);
      assertWindowsSigned(stagedBinary);
    } else if (target === "macArm64" && process.env.macCodesign === "1" && process.env.APPLE_SIGNING_IDENTITY && process.env.APPLE_SIGNING_IDENTITY !== "-") {
      execFileSync("codesign", ["--force", "--options", "runtime", "--timestamp", "--sign", process.env.APPLE_SIGNING_IDENTITY, stagedBinary], { stdio: "inherit" });
      execFileSync("codesign", ["--verify", "--strict", stagedBinary], { stdio: "inherit" });
    }

    const versionOutput = execFileSync(stagedBinary, ["--version"], { encoding: "utf8", env: buildEnvironment() }).trim();
    if (!versionOutput || !versionOutput.includes(kernel.version)) {
      throw new Error(`coda --version 输出异常：${versionOutput || "（空）"}，预期包含 ${kernel.version}`);
    }
    console.log(`已验证二进制运行：${versionOutput}`);

    mkdirSync(outDir, { recursive: true });
    const archiveName = cliArchiveName(target, kernel.version);
    const archivePath = join(outDir, archiveName);
    if (spec.archiveExt === "zip") {
      writeAtomicSync(archivePath, createSingleFileZip(spec.binaryName, readFileSync(stagedBinary)), { mode: 0o644 });
    } else {
      const tempArchive = join(outDir, `.tmp-${process.pid}-${archiveName}`);
      try {
        execFileSync("tar", ["-czf", tempArchive, "-C", stageDir, spec.binaryName], {
          env: { ...buildEnvironment(), COPYFILE_DISABLE: "1" },
          stdio: "inherit",
        });
        renameSync(tempArchive, archivePath);
      } catch (error) {
        rmSync(tempArchive, { force: true });
        throw error;
      }
    }
    const archiveSize = statSync(archivePath).size;
    if (archiveSize <= 0) throw new Error(`CLI 归档为空：${archivePath}`);
    const archiveHash = await sha256File(archivePath);
    console.log(`已生成 CLI 归档：${archivePath}（${archiveSize} 字节，sha256=${archiveHash}）`);
  } finally {
    rmSync(stageDir, { recursive: true, force: true });
    if (tempSourceDir) rmSync(tempSourceDir, { recursive: true, force: true });
  }
}

function collectArchives(inputs: string[], cliVersion: string, appVersion: string): Map<CliTargetName, string> {
  const candidates = inputs.length
    ? inputs.map(item => resolve(item))
    : cliTargetNames.map(target => join(projectDir, "build/desktop/releases", target, appVersion)).filter(dir => existsSync(dir));
  const archiveByName = new Map(cliTargetNames.map(target => [cliArchiveName(target, cliVersion), target]));
  const found = new Map<CliTargetName, string>();

  const register = (filePath: string) => {
    const target = archiveByName.get(basename(filePath));
    if (!target) throw new Error(`未知或版本不符的 CLI 归档文件名：${basename(filePath)}（预期版本 ${cliVersion}）`);
    if (statSync(filePath).size <= 0) throw new Error(`CLI 归档文件为空：${filePath}`);
    const existing = found.get(target);
    if (existing && existing !== filePath) throw new Error(`重复提供 ${target} 的 CLI 归档：${existing} 与 ${filePath}`);
    found.set(target, filePath);
  };

  for (const input of candidates) {
    if (!existsSync(input)) throw new Error(`输入路径不存在：${input}`);
    const info = statSync(input);
    if (info.isFile()) {
      register(input);
      continue;
    }
    if (!info.isDirectory()) throw new Error(`不支持的输入类型：${input}`);
    for (const entry of readdirSync(input, { withFileTypes: true })) {
      if (entry.isFile() && archiveByName.has(entry.name)) register(join(input, entry.name));
    }
  }
  if (!found.size) throw new Error(`未找到任何版本号为 ${cliVersion} 的 CLI 归档文件`);
  return found;
}

async function loadRemoteOrLocalSig(source: string, publicKeys: string[]) {
  let raw: string | undefined;
  if (/^https?:\/\//i.test(source)) {
    let response: Response;
    try {
      response = await fetch(`${source}${source.includes("?") ? "&" : "?"}t=${Date.now()}`, {
        signal: AbortSignal.timeout(30_000),
        redirect: "error",
      });
    } catch (error) {
      throw new Error(`读取线上 CLI 签名失败：${source}`, { cause: error });
    }
    if (response.status === 404) return undefined;
    if (!response.ok) throw new Error(`读取线上 CLI 签名失败（HTTP ${response.status}）：${source}`);
    const contentLength = Number(response.headers.get("content-length"));
    if (Number.isFinite(contentLength) && contentLength > maxRemoteSigBytes) {
      throw new Error(`线上 CLI 签名响应超过 ${maxRemoteSigBytes} 字节限制`);
    }
    raw = await response.text();
    if (Buffer.byteLength(raw, "utf8") > maxRemoteSigBytes) {
      throw new Error(`线上 CLI 签名响应超过 ${maxRemoteSigBytes} 字节限制`);
    }
  } else if (existsSync(resolve(source))) {
    const resolvedPath = resolve(source);
    if (statSync(resolvedPath).size > maxRemoteSigBytes) {
      throw new Error(`本地 CLI 签名文件超过 ${maxRemoteSigBytes} 字节限制：${resolvedPath}`);
    }
    raw = readFileSync(resolvedPath, "utf8");
  }
  return raw ? verifyCliSignature(raw, publicKeys) : undefined;
}

function writeNpmPackages(
  npmDir: string,
  cliVersion: string,
  binaries: Map<CliTargetName, Buffer>,
) {
  const npm = resolveCliNpmConfig();
  mkdirSync(npmDir, { recursive: true });
  const targetEntries: Record<string, { pkg: string; dir: string; bin: string }> = {};

  for (const target of cliTargetNames) {
    const spec = cliTargets[target];
    const pkgName = npm.platformPackageName(target);
    const dirName = npm.platformDirName(target);
    targetEntries[`${spec.npmOs}:${spec.npmCpu}`] = { pkg: pkgName, dir: dirName, bin: `bin/${spec.binaryName}` };

    const binaryBytes = binaries.get(target);
    if (!binaryBytes) continue;
    const pkgDir = join(npmDir, dirName);
    rmSync(pkgDir, { recursive: true, force: true });
    mkdirSync(join(pkgDir, "bin"), { recursive: true });
    const binPath = join(pkgDir, "bin", spec.binaryName);
    writeAtomicSync(binPath, binaryBytes, { mode: 0o755 });
    if (process.platform !== "win32") chmodSync(binPath, 0o755);

    writeAtomicSync(join(pkgDir, "package.json"), `${JSON.stringify({
      name: pkgName,
      version: cliVersion,
      description: `Coda Harness CLI native binary for ${spec.label}`,
      license: "MIT",
      os: [spec.npmOs],
      cpu: [spec.npmCpu],
      preferUnplugged: true,
      files: ["bin/"],
      exports: {
        "./package.json": "./package.json",
        [`./${spec.binaryName}`]: `./bin/${spec.binaryName}`,
      },
      repository: { type: "git", url: "https://github.com/ZASENJC/codabot.git" },
    }, null, 2)}\n`, { mode: 0o644 });
  }

  const mainDir = join(npmDir, npm.baseName);
  rmSync(mainDir, { recursive: true, force: true });
  mkdirSync(join(mainDir, "bin"), { recursive: true });

  const optionalDependencies = Object.fromEntries(cliTargetNames.map(target => [npm.platformPackageName(target), cliVersion]));
  writeAtomicSync(join(mainDir, "package.json"), `${JSON.stringify({
    name: npm.mainPackageName,
    version: cliVersion,
    description: "Coda Harness CLI — native multi-model AI coding agent",
    license: "MIT",
    type: "module",
    bin: { coda: "bin/coda.mjs" },
    files: ["bin/", "README.md"],
    engines: { node: ">=18" },
    optionalDependencies,
    publishConfig: { access: "public" },
    repository: { type: "git", url: "https://github.com/ZASENJC/codabot.git" },
  }, null, 2)}\n`, { mode: 0o644 });

  const launcher = [
    "#!/usr/bin/env node",
    "import { spawnSync } from \"node:child_process\";",
    "import { existsSync, readFileSync } from \"node:fs\";",
    "import { createRequire } from \"node:module\";",
    "import { dirname, join, resolve } from \"node:path\";",
    "import { fileURLToPath } from \"node:url\";",
    "",
    `const targets = ${JSON.stringify(targetEntries, null, 2)};`,
    "",
    "const entry = targets[`${process.platform}:${process.arch}`];",
    "if (!entry) {",
    "  console.error(`Coda Harness CLI does not support ${process.platform}/${process.arch}. Supported targets: ${Object.keys(targets).join(\", \")}.`);",
    "  process.exit(1);",
    "}",
    "",
    "function resolveBinary() {",
    "  const require = createRequire(import.meta.url);",
    "  try {",
    "    const pkgJson = require.resolve(`${entry.pkg}/package.json`);",
    "    const candidate = join(dirname(pkgJson), entry.bin);",
    "    if (existsSync(candidate)) return candidate;",
    "  } catch {",
    "    // Fallback to sibling staging directory layout when invoked directly before npm install.",
    "  }",
    "  const scriptDir = dirname(fileURLToPath(import.meta.url));",
    "  const siblingPkgJson = resolve(scriptDir, \"../..\", entry.dir, \"package.json\");",
    "  if (existsSync(siblingPkgJson)) {",
    "    const meta = JSON.parse(readFileSync(siblingPkgJson, \"utf8\"));",
    "    if (meta?.name === entry.pkg) {",
    "      const candidate = join(dirname(siblingPkgJson), entry.bin);",
    "      if (existsSync(candidate)) return candidate;",
    "    }",
    "  }",
    "  return undefined;",
    "}",
    "",
    "const binaryPath = resolveBinary();",
    "if (!binaryPath) {",
    "  console.error(`Coda Harness CLI binary package ${entry.pkg} is not installed. Reinstall without --no-optional.`);",
    "  process.exit(1);",
    "}",
    "",
    "const result = spawnSync(binaryPath, process.argv.slice(2), { stdio: \"inherit\" });",
    "if (result.error) {",
    "  console.error(`Failed to launch Coda Harness CLI (${binaryPath}): ${result.error.message}`);",
    "  process.exit(1);",
    "}",
    "if (result.signal) {",
    "  try { process.kill(process.pid, result.signal); } catch { process.exit(1); }",
    "}",
    "process.exit(result.status ?? 0);",
    "",
  ].join("\n");
  const launcherPath = join(mainDir, "bin/coda.mjs");
  writeAtomicSync(launcherPath, launcher, { mode: 0o755 });
  if (process.platform !== "win32") chmodSync(launcherPath, 0o755);

  writeAtomicSync(join(mainDir, "README.md"), [
    "# Coda Harness CLI",
    "",
    `Terminal CLI distribution of **Coda Harness** (powered by the \`codacli\` engine, v${cliVersion}).`,
    "",
    "## Installation",
    "",
    "```sh",
    `npm install -g ${npm.mainPackageName}`,
    `# or run directly:`,
    `npx ${npm.mainPackageName} --help`,
    "```",
    "",
    "## Supported Platforms",
    "",
    "- macOS Apple Silicon (`darwin/arm64`)",
    "- Windows x64 (`win32/x64`)",
    "- Linux x64 (`linux/x64`)",
    "",
    "More information: <https://github.com/ZASENJC/codabot>",
    "",
  ].join("\n"), { mode: 0o644 });

  return { npm, mainDir };
}

async function runPack(args: string[]) {
  const { values, positionals } = parseArgs({
    args,
    allowPositionals: true,
    options: {
      outDir: { type: "string" },
      npmDir: { type: "string" },
      appVersion: { type: "string" },
      mergeSig: { type: "string" },
      publishNpm: { type: "boolean" },
    },
  });
  const appVersion = parseVersion(values.appVersion ?? desktopConfig.app.version);
  const kernel = readKernelInfo();
  const outDir = values.outDir ? resolve(values.outDir) : join(projectDir, "build/desktop/publish", appVersion, "cli");
  const npmDir = values.npmDir ? resolve(values.npmDir) : join(outDir, "npm");
  const archives = collectArchives(positionals, kernel.version, appVersion);
  const privateKey = loadSigningKey();

  const binaries = new Map<CliTargetName, Buffer>();
  const platforms: Partial<Record<CliTargetName, CliPlatformEntry>> = {};
  for (const target of cliTargetNames) {
    const archivePath = archives.get(target);
    if (!archivePath) continue;
    const spec = cliTargets[target];
    const binaryBytes = extractBinaryFromArchive(archivePath, target);
    if (!binaryBytes.byteLength) throw new Error(`归档内二进制为空：${archivePath}`);
    binaries.set(target, binaryBytes);
    platforms[target] = {
      archive: {
        file: cliArchiveName(target, kernel.version),
        sha256: await sha256File(archivePath),
        size: statSync(archivePath).size,
      },
      binary: {
        file: spec.binaryName,
        sha256: createHash("sha256").update(binaryBytes).digest("hex"),
        size: binaryBytes.byteLength,
      },
    };
  }

  if (values.mergeSig) {
    const signingPublicKey = createPublicKey(privateKey).export({ format: "jwk" }).x!;
    const trustedKeys = [
      signingPublicKey,
      ...(process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "").split(",").map(s => s.trim()).filter(Boolean),
    ];
    const existing = await loadRemoteOrLocalSig(values.mergeSig, trustedKeys);
    if (existing) {
      if (existing.version === kernel.version && existing.commit === kernel.commit) {
        for (const target of cliTargetNames) {
          if (!platforms[target] && existing.platforms[target]) {
            platforms[target] = existing.platforms[target];
          }
        }
      } else {
        console.warn(`已有 CLI 签名提交（${existing.commit.slice(0, 8)}）与本次（${kernel.shortCommit}）不同，跳过合并旧平台条目。`);
      }
    }
  }

  mkdirSync(outDir, { recursive: true });
  const payload: cliReleasePayload = {
    kind: "cli",
    version: kernel.version,
    commit: kernel.commit,
    codaBotVersion: appVersion,
    platforms,
  };
  parseCliReleasePayload(JSON.stringify(payload));

  const sigFileName = cliSignatureName(kernel.version);
  const sigPath = join(outDir, sigFileName);
  writeAtomicSync(sigPath, JSON.stringify(signPayload(payload, privateKey)), { mode: 0o644 });

  const sumsLines = cliTargetNames
    .filter(target => archives.has(target))
    .map(target => `${platforms[target]!.archive.sha256}  ${platforms[target]!.archive.file}`);
  writeAtomicSync(join(outDir, "SHA256SUMS"), `${sumsLines.join("\n")}\n`, { mode: 0o644 });

  const { npm, mainDir } = writeNpmPackages(npmDir, kernel.version, binaries);
  console.log(`已签名 CLI ${kernel.version}（commit ${kernel.shortCommit}，平台：${Object.keys(platforms).join(", ")}）→ ${sigPath}`);
  console.log(`已生成 npm 包目录（未执行 npm publish）：${npmDir}`);

  if (!values.publishNpm) return;
  const missingTargets = cliTargetNames.filter(target => !binaries.has(target));
  if (missingTargets.length) {
    throw new Error(`发布 npm 包需要全部三个平台产物，当前缺少：${missingTargets.join(", ")}`);
  }
  const publishEnv = buildEnvironment();
  for (const target of cliTargetNames) {
    execFileSync("npm", ["publish", "--access", "public"], { cwd: join(npmDir, npm.platformDirName(target)), env: publishEnv, stdio: "inherit" });
  }
  execFileSync("npm", ["publish", "--access", "public"], { cwd: mainDir, env: publishEnv, stdio: "inherit" });
}

const [mode, ...restArgs] = process.argv.slice(2);
if (mode !== "build" && mode !== "pack") {
  throw new Error("用法：packCli.ts <build|pack> [选项]");
}

if (mode === "build") await runBuild(restArgs);
else await runPack(restArgs);
