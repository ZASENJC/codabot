import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";

const base32Alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

export function encodeBase32(bytes: Uint8Array): string {
  let bits = 0;
  let value = 0;
  let output = "";
  for (const byte of bytes) {
    value = (value << 8) | byte;
    bits += 8;
    while (bits >= 5) {
      output += base32Alphabet[(value >>> (bits - 5)) & 31];
      bits -= 5;
    }
  }
  if (bits > 0) {
    output += base32Alphabet[(value << (5 - bits)) & 31];
  }
  return output;
}

export function decodeBase32(encoded: string): Buffer {
  const cleaned = encoded.toUpperCase().replace(/=+$/g, "").replace(/\s+/g, "");
  let bits = 0;
  let value = 0;
  const bytes: number[] = [];
  for (const char of cleaned) {
    const index = base32Alphabet.indexOf(char);
    if (index === -1) throw Object.assign(new Error("TOTP 密钥编码无效"), { status: 400 });
    value = (value << 5) | index;
    bits += 5;
    if (bits >= 8) {
      bytes.push((value >>> (bits - 8)) & 0xff);
      bits -= 8;
    }
  }
  return Buffer.from(bytes);
}

export function generateTotpSecret(): string {
  return encodeBase32(randomBytes(20));
}

export function computeHotp(secretBase32: string, counter: bigint): string {
  const key = decodeBase32(secretBase32);
  const buffer = Buffer.alloc(8);
  buffer.writeBigUInt64BE(counter, 0);
  const digest = createHmac("sha1", key).update(buffer).digest();
  const offset = digest[digest.length - 1]! & 0x0f;
  const binary =
    ((digest[offset]! & 0x7f) << 24) |
    ((digest[offset + 1]! & 0xff) << 16) |
    ((digest[offset + 2]! & 0xff) << 8) |
    (digest[offset + 3]! & 0xff);
  return String(binary % 1_000_000).padStart(6, "0");
}

export function verifyTotpCode({
  secretBase32,
  code,
  lastStep,
  nowMs = Date.now(),
}: {
  secretBase32: string;
  code: string;
  lastStep?: bigint | null;
  nowMs?: number;
}): { matched: false } | { matched: true; step: bigint } {
  if (!/^\d{6}$/.test(code)) return { matched: false };
  const currentStep = BigInt(Math.floor(nowMs / 30000));
  const candidateBuf = Buffer.from(code, "utf8");
  for (const delta of [-1n, 0n, 1n]) {
    const step = currentStep + delta;
    if (lastStep !== null && lastStep !== undefined && step <= lastStep) continue;
    const expectedBuf = Buffer.from(computeHotp(secretBase32, step), "utf8");
    if (timingSafeEqual(candidateBuf, expectedBuf)) {
      return { matched: true, step };
    }
  }
  return { matched: false };
}

export function normalizeRecoveryCode(code: string): string {
  return code.trim().toUpperCase().replace(/[^A-Z0-9]/g, "");
}

// ACT: 仅用于校验 m015 上线前生成的恢复码；数据库中不再存在无前缀哈希后可删除。
export function legacyRecoveryCodeHash(code: string): string {
  return createHash("sha256").update(`recovery:${normalizeRecoveryCode(code)}`).digest("hex");
}

export function generateRecoveryCodes(count: number, hashCode: (code: string) => string): { codes: string[]; hashes: string[] } {
  const codes: string[] = [];
  const hashes: string[] = [];
  for (let i = 0; i < count; i++) {
    const raw = randomBytes(5).toString("hex").toUpperCase();
    const formatted = `${raw.slice(0, 5)}-${raw.slice(5, 10)}`;
    codes.push(formatted);
    hashes.push(hashCode(formatted));
  }
  return { codes, hashes };
}

export function buildOtpAuthUri({
  issuer,
  accountName,
  secretBase32,
}: {
  issuer: string;
  accountName: string;
  secretBase32: string;
}): string {
  const label = `${encodeURIComponent(issuer)}:${encodeURIComponent(accountName)}`;
  const params = new URLSearchParams({
    secret: secretBase32,
    issuer,
    algorithm: "SHA1",
    digits: "6",
    period: "30",
  });
  return `otpauth://totp/${label}?${params.toString()}`;
}
