// 发布前启动检查：把本次构建的应用真正启动一次，要求本机服务能返回页面、并在 5 秒后仍在运行。
// 用法：bun apps/desktop/shell/scripts/smokeLaunch.ts <发布目录>          解压目录内的完整更新包后启动
//       bun apps/desktop/shell/scripts/smokeLaunch.ts --installed <应用目录> --version <版本>
//         检查已安装的应用（Linux 先装 deb，应用目录为 /opt/codaBot）
// 数据目录与助手工作区用临时目录，不读写本机已有数据；结束后结束整个进程树并清理临时目录。
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "@coda/file";
import { file, write } from "@coda/file/bun";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

const startTimeoutMs = 120_000;
const stayUpMs = 5_000;

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { installed: { type: "string" }, version: { type: "string" } },
});
const usage = "用法：smokeLaunch.ts <发布目录> | smokeLaunch.ts --installed <应用目录> --version <版本>";

const workDir = mkdtempSync(join(tmpdir(), "codaSmoke-"));
let appRoot: string;
let version: string;
if (values.installed) {
  if (!values.version || positionals.length) throw new Error(usage);
  appRoot = resolve(values.installed);
  version = values.version;
} else {
  if (positionals.length !== 1) throw new Error(usage);
  ({ appRoot, version } = await extract(resolve(positionals[0]!)));
}

try {
  await launch();
} finally {
  removeWorkDir();
}

async function extract(releaseDir: string) {
  const manifests = readdirSync(releaseDir).filter(name => name.endsWith("-update.json"));
  if (manifests.length !== 1) throw new Error(`${releaseDir} 须恰好包含一个 *-update.json`);
  const manifest = JSON.parse(readFileSync(join(releaseDir, manifests[0]!), "utf8"));
  const tarPath = join(workDir, "app.tar");
  await write(tarPath, Bun.zstdDecompressSync(await file(join(releaseDir, manifest.artifact.file)).arrayBuffer()));
  const appDir = join(workDir, "app");
  mkdirSync(appDir);
  // ACT: Windows 用系统自带 bsdtar 并以相对路径解压，避开 GNU tar 把盘符当作远程主机。
  const tar = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
  execFileSync(tar, ["-xf", "app.tar", "-C", "app"], { cwd: workDir, stdio: "inherit" });
  const entries = readdirSync(appDir);
  if (entries.length !== 1) throw new Error(`完整更新包应只有一个顶层目录，实际 ${entries.join(", ")}`);
  return { appRoot: join(appDir, entries[0]!), version: manifest.version as string };
}

function layout() {
  if (process.platform === "darwin") {
    const resources = join(appRoot, "Contents/Resources");
    return { launcher: join(appRoot, "Contents/MacOS", existsSync(join(resources, "app/sidecar.js")) ? "coda-desktop" : "launcher"), resources };
  }
  const exe = process.platform === "win32" ? "launcher.exe" : "launcher";
  return { launcher: join(appRoot, "bin", exe), resources: join(appRoot, "Resources") };
}

async function launch() {
  const { launcher, resources } = layout();
  if (!existsSync(launcher)) throw new Error(`找不到启动程序：${launcher}`);
  const built = JSON.parse(readFileSync(join(resources, "version.json"), "utf8"));
  if (built.version !== version) throw new Error(`应用内版本 ${built.version} 与发布版本 ${version} 不一致`);

  const logs: string[] = [];
  const child = spawn(launcher, [], {
    cwd: workDir,
    detached: process.platform !== "win32",
    stdio: ["ignore", "pipe", "pipe"],
    env: {
      ...process.env,
      CODA_DATA_DIR: join(workDir, "data"),
      CODA_BOT_HOME: join(workDir, "bot"),
    },
  });
  let exitCode: number | null | undefined;
  child.on("exit", code => { exitCode = code; });
  for (const stream of [child.stdout, child.stderr]) stream.on("data", (chunk: Buffer) => { logs.push(chunk.toString()); });

  const fail = (reason: string) => {
    console.error(logs.join("").split("\n").slice(-40).join("\n"));
    return new Error(`启动检查失败（${version}）：${reason}`);
  };

  try {
    const port = await waitForPort(() => logs.join(""), resources, () => exitCode);
    if (port === undefined) {
      throw fail(exitCode === undefined ? `${startTimeoutMs / 1000} 秒内本机服务未就绪` : `应用已退出（退出码 ${exitCode}）`);
    }
    await expectPage(port, fail);
    await Bun.sleep(stayUpMs);
    if (exitCode !== undefined) throw fail(`服务就绪后应用退出（退出码 ${exitCode}）`);
    await expectPage(port, fail);
    console.log(`启动检查通过：${version}，本机服务 127.0.0.1:${port} 返回页面，${stayUpMs / 1000} 秒后仍在运行`);
  } finally {
    stopTree(child.pid);
  }
}

// 端口来自启动日志；Windows 的 GUI 子进程可能不继承输出，再读外壳写下的 desktopRuntime.json。
async function waitForPort(output: () => string, resources: string, exited: () => number | null | undefined) {
  const runtimeFile = join(resources, "desktopRuntime.json");
  const deadline = Date.now() + startTimeoutMs;
  while (Date.now() < deadline) {
    const match = /桌面服务：http:\/\/127\.0\.0\.1:(\d+)/.exec(output());
    if (match) return Number(match[1]);
    if (existsSync(runtimeFile)) {
      try {
        const runtime = JSON.parse(readFileSync(runtimeFile, "utf8"));
        if (Number.isInteger(runtime.port)) return runtime.port as number;
      } catch {
        // 外壳正在写入，下一轮再读。
      }
    }
    if (exited() !== undefined) return undefined;
    await Bun.sleep(500);
  }
  return undefined;
}

async function expectPage(port: number, fail: (reason: string) => Error) {
  let response: Response;
  try {
    response = await fetch(`http://127.0.0.1:${port}/`, { signal: AbortSignal.timeout(15_000) });
  } catch (error) {
    throw fail(`本机服务无响应：${error instanceof Error ? error.message : String(error)}`);
  }
  const body = await response.text();
  if (!response.ok || !/<html/i.test(body)) throw fail(`首页返回 HTTP ${response.status}，不是应用页面`);
}

function stopTree(pid: number | undefined) {
  if (!pid) return;
  try {
    if (process.platform === "win32") execFileSync("taskkill", ["/PID", String(pid), "/T", "/F"], { stdio: "ignore" });
    else process.kill(-pid, "SIGKILL");
  } catch {
    // 进程已退出。
  }
}

// Windows 结束进程后句柄释放有延迟，删除失败时稍后重试。
function removeWorkDir() {
  for (let attempt = 1; attempt <= 5; attempt++) {
    try {
      rmSync(workDir, { recursive: true, force: true });
      return;
    } catch (error) {
      if (attempt === 5) console.warn(`临时目录未能删除：${workDir}（${error instanceof Error ? error.message : String(error)}）`);
      else Bun.sleepSync(1000);
    }
  }
}
