import { randomBytes } from "node:crypto";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { lstat, mkdir, readFile, readdir, rm, writeAtomic } from "@coda/file";
import { prepareQqRuntime } from "./runtimeInstaller";

export interface ManagedQqStatus {
  phase: "idle" | "preparing" | "starting" | "waitingScan" | "waitingConfirm" | "connecting" | "ready" | "expired" | "error";
  qrDataUrl?: string;
  message?: string;
}

type RuntimeConnection = { wsUrl: string; accessToken: string };
const runtimes = new Map<string, ManagedQqRuntime>();

async function availablePort(): Promise<number> {
  return new Promise((resolvePort, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(error => {
        if (error) reject(error);
        else if (address && typeof address !== "string") resolvePort(address.port);
        else reject(new Error("无法分配扫码连接端口"));
      });
    });
  });
}

export class ManagedQqRuntime {
  private current: ManagedQqStatus = { phase: "idle" };
  private controller?: AbortController;
  private launchTask?: Promise<void>;
  private child?: Bun.Subprocess<"ignore", "pipe", "pipe">;
  private endpoint: RuntimeConnection | null = null;
  private probeTimer?: ReturnType<typeof setTimeout>;
  private startupTimer?: ReturnType<typeof setTimeout>;
  private probeSocket?: WebSocket;
  private qrCreatedAt = 0;
  private generation = 0;
  private lastAccount = "";

  constructor(private readonly dataDirectory: string) {}

  connection(): RuntimeConnection | null {
    return this.child && this.endpoint ? { ...this.endpoint } : null;
  }

  async status(): Promise<ManagedQqStatus> {
    const generation = this.generation;
    const state = { ...this.current };
    if (!this.child || !this.qrCreatedAt || !["waitingScan", "waitingConfirm"].includes(state.phase)) return state;
    if (Date.now() - this.qrCreatedAt > 180000) {
      this.current = { phase: "expired", message: "二维码展示已超时，请刷新后重新扫码" };
      this.qrCreatedAt = 0;
      return { ...this.current };
    }
    const path = join(this.dataDirectory, "session", "cache", "qrcode.png");
    const file = await lstat(path).catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return null;
      throw error;
    });
    if (!file) return state;
    if (!file.isFile() || file.isSymbolicLink() || file.size > 1024 * 1024) throw new Error("登录二维码文件无效");
    const bytes = await readFile(path);
    if (bytes.length < 8 || !bytes.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))) {
      throw new Error("登录二维码不是有效的 PNG 图片");
    }
    if (generation !== this.generation) return { ...this.current };
    return { ...state, qrDataUrl: `data:image/png;base64,${bytes.toString("base64")}` };
  }

  async start(): Promise<ManagedQqStatus> {
    return this.begin(false);
  }

  async refresh(): Promise<ManagedQqStatus> {
    await this.stop();
    return this.begin(true);
  }

  private async begin(forceQr: boolean): Promise<ManagedQqStatus> {
    if (this.controller) return this.status();
    const controller = new AbortController();
    const generation = ++this.generation;
    this.controller = controller;
    this.current = { phase: "preparing", message: "正在准备独立的 QQ 扫码运行环境" };
    const task = this.launch(controller.signal, generation, forceQr).catch(error => {
      if (generation !== this.generation || controller.signal.aborted) return;
      this.controller = undefined;
      this.endpoint = null;
      this.qrCreatedAt = 0;
      this.current = { phase: "error", message: error instanceof Error ? error.message : "扫码运行时启动失败" };
    }).finally(() => {
      if (this.launchTask === task) this.launchTask = undefined;
    });
    this.launchTask = task;
    return this.status();
  }

  async stop(): Promise<void> {
    this.generation++;
    this.controller?.abort();
    this.controller = undefined;
    clearTimeout(this.probeTimer);
    clearTimeout(this.startupTimer);
    this.probeSocket?.close();
    this.probeSocket = undefined;
    const child = this.child;
    this.child = undefined;
    this.endpoint = null;
    this.qrCreatedAt = 0;
    this.current = { phase: "idle" };
    if (child) {
      child.kill();
      await child.exited;
    }
    await this.launchTask;
    await rm(join(this.dataDirectory, "session", "cache", "qrcode.png"), { force: true });
  }

  private async launch(signal: AbortSignal, generation: number, forceQr: boolean): Promise<void> {
    const installation = await prepareQqRuntime(this.dataDirectory, signal, message => {
      if (generation === this.generation) this.current = { phase: "preparing", message };
    });
    signal.throwIfAborted();
    const sessionDirectory = join(this.dataDirectory, "session");
    const configDirectory = join(sessionDirectory, "config");
    const accountDirectory = join(this.dataDirectory, "qqData");
    const temporaryDirectory = join(this.dataDirectory, "temporary");
    for (const path of [sessionDirectory, configDirectory, accountDirectory, temporaryDirectory, join(sessionDirectory, "cache")]) {
      await mkdir(path, { recursive: true });
      if ((await lstat(path)).isSymbolicLink()) throw new Error("扫码运行目录不能是符号链接");
    }
    await rm(join(sessionDirectory, "cache", "qrcode.png"), { force: true });
    const port = await availablePort();
    const accessToken = randomBytes(32).toString("hex");
    const config = JSON.stringify({ network: {
      httpServers: [], httpSseServers: [], httpClients: [], websocketClients: [], plugins: [],
      websocketServers: [{ name: "coda", enable: true, host: "127.0.0.1", port, token: accessToken,
        messagePostFormat: "array", reportSelfMessage: true, enableForcePushEvent: true, debug: false, heartInterval: 30000 }],
    } });
    const configs = (await readdir(configDirectory)).filter(name => /^onebot11_\d+\.json$/.test(name));
    for (const name of ["onebot11.json", ...configs]) await writeAtomic(join(configDirectory, name), config);
    await writeAtomic(join(configDirectory, "webui.json"), JSON.stringify({ disableWebUI: true, host: "127.0.0.1", token: randomBytes(32).toString("hex") }));
    let account = "";
    if (!forceQr) {
      const saved = await readFile(join(this.dataDirectory, "account.json"), "utf8").catch((error: NodeJS.ErrnoException) => {
        if (error.code === "ENOENT") return "";
        throw error;
      });
      if (saved) {
        const value: unknown = JSON.parse(saved);
        if (value && typeof value === "object" && "uin" in value && typeof value.uin === "string" && /^\d{5,20}$/.test(value.uin)) account = value.uin;
      }
    }
    const env = { ...process.env };
    for (const key of Object.keys(env)) if (/^NAPCAT_|^NODE_OPTIONS$|^NODE_PATH$|^ELECTRON_RUN_AS_NODE$/i.test(key)) delete env[key];
    Object.assign(env, {
      NAPCAT_WORKDIR: sessionDirectory,
      NAPCAT_QQ_DATA_DIR: accountDirectory,
      NAPCAT_DISABLE_PIPE: "1",
      NAPCAT_DISABLE_MULTI_PROCESS: "1",
      TEMP: temporaryDirectory,
      TMP: temporaryDirectory,
    });
    signal.throwIfAborted();
    this.endpoint = { wsUrl: `ws://127.0.0.1:${port}`, accessToken };
    this.current = { phase: "starting", message: "正在启动 QQ 登录服务" };
    const child = Bun.spawn([installation.executable, installation.entry, ...(account ? ["-q", account] : [])], {
      cwd: installation.directory, env, stdin: "ignore", stdout: "pipe", stderr: "pipe", windowsHide: true,
    });
    this.child = child;
    const consume = async (stream: ReadableStream<Uint8Array>) => {
      const decoder = new TextDecoder();
      const reader = stream.getReader();
      let pending = "";
      try {
        while (generation === this.generation) {
          const { done, value } = await reader.read();
          if (done) break;
          pending += decoder.decode(value, { stream: true });
          const lines = pending.split(/\r?\n/);
          pending = lines.pop()?.slice(-65536) ?? "";
          for (const line of lines) this.handleLine(line, generation);
        }
      } finally { reader.releaseLock(); }
    };
    void Promise.all([consume(child.stdout), consume(child.stderr)]).catch(() => {});
    void child.exited.then(code => {
      if (generation !== this.generation) return;
      clearTimeout(this.probeTimer);
      clearTimeout(this.startupTimer);
      this.child = undefined;
      this.endpoint = null;
      this.controller = undefined;
      this.qrCreatedAt = 0;
      this.current = { phase: "error", message: `QQ 扫码运行时已退出（退出码 ${code}），请重新连接` };
    });
    this.startupTimer = setTimeout(() => {
      if (generation !== this.generation || !["starting", "connecting"].includes(this.current.phase)) return;
      void this.stop().then(() => {
        if (this.generation === generation + 1) this.current = { phase: "error", message: "QQ 登录服务启动超时，请检查网络连接后重试" };
      }).catch(() => {});
    }, 120000);
    this.scheduleProbe(generation);
  }

  private handleLine(rawLine: string, generation: number): void {
    if (generation !== this.generation) return;
    const line = rawLine.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "");
    if (line.includes("二维码已保存到")) {
      this.qrCreatedAt = Date.now();
      this.current = { phase: "waitingScan", message: "请使用手机 QQ 扫码登录" };
    } else if (line.includes("二维码已被扫描")) {
      this.current = { phase: "waitingConfirm", message: "已扫码，请在手机 QQ 上确认登录" };
    } else if (/二维码.*过期/.test(line)) {
      this.qrCreatedAt = 0;
      this.current = { phase: "expired", message: "二维码已过期，正在等待新的二维码" };
    } else if (line.includes("Login Error") || line.includes("无法重复登录")) {
      this.qrCreatedAt = 0;
      this.current = { phase: "error", message: "QQ 登录失败，请刷新二维码后重试" };
    } else if (line.includes("WebSocket服务:") || line.includes("登录服务重连完成")) {
      this.current = { phase: "connecting", message: "正在验证 QQ WebSocket 连接" };
      this.qrCreatedAt = 0;
    }
  }

  private scheduleProbe(generation: number): void {
    this.probeTimer = setTimeout(async () => {
      if (generation !== this.generation || !this.child || !this.endpoint) return;
      const account = await this.probeLogin(this.endpoint).catch(() => null);
      if (generation !== this.generation) return;
      if (account) {
        this.current = { phase: "ready", message: "QQ 已登录，WebSocket 连接已验证" };
        this.qrCreatedAt = 0;
        clearTimeout(this.startupTimer);
        if (account !== this.lastAccount) {
          try {
            await writeAtomic(join(this.dataDirectory, "account.json"), JSON.stringify({ uin: account }));
            this.lastAccount = account;
          } catch {
            if (generation === this.generation) this.current = { phase: "ready", message: "QQ 已连接，但未能保存自动登录账号" };
          }
        }
      } else if (this.current.phase === "ready") {
        this.current = { phase: "connecting", message: "QQ 连接已中断，正在等待协议端恢复" };
      }
      if (generation === this.generation) this.scheduleProbe(generation);
    }, this.current.phase === "ready" ? 10000 : 1500);
  }

  private probeLogin(connection: RuntimeConnection): Promise<string | null> {
    return new Promise(resolveProbe => {
      let account = "";
      let online = false;
      let ended = false;
      const socket = new WebSocket(connection.wsUrl, { headers: { Authorization: `Bearer ${connection.accessToken}` } } as unknown as string);
      this.probeSocket = socket;
      const finish = (value: string | null) => {
        if (ended) return;
        ended = true;
        clearTimeout(timer);
        socket.close();
        if (this.probeSocket === socket) this.probeSocket = undefined;
        resolveProbe(value);
      };
      const timer = setTimeout(() => finish(null), 2500);
      socket.addEventListener("open", () => {
        socket.send(JSON.stringify({ action: "get_login_info", params: {}, echo: "login" }));
        socket.send(JSON.stringify({ action: "get_status", params: {}, echo: "status" }));
      });
      socket.addEventListener("message", event => {
        try {
          const frame = JSON.parse(String(event.data)) as { echo?: string; retcode?: number; status?: string; data?: { user_id?: string | number; online?: boolean; good?: boolean } };
          if (frame.retcode !== 0 || frame.status !== "ok") return;
          if (frame.echo === "login" && /^\d{5,20}$/.test(String(frame.data?.user_id ?? ""))) account = String(frame.data!.user_id);
          if (frame.echo === "status") online = frame.data?.online === true && frame.data.good !== false;
          if (account && online) finish(account);
        } catch {}
      });
      socket.addEventListener("error", () => finish(null));
      socket.addEventListener("close", () => finish(null));
    });
  }
}

export function getManagedQqRuntime(dataDirectory: string): ManagedQqRuntime {
  const root = resolve(dataDirectory);
  let runtime = runtimes.get(root);
  if (!runtime) {
    runtime = new ManagedQqRuntime(root);
    runtimes.set(root, runtime);
  }
  return runtime;
}
