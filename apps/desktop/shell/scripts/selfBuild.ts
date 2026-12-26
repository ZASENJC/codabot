// 自构建链路：在固定的几台机器上构建同一提交，每个平台先真正启动一次，产物归回本机后交给 publishRelease.ts。
// 默认在部分平台构建或启动检查失败时跳过失败平台、自动发布已通过的平台（传入 --strictAll 可恢复任一失败即中止）。
// 用法：bun apps/desktop/shell/scripts/selfBuild.ts <版本号> [平台,...] [--initial] [--skipPublish] [--strictAll] [--prebuildModules] [--ios]
//   macOS ARM64 与 Android ARM64 在本机同时构建；Windows x64 与 Linux x64 在远端构建机（Linux 用原生 amd64 容器，不能用本机 Rosetta 模拟）。
//   远端主机与目录经环境变量指定：CODA_SELF_BUILD_WINDOWS_HOST / _WINDOWS_HOME / _WINDOWS_REPO、CODA_SELF_BUILD_LINUX_HOST / _LINUX_REPO；
//   Windows 签名证书须事先导入 Windows 构建机证书库，指纹写在 CODA_WINDOWS_SIGNING_THUMBPRINT。
//   远端两台以后台作业构建（remoteJob.ts）：本机断网、休眠或中断都不影响远端，重跑同一命令即接上同一作业；
//   连不上构建机时默认最多等 30 分钟（CODA_SELF_BUILD_OFFLINE_MINUTES）。
//   Android 发布构建默认关闭（即使平台列表里写了 androidArm64），设置 CODA_SELF_BUILD_ANDROID=1 才构建。
// 前提：工作树干净且 HEAD 已打 v<版本号> 标签；本机已能免密 ssh 两台远端构建机；
//   本机与 Windows 构建机的 bun 等于根 package.json 的 packageManager（Linux 容器镜像按它选取）。
// Coda Bot 在 Mac 上可用 --ios 或 CODA_SELF_BUILD_IOS=1 同时构建 iOS。该产物不进公开发布目录。
// 发布所需环境变量见 publishRelease.ts。
import { $ } from "bun";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, writeAtomicSync } from "@coda/file";
import { availableParallelism, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { cliArchiveName, isCliTarget, readKernelInfo } from "./cliRelease";
import desktopConfig, { productEnv } from "./desktopConfig";
import { runRemoteJob } from "./remoteJob";
import {
  assertRemoteNotNewer, buildEnvironment, compareVersions, git, parseTargets, parseVersion, prebuiltCommitFile, productReleaseDir, projectDir, publishConfig, publishStagingDir, remoteFileExists, targetsForProduct,
  versionPattern, type TargetName,
} from "./releaseShared";
import { findSigningCertificate } from "./windowsSigning";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { ios: { type: "boolean" }, initial: { type: "boolean" }, skipPublish: { type: "boolean" }, strictAll: { type: "boolean" }, prebuildModules: { type: "boolean" } },
});
const profile = desktopConfig.app;
const product = profile.product;
const isStandalone = product !== "bot";
const productTargets = targetsForProduct(product);
const version = parseVersion(positionals[0]);
const requested = parseTargets(positionals[1], product);
// Android 发布构建从 v0.1.2 起一直失败。AGP 9 依赖准备的变体歧义、QuickJS 缺 Android 绑定与桌面专用模块的条件编译已修，
// Android 目标能编译并打出 debug APK（卡牌舞台 MVP 真机验收中），但发布构建还没在发布机上跑通。现与 macOS 在本机同时构建、
// 不再排在其后；仍默认跳过，发布构建跑通后设置 CODA_SELF_BUILD_ANDROID=1 纳入。
const androidEnabled = process.env.CODA_SELF_BUILD_ANDROID?.trim() === "1";
const selected = androidEnabled ? requested : requested.filter(name => name !== "androidArm64");
if (!selected.length) throw new Error("Android 发布构建默认关闭，本次没有可构建的平台；确认构建环境就绪后设置 CODA_SELF_BUILD_ANDROID=1 再运行。");
if (selected.length < requested.length) console.warn("Android 发布构建默认关闭，本次跳过 androidArm64；需要时设置 CODA_SELF_BUILD_ANDROID=1。");
const includeIos = values.ios || (process.env.CODA_SELF_BUILD_IOS === "1" && !isStandalone && selected.includes("macArm64"));
if (includeIos && (process.platform !== "darwin" || isStandalone || !selected.includes("macArm64"))) {
  throw new Error("iOS 随 Coda Bot 的 Mac 构建执行。单独构建使用 build:ios。");
}
const releaseMode = values.initial ? "--initial" : "--auto";
// 各平台用同一个 bun 构建：以 packageManager 为准，本机在这里核对，Windows 构建机在构建前核对，Linux 直接用同版本镜像。
const bunVersion = /^bun@(\d+\.\d+\.\d+)$/.exec(JSON.parse(readFileSync(join(projectDir, "package.json"), "utf8")).packageManager ?? "")?.[1];
if (!bunVersion) throw new Error("根 package.json 的 packageManager 须写成 bun@X.Y.Z。");
if (Bun.version !== bunVersion) throw new Error(`本机 bun 为 ${Bun.version}，与 packageManager 指定的 ${bunVersion} 不一致。`);
const origins = {
  ...productEnv(profile),
  CODA_DESKTOP_ACCOUNT_ORIGIN: "https://auth.codabot.app",
  CODA_DESKTOP_GATEWAY_ORIGIN: "https://gateway.codabot.app",
  CODA_DESKTOP_WORKBENCH_ORIGIN: "https://web.codabot.app",
  CODA_DESKTOP_UPDATE_URL: process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop",
  CODA_DESKTOP_UPDATE_GITHUB_URL: process.env.CODA_DESKTOP_UPDATE_GITHUB_URL ?? "",
  CODA_DESKTOP_UPDATE_PUBLIC_KEYS: process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "",
};
if (!origins.CODA_DESKTOP_UPDATE_PUBLIC_KEYS) throw new Error("缺少 CODA_DESKTOP_UPDATE_PUBLIC_KEYS：没有它构建出的客户端无法验证更新。");
function prepareAndroidSigningEnv() {
  const androidKeystore = process.env.CODA_ANDROID_KEYSTORE?.trim();
  const androidSigningEnv = androidKeystore ? { CODA_ANDROID_KEYSTORE: resolve(projectDir, androidKeystore) } : {};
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
  return androidSigningEnv;
}

// Windows 发布包必须签名：签名证书事先导入 Windows 构建机的证书库（私钥不可导出），构建时按指纹取用，
// 本机不再向远端传证书与口令，远端后台作业也就不经手任何密钥材料。
function windowsSigningThumbprint() {
  const thumbprint = process.env.CODA_WINDOWS_SIGNING_THUMBPRINT?.replace(/\s+/g, "").toUpperCase() ?? "";
  if (!/^[0-9A-F]{40}$/.test(thumbprint)) {
    throw new Error("缺少或无效的 CODA_WINDOWS_SIGNING_THUMBPRINT：先把签名证书导入 Windows 构建机的证书库，再把证书指纹（40 位十六进制）写进本机发布环境文件。");
  }
  return thumbprint;
}

// 本机同一时间只跑一次自构建：两次并行会互相覆盖构建机上的检出与容器。锁放在各工作树共用的 Git 目录；
// 持锁进程已不在时视为中断遗留，直接接管。
const lockPath = resolve(projectDir, git("rev-parse", "--git-common-dir"), "codaSelfBuild.lock");
const takeLock = () => {
  try {
    writeAtomicSync(lockPath, JSON.stringify({ pid: process.pid, version, startedAt: new Date().toISOString() }), { exclusive: true });
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
    return false;
  }
};
const readLock = (): { pid?: number; version?: string; startedAt?: string } | undefined => {
  try {
    return JSON.parse(readFileSync(lockPath, "utf8"));
  } catch {
    return undefined; // 锁已释放或内容不完整，按无人持有处理。
  }
};
const isRunning = (pid: number) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
};
if (!takeLock()) {
  const holder = readLock();
  if (holder?.pid && isRunning(holder.pid)) {
    throw new Error(`本机已有自构建在运行（pid ${holder.pid}，${holder.version}，始于 ${holder.startedAt}）；等它结束后再发布。`);
  }
  rmSync(lockPath, { force: true });
  if (!takeLock()) throw new Error("本机另一次自构建刚刚开始；等它结束后再发布。");
}
process.on("exit", () => {
  if (readLock()?.pid === process.pid) rmSync(lockPath, { force: true });
});

const releasesRoot = join(projectDir, "build/desktop/releases");
// 发布构建用远端专用目录（不要与远端的日常验证仓库或服务部署目录共用，发布时强制检出会冲掉它们的状态）。
// 专用目录首次使用时自动 git init，再从 bundle 取提交。各平台在自身 builder 内按需读取与探测，单个平台离线不阻断其他平台。
function remoteSetting(name: string) {
  const value = process.env[name]?.trim() ?? "";
  if (!value) throw new Error(`缺少自构建配置 ${name}；写在本机发布环境文件中。`);
  return value;
}
const winPath = "$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User') + ';' + $env:USERPROFILE + '\\.bun\\bin;' + $env:USERPROFILE + '\\.cargo\\bin;C:\\Program Files (x86)\\NSIS'";

const startedAt = Date.now();
const minutes = (since: number) => `${((Date.now() - since) / 60_000).toFixed(1)} 分钟`;
const commit = git("rev-parse", "HEAD");
// 要发布（或编排器传 --prebuildModules 并行预构建模块包）时先查完发布配置、gh 登录与提交是否已推送，不让构建几十分钟后才发现。
const publishSettings = !values.skipPublish || values.prebuildModules ? publishConfig(commit) : undefined;

// 同一提交：工作树干净、标签指向 HEAD，远端都检出这个提交。
if (git("status", "--porcelain")) throw new Error("工作树有未提交改动；自构建发布只构建已提交的代码。");
const gitTag = isStandalone ? `${product}-v${version}` : `v${version}`;
let tagCommit = "";
try {
  tagCommit = git("rev-parse", `${gitTag}^{commit}`);
} catch {
  throw new Error(`缺少标签 ${gitTag}；请先为当前提交创建 ${gitTag} 标签。`);
}
if (tagCommit !== commit) throw new Error(`${gitTag} 指向 ${tagCommit.slice(0, 8)}，不是当前 HEAD ${commit.slice(0, 8)}。`);
for (const target of selected) {
  if (existsSync(productReleaseDir(target, version, product))) throw new Error(`${target} 已有 ${version} 的产物目录；版本号不能重复构建。`);
}
// 先挡住回退：线上清单已是更高版本时不必花时间构建。
if (!values.skipPublish || values.prebuildModules) await assertRemoteNotNewer(version, selected.flatMap(name => productTargets[name].manifest ?? []));

// 远端前置检查（bun 版本、剩余空间、签名证书）写在各平台的远端构建脚本开头，失败即作业失败，不阻断其余平台。
const minFreeGb = 5;

const workDir = join(tmpdir(), `codaSelfBuild-${product}-${version}`);
rmSync(workDir, { recursive: true, force: true });
mkdirSync(workDir, { recursive: true });
const bundle = join(workDir, "coda.bundle");
git("bundle", "create", bundle, gitTag);

async function buildMac() {
  const outDir = productReleaseDir("macArm64", version, product);
  const env = {
    ...buildEnvironment(), ...origins, appVersion: version,
    // 既有发布环境可继续使用原证书与公证凭据，新构建工具只接收 Apple 的标准变量。
    APPLE_SIGNING_IDENTITY: process.env.APPLE_SIGNING_IDENTITY || process.env.ELECTROBUN_DEVELOPER_ID,
    APPLE_API_KEY: process.env.APPLE_API_KEY || process.env.ELECTROBUN_APPLEAPIKEY,
    APPLE_API_ISSUER: process.env.APPLE_API_ISSUER || process.env.ELECTROBUN_APPLEAPIISSUER,
    APPLE_API_KEY_PATH: process.env.APPLE_API_KEY_PATH || process.env.ELECTROBUN_APPLEAPIKEYPATH,
  };
  await $`bun run release:desktop ${version} ${releaseMode}`.cwd(projectDir).env(env);
  // 一项失败也要等另一项结束再抛出：失败后会清理产物目录，仍在运行的 packCli 结束时会把它重建出来，挡住重试。
  const results = await Promise.allSettled([
    ...(isStandalone ? [] : [$`bun apps/desktop/shell/scripts/packCli.ts build --target macArm64 --appVersion ${version} --outDir ${outDir}`.cwd(projectDir).env(env)]),
    $`bun apps/desktop/shell/scripts/smokeLaunch.ts ${outDir}`.cwd(projectDir).env(env),
  ]);
  const failed = results.find((result): result is PromiseRejectedResult => result.status === "rejected");
  if (failed) throw failed.reason;
}

async function buildAndroid() {
  const androidSigningEnv = prepareAndroidSigningEnv();
  const env = {
    ...buildEnvironment(), ...origins, ...androidSigningEnv, appVersion: version, androidRelease: "1",
    ANDROID_HOME: process.env.ANDROID_HOME || "/opt/homebrew/share/android-commandlinetools",
    JAVA_HOME: process.env.JAVA_HOME_17 || "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
    // 与同时进行的 macOS 构建分开 Cargo 目标目录（不争 target 锁，即使发布环境设了 CARGO_TARGET_DIR），编译并发取本机一半的核
    // （mobile/scripts/build.ts 自己默认只用 4 个）；前端输出到 build/mobile/web，不碰 macOS 构建的 build/web。
    CARGO_TARGET_DIR: join(projectDir, "build/mobile/cargoTarget"),
    CARGO_BUILD_JOBS: process.env.CARGO_BUILD_JOBS || String(Math.max(4, Math.floor(availableParallelism() / 2))),
  };
  await $`bun run --cwd apps/desktop/mobile setup`.cwd(projectDir).env(env);
  await $`bun run --cwd apps/desktop/mobile build`.cwd(projectDir).env(env);
  const directory = productReleaseDir("androidArm64", version, product);
  mkdirSync(directory, { recursive: true });
  copyFileSync(join(projectDir, "build/mobile/codaMobile.apk"), join(directory, productTargets.androidArm64.installers(version)[0]!));
}

// Windows 与 Linux 在远端构建机以后台作业构建（见 remoteJob.ts）：本机只上传 bundle 与构建脚本、短连接查进度、
// 按清单断点续传取回产物。作业名含产品、版本与提交，重跑同一命令时接上同名作业，不重复构建。
const jobName = `${product}-${version}-${commit.slice(0, 12)}`;
const incomingRoot = join(projectDir, "build/desktop/selfBuildIncoming");
const quotePs = (value: string) => `'${value.replaceAll("'", "''")}'`;
const quoteSh = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;

// Windows：构建、签名与启动检查都在构建机的桌面会话里跑（WebView2 窗口要交互会话）。
async function buildWindows() {
  const winHost = remoteSetting("CODA_SELF_BUILD_WINDOWS_HOST");
  const winHome = remoteSetting("CODA_SELF_BUILD_WINDOWS_HOME");
  const winRepo = remoteSetting("CODA_SELF_BUILD_WINDOWS_REPO");
  const thumbprint = windowsSigningThumbprint();
  const winOutRel = isStandalone ? `build\\desktop\\releases\\${product}\\windowsX64\\${version}` : `build\\desktop\\releases\\windowsX64\\${version}`;
  const envLines = Object.entries({ ...origins, appVersion: version, CODA_WINDOWS_SIGNING_THUMBPRINT: thumbprint })
    .map(([key, value]) => `$env:${key} = ${quotePs(value)}`);
  const script = [
    "$ErrorActionPreference = 'Stop'",
    "$ProgressPreference = 'SilentlyContinue'",
    // 日志经 cmd 重定向进文件：PowerShell 自己的输出也按 UTF-8 写，与原生程序的输出一致。
    "try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false) } catch {}",
    "$job = $PSScriptRoot",
    "function step([string]$text) { Write-Output \"== $((Get-Date).ToUniversalTime().ToString('HH:mm:ss'))Z $text\" }",
    "function Run { param([string]$cmd, [string[]]$rest) & $cmd @rest; if ($LASTEXITCODE -ne 0) { throw \"$cmd $rest 失败（$LASTEXITCODE）\" } }",
    winPath,
    ...envLines,
    // 全局互斥量随进程退出自动释放；被占用说明还有别的自构建在用这个工作树。
    "$lock = New-Object System.Threading.Mutex($false, 'Global\\codaSelfBuild')",
    "try { $owned = $lock.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $owned = $true }",
    "if (-not $owned) { throw 'Windows 构建机上已有自构建在运行；等它结束后再发布。' }",
    "if ((Get-Process -Id $PID).SessionId -eq 0) { throw '构建作业没有进入桌面会话，启动检查无法创建窗口。' }",
    "step '检查构建环境'",
    `$bun = (& bun --version | Out-String).Trim(); if ($bun -ne '${bunVersion}') { throw "bun 为 $bun，与 packageManager 指定的 ${bunVersion} 不一致。" }`,
    `$free = [Math]::Floor((New-Object IO.DriveInfo([IO.Path]::GetPathRoot(${quotePs(winRepo)}))).AvailableFreeSpace / 1GB)`,
    `if ($free -lt ${minFreeGb}) { throw "剩余空间 $free GB，少于 ${minFreeGb} GB；先清理再发布。" }`,
    // 签名证书须已导入证书库且带私钥；开工前查，不让构建几十分钟后才在签名时失败。
    `$cert = ${findSigningCertificate}`,
    "if (-not $cert) { throw \"证书库里没有指纹为 $env:CODA_WINDOWS_SIGNING_THUMBPRINT 且带私钥的签名证书；先在构建机导入签名证书。\" }",
    `step '检出 ${commit.slice(0, 12)}'`,
    `New-Item -ItemType Directory -Force -Path ${quotePs(winRepo)} | Out-Null`,
    `Set-Location ${quotePs(winRepo)}`,
    "Run git @('init', '-q')",
    `Run git @('fetch', "$job\\coda.bundle", 'refs/tags/${gitTag}:refs/tags/${gitTag}', '--force')`,
    `Run git @('checkout', '--force', '--detach', '${commit}')`,
    "Run git @('clean', '-fdq', '-e', 'node_modules', '-e', 'build/desktop/releases')",
    // 远端产物只作中转：开工前清空，既不累积，也让同一版本在上次失败后能重跑。
    "if (Test-Path build\\desktop\\releases) { Remove-Item build\\desktop\\releases -Recurse -Force }",
    "step '安装依赖'",
    "Run bun @('install', '--frozen-lockfile')",
    "step '构建'",
    `Run bun @('run', 'release:desktop', '${version}', '${releaseMode}')`,
    ...(isStandalone ? [] : [
      "step '构建 CLI'",
      `Run bun @('apps/desktop/shell/scripts/packCli.ts', 'build', '--target', 'windowsX64', '--appVersion', '${version}', '--outDir', '${winOutRel}')`,
    ]),
    "step '启动检查'",
    `Run bun @('apps/desktop/shell/scripts/smokeLaunch.ts', '${winOutRel}')`,
    "step '生成产物清单'",
    `$out = (Resolve-Path -LiteralPath '${winOutRel}').Path`,
    "$lines = foreach ($file in Get-ChildItem -LiteralPath $out -Recurse -File) { '{0} {1} {2}' -f (Get-FileHash -Algorithm SHA256 -LiteralPath $file.FullName).Hash.ToLower(), $file.Length, $file.FullName.Substring($out.Length + 1).Replace('\\', '/') }",
    "[IO.File]::WriteAllText(\"$job\\manifest.txt.tmp\", (($lines -join \"`n\") + \"`n\"))",
    "Move-Item -LiteralPath \"$job\\manifest.txt.tmp\" -Destination \"$job\\manifest.txt\" -Force",
    "step '完成'",
  ].join("\r\n");
  const scriptPath = join(workDir, "build.ps1");
  // PowerShell 5 按系统代码页读无 BOM 的脚本，中文提示会乱码，写入 UTF-8 BOM。
  writeAtomicSync(scriptPath, `﻿${script}\r\n`);
  await runRemoteJob({
    label: "windowsX64", host: winHost, os: "windows", root: `${winHome}\\codaSelfBuild`, name: jobName,
    uploads: [{ local: bundle, name: "coda.bundle" }, { local: scriptPath, name: "build.ps1" }],
    outputDir: `${winRepo}\\${winOutRel}`, localDir: productReleaseDir("windowsX64", version, product), incomingRoot, workDir,
  });
}

// Linux：在 Linux 构建机用原生 amd64 容器构建；再在干净容器里装 deb、用 xvfb 启动检查，确认依赖声明完整。
// 容器以构建机账号的 UID 运行（root 账号即 0）：工作树、target 与产物都归这个账号，下次检出与清理不会碰到 root 属主的文件；
// 缓存卷首次创建时属 root，开工前把卷的根目录交给这个 UID（卷里的内容本来就是它写的）。
// 构建与启动检查容器都设内存上限：构建机可能还跑着别的服务，没有 Swap 时整机 OOM 会误杀它们，超限只让本次构建失败。
// 实测（8 vCPU 构建机）：冷编译峰值约 7.6 GB，增量发布约 6.2 GB（coda-runtime 代码生成）；v0.2.3 时 coda-runtime 单个
// rustc 超过 8.3 GB，9 GB 上限被 OOM 杀掉，上限改为 14 GB（构建机需至少 16 GB 内存）。
const linuxMemory = "14g";
const smokeMemory = "3g";
async function buildLinux() {
  const linuxHost = remoteSetting("CODA_SELF_BUILD_LINUX_HOST");
  const linuxRepo = remoteSetting("CODA_SELF_BUILD_LINUX_REPO");
  const linuxGpgKeyId = !values.prebuildModules ? (process.env.CODA_LINUX_GPG_KEY_ID?.trim() ?? "") : "";
  const linuxGpgHomeDir = !values.prebuildModules ? (process.env.CODA_LINUX_GPG_HOMEDIR?.trim() ?? "") : "";
  if (/[\r\n]/.test(linuxGpgKeyId)) throw new Error("CODA_LINUX_GPG_KEY_ID 不能包含换行符。");
  if (/[\r\n:]/.test(linuxGpgHomeDir)) throw new Error("CODA_LINUX_GPG_HOMEDIR 不能包含换行符或冒号。");
  const volumes = [["coda-linux-cargo", "/opt/cargo"], ["coda-linux-rustup", "/opt/rustup"], ["coda-linux-nm", "/app/node_modules"]] as const;
  const envArgs = Object.entries({ ...origins, appVersion: version }).flatMap(([key, value]) => ["-e", quoteSh(`${key}=${value}`)]).join(" ");
  const volumeArgs = volumes.flatMap(([name, path]) => ["-v", `${name}:${path}`]).join(" ");
  const gpgSetupLines = values.prebuildModules
    ? []
    : [
        ...(linuxGpgKeyId ? [`if [ -z "\${CODA_LINUX_GPG_KEY_ID:-}" ]; then export CODA_LINUX_GPG_KEY_ID=${quoteSh(linuxGpgKeyId)}; fi`] : []),
        ...(linuxGpgHomeDir ? [`if [ -z "\${CODA_LINUX_GPG_HOMEDIR:-}" ]; then export CODA_LINUX_GPG_HOMEDIR=${quoteSh(linuxGpgHomeDir)}; fi`] : []),
        'if [ -n "${CODA_LINUX_GPG_KEY_ID:-}" ]; then',
        "  dockerBuildArgs+=(-e CODA_LINUX_GPG_KEY_ID)",
        '  if [ -n "${CODA_LINUX_GPG_PASSPHRASE:-}" ]; then dockerBuildArgs+=(-e CODA_LINUX_GPG_PASSPHRASE); fi',
        '  if [ -n "${CODA_LINUX_GPG_HOMEDIR:-}" ]; then',
        '    case "$CODA_LINUX_GPG_HOMEDIR" in',
        "      /*) ;;",
        '      *) echo "CODA_LINUX_GPG_HOMEDIR 须为绝对路径" >&2; exit 1 ;;',
        "    esac",
        '    case "$CODA_LINUX_GPG_HOMEDIR" in',
        '      *:*) echo "CODA_LINUX_GPG_HOMEDIR 不能包含冒号" >&2; exit 1 ;;',
        "    esac",
        '    [ -d "$CODA_LINUX_GPG_HOMEDIR" ] || { echo "找不到 CODA_LINUX_GPG_HOMEDIR 指定的 GPG 目录" >&2; exit 1; }',
        '    dockerBuildArgs+=(-e CODA_LINUX_GPG_HOMEDIR -v "$CODA_LINUX_GPG_HOMEDIR:$CODA_LINUX_GPG_HOMEDIR:ro")',
        "  fi",
        "fi",
      ];
  const output = isStandalone ? `build/desktop/releases/${product}/linuxX64/${version}` : `build/desktop/releases/linuxX64/${version}`;
  const image = `coda-linux-build:${bunVersion}`;
  const script = [
    "set -euo pipefail",
    "job=$PWD",
    `repo=${quoteSh(linuxRepo)}`,
    'step() { echo "== $(date -u +%H:%M:%S)Z $*"; }',
    // flock 随进程退出释放；被占用说明还有别的自构建在用这个工作树。
    'exec 9>"$repo.lock"',
    "flock -n 9 || { echo 'Linux 构建机上已有自构建在运行；等它结束后再发布。' >&2; exit 1; }",
    "step 检查构建环境",
    'test "$(uname -m)" = x86_64',
    "docker info > /dev/null",
    'mkdir -p "$repo"',
    // 启动检查容器里以 bun 用户（UID 1000）只读挂载 $repo；预先按 0750 建目录时补齐可读遍历位。
    'chmod a+rX "$repo"',
    'free=$(df --output=avail -BG "$repo" | tail -1 | tr -dc 0-9)',
    `[ "$free" -ge ${minFreeGb} ] || { echo "剩余空间 $free GB，少于 ${minFreeGb} GB；先清理再发布。" >&2; exit 1; }`,
    // 构建容器可能比上次中断的作业活得久，仍在时不强删，停下交给人确认。
    `for name in coda-linux coda-linux-smoke; do if docker container inspect "$name" > /dev/null 2>&1; then echo "容器 $name 仍在（可能是上次中断的构建）；确认无人使用后在 ${linuxHost} 上运行 docker rm -f $name。" >&2; exit 1; fi; done`,
    'uid=$(id -u) gid=$(id -g)',
    `step 检出 ${commit.slice(0, 12)}`,
    'cd "$repo"',
    "git init -q",
    `git fetch "$job/coda.bundle" 'refs/tags/${gitTag}:refs/tags/${gitTag}' --force`,
    `git checkout --force --detach ${commit}`,
    "git clean -fdq -e node_modules -e build/desktop/releases",
    "rm -rf build/desktop/releases",
    "step 构建镜像",
    `docker build --build-arg BUN_VERSION=${bunVersion} -t ${image} - < apps/desktop/shell/scripts/linuxContainer.dockerfile`,
    `docker run --rm --user 0 ${volumeArgs} --entrypoint chown ${image} "$uid:$gid" ${volumes.map(([, path]) => path).join(" ")}`,
    "step 构建",
    `dockerBuildArgs=(run --rm --name coda-linux --user "$uid:$gid" -e HOME=/tmp/home --memory ${linuxMemory} --memory-swap ${linuxMemory} ${envArgs} -v "$repo":/app ${volumeArgs})`,
    ...gpgSetupLines,
    `dockerBuildArgs+=(-w /app ${image} ${version} ${releaseMode})`,
    'docker "${dockerBuildArgs[@]}"',
    // 启动检查的容器每次都是干净的（只按 deb 的依赖声明安装）；下载过的 deb 与软件源索引留在缓存卷里，不必每次重新下载。
    "step 启动检查",
    `docker run --rm --name coda-linux-smoke --memory ${smokeMemory} --memory-swap ${smokeMemory} ${envArgs} -v "$repo":/app:ro -v coda-linux-nm:/app/node_modules:ro -v coda-linux-smoke-apt:/var/cache/apt/archives -v coda-linux-smoke-lists:/var/lib/apt/lists -w /app oven/bun:${bunVersion} bash apps/desktop/shell/scripts/linuxSmoke.sh ${version}`,
    "step 生成产物清单",
    `cd ${quoteSh(output)}`,
    `find . -type f -printf '%P\\n' | LC_ALL=C sort | while IFS= read -r file; do printf '%s %s %s\\n' "$(sha256sum -- "$file" | cut -d' ' -f1)" "$(stat -c %s -- "$file")" "$file"; done > "$job/manifest.txt.tmp"`,
    'mv "$job/manifest.txt.tmp" "$job/manifest.txt"',
    "step 完成",
  ].join("\n");
  const scriptPath = join(workDir, "run.sh");
  writeAtomicSync(scriptPath, `${script}\n`);
  await runRemoteJob({
    label: "linuxX64", host: linuxHost, os: "linux", root: `${linuxRepo}.jobs`, name: jobName,
    uploads: [{ local: bundle, name: "coda.bundle" }, { local: scriptPath, name: "run.sh" }],
    outputDir: `${linuxRepo}/${output}`, localDir: productReleaseDir("linuxX64", version, product), incomingRoot, workDir,
  });
}

const builders: Record<TargetName, () => Promise<void>> = {
  macArm64: buildMac, androidArm64: buildAndroid, windowsX64: buildWindows, linuxX64: buildLinux,
};
const kernel = readKernelInfo();
// 每个平台单独计时、核验产物并记下成功或失败原因，单个平台失败不阻断其他平台继续构建与发布。
const passed = new Set<TargetName>();
const errors = new Map<TargetName, string>();
const build = async (name: TargetName) => {
  const since = Date.now();
  await builders[name]();
  const files = readdirSync(productReleaseDir(name, version, product));
  for (const installer of productTargets[name].installers(version)) {
    if (!files.includes(installer)) throw new Error(`${name} 缺少安装包 ${installer}`);
  }
  if (!isStandalone && isCliTarget(name)) {
    const cliArchive = cliArchiveName(name, kernel.version);
    if (!files.includes(cliArchive)) throw new Error(`${name} 缺少 CLI 归档 ${cliArchive}`);
  }
  passed.add(name);
  console.log(`${productTargets[name].label} 构建并启动检查通过，用时 ${minutes(since)}`);
  // 编排器据此先发布已完成的平台，不等其余平台。
  console.log(`[selfBuild] ready=${name}`);
};
function formatBuildError(error: unknown) {
  const base = error instanceof Error ? error.message : String(error);
  const stderr = typeof error === "object" && error && "stderr" in error ? String((error as { stderr?: unknown }).stderr ?? "") : "";
  if (!stderr.trim()) return base;
  const lines = stderr.split(/\r?\n/).map(line => line.trim()).filter(Boolean);
  const detail = lines.find(line => /^error(?:\[E\d+\])?:/.test(line)) ?? lines.at(-1);
  return detail && !base.includes(detail) ? `${base}（${detail.slice(0, 200)}）` : base;
}
const runTarget = async (name: TargetName) => {
  try {
    await build(name);
  } catch (error) {
    errors.set(name, formatBuildError(error));
    // 清理失败平台可能留下的半成品目录，避免干扰后续重试或被误发布。
    rmSync(productReleaseDir(name, version, product), { recursive: true, force: true });
  }
};
// 模块包（工作台、Harness、Science）与远端助手不依赖任何平台产物：发布时要用的话就与平台构建并行提前打好，
// publishRelease.ts 核对签名与哈希后直接复用，省掉构建完各平台后再串行构建的时间；这里失败只记警告，由它照旧现场构建。
// 远端助手的 cargo 用独立的 agent 配置与 musl 目标目录，不与桌面构建争同一把目录锁。
async function prebuildPublishModules() {
  if (!publishSettings || isStandalone) return;
  const since = Date.now();
  const staging = publishStagingDir(version, product);
  const env = {
    ...buildEnvironment(), appVersion: version,
    CODA_UPDATE_SIGNING_KEY: publishSettings.signingKey, CODA_DESKTOP_UPDATE_PUBLIC_KEYS: origins.CODA_DESKTOP_UPDATE_PUBLIC_KEYS,
  };
  const modules = [
    { kind: "workbench", script: "packWorkbench.ts" },
    { kind: "harness", script: "packHarness.ts" },
    { kind: "science", script: "packScience.ts" },
    { kind: "harnessAgent", script: "packHarnessAgent.ts" },
  ];
  const built: string[] = [];
  for (const { kind, script } of modules) {
    try {
      if (await remoteFileExists(`${kind}-${version}.sig.json`)) continue;
      // 先清掉上次（可能是同版本的别的提交）留下的包：这次失败时发布会现场重建，不会误用旧包。
      const dir = join(staging, kind);
      rmSync(dir, { recursive: true, force: true });
      // 输出先收起来，免得与各平台构建日志交错；失败时只打印末尾几行。
      const result = await $`bun run ${join(projectDir, "apps/desktop/shell/scripts", script)} ${dir}`.cwd(projectDir).env(env).nothrow().quiet();
      if (result.exitCode !== 0) {
        const tail = `${result.stdout.toString()}\n${result.stderr.toString()}`.trim().split("\n").slice(-20).join("\n");
        throw new Error(`退出码 ${result.exitCode}\n${tail}`);
      }
      writeAtomicSync(join(dir, prebuiltCommitFile), commit);
      built.push(kind);
    } catch (error) {
      console.warn(`提前构建 ${kind} 失败，发布时将现场重建：${error instanceof Error ? error.message : String(error)}`);
    }
  }
  if (built.length) console.log(`已提前构建 ${built.join(", ")}，用时 ${minutes(since)}`);
}
// 各平台并行：本机的 macOS 与 Android 共用工作树但输出与 Cargo 目标目录互不重叠（见 buildAndroid），远端两台是后台作业；
// 单个平台失败不阻断其他平台。
async function buildIos() {
  if (!includeIos) return;
  // 不加入公开 TargetName、版本清单、校验和或上传队列。签名和导出走独立的 Apple 材料。
  await $`cargo run --locked -p coda-ios --bin iosRelease --`.cwd(projectDir).env({
    ...buildEnvironment(),
    appVersion: version,
    CARGO_TARGET_DIR: process.env.CODA_IOS_CARGO_TARGET_DIR || join(projectDir, "target/ios"),
  });
}
let iosFailure: unknown;
await Promise.all([...selected.map(name => runTarget(name)), prebuildPublishModules(), buildIos().catch(error => { iosFailure = error; })]);
const passedList = selected.filter(name => passed.has(name));
const failedList = selected.filter(name => !passed.has(name));
const failedLines = failedList.map(name => `${name}：${errors.get(name) ?? "未知错误"}`);
const commandEnv = isStandalone ? `CODA_APP_PRODUCT=${product} bun --env-file <发布环境文件>` : "bun --env-file <发布环境文件>";
const retryCommand = `${commandEnv} apps/desktop/shell/scripts/selfBuild.ts ${version} ${failedList.join(",")} --skipPublish`;
const publishPassedCommand = `${commandEnv} apps/desktop/shell/scripts/publishRelease.ts ${version} ${passedList.join(",")}`;
const publishFailedCommand = `${commandEnv} apps/desktop/shell/scripts/publishRelease.ts ${version} ${failedList.join(",")}`;
rmSync(workDir, { recursive: true, force: true });

if (iosFailure) throw new Error("iOS 本地构建失败，已保留其他平台产物，本次没有进入发布。", { cause: iosFailure });
if (!passedList.length) {
  throw new Error([
    "全部选定平台构建或启动检查失败，未发布：", ...failedLines,
    "排除环境问题后可重试：",
    `  ${retryCommand}`,
    "需要改代码时，换新版本号重新发布。",
  ].join("\n"));
}
if (values.strictAll && failedList.length) {
  throw new Error([
    "以下平台构建或启动检查失败，因启用 --strictAll 已中止发布：", ...failedLines,
    "排除后只重建失败的平台，再一起发布：",
    `  ${retryCommand}`,
    `  ${commandEnv} apps/desktop/shell/scripts/publishRelease.ts ${version} ${selected.join(",")}`,
    "需要改代码时，换新版本号重新发布。",
  ].join("\n"));
}
if (failedList.length) {
  console.warn([
    `部分平台构建或启动检查失败，跳过失败平台，仅继续处理已通过平台（${passedList.join(", ")}），总用时 ${minutes(startedAt)}：`,
    ...failedLines.map(line => `  - ${line}`),
  ].join("\n"));
} else {
  console.log(`全部平台构建并启动检查通过：${passedList.join(", ")}，用时 ${minutes(startedAt)}`);
}

if (values.skipPublish) {
  console.log(`已跳过发布；发布已通过平台可运行：${publishPassedCommand}`);
  if (failedList.length) console.log(`补建失败平台可运行：${retryCommand}`);
  console.log(`[selfBuild] skipped=true passed=${passedList.join(",")} failed=${failedList.join(",")}`);
} else {
  const publishStart = Date.now();
  try {
    await $`bun apps/desktop/shell/scripts/publishRelease.ts ${version} ${passedList.join(",")}`
      .cwd(projectDir)
      .env({ ...process.env, ...productEnv(profile) });
  } catch (error) {
    // 发布可安全重跑：已有草稿会追加文件，已上传的对象会覆盖。
    throw new Error(`发布失败，产物已保留；排除原因后重跑：${publishPassedCommand}`, { cause: error });
  }
  console.log(`发布完成（${passedList.join(", ")}），用时 ${minutes(publishStart)}；全程 ${minutes(startedAt)}`);
  if (failedList.length) {
    console.warn([
      `以下平台本次未发布（${failedList.join(", ")}），修复后可按同提交补发：`,
      `  ${retryCommand}`,
      `  ${publishFailedCommand}`,
    ].join("\n"));
  }
  // 已发布的旧版本在 GitHub Release 与更新源各有一份，补丁基线也取自线上，本机只留本次版本。
  const productReleasesBase = isStandalone ? join(releasesRoot, product) : releasesRoot;
  for (const target of passedList) {
    for (const old of readdirSync(join(productReleasesBase, target))) {
      if (versionPattern.test(old) && compareVersions(old, version) < 0) rmSync(join(productReleasesBase, target, old), { recursive: true, force: true });
    }
  }
  console.log(`[selfBuild] published=${passedList.join(",")} failed=${failedList.join(",")}`);
}
