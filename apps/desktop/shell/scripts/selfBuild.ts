// 自构建链路：在固定的几台机器上构建同一提交，每个平台先真正启动一次，产物归回本机后交给 publishRelease.ts。
// 默认在部分平台构建或启动检查失败时跳过失败平台、自动发布已通过的平台（传入 --strictAll 可恢复任一失败即中止）。
// 用法：bun apps/desktop/shell/scripts/selfBuild.ts <版本号> [平台,...] [--initial] [--skipPublish] [--strictAll]
//   macOS ARM64 与 Android ARM64 在本机构建；Windows x64 与 Linux x64 在远端构建机（Linux 用原生 amd64 容器，不能用本机 Rosetta 模拟）。
//   远端主机与目录经环境变量指定：CODA_SELF_BUILD_WINDOWS_HOST / _WINDOWS_HOME / _WINDOWS_REPO、CODA_SELF_BUILD_LINUX_HOST / _LINUX_REPO。
//   Android 发布构建默认关闭（即使平台列表里写了 androidArm64），设置 CODA_SELF_BUILD_ANDROID=1 才构建。
// 前提：工作树干净且 HEAD 已打 v<版本号> 标签；本机已能免密 ssh 两台远端构建机；
//   本机与 Windows 构建机的 bun 等于根 package.json 的 packageManager（Linux 容器镜像按它选取）。
// 发布所需环境变量见 publishRelease.ts。
import { $ } from "bun";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, writeAtomicSync } from "@coda/file";
import { tmpdir } from "node:os";
import { join, posix, resolve } from "node:path";
import { parseArgs } from "node:util";
import { cliArchiveName, isCliTarget, readKernelInfo } from "./cliRelease";
import desktopConfig, { productEnv } from "./desktopConfig";
import {
  assertRemoteNotNewer, buildEnvironment, compareVersions, git, parseTargets, parseVersion, prebuiltCommitFile, productReleaseDir, projectDir, publishConfig, publishStagingDir, remoteFileExists, targetsForProduct,
  versionPattern, type TargetName,
} from "./releaseShared";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { initial: { type: "boolean" }, skipPublish: { type: "boolean" }, strictAll: { type: "boolean" } },
});
const profile = desktopConfig.app;
const product = profile.product;
const isStandalone = product !== "bot";
const productTargets = targetsForProduct(product);
const version = parseVersion(positionals[0]);
const requested = parseTargets(positionals[1], product);
// Android 发布构建尚未在具备 NDK 的环境里跑通（v0.1.2、v0.1.4–v0.1.6 均失败），又排在 macOS 之后在本机串行构建，每次都拖住整次发布：
// 默认跳过，构建环境就绪后设置 CODA_SELF_BUILD_ANDROID=1 再纳入。
const androidEnabled = process.env.CODA_SELF_BUILD_ANDROID?.trim() === "1";
const selected = androidEnabled ? requested : requested.filter(name => name !== "androidArm64");
if (!selected.length) throw new Error("Android 发布构建默认关闭，本次没有可构建的平台；确认构建环境就绪后设置 CODA_SELF_BUILD_ANDROID=1 再运行。");
if (selected.length < requested.length) console.warn("Android 发布构建默认关闭，本次跳过 androidArm64；需要时设置 CODA_SELF_BUILD_ANDROID=1。");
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

// Windows 发布包必须签名：证书与口令经 ssh 标准输入交给 Windows 构建机，不写入远端文件。
// 两项都编成单行 Base64（口令先转 UTF-8），远端按 UTF-8 解码，不受远端输入代码页与换行影响。
function prepareWindowsSigningInput() {
  const pfxPath = process.env.CODA_WINDOWS_SIGNING_PFX?.trim();
  const password = process.env.CODA_WINDOWS_SIGNING_PASSWORD ?? "";
  if ((!pfxPath && !process.env.CODA_WINDOWS_SIGNING_PFX_BASE64?.trim()) || !password) {
    throw new Error("缺少 Windows 签名配置（CODA_WINDOWS_SIGNING_PFX 或 CODA_WINDOWS_SIGNING_PFX_BASE64、CODA_WINDOWS_SIGNING_PASSWORD）。");
  }
  if (pfxPath && !existsSync(resolve(projectDir, pfxPath))) throw new Error(`找不到 CODA_WINDOWS_SIGNING_PFX 指定的证书：${resolve(projectDir, pfxPath)}`);
  const pfxBase64 = process.env.CODA_WINDOWS_SIGNING_PFX_BASE64?.replace(/\s+/g, "") || readFileSync(resolve(projectDir, pfxPath!)).toString("base64");
  return `${pfxBase64}\n${Buffer.from(password, "utf8").toString("base64")}\n`;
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
// 要发布时先查完发布配置、gh 登录与提交是否已推送，不让构建几十分钟后才发现。
const publishSettings = values.skipPublish ? undefined : publishConfig(commit);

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
if (!values.skipPublish) await assertRemoteNotNewer(version, selected.flatMap(name => productTargets[name].manifest ?? []));

const sshNoise = /post-quantum|store now, decrypt later|may need to be upgraded/;
// 远端构建要几十分钟且常长时间无输出：保活防止连接被判超时；异步执行，三台机器才能真正并行。
const keepAlive = ["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=20"];
async function run(command: string[], label: string, capture = false, input?: string) {
  const child = Bun.spawn(command, {
    ...(input === undefined ? {} : { stdin: new TextEncoder().encode(input) }),
    stdout: capture ? "pipe" : "inherit", stderr: "pipe",
  });
  const [stdout, stderr] = await Promise.all([
    child.stdout instanceof ReadableStream ? new Response(child.stdout).text() : "",
    new Response(child.stderr).text(),
  ]);
  const message = stderr.split("\n").filter(line => line && !sshNoise.test(line)).join("\n");
  if (message) console.error(message);
  if (await child.exited !== 0) throw new Error(`${label} 执行失败（退出码 ${child.exitCode}）`);
  return stdout.trim();
}
const ssh = (host: string, command: string, input?: string) => run(["ssh", ...keepAlive, host, command], host, false, input);
const scp = (...args: string[]) => run(["scp", "-q", ...keepAlive, ...args], "scp");

// 远端前置检查（连通性、bun 版本、剩余空间）由各平台 builder 独立执行，单机异常不阻断其余健康平台。
const minFreeGb = 5;
const assertFree = (host: string, freeGb: number) => {
  if (!(freeGb >= minFreeGb)) throw new Error(`${host} 剩余空间 ${freeGb} GB，少于 ${minFreeGb} GB；先清理再发布。`);
};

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
  if (!isStandalone) {
    await $`bun apps/desktop/shell/scripts/packCli.ts build --target macArm64 --appVersion ${version} --outDir ${outDir}`.cwd(projectDir).env(env);
  }
  await $`bun apps/desktop/shell/scripts/smokeLaunch.ts ${outDir}`.cwd(projectDir).env(env);
}

async function buildAndroid() {
  const androidSigningEnv = prepareAndroidSigningEnv();
  const env = {
    ...buildEnvironment(), ...origins, ...androidSigningEnv, appVersion: version, androidRelease: "1",
    ANDROID_HOME: process.env.ANDROID_HOME || "/opt/homebrew/share/android-commandlinetools",
    JAVA_HOME: process.env.JAVA_HOME_17 || "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
  };
  await $`bun run --cwd apps/desktop/mobile setup`.cwd(projectDir).env(env);
  await $`bun run --cwd apps/desktop/mobile build`.cwd(projectDir).env(env);
  const directory = productReleaseDir("androidArm64", version, product);
  mkdirSync(directory, { recursive: true });
  copyFileSync(join(projectDir, "build/mobile/codaMobile.apk"), join(directory, productTargets.androidArm64.installers(version)[0]!));
}

// Windows：PowerShell 脚本里设好环境，检出同一提交，构建并启动检查，产物取回本机。
async function buildWindows() {
  const winHost = remoteSetting("CODA_SELF_BUILD_WINDOWS_HOST");
  const winHome = remoteSetting("CODA_SELF_BUILD_WINDOWS_HOME");
  const winRepo = remoteSetting("CODA_SELF_BUILD_WINDOWS_REPO");
  const windowsSigningInput = prepareWindowsSigningInput();
  // 远端 OpenSSH 默认壳可能是 cmd 也可能是 PowerShell，用 -EncodedCommand 规避双引号内变量提前展开。
  const probeScript = `$ProgressPreference = 'SilentlyContinue'; ${winPath}; bun --version; [math]::Floor((Get-PSDrive C).Free / 1GB)`;
  const encodedProbe = Buffer.from(probeScript, "utf16le").toString("base64");
  const [remoteBun, freeGb] = (await run(["ssh", ...keepAlive, winHost,
    `powershell -NoProfile -OutputFormat Text -EncodedCommand ${encodedProbe}`], winHost, true)).split(/\r?\n/);
  if (remoteBun?.trim() !== bunVersion) throw new Error(`${winHost} 的 bun 为 ${remoteBun?.trim()}，与 packageManager 指定的 ${bunVersion} 不一致。`);
  assertFree(winHost, Number(freeGb));

  const winOutRel = isStandalone ? `build\\desktop\\releases\\${product}\\windowsX64\\${version}` : `build\\desktop\\releases\\windowsX64\\${version}`;
  const remoteRel = winOutRel.replace(/\\/g, "/");
  const smokeRunId = crypto.randomUUID().replaceAll("-", "");
  const envLines = Object.entries({ ...origins, appVersion: version }).map(([key, value]) => `$env:${key} = '${value.replace(/'/g, "''")}'`);
  const script = [
    "$ErrorActionPreference = 'Stop'",
    // 签名证书与口令先从标准输入读进脚本变量，等 bun install 之后才放进环境变量，依赖的安装脚本读不到。
    "$signingPfx = [Console]::In.ReadLine()",
    "$signingPassword = [Console]::In.ReadLine()",
    "if (-not $signingPfx -or -not $signingPassword) { throw '未收到 Windows 签名证书。' }",
    winPath,
    ...envLines,
    "function Run { param([string]$cmd, [string[]]$rest) & $cmd @rest; if ($LASTEXITCODE -ne 0) { throw \"$cmd $rest 失败（$LASTEXITCODE）\" } }",
    // 全局互斥量随进程退出自动释放，不会留下陈旧锁；被占用说明上次中断的构建仍在跑。
    "$lock = New-Object System.Threading.Mutex($false, 'Global\\codaSelfBuild')",
    "try { $owned = $lock.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $owned = $true }",
    "if (-not $owned) { throw 'Windows 构建机上已有自构建在运行（可能是上次中断的构建）；等它结束后再发布。' }",
    "$taskName = 'CodaSelfBuildSmoke'",
    "function getSmokeTasks { try { return @(Get-ScheduledTask -TaskPath '\\' -TaskName $taskName -ErrorAction Stop) } catch { if ($_.FullyQualifiedErrorId -eq 'CmdletizationQuery_NotFound,Get-ScheduledTask') { return @() }; throw } }",
    // 上次 SSH 构建异常退出会释放互斥量，但交互桌面里的计划任务可能仍在读取远端工作树或发布目录；首次改动远端目录前先拦截。
    "if (@(getSmokeTasks | Where-Object { $_.State.ToString() -notin @('Ready', 'Disabled') }).Count -gt 0) { throw \"交互式启动检查计划任务 $taskName 处于活动或未知状态，请先结束残留任务后再发布\" }",
    `New-Item -ItemType Directory -Force -Path ${winRepo} | Out-Null`,
    `Set-Location ${winRepo}`,
    "Run git @('init', '-q')",
    `Run git @('fetch', '${winHome}\\coda.bundle', 'refs/tags/${gitTag}:refs/tags/${gitTag}', '--force')`,
    `Run git @('checkout', '--force', '--detach', '${commit}')`,
    "Run git @('clean', '-fdq', '-e', 'node_modules', '-e', 'build/desktop/releases')",
    // 远端产物只作中转：开工前清空，既不累积，也让同一版本在上次失败后能重跑。
    "if (Test-Path build\\desktop\\releases) { Remove-Item build\\desktop\\releases -Recurse -Force }",
    "Run bun @('install', '--frozen-lockfile')",
    "$env:CODA_WINDOWS_SIGNING_PFX_BASE64 = $signingPfx",
    "$env:CODA_WINDOWS_SIGNING_PASSWORD = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($signingPassword))",
    `Run bun @('run', 'release:desktop', '${version}', '${releaseMode}')`,
    ...(isStandalone ? [] : [`Run bun @('apps/desktop/shell/scripts/packCli.ts', 'build', '--target', 'windowsX64', '--appVersion', '${version}', '--outDir', '${winOutRel}')`]),
    "Remove-Item Env:CODA_WINDOWS_SIGNING_PFX_BASE64, Env:CODA_WINDOWS_SIGNING_PASSWORD",
    // SSH 处于非交互 Session 0 时无法创建 WebView2 窗口（0x80070578），自动通过交互式一次性计划任务在当前活动桌面会话运行 smokeLaunch。
    "if ((Get-Process -Id $PID).SessionId -eq 0) {",
    `  $smokeLog = '${winHome}\\codaSmoke-${smokeRunId}.log'`,
    `  $smokeCode = '${winHome}\\codaSmoke-${smokeRunId}.code'`,
    `  $smokeCodeTmp = '${winHome}\\codaSmoke-${smokeRunId}.code.tmp'`,
    `  $smokeRunner = '${winHome}\\codaSmokeRunner-${smokeRunId}.ps1'`,
    "  $taskCmd = \"powershell.exe -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `\"$smokeRunner`\"\"",
    "  function invokeSchtasks { param([string[]]$rest) $prev = $ErrorActionPreference; $ErrorActionPreference = 'Continue'; try { & schtasks @rest 2>&1 | Out-Null; return $LASTEXITCODE } finally { $ErrorActionPreference = $prev } }",
    "  $taskCreated = $false",
    "  $smokeErr = $null",
    "  $cleanupErr = $null",
    "  try {",
    "    foreach ($p in @($smokeLog, $smokeCode, $smokeCodeTmp, $smokeRunner)) {",
    "      if (Test-Path -LiteralPath $p) {",
    "        Remove-Item -LiteralPath $p -Force -ErrorAction Stop",
    "      }",
    "      if (Test-Path -LiteralPath $p) {",
    "        throw \"清理旧启动检查临时文件失败：$p\"",
    "      }",
    "    }",
    "    $runnerBody = @'",
    "$ErrorActionPreference = 'Continue'",
    winPath,
    ...envLines,
    `Set-Location '${winRepo}'`,
    "try {",
    `  & bun apps/desktop/shell/scripts/smokeLaunch.ts '${winOutRel}' *>&1 | Tee-Object -FilePath '${winHome}\\codaSmoke-${smokeRunId}.log'`,
    "  $code = $LASTEXITCODE",
    "} catch {",
    `  $_ | Out-File -FilePath '${winHome}\\codaSmoke-${smokeRunId}.log' -Append -Encoding utf8`,
    "  $code = 1",
    "}",
    "if ($null -eq $code) { $code = 1 }",
    "$ErrorActionPreference = 'Stop'",
    `Set-Content -Path '${winHome}\\codaSmoke-${smokeRunId}.code.tmp' -Value $code -Encoding ascii -ErrorAction Stop`,
    `Move-Item -LiteralPath '${winHome}\\codaSmoke-${smokeRunId}.code.tmp' -Destination '${winHome}\\codaSmoke-${smokeRunId}.code' -Force -ErrorAction Stop`,
    "'@",
    "    [IO.File]::WriteAllText($smokeRunner, $runnerBody + \"`r`n\", (New-Object System.Text.UTF8Encoding($true)))",
    "    $existingActive = @(getSmokeTasks | Where-Object { $_.State.ToString() -notin @('Ready', 'Disabled') })",
    "    if ($existingActive.Count -gt 0) { throw \"交互式启动检查计划任务 $taskName 处于活动或未知状态，请先结束残留任务后再发布\" }",
    "    $null = invokeSchtasks @('/Delete', '/TN', $taskName, '/F')",
    "    if ((invokeSchtasks @('/Create', '/TN', $taskName, '/SC', 'ONCE', '/ST', '00:00', '/RL', 'HIGHEST', '/IT', '/F', '/TR', $taskCmd)) -ne 0) { throw '创建交互式启动检查计划任务失败（请确认 Windows 构建机存在已登录的桌面会话）' }",
    "    $taskCreated = $true",
    "    if ((invokeSchtasks @('/Run', '/TN', $taskName)) -ne 0) { throw '触发交互式启动检查计划任务失败' }",
    "    $deadline = (Get-Date).AddSeconds(240)",
    "    while (-not (Test-Path $smokeCode)) {",
    "      if ((Get-Date) -gt $deadline) { throw '交互式桌面启动检查超时（240 秒），请确认 Windows 构建机已登录交互会话' }",
    "      Start-Sleep -Seconds 2",
    "    }",
    "    if (Test-Path $smokeLog) { Get-Content $smokeLog -Encoding utf8 | Write-Output }",
    "    $rawCode = Get-Content -LiteralPath $smokeCode -Raw -ErrorAction Stop",
    "    if ($null -eq $rawCode) { throw 'Windows 交互桌面启动检查结果文件为空' }",
    "    $trimmedCode = $rawCode.Trim()",
    "    $rc = 0",
    "    if ($trimmedCode -notmatch '^-?\\d+$' -or -not [int]::TryParse($trimmedCode, [ref]$rc)) { throw \"Windows 交互桌面启动检查退出码格式无效：$trimmedCode\" }",
    "    if ($rc -ne 0) { throw \"Windows 交互桌面启动检查失败（退出码 $rc）\" }",
    "  } catch {",
    "    $smokeErr = $_",
    "  } finally {",
    "    $canDeleteArtifacts = $true",
    "    if ($taskCreated) {",
    "      $null = invokeSchtasks @('/End', '/TN', $taskName)",
    "      $taskStillActive = $true",
    "      $taskQueryFailed = $false",
    "      $endDeadline = (Get-Date).AddSeconds(10)",
    "      do {",
    "        try {",
    "          $activeTasks = @(getSmokeTasks | Where-Object { $_.State.ToString() -notin @('Ready', 'Disabled') })",
    "          $taskStillActive = $activeTasks.Count -gt 0",
    "        } catch {",
    "          $taskQueryFailed = $true",
    "          $taskStillActive = $false",
    "          break",
    "        }",
    "        if ($taskStillActive -and (Get-Date) -lt $endDeadline) { Start-Sleep -Milliseconds 500 }",
    "      } while ($taskStillActive -and (Get-Date) -lt $endDeadline)",
    "      if ($taskStillActive -or $taskQueryFailed) {",
    "        $canDeleteArtifacts = $false",
    `        $cleanupErr = "交互式启动检查计划任务未能确认退出，已保留任务定义与临时文件待排查（任务：$taskName，运行标识：${smokeRunId}，未确认退出：$taskStillActive，无法核验：$taskQueryFailed）"`,
    "      } else {",
    "        $deleteExit = invokeSchtasks @('/Delete', '/TN', $taskName, '/F')",
    "        $taskStillExists = $false",
    "        try {",
    "          $matchedTasks = @(getSmokeTasks)",
    "          $taskStillExists = $matchedTasks.Count -gt 0",
    "        } catch {",
    "          $taskQueryFailed = $true",
    "        }",
    "        if ($deleteExit -ne 0 -or $taskStillExists -or $taskQueryFailed) {",
    "          $canDeleteArtifacts = $false",
    `          $cleanupErr = "清理交互式启动检查计划任务失败，已保留任务定义与临时文件待排查（任务：$taskName，运行标识：${smokeRunId}，删除退出码 $deleteExit，仍存在：$taskStillExists，无法核验：$taskQueryFailed）"`,
    "        }",
    "      }",
    "    }",
    "    if ($canDeleteArtifacts) {",
    "      Remove-Item $smokeLog, $smokeCode, $smokeCodeTmp, $smokeRunner -Force -ErrorAction SilentlyContinue",
    "      $remainingFiles = @($smokeLog, $smokeCode, $smokeCodeTmp, $smokeRunner | Where-Object { Test-Path -LiteralPath $_ })",
    "      if ($remainingFiles.Count -gt 0) {",
    `        $fileErr = "清理启动检查临时文件失败（运行标识：${smokeRunId}）：$($remainingFiles -join ', ')"`,
    "        $cleanupErr = if ($cleanupErr) { \"$cleanupErr；$fileErr\" } else { $fileErr }",
    "      }",
    "    }",
    "  }",
    "  if ($smokeErr -and $cleanupErr) { throw \"$($smokeErr.Exception.Message)；$cleanupErr\" }",
    "  if ($smokeErr) { throw $smokeErr }",
    "  if ($cleanupErr) { throw $cleanupErr }",
    "} else {",
    `  Run bun @('apps/desktop/shell/scripts/smokeLaunch.ts', '${winOutRel}')`,
    "}",
  ].join("\r\n");
  const scriptPath = join(workDir, "winBuild.ps1");
  // PowerShell 5 按系统代码页读无 BOM 的脚本，中文提示会乱码，写入 UTF-8 BOM。
  writeAtomicSync(scriptPath, `\uFEFF${script}\r\n`);
  await scp(bundle, `${winHost}:${winHome.replace(/\\/g, "/")}/coda.bundle`);
  await scp(scriptPath, `${winHost}:${winHome.replace(/\\/g, "/")}/codaBuild.ps1`);
  await ssh(winHost, `powershell -NoProfile -ExecutionPolicy Bypass -File ${winHome}\\codaBuild.ps1`, windowsSigningInput);
  const directory = productReleaseDir("windowsX64", version, product);
  mkdirSync(directory, { recursive: true });
  await scp("-r", `${winHost}:${winRepo.replace(/\\/g, "/")}/${remoteRel}/*`, directory);
}

// Linux：在 Linux 构建机用原生 amd64 容器构建；再在干净容器里装 deb、用 xvfb 启动检查，确认依赖声明完整。
async function buildLinux() {
  const linuxHost = remoteSetting("CODA_SELF_BUILD_LINUX_HOST");
  const linuxRepo = remoteSetting("CODA_SELF_BUILD_LINUX_REPO");
  assertFree(linuxHost, Number(await run(["ssh", ...keepAlive, linuxHost,
    `mkdir -p ${posix.dirname(linuxRepo)} && docker info >/dev/null && df --output=avail -BG ${posix.dirname(linuxRepo)} | tail -1 | tr -dc 0-9`], linuxHost, true)));

  const env = Object.entries({ ...origins, appVersion: version }).map(([key, value]) => `-e ${key}='${value.replace(/'/g, "'\\''")}'`).join(" ");
  const output = isStandalone ? `build/desktop/releases/${product}/linuxX64/${version}` : `build/desktop/releases/linuxX64/${version}`;
  await scp(bundle, `${linuxHost}:/tmp/coda.bundle`);
  await ssh(linuxHost, [
    "set -euo pipefail",
    // flock 随进程退出释放；构建容器可能比 ssh 会话活得久，仍在时不强删，停下交给人确认。
    `exec 9>${linuxRepo}.lock`,
    "flock -n 9 || { echo 'Linux 构建机上已有自构建在运行；等它结束后再发布。' >&2; exit 1; }",
    `for name in coda-linux coda-linux-smoke; do if docker container inspect $name >/dev/null 2>&1; then echo "${linuxHost} 上容器 $name 仍在（可能是上次中断的构建）；确认无人使用后运行 ssh ${linuxHost} docker rm -f $name。" >&2; exit 1; fi; done`,
    `mkdir -p ${linuxRepo}`,
    `cd ${linuxRepo}`,
    "git init -q",
    `git fetch /tmp/coda.bundle 'refs/tags/${gitTag}:refs/tags/${gitTag}' --force`,
    `git checkout --force --detach ${commit}`,
    "git clean -fdq -e node_modules -e build/desktop/releases",
    "rm -rf build/desktop/releases",
    `test "$(uname -m)" = x86_64`,
    `docker build --build-arg BUN_VERSION=${bunVersion} -t coda-linux-build:${bunVersion} - < apps/desktop/shell/scripts/linuxContainer.dockerfile`,
    `docker run --rm --name coda-linux ${env} -v ${linuxRepo}:/app -v coda-linux-nm:/app/node_modules -v coda-linux-cargo:/opt/cargo -v coda-linux-rustup:/opt/rustup -w /app coda-linux-build:${bunVersion} ${version} ${releaseMode}`,
    `docker run --rm --name coda-linux-smoke ${env} -v ${linuxRepo}:/app:ro -v coda-linux-nm:/app/node_modules:ro -w /app oven/bun:${bunVersion} bash apps/desktop/shell/scripts/linuxSmoke.sh ${version}`,
  ].join("\n"));
  const directory = productReleaseDir("linuxX64", version, product);
  mkdirSync(directory, { recursive: true });
  await scp("-r", `${linuxHost}:${linuxRepo}/${output}/*`, directory);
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
};
const runTarget = async (name: TargetName) => {
  try {
    await build(name);
  } catch (error) {
    errors.set(name, error instanceof Error ? error.message : String(error));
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
// 远端两台与本机并行；本机的 Mac 与 Android 共用工作树，依次构建，单个失败不阻断另一个。
const local: TargetName[] = selected.filter(name => name === "macArm64" || name === "androidArm64");
const jobs = [
  ...selected.filter(name => !local.includes(name)).map(name => () => runTarget(name)),
  ...(local.length ? [async () => { for (const name of local) await runTarget(name); }] : []),
];
await Promise.all([...jobs.map(job => job()), prebuildPublishModules()]);
const passedList = selected.filter(name => passed.has(name));
const failedList = selected.filter(name => !passed.has(name));
const failedLines = failedList.map(name => `${name}：${errors.get(name) ?? "未知错误"}`);
const commandEnv = isStandalone ? `CODA_APP_PRODUCT=${product} bun --env-file <发布环境文件>` : "bun --env-file <发布环境文件>";
const retryCommand = `${commandEnv} apps/desktop/shell/scripts/selfBuild.ts ${version} ${failedList.join(",")} --skipPublish`;
const publishPassedCommand = `${commandEnv} apps/desktop/shell/scripts/publishRelease.ts ${version} ${passedList.join(",")}`;
const publishFailedCommand = `${commandEnv} apps/desktop/shell/scripts/publishRelease.ts ${version} ${failedList.join(",")}`;
rmSync(workDir, { recursive: true, force: true });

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
