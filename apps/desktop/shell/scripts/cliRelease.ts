// Harness CLI（codacli 终端程序）发布元数据、平台矩阵、内核版本读取与签名载荷校验。
import { createPublicKey, verify } from "node:crypto";
import { readFileSync } from "@coda/file";
import { join } from "node:path";
import type { desktopReleaseSignature } from "@coda/contracts/desktop";
import { projectDir, versionPattern } from "./releaseShared";

export const cliTargetNames = ["macArm64", "windowsX64", "linuxX64"] as const;
export type CliTargetName = typeof cliTargetNames[number];

export type CliTargetSpec = {
  target: CliTargetName;
  label: string;
  rustTarget: string;
  platformSegment: string;
  binaryName: string;
  archiveExt: "tar.gz" | "zip";
  npmOs: "darwin" | "win32" | "linux";
  npmCpu: "arm64" | "x64";
};

export const cliTargets: Record<CliTargetName, CliTargetSpec> = {
  macArm64: {
    target: "macArm64",
    label: "macOS ARM64",
    rustTarget: "aarch64-apple-darwin",
    platformSegment: "macos-arm64",
    binaryName: "coda",
    archiveExt: "tar.gz",
    npmOs: "darwin",
    npmCpu: "arm64",
  },
  windowsX64: {
    target: "windowsX64",
    label: "Windows x64",
    rustTarget: "x86_64-pc-windows-msvc",
    platformSegment: "win-x64",
    binaryName: "coda.exe",
    archiveExt: "zip",
    npmOs: "win32",
    npmCpu: "x64",
  },
  linuxX64: {
    target: "linuxX64",
    label: "Linux x64",
    rustTarget: "x86_64-unknown-linux-gnu",
    platformSegment: "linux-x64",
    binaryName: "coda",
    archiveExt: "tar.gz",
    npmOs: "linux",
    npmCpu: "x64",
  },
};

export const semverPattern = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;
export const commitShaPattern = /^[0-9a-f]{40}$/;
export const sha256HexPattern = /^[0-9a-f]{64}$/;

export function isCliTarget(target: string): target is CliTargetName {
  return cliTargetNames.includes(target as CliTargetName);
}

export function cliArchiveName(target: CliTargetName, cliVersion: string) {
  const spec = cliTargets[target];
  return `coda-cli-${cliVersion}-${spec.platformSegment}.${spec.archiveExt}`;
}

export function cliSignatureName(cliVersion: string) {
  return `cli-${cliVersion}.sig.json`;
}

export type KernelInfo = {
  name: "coda";
  version: string;
  commit: string;
  shortCommit: string;
  repoUrl: string;
};

function normalizeGitUrl(raw: string) {
  return raw.trim().replace(/\.git$/i, "").replace(/\/+$/, "");
}

// 从 crates/codaKernel/Cargo.toml 与根 Cargo.lock 解析当前链入的 codacli 内核版本与精确 40 位提交号。
export function readKernelInfo(rootDir = projectDir): KernelInfo {
  const kernelManifest = Bun.TOML.parse(readFileSync(join(rootDir, "crates/codaKernel/Cargo.toml"), "utf8")) as {
    dependencies?: { coda?: { git?: unknown; rev?: unknown } };
  };
  const codaDep = kernelManifest?.dependencies?.coda;
  if (!codaDep || typeof codaDep.git !== "string" || !codaDep.git.trim()) {
    throw new Error("crates/codaKernel/Cargo.toml 缺少 coda 的 git 依赖声明。");
  }
  const repoUrl = normalizeGitUrl(codaDep.git);
  const declaredRev = typeof codaDep.rev === "string" ? codaDep.rev.trim().toLowerCase() : undefined;
  if (declaredRev !== undefined && !commitShaPattern.test(declaredRev)) {
    throw new Error(`crates/codaKernel/Cargo.toml 的 coda rev 不是有效 40 位提交 SHA：${declaredRev}`);
  }

  const lock = Bun.TOML.parse(readFileSync(join(rootDir, "Cargo.lock"), "utf8")) as {
    package?: Array<{ name?: unknown; version?: unknown; source?: unknown }>;
  };
  const packages = Array.isArray(lock?.package) ? lock.package : [];
  const matched = packages.find(entry => {
    if (entry.name !== "coda" || typeof entry.source !== "string" || !entry.source.startsWith("git+")) return false;
    const sourceBase = normalizeGitUrl(entry.source.slice(4).split(/[?#]/)[0] ?? "");
    return sourceBase === repoUrl;
  });
  if (!matched || typeof matched.version !== "string" || typeof matched.source !== "string") {
    throw new Error(`Cargo.lock 中未找到来源为 ${repoUrl} 的 coda 包。`);
  }
  const version = matched.version.trim();
  if (!semverPattern.test(version)) {
    throw new Error(`Cargo.lock 中 coda 版本号无效：${version}`);
  }
  const hashMatch = /#([0-9a-fA-F]{40})$/.exec(matched.source.trim());
  if (!hashMatch) {
    throw new Error(`Cargo.lock 中 coda 来源缺少完整提交 SHA：${matched.source}`);
  }
  const commit = hashMatch[1]!.toLowerCase();
  if (declaredRev && declaredRev !== commit) {
    throw new Error(`crates/codaKernel/Cargo.toml 的 rev（${declaredRev}）与 Cargo.lock（${commit}）不一致。`);
  }
  return { name: "coda", version, commit, shortCommit: commit.slice(0, 8), repoUrl };
}

export type CliArtifactDigest = {
  file: string;
  sha256: string;
  size: number;
};

export type CliPlatformEntry = {
  archive: CliArtifactDigest;
  binary: CliArtifactDigest;
};

export type cliReleasePayload = {
  kind: "cli";
  version: string;
  commit: string;
  codaBotVersion: string;
  platforms: Partial<Record<CliTargetName, CliPlatformEntry>>;
};

function validDigest(value: unknown, expectedFile: string): value is CliArtifactDigest {
  const entry = value as Partial<CliArtifactDigest> | null;
  return Boolean(entry) && typeof entry === "object"
    && entry!.file === expectedFile
    && typeof entry!.sha256 === "string" && sha256HexPattern.test(entry!.sha256)
    && Number.isSafeInteger(entry!.size) && (entry!.size as number) > 0;
}

// 严格解析已验签的 CLI 签名载荷；固定 kind: "cli"，与桌面更新及工作台签名严格隔离。
export function parseCliReleasePayload(text: string): cliReleasePayload {
  const value = JSON.parse(text) as Partial<cliReleasePayload> | null;
  const platforms = value?.platforms;
  const keys = platforms && typeof platforms === "object" && !Array.isArray(platforms) ? Object.keys(platforms) : [];
  const validHeader = value?.kind === "cli"
    && typeof value.version === "string" && semverPattern.test(value.version)
    && typeof value.commit === "string" && commitShaPattern.test(value.commit)
    && typeof value.codaBotVersion === "string" && versionPattern.test(value.codaBotVersion)
    && keys.length > 0
    && keys.every(key => isCliTarget(key));
  if (!validHeader || !platforms) throw new Error("CLI 签名声明格式无效");
  for (const key of keys) {
    const target = key as CliTargetName;
    const entry = platforms[target] as Partial<CliPlatformEntry> | undefined;
    if (!entry || typeof entry !== "object"
      || !validDigest(entry.archive, cliArchiveName(target, value!.version!))
      || !validDigest(entry.binary, cliTargets[target].binaryName)) {
      throw new Error(`CLI 签名声明平台条目无效：${target}`);
    }
  }
  return value as cliReleasePayload;
}

// 验证已有 cli-<version>.sig.json 信封（用于部分平台补发或合并签名）；公钥格式为 JWK Ed25519 x 坐标（Base64URL）。
export function verifyCliSignature(rawEnvelope: string, publicKeys: string[]): cliReleasePayload {
  if (Buffer.byteLength(rawEnvelope, "utf8") > 16 * 1024) throw new Error("CLI 签名信封超过 16 KiB 限制");
  const envelope = JSON.parse(rawEnvelope) as Partial<desktopReleaseSignature> | null;
  if (envelope?.schemaVersion !== 1 || typeof envelope.payload !== "string" || typeof envelope.signature !== "string") {
    throw new Error("CLI 签名信封格式无效");
  }
  const signatureBytes = Buffer.from(envelope.signature, "base64");
  const payloadBytes = Buffer.from(envelope.payload, "utf8");
  const validKeys = publicKeys.map(key => key.trim()).filter(Boolean);
  if (!validKeys.length) throw new Error("缺少可用于校验现有 CLI 签名的更新公钥");
  const verified = validKeys.some(x => {
    try {
      const publicKey = createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x }, format: "jwk" });
      return verify(null, payloadBytes, publicKey, signatureBytes);
    } catch {
      return false;
    }
  });
  if (!verified) throw new Error("现有 CLI 签名校验失败，拒绝合并未受信签名条目");
  return parseCliReleasePayload(envelope.payload);
}

export type CliNpmConfig = {
  mainPackageName: string;
  baseName: string;
  scope: string;
  platformPackageName: (target: CliTargetName) => string;
  platformDirName: (target: CliTargetName) => string;
};

const npmPackageNamePattern = /^(?:@[a-z0-9-~][a-z0-9-._~]*\/)?[a-z0-9-~][a-z0-9-._~]*$/;

// 解析 npm 包名配置：默认主包 @codabot/cli，平台子包 @codabot/cli-{darwin-arm64,win32-x64,linux-x64}。
export function resolveCliNpmConfig(env: NodeJS.ProcessEnv = process.env): CliNpmConfig {
  const rawName = (env.CODA_CLI_NPM_NAME ?? "cli").trim();
  const hasExplicitScope = env.CODA_CLI_NPM_SCOPE !== undefined;
  let scope = hasExplicitScope ? env.CODA_CLI_NPM_SCOPE!.trim() : "@codabot";
  let baseName = rawName;
  if (rawName.startsWith("@")) {
    const slash = rawName.indexOf("/");
    if (slash <= 1 || slash === rawName.length - 1) throw new Error(`无效的 CODA_CLI_NPM_NAME：${rawName}`);
    if (!hasExplicitScope) scope = rawName.slice(0, slash);
    baseName = rawName.slice(slash + 1);
  }
  if (scope && !scope.startsWith("@")) scope = `@${scope}`;
  if (!baseName) throw new Error("CODA_CLI_NPM_NAME 不能为空");
  const mainPackageName = scope ? `${scope}/${baseName}` : baseName;
  if (!npmPackageNamePattern.test(mainPackageName)) {
    throw new Error(`无效的 npm 主包名：${mainPackageName}`);
  }
  const platformDirName = (target: CliTargetName) => {
    const spec = cliTargets[target];
    return `${baseName}-${spec.npmOs}-${spec.npmCpu}`;
  };
  const platformPackageName = (target: CliTargetName) => {
    const dirName = platformDirName(target);
    const fullName = scope ? `${scope}/${dirName}` : dirName;
    if (!npmPackageNamePattern.test(fullName)) throw new Error(`无效的 npm 平台包名：${fullName}`);
    return fullName;
  };
  return { mainPackageName, baseName, scope, platformPackageName, platformDirName };
}
