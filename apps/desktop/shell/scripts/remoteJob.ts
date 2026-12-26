// 远端构建作业：Windows / Linux 构建机上的发布构建以后台作业运行，控制端（selfBuild.ts）只用短连接查进度、取产物。
// 控制端断网、休眠或被中断都不影响远端构建；再次运行同一命令时按作业名接上：还在跑就继续等，已成功就直接取回产物。
// 远端作业目录 <根>/<作业名>/：上传的 coda.bundle 与构建脚本，启动器写入的 status（running / succeeded / failed）、
// exitCode、log.txt，构建脚本成功后写入的 manifest.txt（每行「sha256 字节数 相对路径」）；根目录的 active 记最近启动的作业，
// 作业之间共用同一个构建工作树，active 换了说明产物目录已被后来的作业覆盖。
// Windows 作业经计划任务 CodaSelfBuild 在已登录的桌面会话里运行（启动检查要创建 WebView2 窗口，SSH 所在的 Session 0 不行）；
// Linux 作业经 setsid 脱离 SSH 会话。上传与取回都走 sftp 断点续传，逐个文件核对大小与 SHA-256。
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeAtomicSync } from "@coda/file";
import { dirname, join } from "node:path";
import { sha256File } from "./releaseShared";

export type RemoteOs = "windows" | "linux";

export interface RemoteJob {
  /** 日志前缀与报错里的平台名，例如 windowsX64。 */
  label: string;
  host: string;
  os: RemoteOs;
  /** 远端作业根目录（Windows 用反斜杠路径）。 */
  root: string;
  /** 作业名：产品-版本-提交，同名即同一次构建。 */
  name: string;
  /** 上传进作业目录的文件；构建脚本须叫 build.ps1（Windows）或 run.sh（Linux），成功时在作业目录写出 manifest.txt。 */
  uploads: { local: string; name: string }[];
  /** 远端产物目录，manifest.txt 里的相对路径以它为基准。 */
  outputDir: string;
  /** 本机产物目录：全部取回并核对后才出现，不会留下半成品。 */
  localDir: string;
  /** 取回中转目录的父目录：先取到 <它>/<label>-<作业名>，中断后重跑接着取。 */
  incomingRoot: string;
  /** 本机临时目录：放 sftp 批处理文件与启动器。 */
  workDir: string;
}

const sshOptions = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=20", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4"];
const pollMs = 15_000;
const logChunkBytes = 512 * 1024;
// 连不上构建机时最多等这么久（期间远端照常构建）；超过才判失败，之后重跑同一命令仍可接上。
const offlineMinutes = Number(process.env.CODA_SELF_BUILD_OFFLINE_MINUTES?.trim() || 30);
if (!(offlineMinutes > 0)) throw new Error("CODA_SELF_BUILD_OFFLINE_MINUTES 须为正数（单位分钟，例如 30）。");
const offlineLimitMs = offlineMinutes * 60_000;
// 单个作业从开始等待到结束的上限，防止远端卡死时永远等下去。
const jobLimitMs = 180 * 60_000;
const taskName = "CodaSelfBuild";
const sleep = (ms: number) => new Promise(done => setTimeout(done, ms));
const quotePs = (value: string) => `'${value.replaceAll("'", "''")}'`;
const quoteSh = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;
const quoteSftp = (value: string) => `"${value.replaceAll("\\", "\\\\").replaceAll("\"", "\\\"")}"`;
// Windows OpenSSH 的 sftp 把盘符路径写成 /C:/...。
const sftpPath = (job: RemoteJob, path: string) => job.os === "windows" ? `/${path.replaceAll("\\", "/")}` : path;
const joinRemote = (job: RemoteJob, ...parts: string[]) => parts.join(job.os === "windows" ? "\\" : "/");
const jobDir = (job: RemoteJob) => joinRemote(job, job.root, job.name);
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

interface ExecResult { code: number | null; signal: string | null; timedOut: boolean; stdout: string; stderr: string }
async function exec(args: string[], timeoutMs: number): Promise<ExecResult> {
  const child = Bun.spawn(args, { stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    child.kill();
  }, timeoutMs);
  const [stdout, stderr] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text()]);
  await child.exited;
  clearTimeout(timer);
  return { code: child.exitCode, signal: child.signalCode, timedOut, stdout, stderr };
}

// 连接层面的失败（连不上、断线、超时）等一会儿重试；远端脚本自己报错（退出码 1 等）重试也没用，直接失败。
class RemoteFailure extends Error {
  constructor(text: string, readonly transient: boolean) {
    super(text);
  }
}
const sshNoise = /post-quantum|store now, decrypt later|may need to be upgraded|^#< CLIXML|^<Objs /;
const connectionTrouble = /Connection (?:closed|reset|refused|timed out)|Broken pipe|timed out|Could not resolve|unreachable|No route to host|lost connection|kex_exchange_identification|Couldn't read packet/i;
// 认证、主机密钥与配置错误同样返回 255，但等多久都不会好，直接失败。
const configTrouble = /Permission denied|Host key verification failed|REMOTE HOST IDENTIFICATION HAS CHANGED|Bad configuration option|Too many authentication failures/i;
function check(label: string, result: ExecResult) {
  if (result.code === 0) return;
  const detail = result.stderr.split(/\r?\n/).filter(line => line.trim() && !sshNoise.test(line)).slice(-12).join("\n");
  // ssh / sftp 连接失败返回 255；传输中断线时 sftp 常被 SIGPIPE 结束。
  const transient = !configTrouble.test(detail)
    && (result.timedOut || result.signal !== null || result.code === 255 || (result.code ?? 0) > 128 || connectionTrouble.test(detail));
  const how = result.timedOut ? "超时" : result.signal ? `被 ${result.signal} 结束` : `退出码 ${result.code}`;
  throw new RemoteFailure(`${label}（${how}）${detail ? `：\n${detail}` : ""}`, transient);
}

/** 在远端跑一段短脚本（PowerShell 或 bash），返回脚本输出里 `@@键 值` 形式的行；其余输出忽略。 */
async function remoteQuery(host: string, os: RemoteOs, script: string) {
  const command = os === "windows"
    ? `powershell -NoProfile -NonInteractive -OutputFormat Text -EncodedCommand ${Buffer.from(
      `$ProgressPreference = 'SilentlyContinue'\n$ErrorActionPreference = 'Stop'\n${script}`, "utf16le").toString("base64")}`
    : `printf %s ${Buffer.from(`set -euo pipefail\n${script}`).toString("base64")} | base64 -d | bash`;
  const result = await exec(["ssh", ...sshOptions, host, command], 120_000);
  check(`${host} 执行失败`, result);
  const values = new Map<string, string>();
  for (const line of result.stdout.split(/\r?\n/)) {
    const match = /^@@(\w+)(?: (.*))?$/.exec(line.trim());
    if (match) values.set(match[1]!, match[2] ?? "");
  }
  return values;
}

async function sftp(job: RemoteJob, commands: string[], timeoutMs: number) {
  const batch = join(job.workDir, `sftp-${job.label}.txt`);
  writeAtomicSync(batch, `${commands.join("\n")}\n`);
  check(`sftp ${job.host}`, await exec(["sftp", "-q", ...sshOptions, "-b", batch, job.host], timeoutMs));
}

/** 断网时的等待：网络类失败每隔一个轮询间隔重试，连续失败超过离线上限才放弃；其余错误直接抛出。 */
function offlineTracker(job: RemoteJob, what: string) {
  let since: number | undefined;
  return {
    ok() {
      if (since !== undefined) console.log(`[${job.label}] 已重新连上 ${job.host}`);
      since = undefined;
    },
    async failed(error: unknown) {
      if (!(error instanceof RemoteFailure) || !error.transient) throw error;
      if (since === undefined) {
        since = Date.now();
        console.warn(`[${job.label}] ${what}失败，网络恢复前每 ${pollMs / 1000} 秒重试一次：${error.message.split("\n")[0]}`);
      } else if (Date.now() - since > offlineLimitMs) {
        throw new Error(`${what}：${Number((offlineLimitMs / 60_000).toFixed(1))} 分钟内一直连不上 ${job.host}；远端作业不受影响，恢复后重跑同一命令即可接上。\n${error.message}`);
      }
      await sleep(pollMs);
    },
  };
}
async function patiently<T>(job: RemoteJob, what: string, action: () => Promise<T>): Promise<T> {
  const tracker = offlineTracker(job, what);
  for (;;) {
    try {
      const result = await action();
      tracker.ok();
      return result;
    } catch (error) {
      await tracker.failed(error);
    }
  }
}

// alive：进程在、不在，或查不准（计划任务服务一时出错），查不准时按还在跑处理。script：远端构建脚本的 SHA-256。
interface JobState {
  status: string; active: string; alive: "yes" | "no" | "unknown"; total: number; log: Uint8Array; manifest: string; exitCode: string; script: string;
}
const scriptName = (job: RemoteJob) => job.os === "windows" ? "build.ps1" : "run.sh";

// 先查进程是否还在、再读 status：启动器总是先写最终 status 再退出，进程已不在时读到的 status 一定是最终结果。
function queryScript(job: RemoteJob, offset: number) {
  if (job.os === "windows") {
    return `$job = ${quotePs(jobDir(job))}
$root = ${quotePs(job.root)}
# 读的同时允许启动器删除替换（共享 ReadWrite、Delete），不会因为正在读而让启动器写结果失败。
function readText([string]$path) { try { $fs = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite, Delete'); try { (New-Object IO.StreamReader($fs)).ReadToEnd().Trim() } finally { $fs.Dispose() } } catch { '' } }
function b64([string]$path) { if (Test-Path -LiteralPath $path) { [Convert]::ToBase64String([IO.File]::ReadAllBytes($path)) } else { '' } }
$active = readText "$root\\active"
$alive = 'no'
try {
  $task = Get-ScheduledTask -TaskPath '\\' -TaskName ${quotePs(taskName)} -ErrorAction Stop
  if ($task.State.ToString() -eq 'Running' -and $active -eq ${quotePs(job.name)}) { $alive = 'yes' }
} catch { if ($_.FullyQualifiedErrorId -notlike 'CmdletizationQuery_NotFound*') { $alive = 'unknown' } }
$status = readText "$job\\status"
"@@status $(if ($status) { $status } else { 'none' })"
"@@active $active"
"@@alive $alive"
if (Test-Path -LiteralPath "$job\\log.txt") {
  $fs = [IO.File]::Open("$job\\log.txt", 'Open', 'Read', 'ReadWrite')
  try {
    "@@total $($fs.Length)"
    $count = [Math]::Max(0, [Math]::Min($fs.Length - ${offset}, ${logChunkBytes}))
    if ($count -gt 0) {
      $buffer = New-Object byte[] $count
      $null = $fs.Seek(${offset}, 'Begin')
      $read = $fs.Read($buffer, 0, $count)
      "@@log $([Convert]::ToBase64String($buffer, 0, $read))"
    }
  } finally { $fs.Dispose() }
}
if ($status -eq 'succeeded') { "@@manifest $(b64 "$job\\manifest.txt")" }
"@@exitCode $(readText "$job\\exitCode")"
if (Test-Path -LiteralPath "$job\\${scriptName(job)}") { "@@script $((Get-FileHash -Algorithm SHA256 -LiteralPath "$job\\${scriptName(job)}").Hash.ToLower())" }`;
  }
  return `job=${quoteSh(jobDir(job))}
root=${quoteSh(job.root)}
active=$(cat "$root/active" 2>/dev/null || true)
alive=no
if [ -f "$job/pid" ] && kill -0 "$(cat "$job/pid")" 2>/dev/null; then alive=yes; fi
status=$(cat "$job/status" 2>/dev/null || true)
echo "@@status \${status:-none}"
echo "@@active $active"
echo "@@alive $alive"
if [ -f "$job/log.txt" ]; then
  echo "@@total $(stat -c %s "$job/log.txt")"
  echo "@@log $(tail -c +${offset + 1} "$job/log.txt" | head -c ${logChunkBytes} | base64 -w0)"
fi
if [ "$status" = succeeded ]; then echo "@@manifest $(base64 -w0 < "$job/manifest.txt")"; fi
echo "@@exitCode $(cat "$job/exitCode" 2>/dev/null || true)"
if [ -f "$job/${scriptName(job)}" ]; then echo "@@script $(sha256sum "$job/${scriptName(job)}" | cut -d' ' -f1)"; fi`;
}

async function query(job: RemoteJob, offset: number): Promise<JobState> {
  const values = await remoteQuery(job.host, job.os, queryScript(job, offset));
  return {
    status: values.get("status") || "none",
    active: values.get("active") ?? "",
    alive: values.get("alive") === "yes" ? "yes" : values.get("alive") === "unknown" ? "unknown" : "no",
    total: Number(values.get("total") ?? 0),
    log: Buffer.from(values.get("log") ?? "", "base64"),
    manifest: Buffer.from(values.get("manifest") ?? "", "base64").toString("utf8"),
    exitCode: values.get("exitCode") ?? "",
    script: values.get("script") ?? "",
  };
}

// 上传：远端已有且大小、哈希一致的跳过；远端比本地短（上次传到一半）接着传，其余删掉重传。
async function upload(job: RemoteJob, files: { local: string; name: string }[]) {
  const dir = jobDir(job);
  const local = await Promise.all(files.map(async item => ({
    ...item, key: item.name.replace(/\W/g, "_"), size: statSync(item.local).size, sha: await sha256File(item.local),
  })));
  const listScript = job.os === "windows"
    ? `$job = ${quotePs(dir)}
New-Item -ItemType Directory -Force -Path $job | Out-Null
foreach ($name in @(${local.map(item => quotePs(item.name)).join(", ")})) {
  $path = Join-Path $job $name
  if (Test-Path -LiteralPath $path) { "@@$($name -replace '\\W', '_') $((Get-Item -LiteralPath $path).Length) $((Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLower())" }
}`
    : `job=${quoteSh(dir)}
mkdir -p "$job"
for name in ${local.map(item => quoteSh(item.name)).join(" ")}; do
  if [ -f "$job/$name" ]; then echo "@@\${name//[^A-Za-z0-9_]/_} $(stat -c %s "$job/$name") $(sha256sum "$job/$name" | cut -d' ' -f1)"; fi
done`;
  const transfers = new Map<string, number>();
  const tracker = offlineTracker(job, "上传作业文件");
  for (;;) {
    const remote = await patiently(job, "核对远端作业文件", () => remoteQuery(job.host, job.os, listScript));
    const pending = local.filter(item => remote.get(item.key) !== `${item.size} ${item.sha}`);
    if (!pending.length) return;
    const commands = pending.flatMap(item => {
      const done = transfers.get(item.name) ?? 0;
      if (done >= 3) throw new Error(`${job.label} 的 ${item.name} 上传到 ${job.host} 后大小或哈希仍不一致`);
      const target = quoteSftp(sftpPath(job, joinRemote(job, dir, item.name)));
      const remoteSize = Number(remote.get(item.key)?.split(" ")[0] ?? 0);
      // 完整传过一次仍不一致说明远端残留的不是同一份内容，之后只删掉重传。
      return done === 0 && remoteSize > 0 && remoteSize < item.size
        ? [`put -a ${quoteSftp(item.local)} ${target}`]
        : [`-rm ${target}`, `put ${quoteSftp(item.local)} ${target}`];
    });
    try {
      await sftp(job, commands, 30 * 60_000);
      tracker.ok();
      for (const item of pending) transfers.set(item.name, (transfers.get(item.name) ?? 0) + 1);
    } catch (error) {
      await tracker.failed(error);
    }
  }
}

function startScript(job: RemoteJob) {
  const dir = jobDir(job);
  if (job.os === "windows") {
    return `$job = ${quotePs(dir)}
$root = ${quotePs(job.root)}
$name = ${quotePs(job.name)}
# 只有「任务不存在」才当作没有作业在跑；计划任务服务出错时停下，不覆盖可能还在跑的作业。
try { $task = Get-ScheduledTask -TaskPath '\\' -TaskName ${quotePs(taskName)} -ErrorAction Stop }
catch { if ($_.FullyQualifiedErrorId -like 'CmdletizationQuery_NotFound*') { $task = $null } else { throw } }
if ($task -and $task.State.ToString() -eq 'Running') {
  $active = if (Test-Path -LiteralPath "$root\\active") { ([IO.File]::ReadAllText("$root\\active")).Trim() } else { '' }
  if ($active -eq $name) { '@@started'; return }
  throw "Windows 构建机上已有自构建作业在运行（$active）；等它结束后再发布。"
}
foreach ($file in 'status', 'status.tmp', 'exitCode', 'exitCode.tmp', 'log.txt', 'manifest.txt', 'manifest.txt.tmp') { Remove-Item -LiteralPath (Join-Path $job $file) -Force -ErrorAction SilentlyContinue }
# 一周前的旧作业目录（bundle、脚本、日志）顺手清掉。
Get-ChildItem -LiteralPath $root -Directory | Where-Object { $_.Name -ne $name -and $_.LastWriteTime -lt (Get-Date).AddDays(-7) } | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
[IO.File]::WriteAllText("$root\\active", $name)
# 只在用户已登录时运行（Interactive）即进入其桌面会话；计划任务默认是低优先级（7），构建要用正常优先级（4）。
# 用不带窗口的控制台承载：默认终端是 Windows Terminal 时，-WindowStyle Hidden 仍会在桌面留下窗口，被关掉构建就中断。
$action = New-ScheduledTaskAction -Execute 'conhost.exe' -Argument "--headless powershell.exe -NoProfile -ExecutionPolicy Bypass -File \`"$job\\launch.ps1\`"" -WorkingDirectory $job
$principal = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -Priority 4 -ExecutionTimeLimit (New-TimeSpan -Hours 4) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew
Register-ScheduledTask -TaskPath '\\' -TaskName ${quotePs(taskName)} -Action $action -Principal $principal -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskPath '\\' -TaskName ${quotePs(taskName)}
$deadline = (Get-Date).AddSeconds(60)
while (-not (Test-Path -LiteralPath "$job\\status")) {
  if ((Get-Date) -gt $deadline) { throw '构建计划任务没有启动：Windows 构建机须保持该账号登录桌面会话（断开远程桌面即可，不要注销）。' }
  Start-Sleep -Seconds 1
}
'@@started'`;
  }
  return `job=${quoteSh(dir)}
root=${quoteSh(job.root)}
name=${quoteSh(job.name)}
cd "$job"
active=$(cat "$root/active" 2>/dev/null || true)
if [ -n "$active" ] && [ -f "$root/$active/pid" ] && kill -0 "$(cat "$root/$active/pid")" 2>/dev/null; then
  if [ "$active" = "$name" ]; then echo '@@started'; exit 0; fi
  echo "Linux 构建机上已有自构建作业在运行（$active）；等它结束后再发布。" >&2; exit 1
fi
rm -f status status.tmp exitCode log.txt manifest.txt manifest.txt.tmp pid pid.tmp
find "$root" -mindepth 1 -maxdepth 1 -type d ! -name "$name" -mtime +7 -exec rm -rf {} +
printf '%s' "$name" > "$root/active"
setsid nohup bash launch.sh > /dev/null 2>&1 < /dev/null &
for _ in $(seq 1 60); do [ -f status ] && break; sleep 1; done
[ -f status ] || { echo '远端作业没有启动。' >&2; exit 1; }
echo '@@started'`;
}

// 启动器：标记运行中，跑构建脚本并把全部输出写进 log.txt，最后按退出码与 manifest.txt 写结果。
// Windows 经 cmd 重定向：构建脚本里原生程序的输出原样进日志，不经 PowerShell 管道转码。
const windowsLauncher = `$job = Split-Path -Parent $MyInvocation.MyCommand.Path
function put([string]$name, [string]$text) {
  [IO.File]::WriteAllText("$job\\$name.tmp", $text)
  # Move-Item -Force 在目标已存在时是先删后移，删除可能撞上正在读的查询，失败就稍后重试。
  for ($i = 0; $i -lt 50; $i++) {
    try { Move-Item -LiteralPath "$job\\$name.tmp" -Destination "$job\\$name" -Force -ErrorAction Stop; return } catch { Start-Sleep -Milliseconds 200 }
  }
}
put 'status' 'running'
& cmd.exe /d /c "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \`"$job\\build.ps1\`" > \`"$job\\log.txt\`" 2>&1"
$code = $LASTEXITCODE
put 'exitCode' "$code"
put 'status' $(if ($code -eq 0 -and (Test-Path -LiteralPath "$job\\manifest.txt")) { 'succeeded' } else { 'failed' })`;
const linuxLauncher = `cd "$(dirname "$0")"
echo $$ > pid.tmp && mv pid.tmp pid
echo running > status.tmp && mv status.tmp status
code=0
bash run.sh > log.txt 2>&1 < /dev/null || code=$?
echo "$code" > exitCode
if [ "$code" -eq 0 ] && [ -f manifest.txt ]; then result=succeeded; else result=failed; fi
echo "$result" > status.tmp && mv status.tmp status`;

/** 按行输出远端日志，带平台前缀；跨块的半行与被切开的 UTF-8 字符留到下一块。从日志中途接上时丢掉第一段残行。 */
function logPrinter(label: string, midway: boolean) {
  const decoder = new TextDecoder();
  let pending = "";
  let skipFirst = midway;
  const emit = (text: string) => {
    const lines = (pending + text).split("\n");
    pending = lines.pop() ?? "";
    if (skipFirst && lines.length) {
      lines.shift();
      skipFirst = false;
    }
    for (const line of lines) console.log(`[${label}] ${line.replace(/^\uFEFF/, "").replace(/\r$/, "")}`);
  };
  return {
    write: (bytes: Uint8Array) => emit(decoder.decode(bytes, { stream: true })),
    flush: () => {
      emit(decoder.decode());
      if (pending.trim()) console.log(`[${label}] ${pending.replace(/\r$/, "")}`);
      pending = "";
    },
  };
}

async function waitForJob(job: RemoteJob, startOffset: number) {
  const printer = logPrinter(job.label, startOffset > 0);
  const started = Date.now();
  let offset = startOffset;
  let deadPolls = 0;
  for (;;) {
    const state = await patiently(job, "查询远端构建进度", () => query(job, offset));
    if (state.log.length) {
      printer.write(state.log);
      offset += state.log.length;
      if (offset < state.total) continue;
    }
    if (state.status === "succeeded") {
      printer.flush();
      return state.manifest;
    }
    // 进程已不在却没写出成功结果：连续两次看到才判失败（避开启动器正在替换 status 的瞬间与一次查不准）。
    const ended = state.status === "failed" || state.alive === "no";
    deadPolls = ended ? deadPolls + 1 : 0;
    if (state.status === "failed" || deadPolls >= 2) {
      printer.flush();
      const reason = state.status === "failed" ? `退出码 ${state.exitCode || "未知"}` : "构建进程已不在，没有写出结果";
      throw new Error(`${job.label} 远端构建失败（${reason}），完整日志在 ${job.host} 的 ${joinRemote(job, jobDir(job), "log.txt")}`);
    }
    if (Date.now() - started > jobLimitMs) {
      throw new Error(`${job.label} 远端构建超过 ${jobLimitMs / 60_000} 分钟仍未结束；远端作业仍保留，可登录 ${job.host} 查看。`);
    }
    await sleep(pollMs);
  }
}

// 取回：按清单逐个文件断点续传到中转目录，大小与哈希都对上才算完成；全部完成后整体改名为本机产物目录。
async function fetchArtifacts(job: RemoteJob, manifest: string) {
  const entries = manifest.split(/\r?\n/).filter(Boolean).map(line => {
    const match = /^([0-9a-f]{64}) (\d+) (.+)$/.exec(line.trim());
    if (!match || match[3]!.split("/").some(part => part === ".." || part === "." || part === "")) throw new Error(`${job.label} 的产物清单格式无效：${line}`);
    return { sha: match[1]!, size: Number(match[2]), path: match[3]! };
  });
  if (!entries.length) throw new Error(`${job.label} 的产物清单为空`);
  const stagingName = `${job.label}-${job.name}`;
  const staging = join(job.incomingRoot, stagingName);
  // 同一平台别的作业留下的中转目录已无用；同一作业但清单变了（远端重建过）也从头取。
  if (existsSync(job.incomingRoot)) {
    for (const entry of readdirSync(job.incomingRoot)) {
      if (entry.startsWith(`${job.label}-`) && entry !== stagingName) rmSync(join(job.incomingRoot, entry), { recursive: true, force: true });
    }
  }
  const marker = join(staging, ".manifest");
  if (existsSync(marker) && readFileSync(marker, "utf8") !== manifest) rmSync(staging, { recursive: true, force: true });
  mkdirSync(staging, { recursive: true });
  writeAtomicSync(marker, manifest);
  let reused = 0;
  for (const entry of entries) {
    const target = join(staging, ...entry.path.split("/"));
    mkdirSync(dirname(target), { recursive: true });
    const remote = quoteSftp(sftpPath(job, joinRemote(job, job.outputDir, ...entry.path.split("/"))));
    const tracker = offlineTracker(job, `取回 ${entry.path}`);
    let bad = 0;
    let fetched = false;
    const sizeOf = () => existsSync(target) ? statSync(target).size : -1;
    for (;;) {
      const have = sizeOf();
      if (have === entry.size && await sha256File(target) === entry.sha) break;
      // 已取满却对不上（或比清单还大）：删掉重取；短于清单的是上次断在半路，接着取。
      if (have >= entry.size) {
        rmSync(target, { force: true });
        if (++bad >= 3) throw new Error(`${job.label} 的 ${entry.path} 取回后大小或哈希仍不一致`);
      }
      try {
        fetched = true;
        const before = sizeOf();
        await sftp(job, [`get -a ${remote} ${quoteSftp(target)}`], 30 * 60_000);
        tracker.ok();
        // 取完一次大小却没变（远端文件比清单短，例如已被后来的作业改写）：计为一次失败，不空转。
        if (sizeOf() <= before && sizeOf() < entry.size && ++bad >= 3) {
          throw new Error(`${job.label} 的 ${entry.path} 在远端比清单短，可能已被后来的作业改写；重跑会重新构建。`);
        }
      } catch (error) {
        await tracker.failed(error);
      }
    }
    if (!fetched) reused++;
  }
  rmSync(marker, { force: true });
  mkdirSync(dirname(job.localDir), { recursive: true });
  renameSync(staging, job.localDir);
  console.log(`[${job.label}] 已取回并核对 ${entries.length} 个产物文件${reused ? `（${reused} 个是上次已取回的）` : ""}`);
}

export async function runRemoteJob(job: RemoteJob) {
  const launcher = join(job.workDir, job.os === "windows" ? `launch-${job.label}.ps1` : `launch-${job.label}.sh`);
  // PowerShell 5 按系统代码页读无 BOM 的脚本，写入 UTF-8 BOM。
  writeAtomicSync(launcher, job.os === "windows" ? `\uFEFF${windowsLauncher.replaceAll("\n", "\r\n")}\r\n` : `${linuxLauncher}\n`);

  const state = await patiently(job, "查询远端作业", () => query(job, 0));
  // 构建脚本里写着环境（更新源、公钥、签名指纹）与构建方式：只有和这次生成的一模一样，才接上或复用远端作业。
  const script = job.uploads.find(item => item.name === scriptName(job));
  if (!script) throw new Error(`${job.label} 缺少构建脚本 ${scriptName(job)}`);
  const sameScript = state.script === await sha256File(script.local);
  let manifest: string;
  if (state.status === "succeeded" && state.active === job.name && sameScript) {
    console.log(`[${job.label}] ${job.host} 上同一提交、同一构建参数的作业已构建成功，直接取回产物`);
    manifest = state.manifest;
  } else if (state.status === "running" && state.alive !== "no" && !sameScript) {
    throw new Error(`${job.label}：${job.host} 上同一提交的作业正在用不同的构建参数（环境变量或构建方式）运行；等它结束或在构建机上停掉后再重跑。`);
  } else if (state.status === "running" && state.alive !== "no") {
    console.log(`[${job.label}] 接上 ${job.host} 上正在运行的作业 ${job.name}（从最近的日志开始显示）`);
    manifest = await waitForJob(job, Math.max(0, state.total - 16 * 1024));
  } else {
    await upload(job, [...job.uploads, { local: launcher, name: job.os === "windows" ? "launch.ps1" : "launch.sh" }]);
    await patiently(job, "启动远端作业", () => remoteQuery(job.host, job.os, startScript(job)));
    console.log(`[${job.label}] 已在 ${job.host} 启动作业 ${job.name}；本机断网或中断不影响远端构建，重跑同一命令即可接上`);
    manifest = await waitForJob(job, 0);
  }
  await fetchArtifacts(job, manifest);
}
