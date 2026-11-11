import { mkdir, realpath } from "@coda/file";
import { resolve } from "node:path";

const serverPort = Number(process.env.CODA_SERVER_PORT || 3000);
const baseOrigin = `http://127.0.0.1:${serverPort}`;
const headers = {
  Origin: baseOrigin,
  "Content-Type": "application/json",
  "x-coda-mobile-link": "1",
  "x-coda-workspace": "1",
};

type MobileStatus = {
  enabled: boolean;
  port: number;
  addresses: string[];
  publicUrl: string;
  fingerprint?: string;
  shortFingerprint?: string;
  directories: string[];
};

async function request<T>(method: "GET" | "POST" | "PUT", path: string, body?: unknown): Promise<T> {
  const response = await fetch(`${baseOrigin}${path}`, {
    method,
    headers,
    ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
  });
  const payload = (await response.json().catch(() => null)) as { code?: number; data?: T; message?: string } | null;
  if (!response.ok || !payload || payload.code !== 200) {
    throw new Error(payload?.message || `请求 ${path} 失败（HTTP ${response.status}）`);
  }
  return payload.data as T;
}

const dataDirectory = process.env.CODA_DATA_DIR ?? resolve(import.meta.dirname, "../../data");
const defaultWorkspace = resolve(dataDirectory, "workspaces");
await mkdir(defaultWorkspace, { recursive: true });
const workspacePath = await realpath(defaultWorkspace);

let status = await request<MobileStatus>("GET", "/api/mobileLink/status");
const argSource = process.argv[2]?.trim() ?? "";
const isHttpsArg = argSource.startsWith("https://");
const nextPublicUrl = isHttpsArg ? new URL(argSource).origin : status.publicUrl;
const nextDirectories = [...new Set([...status.directories, workspacePath])];

if (!status.enabled || nextPublicUrl !== status.publicUrl || nextDirectories.length !== status.directories.length) {
  status = await request<MobileStatus>("PUT", "/api/mobileLink/config", {
    enabled: true,
    port: status.port || Number(process.env.CODA_MOBILE_LINK_PORT || 43123),
    publicUrl: nextPublicUrl,
    directories: nextDirectories,
  });
}

const source = (argSource ? new URL(argSource).origin : "") || status.publicUrl || status.addresses[0];
if (!source) {
  throw new Error("未检测到可用的局域网或公网共享地址，请通过 CODA_HOST_ADDRESS 或 CODA_MOBILE_LINK_PUBLIC_URL 指定地址后重试。");
}

const pairing = await request<{
  url: string;
  manualCode: string;
  qrCode: string;
  fingerprint?: string;
  shortFingerprint?: string;
}>("POST", "/api/mobileLink/pairing", { url: source });
console.log("========================================");
console.log("Coda Bot 远程连接配对信息");
console.log(`连接地址: ${pairing.url}`);
console.log(`12 位配对码: ${pairing.manualCode}`);
if (pairing.shortFingerprint) console.log(`证书核对码: ${pairing.shortFingerprint}`);
if (pairing.fingerprint) console.log(`证书 SHA-256 指纹: ${pairing.fingerprint}`);
console.log(`二维码载荷: ${pairing.qrCode}`);
console.log("========================================");
console.log("在 Coda Bot 客户端打开「设置 → 设备互联 → 连接到其他设备」，填入上述连接地址与 12 位配对码并核对证书指纹即可连接。");
