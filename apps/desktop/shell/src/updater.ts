import { AsyncLocalStorage } from "node:async_hooks";
import type { RequestHandler, Response } from "express";
import type { DesktopRuntime } from "@coda/contracts/desktop";
import { linuxInstallerUrl } from "./update/linuxInstaller";

type Adapter = DesktopRuntime["updater"];
type Info = Awaited<ReturnType<Adapter["getLocalInfo"]>> & { updateTrack: "tauri" };
type Target = { version: string; hash: string; tarSha256: string; updateAvailable: boolean; updateReady: boolean };
type Progress = Parameters<NonNullable<Parameters<NonNullable<Adapter["onStatusChange"]>>[0]>>[0];
type Frame = { type: string; id?: string; value?: unknown; event?: Progress; error?: { message: string; status: number; localFailure: boolean } };
const applyResponse = new AsyncLocalStorage<Response>();
export const bindApplyResponse: RequestHandler = (_req, res, next) => applyResponse.run(res, next);

export function updaterPipe(send: (message: object) => void) {
  const pending = new Map<string, { resolve(value: unknown): void; reject(error: Error): void }>();
  let listener: Parameters<NonNullable<Adapter["onStatusChange"]>>[0] = null;
  let applyError = "";
  function invoke<T>(op: string, base = "", sha = "", id: string = crypto.randomUUID()): Promise<T> {
    return new Promise((resolve, reject) => {
      pending.set(id, { resolve: value => resolve(value as T), reject });
      try { send({ type: "update", id, op, base, sha }); }
      catch (error) { pending.delete(id); reject(error); }
    });
  }
  return {
    receive(frame: Frame) {
      if (frame.type === "progress" && frame.event) listener?.(frame.event);
      if (frame.type === "handoffFailed") applyError = "更新交接取消，未退出外殼";
      if (frame.type !== "reply" || !frame.id) return;
      const call = pending.get(frame.id);
      pending.delete(frame.id);
      if (frame.error) call?.reject(Object.assign(new Error(frame.error.message), {
        status: frame.error.status, localFailure: frame.error.localFailure,
      }));
      else call?.resolve(frame.value);
    },
    close() {
      for (const call of pending.values()) call.reject(new Error("桌面更新管道已關閉"));
      pending.clear();
    },
    async connect(info: Info): Promise<Adapter> {
      let target: Target | undefined;
      let preparedBase = "";
      const mode = await invoke<{ manualUpdate: boolean; unavailable?: boolean }>("mode");
      const adapter: Adapter = {
        async getLocalInfo() { return info; },
        updateInfo() { return target || applyError ? { ...target, error: applyError } : undefined; },
        async checkForUpdate() {
          preparedBase = ""; target = undefined; applyError = "";
          if (mode.unavailable || info.channel === "dev") return { error: "此驗證版未啟用更新" };
          const base = info.baseUrl;
          target = await invoke<Target>("check", base);
          if (target.updateReady) preparedBase = base;
          return {};
        },
        onStatusChange(callback) { listener = callback; },
      };
      if (mode.manualUpdate || info.channel === "dev") return {
        ...adapter, manualUpdate: true, ...(process.platform === "linux" ? { downloadUrl: linuxInstallerUrl } : {}),
      };
      return {
        ...adapter,
        async downloadUpdate() {
          const base = info.baseUrl;
          preparedBase = "";
          if (target) target.updateReady = false;
          target = await invoke<Target>("download", base);
          preparedBase = base;
        },
        async verifyPrepared(sha) {
          if (!target?.updateReady || !preparedBase || target.tarSha256 !== sha) throw Object.assign(new Error("更新歸檔與已確認的簽名不符"), { status: 409 });
          try { await invoke("verify", preparedBase, sha); }
          catch (error) { target.updateReady = false; preparedBase = ""; throw error; }
        },
        async applyUpdate() {
          const res = applyResponse.getStore();
          const base = info.baseUrl;
          if (!res || res.destroyed || !target?.updateReady || !preparedBase || base !== preparedBase) throw Object.assign(new Error("更新來源已改變或請求已結束"), { status: 409 });
          const id = crypto.randomUUID();
          await invoke("apply", base, "", id);
          function finished() {
            res!.off("finish", finished).off("close", finished);
            send({ type: "applyResponse", id, ok: res!.writableFinished && res!.statusCode === 200 });
          }
          if (res.destroyed || res.writableFinished) finished();
          else res.once("finish", finished).once("close", finished);
        },
      };
    },
  };
}
