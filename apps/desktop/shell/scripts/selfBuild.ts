// 自构建链路：在固定的几台机器上构建同一提交，每个平台先真正启动一次，产物归回本机后交给 publishRelease.ts。
// 用法：bun apps/desktop/shell/scripts/selfBuild.ts <版本号> [平台,...] [--initial] [--skipPublish]
//   macOS ARM64 与 Android ARM64 在本机（维护者本机）构建；Windows x64 在局域网虚拟机 Windows 构建机；
//   Linux x64 在开发机 Linux 构建机 的原生 amd64 容器（不能用本机 Rosetta 模拟）。
// 前提：工作树干净且 HEAD 已打 v<版本号> 标签；本机已能免密 ssh Windows 构建机 与 Linux 构建机。
// 发布所需环境变量见 publishRelease.ts。
import { $ } from "bun";
import { copyFileSync, existsSync, mkdirSync, readdirSync, realpathSync, rmSync, writeAtomicSync } from "@coda/file";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { assertRemoteNotNewer, git, parseTargets, parseVersion, projectDir, targets, type TargetName } from "./releaseShared";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { initial: { type: "boolean" }, skipPublish: { type: "boolean" } },
});
const version = parseVersion(positionals[0]);
const selected = parseTargets(positionals[1]);
const releaseMode = values.initial ? "--initial" : "--auto";
const origins = {
  CODA_DESKTOP_ACCOUNT_ORIGIN: "https://auth.codabot.app",
  CODA_DESKTOP_GATEWAY_ORIGIN: "https://gateway.codabot.app",
  CODA_DESKTOP_WORKBENCH_ORIGIN: "https://web.codabot.app",
  CODA_DESKTOP_UPDATE_URL: process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop",
  CODA_DESKTOP_UPDATE_PUBLIC_KEYS: process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "",
};
if (!origins.CODA_DESKTOP_UPDATE_PUBLIC_KEYS) throw new Error("缺少 CODA_DESKTOP_UPDATE_PUBLIC_KEYS：没有它构建出的客户端无法验证更新。");
const androidKeystore = process.env.CODA_ANDROID_KEYSTORE?.trim();
const androidSigningEnv = androidKeystore ? { CODA_ANDROID_KEYSTORE: resolve(projectDir, androidKeystore) } : {};
if (selected.includes("androidArm64")) {
  const keystorePath = androidSigningEnv.CODA_ANDROID_KEYSTORE ?? "";
  const keystoreBase64 = process.env.CODA_ANDROID_KEYSTORE_BASE64?.trim() ?? "";
  const missing = [
    !keystorePath && !keystoreBase64 ? "CODA_ANDROID_KEYSTORE 或 CODA_ANDROID_KEYSTORE_BASE64" : "",
    !process.env.CODA_ANDROID_KEYSTORE_PASSWORD ? "CODA_ANDROID_KEYSTORE_PASSWORD" : "",
    !process.env.CODA_ANDROID_KEY_ALIAS?.trim() ? "CODA_ANDROID_KEY_ALIAS" : "",
    !process.env.CODA_ANDROID_KEY_PASSWORD ? "CODA_ANDROID_KEY_PASSWORD" : "",
  ].filter(Boolean);
  if (missing.length) {
    throw new Error(`缺少 Android 发布签名配置（${missing.join("、")}）：release 构建必须使用私有发布密钥，禁止回退到仓库默认签名。`);
  }
  if (keystorePath) {
    const resolvedKeystore = resolve(keystorePath);
    if (!existsSync(resolvedKeystore)) throw new Error(`找不到 CODA_ANDROID_KEYSTORE 指定的签名文件：${resolvedKeystore}`);
    const defaultKeystore = join(projectDir, "apps/desktop/mobile/native/defaultSigning.keystore");
    if (existsSync(defaultKeystore) && realpathSync(resolvedKeystore) === realpathSync(defaultKeystore)) {
      throw new Error("Android 发布构建禁止使用仓库内的默认签名密钥 defaultSigning.keystore。");
    }
  }
}

const releasesRoot = join(projectDir, "build/desktop/releases");
const winRepo = "<Windows 仓库目录>";
const winHome = "<Windows 用户目录>";
const linuxRepo = "<服务器路径>";

// 同一提交：工作树干净、标签指向 HEAD，远端都检出这个提交。
if (git("status", "--porcelain")) throw new Error("工作树有未提交改动；自构建发布只构建已提交的代码。");
const commit = git("rev-parse", "HEAD");
let tagCommit = "";
try {
  tagCommit = git("rev-parse", `v${version}^{commit}`);
} catch {
  throw new Error(`缺少标签 v${version}；先运行 bun run version <阶段> --tag。`);
}
if (tagCommit !== commit) throw new Error(`v${version} 指向 ${tagCommit.slice(0, 8)}，不是当前 HEAD ${commit.slice(0, 8)}。`);
for (const target of selected) {
  if (existsSync(join(releasesRoot, target, version))) throw new Error(`${target} 已有 ${version} 的产物目录；版本号不能重复构建。`);
}
// 先挡住回退：线上清单已是更高版本时不必花时间构建。
await assertRemoteNotNewer(version, selected.flatMap(name => targets[name].manifest ?? []));

const sshNoise = /post-quantum|store now, decrypt later|may need to be upgraded/;
// 远端构建要几十分钟且常长时间无输出：保活防止连接被判超时；异步执行，三台机器才能真正并行。
const keepAlive = ["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=20"];
async function run(command: string[], label: string) {
  const child = Bun.spawn(command, { stdout: "inherit", stderr: "pipe" });
  const stderr = (await new Response(child.stderr).text()).split("\n").filter(line => line && !sshNoise.test(line)).join("\n");
  if (stderr) console.error(stderr);
  if (await child.exited !== 0) throw new Error(`${label} 执行失败（退出码 ${child.exitCode}）`);
}
const ssh = (host: string, command: string) => run(["ssh", ...keepAlive, host, command], host);
const scp = (...args: string[]) => run(["scp", "-q", ...keepAlive, ...args], "scp");

const workDir = join(tmpdir(), `codaSelfBuild-${version}`);
rmSync(workDir, { recursive: true, force: true });
mkdirSync(workDir, { recursive: true });
const bundle = join(workDir, "coda.bundle");
git("bundle", "create", bundle, `v${version}`);

async function buildMac() {
  const env = { ...process.env, ...origins, appVersion: version };
  await $`bun apps/desktop/shell/node_modules/electrobun/bin/electrobun.cjs prepare`.cwd(projectDir).env(env);
  if (!existsSync(join(projectDir, ".cottontail-tmp/macExtractor/extractor"))) await $`bun apps/desktop/shell/scripts/prepareMacExtractor.ts`.cwd(projectDir).env(env);
  await $`bun run release:desktop ${version} ${releaseMode}`.cwd(projectDir).env(env);
  await $`bun apps/desktop/shell/scripts/smokeLaunch.ts ${join(releasesRoot, "macArm64", version)}`.cwd(projectDir);
}

async function buildAndroid() {
  const env = {
    ...process.env, ...origins, ...androidSigningEnv, appVersion: version, androidRelease: "1",
    ANDROID_HOME: process.env.ANDROID_HOME || "/opt/homebrew/share/android-commandlinetools",
    JAVA_HOME: process.env.JAVA_HOME_17 || "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
  };
  await $`bun run --cwd apps/desktop/mobile setup`.cwd(projectDir).env(env);
  await $`bun run --cwd apps/desktop/mobile build`.cwd(projectDir).env(env);
  const directory = join(releasesRoot, "androidArm64", version);
  mkdirSync(directory, { recursive: true });
  copyFileSync(join(projectDir, "build/mobile/codaMobile.apk"), join(directory, targets.androidArm64.installers(version)[0]!));
}

// Windows：PowerShell 脚本里设好环境，检出同一提交，构建并启动检查，产物取回本机。
async function buildWindows() {
  const envLines = Object.entries({ ...origins, appVersion: version }).map(([key, value]) => `$env:${key} = '${value.replace(/'/g, "''")}'`);
  const script = [
    "$ErrorActionPreference = 'Stop'",
    "$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + $env:USERPROFILE + '\\.cargo\\bin'",
    ...envLines,
    "function Run { param([string]$cmd, [string[]]$rest) & $cmd @rest; if ($LASTEXITCODE -ne 0) { throw \"$cmd $rest 失败（$LASTEXITCODE）\" } }",
    `Set-Location ${winRepo}`,
    `Run git @('fetch', '${winHome}\\coda.bundle', 'refs/tags/v${version}:refs/tags/v${version}', '--force')`,
    `Run git @('checkout', '--force', '--detach', '${commit}')`,
    "Run git @('clean', '-fdq', '-e', 'node_modules', '-e', '.hutch', '-e', 'build/desktop/releases')",
    "Run bun @('install', '--frozen-lockfile')",
    "Run bun @('apps/desktop/shell/node_modules/electrobun/bin/electrobun.cjs', 'prepare')",
    `Run bun @('run', 'release:desktop', '${version}', '${releaseMode}')`,
    `Run bun @('apps/desktop/shell/scripts/smokeLaunch.ts', 'build\\desktop\\releases\\${version}')`,
  ].join("\r\n");
  const scriptPath = join(workDir, "winBuild.ps1");
  // PowerShell 5 按系统代码页读无 BOM 的脚本，中文提示会乱码，写入 UTF-8 BOM。
  writeAtomicSync(scriptPath, `\uFEFF${script}\r\n`);
  await scp(bundle, `Windows 构建机:${winHome.replace(/\\/g, "/")}/coda.bundle`);
  await scp(scriptPath, `Windows 构建机:${winHome.replace(/\\/g, "/")}/codaBuild.ps1`);
  await ssh("Windows 构建机", `powershell -NoProfile -ExecutionPolicy Bypass -File ${winHome}\\codaBuild.ps1`);
  const directory = join(releasesRoot, "windowsX64", version);
  mkdirSync(directory, { recursive: true });
  await scp("-r", `Windows 构建机:${winRepo.replace(/\\/g, "/")}/build/desktop/releases/${version}/*`, directory);
}

// Linux：在 Linux 构建机 用原生 amd64 容器构建；再在干净容器里装 deb、用 xvfb 启动检查，确认依赖声明完整。
async function buildLinux() {
  const env = Object.entries({ ...origins, appVersion: version }).map(([key, value]) => `-e ${key}='${value.replace(/'/g, "'\\''")}'`).join(" ");
  const output = `build/desktop/releases/linuxX64/${version}`;
  await scp(bundle, "Linux 构建机:/tmp/coda.bundle");
  await ssh("Linux 构建机", [
    "set -euo pipefail",
    `cd ${linuxRepo}`,
    `git fetch /tmp/coda.bundle 'refs/tags/v${version}:refs/tags/v${version}' --force`,
    `git checkout --force --detach ${commit}`,
    "git clean -fdq -e node_modules -e .hutch -e build/desktop/releases",
    "docker rm -f coda-linux >/dev/null 2>&1 || true",
    `docker run --rm --name coda-linux ${env} -v ${linuxRepo}:/app -v coda-linux-nm:/app/node_modules -v coda-linux-cargo:/opt/cargo -v coda-linux-rustup:/opt/rustup -w /app oven/bun:1.3.14 bash apps/desktop/shell/scripts/linuxRelease.sh ${version} ${releaseMode}`,
    `docker run --rm -v ${linuxRepo}:/app:ro -v coda-linux-nm:/app/node_modules:ro -w /app oven/bun:1.3.14 bash apps/desktop/shell/scripts/linuxSmoke.sh ${version}`,
  ].join(" && "));
  const directory = join(releasesRoot, "linuxX64", version);
  mkdirSync(directory, { recursive: true });
  await scp("-r", `Linux 构建机:${linuxRepo}/${output}/*`, directory);
}

const builders: Record<TargetName, () => Promise<void>> = {
  macArm64: buildMac, androidArm64: buildAndroid, windowsX64: buildWindows, linuxX64: buildLinux,
};
// 远端两台与本机并行；本机的 Mac 与 Android 共用工作树，依次构建。
const local: TargetName[] = selected.filter(name => name === "macArm64" || name === "androidArm64");
const jobs = [
  ...selected.filter(name => !local.includes(name)).map(name => ({ names: [name], run: builders[name] })),
  ...(local.length ? [{ names: local, run: async () => { for (const name of local) await builders[name](); } }] : []),
];
const results = await Promise.allSettled(jobs.map(job => job.run()));
const failed = results.flatMap((result, index) => result.status === "rejected" ? [`${jobs[index]!.names.join("+")}：${result.reason instanceof Error ? result.reason.message : String(result.reason)}`] : []);
rmSync(workDir, { recursive: true, force: true });
if (failed.length) throw new Error(`以下平台构建或启动检查失败，未发布：\n${failed.join("\n")}`);

for (const target of selected) {
  const files = readdirSync(join(releasesRoot, target, version));
  for (const installer of targets[target].installers(version)) {
    if (!files.includes(installer)) throw new Error(`${target} 缺少安装包 ${installer}`);
  }
}
console.log(`全部平台构建并启动检查通过：${selected.join(", ")}`);
if (values.skipPublish) {
  console.log(`已跳过发布；之后运行：bun apps/desktop/shell/scripts/publishRelease.ts ${version} ${selected.join(",")}`);
} else {
  await $`bun apps/desktop/shell/scripts/publishRelease.ts ${version} ${selected.join(",")} --source selfBuild`.cwd(projectDir);
}
