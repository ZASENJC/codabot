import { normalizeFingerprint } from "./viewerIdentity";

const pinPattern = /^\d{6,8}$/;
const minPbkdf2Iterations = 100_000;

export function isValidUnattendedPin(pin: string): boolean {
  return pinPattern.test(pin.trim());
}

function decodeHexBytes(hex: string, expectedBytes?: number): Uint8Array<ArrayBuffer> {
  const clean = hex.trim();
  if (!clean || clean.length % 2 !== 0 || !/^[0-9a-fA-F]+$/.test(clean)) {
    throw new Error("十六进制参数格式无效");
  }
  const len = clean.length / 2;
  if (expectedBytes !== undefined && len !== expectedBytes) {
    throw new Error("十六进制参数长度不符合要求");
  }
  const out = new Uint8Array(new ArrayBuffer(len));
  for (let i = 0; i < len; i += 1) {
    out[i] = Number.parseInt(clean.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

function encodeHexLower(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 1) {
    out += bytes[i]!.toString(16).padStart(2, "0");
  }
  return out;
}

export async function computeUnattendedPinProof(params: {
  pin: string;
  challenge: string;
  saltHex: string;
  iterations: number;
  viewerFingerprint: string;
  hostFingerprint: string;
}): Promise<string> {
  const trimmedPin = params.pin.trim();
  if (!isValidUnattendedPin(trimmedPin)) {
    throw new Error("无人值守密码须为 6 到 8 位数字");
  }
  const challenge = params.challenge.trim();
  if (!challenge) {
    throw new Error("缺少无人值守密码随机挑战");
  }
  if (!Number.isInteger(params.iterations) || params.iterations < minPbkdf2Iterations) {
    throw new Error("无人值守密码派生迭代次数无效");
  }
  const normViewerFp = normalizeFingerprint(params.viewerFingerprint);
  const normHostFp = normalizeFingerprint(params.hostFingerprint);
  if (!normViewerFp || !normHostFp) {
    throw new Error("双向 DTLS 证书指纹无效，拒绝计算密码证明");
  }
  if (!globalThis.crypto?.subtle) {
    throw new Error("当前页面上下文不支持 WebCrypto，请通过 HTTPS 或本机地址访问");
  }

  const saltBytes = decodeHexBytes(params.saltHex, 16);
  const encoder = new TextEncoder();
  const pinBytes = encoder.encode(trimmedPin);
  let verifierBytes: Uint8Array<ArrayBuffer> | null = null;

  try {
    const baseKey = await crypto.subtle.importKey("raw", pinBytes, "PBKDF2", false, ["deriveBits"]);
    const derivedBits = await crypto.subtle.deriveBits(
      {
        name: "PBKDF2",
        salt: saltBytes,
        iterations: params.iterations,
        hash: "SHA-256",
      },
      baseKey,
      256,
    );
    verifierBytes = new Uint8Array(derivedBits);
    const hmacKey = await crypto.subtle.importKey(
      "raw",
      verifierBytes,
      { name: "HMAC", hash: "SHA-256" },
      false,
      ["sign"],
    );
    const canonical = `coda-rd-pin-v1\n${challenge}\n${normViewerFp}\n${normHostFp}`;
    const signature = await crypto.subtle.sign("HMAC", hmacKey, encoder.encode(canonical));
    return encodeHexLower(new Uint8Array(signature));
  } finally {
    pinBytes.fill(0);
    saltBytes.fill(0);
    verifierBytes?.fill(0);
  }
}
