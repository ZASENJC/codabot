import { access, accessSync } from "@coda/file";
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { constants, homedir } from "node:os";
import { delimiter, join, win32 } from "node:path";
import { nativePath } from "./filePaths";

function available(path: string) {
  try { accessSync(path); return true; } catch { return false; }
}
function shellOnPath(windows: boolean) {
  const found = spawnSync(windows ? "where" : "which", [windows ? "bash.exe" : "bash"], { encoding: "utf8", timeout: 5000, windowsHide: true });
  const path = found.stdout?.trim().split(/\r?\n/)[0];
  return found.status === 0 && path && (!windows || available(path)) ? path : undefined;
}
function resolveShell(custom?: string) {
  if (custom) {
    if (!available(custom)) throw new Error(`Custom shell path not found: ${custom}`);
    return custom;
  }
  if (process.platform !== "win32") return available("/bin/bash") ? "/bin/bash" : shellOnPath(false) ?? "sh";
  const paths = [process.env.ProgramFiles, process.env["ProgramFiles(x86)"]].flatMap(base => base ? [join(base, "Git", "bin", "bash.exe")] : []);
  const shell = paths.find(available) ?? shellOnPath(true);
  if (shell) return shell;
  throw new Error(`No bash shell found. Options:\n  1. Install Git for Windows: https://git-scm.com/download/win\n  2. Add your bash to PATH (Cygwin, MSYS2, etc.)\n  3. Set shellPath in settings.json\n\nSearched Git Bash in:\n${paths.map(p => `  ${p}`).join("\n")}`);
}
export function getShellConfig(custom?: string) {
  const shell = resolveShell(custom);
  const root = process.env.SystemRoot;
  const normalized = win32.normalize(shell).toLowerCase();
  const stdin = root ? /^[a-z]:[\\/]/i.test(root) && ["System32", "Sysnative"].some(dir => normalized === win32.join(root, dir, "bash.exe").toLowerCase())
    : /^[a-z]:\\windows\\(?:system32|sysnative)\\bash\.exe$/.test(normalized);
  return stdin ? { shell, args: ["-s"], commandTransport: "stdin" as const } : { shell, args: ["-c"] };
}

function shellEnv(job?: string) {
  const env = { ...process.env };
  const key = Object.keys(env).find(k => k.toLowerCase() === "path") ?? "PATH";
  const dir = join(process.env.PI_CODING_AGENT_DIR ? nativePath(process.env.PI_CODING_AGENT_DIR) : join(homedir(), ".pi", "agent"), "bin");
  const current = env[key] ?? "";
  if (!current.split(delimiter).includes(dir)) env[key] = [dir, current].filter(Boolean).join(delimiter);
  for (const k of ["PI_SESSION_ID", "PI_SESSION_FILE", "PI_PROVIDER", "PI_MODEL", "PI_REASONING_LEVEL"]) delete env[k];
  if (job) {
    const actual = getShellConfig();
    env.CODA_JOB_BASH = actual.shell;
    env.CODA_JOB_STDIN = actual.commandTransport === "stdin" ? "1" : "0";
  }
  return env;
}

function killTree(pid: number) {
  if (process.platform === "win32") {
    const path = join(process.env.SystemRoot || "C:\\Windows", "System32", "taskkill.exe");
    spawn(path, ["/F", "/T", "/PID", String(pid)], { windowsHide: true, stdio: "ignore" }).once("error", () => {});
    return;
  }
  if (process.platform === "darwin") {
    try { process.kill(-pid, "SIGSTOP"); } catch { /* 已退出或已脱离进程组。 */ }
  }
  try { process.kill(-pid, "SIGKILL"); }
  catch { try { process.kill(pid, "SIGKILL"); } catch { /* 已退出。 */ } }
}

// 子进程退出后继续接收仍在写的后代输出；继承管道一直空闲时释放句柄。
function collect(child: ChildProcess, receive: (data: Buffer) => void) {
  return new Promise<number | null>((resolve, reject) => {
    let idle: NodeJS.Timeout | undefined;
    const finish = () => {
      clearTimeout(idle);
      child.stdout?.destroy(); child.stderr?.destroy();
      resolve(child.exitCode);
    };
    const restart = () => { clearTimeout(idle); idle = setTimeout(finish, 100); };
    const output = (chunk: Buffer) => {
      receive(chunk);
      if (idle) restart();
    };
    child.stdout?.on("data", output); child.stderr?.on("data", output);
    child.once("error", reject);
    child.once("exit", restart);
    child.once("close", finish);
  });
}

export async function runShell(command: string, cwd: string, shellPath: string | undefined, timeout: number | undefined,
  signal: AbortSignal | undefined, receive: (chunk: Buffer) => void) {
  const env = shellEnv(shellPath);
  if (timeout !== undefined && (!Number.isFinite(timeout) || timeout <= 0)) throw new Error("Invalid timeout: must be a finite number of seconds");
  if (timeout !== undefined && timeout * 1000 > 2147483647) throw new Error("Invalid timeout: maximum is 2147483.647 seconds");
  if (signal?.aborted) throw new Error("Command aborted");
  const shell = getShellConfig(shellPath);
  await access(cwd).catch(() => { throw new Error(`Working directory does not exist: ${cwd}\nCannot execute bash commands.`); });
  const stdin = shell.commandTransport === "stdin";
  const child = spawn(shell.shell, stdin ? shell.args : [...shell.args, command], {
    cwd, env, detached: process.platform !== "win32", windowsHide: true, stdio: [stdin ? "pipe" : "ignore", "pipe", "pipe"],
  });
  const kill = () => { if (child.pid) killTree(child.pid); };
  let timedOut = false;
  const timer = timeout === undefined ? undefined : setTimeout(() => { timedOut = true; kill(); }, timeout * 1000);
  try {
    if (stdin) { child.stdin?.on("error", () => {}); child.stdin?.end(command); }
    if (signal?.aborted) kill(); else signal?.addEventListener("abort", kill, { once: true });
    const code = await collect(child, receive);
    if (signal?.aborted) throw new Error("Command aborted");
    if (timedOut) throw new Error(`Command timed out after ${timeout} seconds`);
    return code ?? (child.signalCode ? 128 + (constants.signals[child.signalCode] ?? 0) : 1);
  } finally { clearTimeout(timer); signal?.removeEventListener("abort", kill); }
}
