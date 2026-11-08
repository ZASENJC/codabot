import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { createInterface } from "node:readline";
import { resolve } from "node:path";

export default function createOverlayHost(resourcesFolder: string) {
  type Host = {
    child: ChildProcessWithoutNullStreams;
    exited: Promise<void>;
    pending: Map<number, { resolve: () => void; reject: (error: Error) => void }>;
  };
  let active: Host | undefined;
  let sequence = 0;
  let queue = Promise.resolve();
  let disposed = false;

  function serialize<T>(action: () => Promise<T>): Promise<T> {
    const result = queue.then(action);
    queue = result.then(() => {}, () => {});
    return result;
  }

  function startHost(): Host {
    const child = spawn(resolve(resourcesFolder, "app/overlay/overlayHost.exe"), [String(process.pid)], {
      windowsHide: true,
      stdio: "pipe",
    });
    let onExit!: () => void;
    const host: Host = { child, pending: new Map(), exited: new Promise<void>(resolve => { onExit = resolve; }) };
    active = host;
    const lines = createInterface({ input: child.stdout });
    function fail(error: Error) {
      for (const request of host.pending.values()) request.reject(error);
      host.pending.clear();
    }
    lines.on("line", line => {
      try {
        const message = JSON.parse(line);
        const request = host.pending.get(message.id);
        if (!request) return;
        host.pending.delete(message.id);
        if (message.ok === true) request.resolve();
        else request.reject(new Error(typeof message.error === "string" ? message.error : "悬浮窗启动失败"));
      } catch {
        fail(new Error("悬浮窗宿主返回了无效响应"));
      }
    });
    child.stderr.on("data", data => console.error("悬浮窗宿主：", String(data).trim()));
    child.stdin.on("error", fail);
    child.on("error", fail);
    child.on("close", () => {
      if (active === host) active = undefined;
      fail(new Error("悬浮窗宿主已退出"));
      lines.close();
      onExit();
    });
    return host;
  }

  async function stopHost(host: Host) {
    host.child.stdin.end();
    const timer = setTimeout(() => host.child.kill(), 2000);
    try { await host.exited; }
    finally {
      clearTimeout(timer);
      if (active === host) active = undefined;
    }
  }

  async function send(host: Host, command: Record<string, unknown>) {
    const id = ++sequence;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      await new Promise<void>((resolve, reject) => {
        host.pending.set(id, { resolve, reject });
        timer = setTimeout(() => reject(new Error("悬浮窗响应超时")), 15000);
        host.child.stdin.write(`${JSON.stringify({ ...command, id })}\n`, error => {
          if (error) reject(error);
        });
      });
    } catch (error) {
      await stopHost(host);
      throw error;
    } finally {
      clearTimeout(timer);
      host.pending.delete(id);
    }
  }

  return {
    openOverlayWindow(url: string, title = "大肥鱼桌面伴侣") {
      return serialize(async () => {
        if (disposed) throw new Error("桌面应用正在退出");
        const parsed = new URL(url);
        if (parsed.protocol !== "http:" || parsed.hostname !== "127.0.0.1" || !parsed.port || parsed.username || parsed.password) {
          throw new Error("悬浮窗仅允许本机临时服务地址");
        }
        const host = active ?? startHost();
        await send(host, { action: "open", url, title });
      });
    },
    closeOverlayWindow() {
      return serialize(async () => {
        if (!active) return;
        const host = active;
        await send(host, { action: "close" });
        await stopHost(host);
      });
    },
    dispose() {
      disposed = true;
      if (active) void stopHost(active).catch(error => console.error("悬浮窗退出失败：", error));
    },
  };
}
