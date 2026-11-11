import { createDecipheriv, randomBytes } from "node:crypto";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { mkdir, readFile, writeAtomic } from "@coda/file";
import type { StoredOfficialCredentials } from "./officialTypes";

const bindHost = "https://q.qq.com";
const tokenEndpoint = "https://bots.qq.com/app/getAppAccessToken";
const credentialsFileName = "credentials.json";

const ecCodewordsL = [0, 7, 10, 15, 20, 26, 18, 20, 24, 30, 18];
const numBlocksL = [0, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4];
const totalCodewords = [0, 26, 44, 70, 100, 134, 172, 196, 242, 292, 346];
const alignmentPositions = [[], [], [6, 18], [6, 22], [6, 26], [6, 30], [6, 34], [6, 22, 38], [6, 24, 42], [6, 26, 46], [6, 28, 50]];
const formatCoords: [number, number][] = [
  [8, 0], [8, 1], [8, 2], [8, 3], [8, 4], [8, 5], [8, 7], [8, 8],
  [7, 8], [5, 8], [4, 8], [3, 8], [2, 8], [1, 8], [0, 8],
];

const gfExp = new Uint8Array(512);
const gfLog = new Uint8Array(256);
let gfVal = 1;
for (let i = 0; i < 255; i++) {
  gfExp[i] = gfVal;
  gfLog[gfVal] = i;
  gfVal = (gfVal << 1) ^ (gfVal & 0x80 ? 0x11d : 0);
}
for (let i = 255; i < 512; i++) gfExp[i] = gfExp[i - 255]!;
const gfMul = (a: number, b: number) => (a === 0 || b === 0 ? 0 : gfExp[gfLog[a]! + gfLog[b]!]!);

function encodeQrMatrix(text: string): Uint8Array[] {
  const data = new TextEncoder().encode(text);
  let version = 1;
  while (version <= 10) {
    const dataCap = totalCodewords[version]! - ecCodewordsL[version]! * numBlocksL[version]!;
    const lenBits = version <= 9 ? 8 : 16;
    if (4 + lenBits + data.length * 8 <= dataCap * 8) break;
    version++;
  }
  if (version > 10) {
    throw new Error("二维码内容超出最大容量限制");
  }
  const numBlocks = numBlocksL[version]!;
  const ecPerBlock = ecCodewordsL[version]!;
  const totalCw = totalCodewords[version]!;
  const totalDataCw = totalCw - ecPerBlock * numBlocks;

  const bits: number[] = [];
  const pushBits = (val: number, len: number) => {
    for (let i = len - 1; i >= 0; i--) bits.push((val >>> i) & 1);
  };
  pushBits(0b0100, 4);
  pushBits(data.slice(0, totalDataCw - 2).length, version <= 9 ? 8 : 16);
  for (const byte of data.slice(0, totalDataCw - 2)) pushBits(byte, 8);
  pushBits(0, Math.min(4, totalDataCw * 8 - bits.length));
  while (bits.length % 8 !== 0) bits.push(0);

  const codewords: number[] = [];
  for (let i = 0; i < bits.length; i += 8) {
    let byte = 0;
    for (let j = 0; j < 8; j++) byte = (byte << 1) | bits[i + j]!;
    codewords.push(byte);
  }
  let padByte = 0xec;
  while (codewords.length < totalDataCw) {
    codewords.push(padByte);
    padByte ^= 0xec ^ 0x11;
  }

  let generator = [1];
  for (let i = 0; i < ecPerBlock; i++) {
    const next = new Array<number>(generator.length + 1).fill(0);
    for (let j = 0; j < generator.length; j++) {
      next[j]! ^= generator[j]!;
      next[j + 1]! ^= gfMul(generator[j]!, gfExp[i]!);
    }
    generator = next;
  }

  const blocks: number[][] = [];
  const ecBlocks: Uint8Array[] = [];
  const shortLen = Math.floor(totalDataCw / numBlocks);
  const numShort = numBlocks - (totalDataCw % numBlocks);
  let offset = 0;
  for (let b = 0; b < numBlocks; b++) {
    const len = shortLen + (b < numShort ? 0 : 1);
    const block = codewords.slice(offset, offset + len);
    offset += len;
    blocks.push(block);
    const rem = new Uint8Array(ecPerBlock);
    for (const cw of block) {
      const factor = cw ^ rem[0]!;
      rem.copyWithin(0, 1);
      rem[ecPerBlock - 1] = 0;
      for (let j = 0; j < ecPerBlock; j++) rem[j]! ^= gfMul(generator[j + 1]!, factor);
    }
    ecBlocks.push(rem);
  }

  const finalCw: number[] = [];
  for (let i = 0; i <= shortLen; i++) {
    for (let b = 0; b < numBlocks; b++) if (i < blocks[b]!.length) finalCw.push(blocks[b]![i]!);
  }
  for (let i = 0; i < ecPerBlock; i++) {
    for (let b = 0; b < numBlocks; b++) finalCw.push(ecBlocks[b]![i]!);
  }

  const matrixSize = version * 4 + 17;
  const grid = Array.from({ length: matrixSize }, () => new Uint8Array(matrixSize));
  const isFunction = Array.from({ length: matrixSize }, () => new Uint8Array(matrixSize));
  const setModule = (r: number, c: number, val: boolean | number) => {
    grid[r]![c] = val ? 1 : 0;
    isFunction[r]![c] = 1;
  };

  const drawFinder = (r: number, c: number) => {
    for (let dy = -1; dy <= 7; dy++) {
      for (let dx = -1; dx <= 7; dx++) {
        const y = r + dy;
        const x = c + dx;
        if (y >= 0 && y < matrixSize && x >= 0 && x < matrixSize) {
          const inOuter = dy >= 0 && dy <= 6 && dx >= 0 && dx <= 6 && (dy === 0 || dy === 6 || dx === 0 || dx === 6);
          const inInner = dy >= 2 && dy <= 4 && dx >= 2 && dx <= 4;
          setModule(y, x, inOuter || inInner);
        }
      }
    }
  };
  drawFinder(0, 0);
  drawFinder(0, matrixSize - 7);
  drawFinder(matrixSize - 7, 0);
  for (let i = 8; i < matrixSize - 8; i++) {
    setModule(6, i, i % 2 === 0);
    setModule(i, 6, i % 2 === 0);
  }

  const align = alignmentPositions[version]!;
  for (const r of align) {
    for (const c of align) {
      if ((r === 6 && c === 6) || (r === 6 && c === matrixSize - 7) || (r === matrixSize - 7 && c === 6)) continue;
      for (let dy = -2; dy <= 2; dy++) {
        for (let dx = -2; dx <= 2; dx++) setModule(r + dy, c + dx, Math.max(Math.abs(dy), Math.abs(dx)) !== 1);
      }
    }
  }
  for (let i = 0; i < 9; i++) {
    if (i !== 6) {
      isFunction[8]![i] = 1;
      isFunction[i]![8] = 1;
    }
  }
  for (let i = 0; i < 8; i++) {
    isFunction[8]![matrixSize - 1 - i] = 1;
    isFunction[matrixSize - 1 - i]![8] = 1;
  }
  setModule(matrixSize - 8, 8, 1);
  if (version >= 7) {
    let rem = version;
    for (let i = 0; i < 12; i++) rem = (rem << 1) ^ ((rem >>> 11) * 0x1f25);
    const vBits = (version << 12) | rem;
    for (let i = 0; i < 18; i++) {
      const bit = (vBits >>> i) & 1;
      const a = matrixSize - 11 + (i % 3);
      const b = Math.floor(i / 3);
      setModule(a, b, bit);
      setModule(b, a, bit);
    }
  }

  let bitIdx = 0;
  for (let right = matrixSize - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    for (let vert = 0; vert < matrixSize; vert++) {
      for (let j = 0; j < 2; j++) {
        const c = right - j;
        const upward = ((right + 1) & 2) === 0;
        const r = upward ? matrixSize - 1 - vert : vert;
        if (!isFunction[r]![c]) {
          const bit = bitIdx < finalCw.length * 8 ? (finalCw[bitIdx >>> 3]! >>> (7 - (bitIdx & 7))) & 1 : 0;
          bitIdx++;
          grid[r]![c] = bit ^ ((r + c) % 2 === 0 ? 1 : 0);
        }
      }
    }
  }

  const dataBits = 0b01000;
  let rem = dataBits;
  for (let i = 0; i < 10; i++) rem = (rem << 1) ^ ((rem >>> 9) * 0x537);
  const fmt = ((dataBits << 10) | rem) ^ 0x5412;
  for (let i = 0; i < 15; i++) {
    const bit = (fmt >>> i) & 1;
    const coord = formatCoords[i]!;
    grid[coord[0]]![coord[1]] = bit;
    if (i < 8) grid[8]![matrixSize - 1 - i] = bit;
    else grid[matrixSize - 15 + i]![8] = bit;
  }
  return grid;
}

export function renderQrSvgDataUrl(text: string): string {
  const rows = encodeQrMatrix(text);
  const pad = 2;
  const viewSize = rows.length + pad * 2;
  let d = "";
  for (let r = 0; r < rows.length; r++) {
    const row = rows[r]!;
    let c = 0;
    while (c < row.length) {
      if (!row[c]) {
        c++;
        continue;
      }
      let len = 1;
      while (c + len < row.length && row[c + len]) len++;
      d += `M${c + pad},${r + pad}h${len}v1h-${len}z`;
      c += len;
    }
  }
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${viewSize} ${viewSize}" width="200" height="200"><rect width="100%" height="100%" fill="#FFFFFF"/><path d="${d}" fill="#18181B"/></svg>`;
  return `data:image/svg+xml;encodeURIComponent` in globalThis
    ? `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`
    : `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

function decryptBindSecret(encryptedBase64: string, keyBase64: string): string {
  const key = Buffer.from(keyBase64, "base64");
  const payload = Buffer.from(encryptedBase64, "base64");
  if (payload.length < 29) throw new Error("授权返回的加密密钥格式无效");
  const iv = payload.subarray(0, 12);
  const authTag = payload.subarray(payload.length - 16);
  const ciphertext = payload.subarray(12, payload.length - 16);
  const decipher = createDecipheriv("aes-256-gcm", key, iv);
  decipher.setAuthTag(authTag);
  return Buffer.concat([decipher.update(ciphertext), decipher.final()]).toString("utf8");
}

export type QrPollOutcome =
  | { phase: "idle" }
  | { phase: "waitingScan"; qrDataUrl: string; authUrl: string }
  | { phase: "expired"; message: string }
  | { phase: "completed"; appId: string; appSecret: string; ownerOpenid?: string };

export class OfficialQrAuthSession {
  private taskId = "";
  private key = "";
  private authUrl = "";
  private qrDataUrl = "";
  private createdAt = 0;
  private inFlightPoll: Promise<QrPollOutcome> | null = null;
  private sessionSeq = 0;
  private sessionController = new AbortController();

  async start(signal?: AbortSignal): Promise<{ qrDataUrl: string; authUrl: string }> {
    signal?.throwIfAborted();
    this.stop();
    const seq = this.sessionSeq;
    const sessionSignal = this.sessionController.signal;
    const activeSignal = signal
      ? AbortSignal.any([signal, sessionSignal, AbortSignal.timeout(10_000)])
      : AbortSignal.any([sessionSignal, AbortSignal.timeout(10_000)]);
    const key = randomBytes(32).toString("base64");
    const response = await fetch(`${bindHost}/lite/create_bind_task`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Accept: "application/json" },
      body: JSON.stringify({ key }),
      signal: activeSignal,
    });
    if (!response.ok) {
      throw new Error(`创建 QQ 官方机器人扫码授权任务失败（HTTP ${response.status}），可改用填写 AppID + AppSecret 连接`);
    }
    const body = (await response.json()) as { retcode?: number; msg?: string; data?: { task_id?: string } };
    activeSignal.throwIfAborted();
    if (seq !== this.sessionSeq) {
      throw new Error("扫码授权任务已取消或已刷新");
    }
    if (body.retcode !== 0 || !body.data?.task_id) {
      throw new Error(`创建扫码授权任务失败：${body.msg || "未返回 task_id"}，可改用填写 AppID + AppSecret 连接`);
    }
    this.taskId = body.data.task_id;
    this.key = key;
    this.authUrl = `${bindHost}/qqbot/openclaw/connect.html?task_id=${encodeURIComponent(this.taskId)}&source=coda&_wv=2`;
    this.qrDataUrl = renderQrSvgDataUrl(this.authUrl);
    this.createdAt = Date.now();
    this.inFlightPoll = null;
    return { qrDataUrl: this.qrDataUrl, authUrl: this.authUrl };
  }

  stop(): void {
    this.sessionSeq += 1;
    this.sessionController.abort(new Error("扫码授权任务已停止"));
    this.sessionController = new AbortController();
    this.taskId = "";
    this.key = "";
    this.authUrl = "";
    this.qrDataUrl = "";
    this.createdAt = 0;
    this.inFlightPoll = null;
  }

  hasActiveTask(): boolean {
    return Boolean(this.taskId && this.key);
  }

  async poll(signal?: AbortSignal): Promise<QrPollOutcome> {
    signal?.throwIfAborted();
    if (!this.inFlightPoll) {
      const sessionSignal = this.sessionController.signal;
      const task = this.pollOnce(sessionSignal).finally(() => {
        if (this.inFlightPoll === task) this.inFlightPoll = null;
      });
      this.inFlightPoll = task;
    }
    const currentTask = this.inFlightPoll;
    if (!signal) return currentTask;
    const outcome = await Promise.race([
      currentTask,
      new Promise<never>((_, reject) => {
        if (signal.aborted) {
          reject(signal.reason instanceof Error ? signal.reason : new Error("操作已取消"));
          return;
        }
        signal.addEventListener("abort", () => {
          reject(signal.reason instanceof Error ? signal.reason : new Error("操作已取消"));
        }, { once: true });
      }),
    ]);
    signal.throwIfAborted();
    return outcome;
  }

  private async pollOnce(sessionSignal: AbortSignal): Promise<QrPollOutcome> {
    if (!this.taskId || !this.key || sessionSignal.aborted) return { phase: "idle" };
    if (Date.now() - this.createdAt > 5 * 60_000) {
      this.stop();
      return { phase: "expired", message: "二维码已过期，请点击刷新二维码" };
    }
    const seq = this.sessionSeq;
    const currentTaskId = this.taskId;
    const currentKey = this.key;
    const currentQr = this.qrDataUrl;
    const currentUrl = this.authUrl;

    const response = await fetch(`${bindHost}/lite/poll_bind_result`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Accept: "application/json" },
      body: JSON.stringify({ task_id: currentTaskId }),
      signal: AbortSignal.any([sessionSignal, AbortSignal.timeout(10_000)]),
    });
    sessionSignal.throwIfAborted();
    if (seq !== this.sessionSeq || currentTaskId !== this.taskId) {
      return { phase: "idle" };
    }
    if (!response.ok) {
      return { phase: "waitingScan", qrDataUrl: currentQr, authUrl: currentUrl };
    }
    const body = (await response.json()) as {
      retcode?: number;
      msg?: string;
      data?: {
        status?: number;
        bot_appid?: string | number;
        bot_encrypt_secret?: string;
        user_openid?: string;
      };
    };
    sessionSignal.throwIfAborted();
    if (seq !== this.sessionSeq || currentTaskId !== this.taskId) {
      return { phase: "idle" };
    }
    if (body.retcode !== 0) {
      return { phase: "waitingScan", qrDataUrl: currentQr, authUrl: currentUrl };
    }
    const status = body.data?.status ?? 0;
    if (status === 3) {
      this.stop();
      return { phase: "expired", message: "二维码已过期，请刷新二维码重新扫描" };
    }
    if (status === 2) {
      const appId = String(body.data?.bot_appid ?? "").trim();
      const encrypted = String(body.data?.bot_encrypt_secret ?? "").trim();
      if (!appId || !encrypted) {
        throw new Error("扫码授权已完成，但未返回完整的机器人 AppID 或密钥");
      }
      const appSecret = decryptBindSecret(encrypted, currentKey).trim();
      const ownerOpenid = body.data?.user_openid ? String(body.data.user_openid).trim() : undefined;
      this.stop();
      return { phase: "completed", appId, appSecret, ownerOpenid };
    }
    return { phase: "waitingScan", qrDataUrl: currentQr, authUrl: currentUrl };
  }
}

function fallbackCredentialsDirectory(): string {
  const botHome = resolve(process.env.CODA_BOT_HOME ?? resolve(homedir(), ".coda"));
  return join(botHome, ".agent", "qqOfficial");
}

async function readCredentialsFrom(directory?: string): Promise<StoredOfficialCredentials | null> {
  if (!directory) return null;
  try {
    const raw = await readFile(join(directory, credentialsFileName), "utf8");
    const parsed = JSON.parse(raw) as Partial<StoredOfficialCredentials>;
    if (typeof parsed.appId === "string" && parsed.appId.trim() && typeof parsed.appSecret === "string" && parsed.appSecret.trim()) {
      return {
        appId: parsed.appId.trim(),
        appSecret: parsed.appSecret.trim(),
        ...(typeof parsed.ownerOpenid === "string" && parsed.ownerOpenid.trim() ? { ownerOpenid: parsed.ownerOpenid.trim() } : {}),
        updatedAt: typeof parsed.updatedAt === "number" ? parsed.updatedAt : Date.now(),
      };
    }
    return null;
  } catch {
    return null;
  }
}

async function writeCredentialsTo(directory: string | undefined, record: StoredOfficialCredentials): Promise<void> {
  if (!directory) return;
  try {
    await mkdir(directory, { recursive: true });
    await writeAtomic(join(directory, credentialsFileName), JSON.stringify(record, null, 2), { mode: 0o600 });
  } catch {}
}

export async function loadStoredCredentials(dataDirectory?: string): Promise<StoredOfficialCredentials | null> {
  const fallbackDir = fallbackCredentialsDirectory();
  const [primary, fallback] = await Promise.all([
    readCredentialsFrom(dataDirectory),
    readCredentialsFrom(fallbackDir),
  ]);
  if (primary && fallback) {
    if (fallback.updatedAt > primary.updatedAt) {
      await writeCredentialsTo(dataDirectory, fallback);
      return fallback;
    }
    if (primary.updatedAt > fallback.updatedAt) {
      await writeCredentialsTo(fallbackDir, primary);
    }
    return primary;
  }
  if (primary) {
    await writeCredentialsTo(fallbackDir, primary);
    return primary;
  }
  if (fallback) {
    await writeCredentialsTo(dataDirectory, fallback);
    return fallback;
  }
  return null;
}

export async function saveStoredCredentials(
  dataDirectory: string | undefined,
  credentials: { appId: string; appSecret: string; ownerOpenid?: string },
): Promise<void> {
  const record: StoredOfficialCredentials = {
    appId: credentials.appId.trim(),
    appSecret: credentials.appSecret.trim(),
    ...(credentials.ownerOpenid?.trim() ? { ownerOpenid: credentials.ownerOpenid.trim() } : {}),
    updatedAt: Date.now(),
  };
  await Promise.all([
    writeCredentialsTo(dataDirectory, record),
    writeCredentialsTo(fallbackCredentialsDirectory(), record),
  ]);
}

export async function fetchOfficialAccessToken(
  appId: string,
  appSecret: string,
  signal?: AbortSignal,
): Promise<{ accessToken: string; expiresInSeconds: number }> {
  const cleanAppId = appId.trim();
  const cleanSecret = appSecret.trim();
  if (!cleanAppId || !cleanSecret) {
    throw new Error("缺少 QQ 官方机器人的 AppID 或 AppSecret，请先扫码授权或手动填写");
  }
  const response = await fetch(tokenEndpoint, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify({ appId: cleanAppId, clientSecret: cleanSecret }),
    signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(12_000)]) : AbortSignal.timeout(12_000),
  });
  if (!response.ok) {
    throw new Error(`获取 QQ 官方机器人 AccessToken 失败（HTTP ${response.status}）`);
  }
  const body = (await response.json()) as {
    access_token?: string;
    expires_in?: number | string;
    code?: number;
    message?: string;
  };
  if (!body.access_token) {
    const detail = body.message ? `${body.message}${body.code ? ` (code=${body.code})` : ""}` : "AppID 或 AppSecret 无效";
    throw new Error(`QQ 官方机器人鉴权失败：${detail}`);
  }
  const expiresIn = Math.max(60, Number(body.expires_in) || 7200);
  return { accessToken: body.access_token, expiresInSeconds: expiresIn };
}
