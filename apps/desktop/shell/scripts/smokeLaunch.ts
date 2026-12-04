// 发布前启动检查：把本次构建的应用真正启动一次，要求本机服务能返回页面、并在 5 秒后仍在运行。
// 用法：bun apps/desktop/shell/scripts/smokeLaunch.ts <发布目录>          解压目录内的完整更新包后启动
//       bun apps/desktop/shell/scripts/smokeLaunch.ts --installed <应用目录> --version <版本>
//         检查已安装的应用（Linux 先装 deb，应用目录为 /opt/codaBot）
// 数据目录、助手工作区、单实例锁与 WebView 存储均与本机日常实例隔离；结束后结束整个进程树并清理临时目录。
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "@coda/file";
import { file, write } from "@coda/file/bun";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import desktopConfig from "./desktopConfig";
import { buildEnvironment, desktopTarget, layoutFiles, releaseArchive, targetsForProduct } from "./releaseShared";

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
try {
  if (values.installed) {
    if (!values.version || positionals.length) throw new Error(usage);
    appRoot = resolve(values.installed);
    version = values.version;
  } else {
    if (positionals.length !== 1) throw new Error(usage);
    ({ appRoot, version } = await extract(resolve(positionals[0]!)));
  }
  await launch();
} finally {
  removeWorkDir();
}

async function extract(releaseDir: string) {
  const product = desktopConfig.app.product;
  const manifestName = targetsForProduct(product)[desktopTarget()].manifest!;
  const manifest = JSON.parse(readFileSync(join(releaseDir, manifestName), "utf8"));
  if (manifest.artifact?.file !== releaseArchive(manifestName, product)) throw new Error("Tauri 发布清单引用的归档名称无效");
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
    return { launcher: join(appRoot, "Contents/MacOS", "coda-desktop"), resources };
  }
  const exe = process.platform === "win32" ? "launcher.exe" : "launcher";
  return { launcher: join(appRoot, "bin", exe), resources: join(appRoot, "Resources") };
}

async function launch() {
  const { launcher, resources } = layout();
  if (!existsSync(launcher)) throw new Error(`找不到启动程序：${launcher}`);
  const built = JSON.parse(readFileSync(join(resources, "version.json"), "utf8"));
  const platform = process.platform === "darwin" ? "macos" : process.platform === "win32" ? "win" : "linux";
  if (built.updateTrack !== "tauri" || layoutFiles(built.layoutVersion, platform).some(path => !existsSync(join(appRoot, path)))) throw new Error("启动检查需要本次 Tauri 版应用");
  if (built.version !== version) throw new Error(`应用内版本 ${built.version} 与发布版本 ${version} 不一致`);

  const logs: string[] = [];
  const child = spawn(launcher, [], {
    cwd: workDir,
    detached: process.platform !== "win32",
    stdio: ["ignore", "pipe", "pipe"],
    env: {
      ...buildEnvironment(),
      CODA_DATA_DIR: join(workDir, "data"),
      CODA_BOT_HOME: join(workDir, "bot"),
      CODA_SMOKE_ISOLATED: "1",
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
    const port = await waitForPort(() => logs.join(""), () => exitCode);
    if (port === undefined) {
      throw fail(exitCode === undefined ? `${startTimeoutMs / 1000} 秒内本机服务未就绪` : `应用已退出（退出码 ${exitCode}）`);
    }
    await expectReady(port, fail);
    await Bun.sleep(stayUpMs);
    if (exitCode !== undefined) throw fail(`服务就绪后应用退出（退出码 ${exitCode}）`);
    await expectReady(port, fail);
    console.log(`启动检查通过：${version}，单 Rust 宿主 127.0.0.1:${port} 页面与原生 API 就绪，${stayUpMs / 1000} 秒后仍在运行`);
  } finally {
    stopTree(child.pid);
  }
}

// Tauri 主进程在单 Rust 宿主网关绑定就绪后输出供 WebView 使用的本机端口。
async function waitForPort(output: () => string, exited: () => number | null | undefined) {
  const deadline = Date.now() + startTimeoutMs;
  while (Date.now() < deadline) {
    const match = /桌面服务：http:\/\/127\.0\.0\.1:(\d+)/.exec(output());
    if (match) return Number(match[1]);
    if (exited() !== undefined) return undefined;
    await Bun.sleep(500);
  }
  return undefined;
}

async function expectReady(port: number, fail: (reason: string) => Error) {
  const origin = `http://127.0.0.1:${port}`;
  let response: Response;
  try {
    response = await fetch(`${origin}/`, { signal: AbortSignal.timeout(15_000) });
  } catch (error) {
    throw fail(`本机服务无响应：${error instanceof Error ? error.message : String(error)}`);
  }
  const body = await response.text();
  if (!response.ok || !/<html/i.test(body)) throw fail(`首页返回 HTTP ${response.status}，不是应用页面`);

  const product = desktopConfig.app.product;
  if (product === "bot" || product === "work" || product === "harness") {
    const statePath = product === "harness" ? "/api/harness/state" : "/api/workbench/state";
    const stateLabel = product === "harness" ? "Harness" : "工作台";
    let stateResp: Response;
    try {
      stateResp = await fetch(`${origin}${statePath}`, {
        headers: { Origin: origin },
        signal: AbortSignal.timeout(15_000),
      });
    } catch (error) {
      throw fail(`原生${stateLabel}状态接口无响应：${error instanceof Error ? error.message : String(error)}`);
    }
    if (!stateResp.ok) throw fail(`${statePath} 返回 HTTP ${stateResp.status}`);
    const stateJson = await stateResp.json().catch(() => null) as { code?: number } | null;
    if (stateJson?.code !== 200) throw fail(`${statePath} 返回异常载荷`);
  }

  let connResp: Response;
  try {
    connResp = await fetch(`${origin}/api/connection/connection`, {
      headers: { Origin: origin },
      signal: AbortSignal.timeout(15_000),
    });
  } catch (error) {
    throw fail(`原生设备连接接口无响应：${error instanceof Error ? error.message : String(error)}`);
  }
  if (!connResp.ok) throw fail(`/api/connection/connection 返回 HTTP ${connResp.status}`);
  const connJson = await connResp.json().catch(() => null) as { mode?: string } | null;
  if (connJson?.mode !== "local") throw fail(`/api/connection/connection 返回异常模式：${String(connJson?.mode)}`);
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
