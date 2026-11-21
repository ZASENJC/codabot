import type { DesktopRuntime } from "@coda/contracts/desktop";
import { file } from "@coda/file/bun";
import { execFile, spawn } from "node:child_process";
import { basename, dirname, isAbsolute, join } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";

type Updater = DesktopRuntime["updater"];
type Target = { version: string; hash: string; tarSha256: string; updateAvailable: boolean; updateReady: boolean };
type Approval = { requestQuitApproval(): unknown; cancelQuitApproval(value: unknown): void; quitAfterApproval(value: unknown): void };
const exec = promisify(execFile);
const helperName = process.platform === "win32" ? "codaUpdate.exe" : "codaUpdate";

function failure(text: string, fallback: Error) {
  try {
    const value = JSON.parse(text.trim().split("\n").at(-1)!);
    if (typeof value.message === "string" && [400, 409, 502, 503].includes(value.status)) {
      return Object.assign(new Error(value.message), { status: value.status, localFailure: value.localFailure === true });
    }
  } catch { /* 系統本身的 spawn 錯誤保留原 code。 */ }
  return fallback;
}

// 僅最後一版 Electrobun 使用：啟動確認仍交舊 SDK／Windows 助手，新版下載才走 Rust。
export default async function createBridge(resources: string, lifecycle: Approval, stop: () => Promise<void>, resume: () => Promise<void>, manualUrl: string): Promise<Updater> {
  const helper = join(resources, "app", helperName);
  const local = { ...await file(join(resources, "version.json")).json(), updateTrack: "tauri" as const };
  let target: Target | undefined;
  let source = "";
  let applyError = "";
  let listener: Parameters<NonNullable<Updater["onStatusChange"]>>[0] = null;
  async function invoke(...args: string[]) {
    try {
      return (await exec(helper, args, { windowsHide: true, encoding: "utf8", timeout: 90000 })).stdout.trim();
    } catch (error) {
      throw failure(String((error as { stderr?: string }).stderr ?? ""), error as Error);
    }
  }
  const { manualUpdate } = JSON.parse(await invoke("mode"));
  if (typeof manualUpdate !== "boolean") throw new Error("更新助手未能辨識安裝模式");
  const state = (): NonNullable<ReturnType<Updater["updateInfo"]>> => ({ ...target, error: applyError });
  const adapter: Updater = {
    getLocalInfo: async () => local,
    updateInfo: state,
    checkForUpdate: async () => {
      source = ""; target = undefined; applyError = "";
      const base = local.baseUrl;
      const checked: Target = JSON.parse(await invoke("check", base));
      target = checked; source = base;
      return {};
    },
    onStatusChange: callback => { listener = callback; },
  };
  if (manualUpdate) return { ...adapter, manualUpdate: true, downloadUrl: process.platform === "linux" ? manualUrl : undefined };
  function selected(base: string) {
    if (!target || !target.updateAvailable || source !== base) throw Object.assign(new Error("更新來源已改變，請重新檢查"), { status: 409 });
    return [base, target.version, target.hash, target.tarSha256];
  }
  adapter.downloadUpdate = async () => {
    const args = selected(local.baseUrl);
    target!.updateReady = false;
    const job = spawn(helper, ["download", ...args], { windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
    let stderr = "";
    job.stderr.on("data", chunk => { stderr = (stderr + chunk).slice(-8192); });
    const exit = new Promise<void>((resolve, reject) => {
      job.once("error", reject);
      job.once("close", code => code === 0 ? resolve() : reject(failure(stderr, new Error("無法準備已簽更新"))));
    });
    await Promise.all([exit, (async () => {
      for await (const line of createInterface({ input: job.stdout, crlfDelay: Infinity })) {
        const event = JSON.parse(line);
        if (typeof event.status === "string") listener?.(event);
      }
    })()]);
    target!.updateReady = true;
  };
  adapter.verifyPrepared = async sha => {
    if (!target?.updateReady || target.tarSha256 !== sha) throw Object.assign(new Error("更新歸檔與已確認的簽名不符"), { status: 409 });
    try { await invoke("verify", ...selected(source)); }
    catch (error) { target.updateReady = false; throw error; }
  };
  adapter.applyUpdate = async () => {
    const args = selected(local.baseUrl);
    if (!target?.updateReady) throw new Error("請先下載更新");
    const approval = lifecycle.requestQuitApproval();
    if (!approval) throw new Error("已取消更新重啟");
    let cancel: (() => void) | undefined;
    try {
      const { helper: worker, transaction } = JSON.parse(await invoke("arm", ...args));
      if (typeof worker !== "string" || !isAbsolute(worker) || !/^[a-f0-9]{32}$/.test(transaction) ||
        basename(worker) !== helperName || basename(dirname(worker)) !== `tauri-${transaction}`) throw new Error("更新助手回傳錯誤交易");
      const pid = [process.env.CODA_STARTUP_PID, process.env.ELECTROBUN_LAUNCHER_PID].map(Number)
        .find(value => Number.isSafeInteger(value) && value > 1 && value <= 0x7fffffff) ?? process.pid;
      const job = spawn(worker, ["run", String(pid)], { cwd: dirname(worker), detached: true, windowsHide: true, stdio: ["pipe", "pipe", "pipe"] });
      cancel = () => { job.stdin.end("cancel\n"); };
      job.stdin.on("error", () => { /* 交接前用 stdout 與 error 事件回報。 */ });
      const lines = createInterface({ input: job.stdout, crlfDelay: Infinity })[Symbol.asyncIterator]();
      let stderr = "";
      job.stderr.on("data", chunk => { stderr = (stderr + chunk).slice(-8192); });
      const closed = new Promise<never>((_, reject) => {
        job.once("error", reject);
        job.once("close", () => reject(failure(stderr, new Error("更新助手提前結束"))));
      });
      async function expect(expected: string, timeout: number) {
        let timer: ReturnType<typeof setTimeout> | undefined;
        try {
          const result = await Promise.race([lines.next(), closed, new Promise<never>((_, reject) => {
            timer = setTimeout(() => reject(new Error("更新助手未回覆")), timeout);
          })]);
          if (result.done || result.value !== expected) throw failure(stderr, new Error("更新助手回傳意外狀態"));
        } finally { clearTimeout(timer); }
      }
      await expect("ready", 120000);
      // 讓 apply HTTP 回應先送出；在關閉本機服務與外殼之前仍持有助手的私有 stdin。
      setTimeout(() => {
        let stopping = false;
        void (async () => {
          if (job.exitCode !== null || job.signalCode !== null || applyError) throw new Error("更新助手已結束，未退出外殼");
          stopping = true;
          await stop();
          if (job.exitCode !== null || job.signalCode !== null) throw new Error("更新助手已結束，未提交換包");
          job.stdin.write("commit\n");
          await expect("armed", 15000);
          lifecycle.quitAfterApproval(approval);
        })().catch(async error => {
          applyError = error instanceof Error ? error.message : String(error);
          lifecycle.cancelQuitApproval(approval);
          // 已 commit 後僅 EOF 不能取消，要先送明確非 EOF，再關閉。
          job.stdin.end("cancel\n");
          if (stopping) await resume();
        });
      }, 300);
    } catch (error) {
      lifecycle.cancelQuitApproval(approval);
      cancel?.();
      throw error;
    }
  };
  return adapter;
}
