import { execFileSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { dirname, resolve } from "node:path";
import { mkdirSync, readFileSync, writeAtomicSync } from "@coda/file";
import conf from "@/utils/conf";

const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
let cachedHardwareDeviceId: string | undefined;
const fallbackDeviceIds = new Map<string, string>();

export function isValidDeviceUuid(value: unknown): value is string {
  return typeof value === "string" && uuidPattern.test(value.trim());
}

export function deriveDeterministicDeviceUuid(seed: string): string {
  const bytes = Uint8Array.from(createHash("sha256").update("codaDeviceUniqueId:v2:").update(seed).digest().subarray(0, 16));
  bytes[6] = (bytes[6]! & 0x0f) | 0x50;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = Buffer.from(bytes).toString("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

function readPlatformUniqueSeed(): string | undefined {
  const envSeed = (process.env.CODA_DEVICE_UNIQUE_ID ?? "").trim();
  if (envSeed) return `env:${envSeed}`;

  if (process.platform === "darwin") {
    try {
      const out = execFileSync("/usr/sbin/ioreg", ["-rd1", "-c", "IOPlatformExpertDevice"], {
        encoding: "utf8",
        timeout: 3000,
        stdio: ["ignore", "pipe", "ignore"],
      });
      const match = /"IOPlatformUUID"\s*=\s*"([^"]+)"/i.exec(out);
      const id = match?.[1]?.trim().toLowerCase();
      if (id && id.length >= 8) return `darwin:${id}`;
    } catch {
      // 读取失败时走数据目录持久化兜底
    }
    return undefined;
  }

  if (process.platform === "win32") {
    try {
      const out = execFileSync("reg.exe", ["query", "HKLM\\SOFTWARE\\Microsoft\\Cryptography", "/v", "MachineGuid"], {
        encoding: "utf8",
        timeout: 3000,
        windowsHide: true,
        stdio: ["ignore", "pipe", "ignore"],
      });
      const match = /MachineGuid\s+REG_SZ\s+([^\r\n\s]+)/i.exec(out);
      const id = match?.[1]?.trim().toLowerCase();
      if (id && id.length >= 8) return `win32:${id}`;
    } catch {
      // 读取失败时走数据目录持久化兜底
    }
    return undefined;
  }

  if (process.platform === "linux") {
    for (const candidatePath of ["/etc/machine-id", "/var/lib/dbus/machine-id"]) {
      try {
        const raw = readFileSync(candidatePath, "utf8").split(/\r?\n/)[0]?.trim().toLowerCase() ?? "";
        if (raw.length >= 16 && !/^0+$/.test(raw)) return `linux:${raw}`;
      } catch {
        // 继续尝试下一个候选路径
      }
    }
  }

  return undefined;
}

export function getUniqueDeviceId(fallbackDirectory?: string): string {
  if (cachedHardwareDeviceId) return cachedHardwareDeviceId;
  const seed = readPlatformUniqueSeed();
  if (seed) {
    cachedHardwareDeviceId = deriveDeterministicDeviceUuid(seed);
    return cachedHardwareDeviceId;
  }

  const baseDir = resolve(fallbackDirectory ?? dirname(conf.path));
  const existing = fallbackDeviceIds.get(baseDir);
  if (existing) return existing;

  const fallbackFile = resolve(baseDir, "deviceUniqueId");
  try {
    const saved = readFileSync(fallbackFile, "utf8").trim();
    if (saved.length >= 16) {
      const derived = deriveDeterministicDeviceUuid(`fallback:${saved}`);
      fallbackDeviceIds.set(baseDir, derived);
      return derived;
    }
  } catch {
    // 首次创建持久化标识
  }

  const generatedSeed = randomUUID();
  try {
    mkdirSync(baseDir, { recursive: true });
    writeAtomicSync(fallbackFile, generatedSeed, { mode: 0o600 });
  } catch {
    // 目录只读时仍在当前进程内保持一致
  }
  const derived = deriveDeterministicDeviceUuid(`fallback:${generatedSeed}`);
  fallbackDeviceIds.set(baseDir, derived);
  return derived;
}
