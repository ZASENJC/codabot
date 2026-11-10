import { createHash, createPublicKey, randomBytes, timingSafeEqual, verify } from "node:crypto";
import type { IdentityPasskeyRequestOptions } from "@coda/identity/types";

export type PasskeyAlgorithm = -7 | -8 | -257;

export interface StoredPasskeyCredential {
  credentialId: string;
  alg: PasskeyAlgorithm;
  publicKeySpki: string;
  transports?: string[];
  createdAt: string;
}

export interface PasskeyCreationOptions {
  challenge: string;
  rp: { id: string; name: string };
  user: { id: string; name: string; displayName: string };
  pubKeyCredParams: { type: "public-key"; alg: PasskeyAlgorithm }[];
  timeout: number;
  attestation: "none";
  authenticatorSelection: {
    residentKey: "preferred";
    userVerification: "preferred";
  };
}

export interface PasskeyRegistrationInput {
  id: string;
  rawId?: string;
  clientDataJSON: string;
  attestationObject: string;
  transports?: string[];
}

export interface PasskeyAssertionInput {
  id: string;
  rawId?: string;
  clientDataJSON: string;
  authenticatorData: string;
  signature: string;
}

const allowedTransports = new Set(["ble", "cable", "hybrid", "internal", "nfc", "smart-card", "usb"]);

function badRequest(message: string): Error & { status: number } {
  return Object.assign(new Error(message), { status: 400 });
}

function sameString(left: string, right: string): boolean {
  const a = Buffer.from(left, "utf8");
  const b = Buffer.from(right, "utf8");
  return a.length === b.length && timingSafeEqual(a, b);
}

function decodeBase64Url(value: string, label: string): Buffer {
  if (!value || !/^[A-Za-z0-9_-]+$/.test(value)) {
    throw badRequest(`${label}编码无效`);
  }
  const decoded = Buffer.from(value, "base64url");
  if (!decoded.length || decoded.toString("base64url") !== value) {
    throw badRequest(`${label}编码无效`);
  }
  return decoded;
}

export function rpIdFromOrigin(ssoOrigin: string): string {
  return new URL(ssoOrigin).hostname;
}

export function generateWebAuthnChallenge(): string {
  return randomBytes(32).toString("base64url");
}

export function buildPasskeyCreationOptions({
  ssoOrigin,
  userId,
  accountName,
  displayName,
}: {
  ssoOrigin: string;
  userId: string;
  accountName: string;
  displayName: string;
}): PasskeyCreationOptions {
  return {
    challenge: generateWebAuthnChallenge(),
    rp: {
      id: rpIdFromOrigin(ssoOrigin),
      name: "Coda Bot",
    },
    user: {
      id: Buffer.from(userId, "utf8").toString("base64url"),
      name: accountName,
      displayName,
    },
    pubKeyCredParams: [
      { type: "public-key", alg: -7 },
      { type: "public-key", alg: -8 },
      { type: "public-key", alg: -257 },
    ],
    timeout: 120_000,
    attestation: "none",
    authenticatorSelection: {
      residentKey: "preferred",
      userVerification: "preferred",
    },
  };
}

export function buildPasskeyRequestOptions({
  ssoOrigin,
  credential,
}: {
  ssoOrigin: string;
  credential: StoredPasskeyCredential;
}): IdentityPasskeyRequestOptions {
  return {
    challenge: generateWebAuthnChallenge(),
    rpId: rpIdFromOrigin(ssoOrigin),
    credentialIds: [credential.credentialId],
    ...(credential.transports?.length ? { transports: credential.transports } : {}),
    userVerification: "preferred",
  };
}

function readCborUint(buf: Buffer, offset: number, additional: number): { value: number; nextOffset: number } {
  if (additional < 24) {
    return { value: additional, nextOffset: offset };
  }
  if (additional === 24) {
    if (offset + 1 > buf.length) throw badRequest("通行密钥数据不完整");
    return { value: buf.readUInt8(offset), nextOffset: offset + 1 };
  }
  if (additional === 25) {
    if (offset + 2 > buf.length) throw badRequest("通行密钥数据不完整");
    return { value: buf.readUInt16BE(offset), nextOffset: offset + 2 };
  }
  if (additional === 26) {
    if (offset + 4 > buf.length) throw badRequest("通行密钥数据不完整");
    return { value: buf.readUInt32BE(offset), nextOffset: offset + 4 };
  }
  if (additional === 27) {
    if (offset + 8 > buf.length) throw badRequest("通行密钥数据不完整");
    const big = buf.readBigUInt64BE(offset);
    if (big > BigInt(Number.MAX_SAFE_INTEGER)) throw badRequest("通行密钥数据整数超出范围");
    return { value: Number(big), nextOffset: offset + 8 };
  }
  throw badRequest("不支持的通行密钥 CBOR 编码");
}

function decodeCborItem(buf: Buffer, offset = 0, depth = 0): { value: unknown; nextOffset: number } {
  if (depth > 6) throw badRequest("通行密钥数据结构嵌套过深");
  if (offset >= buf.length) throw badRequest("通行密钥数据不完整");
  const initial = buf[offset]!;
  const major = initial >>> 5;
  const additional = initial & 0x1f;
  const cursor = offset + 1;

  if (major === 0) {
    return readCborUint(buf, cursor, additional);
  }
  if (major === 1) {
    const { value, nextOffset } = readCborUint(buf, cursor, additional);
    return { value: -1 - value, nextOffset };
  }
  if (major === 2) {
    const { value: len, nextOffset } = readCborUint(buf, cursor, additional);
    if (len > 16384 || nextOffset + len > buf.length) throw badRequest("通行密钥字节段长度无效");
    return { value: Buffer.from(buf.subarray(nextOffset, nextOffset + len)), nextOffset: nextOffset + len };
  }
  if (major === 3) {
    const { value: len, nextOffset } = readCborUint(buf, cursor, additional);
    if (len > 4096 || nextOffset + len > buf.length) throw badRequest("通行密钥文本段长度无效");
    return { value: buf.subarray(nextOffset, nextOffset + len).toString("utf8"), nextOffset: nextOffset + len };
  }
  if (major === 4) {
    const { value: count, nextOffset: start } = readCborUint(buf, cursor, additional);
    if (count > 128) throw badRequest("通行密钥数组长度超限");
    const items: unknown[] = [];
    let pos = start;
    for (let i = 0; i < count; i++) {
      const entry = decodeCborItem(buf, pos, depth + 1);
      items.push(entry.value);
      pos = entry.nextOffset;
    }
    return { value: items, nextOffset: pos };
  }
  if (major === 5) {
    const { value: count, nextOffset: start } = readCborUint(buf, cursor, additional);
    if (count > 128) throw badRequest("通行密钥映射长度超限");
    const map = new Map<unknown, unknown>();
    let pos = start;
    for (let i = 0; i < count; i++) {
      const k = decodeCborItem(buf, pos, depth + 1);
      const v = decodeCborItem(buf, k.nextOffset, depth + 1);
      map.set(k.value, v.value);
      pos = v.nextOffset;
    }
    return { value: map, nextOffset: pos };
  }
  if (major === 7) {
    if (additional === 20) return { value: false, nextOffset: cursor };
    if (additional === 21) return { value: true, nextOffset: cursor };
    if (additional === 22) return { value: null, nextOffset: cursor };
    if (additional === 23) return { value: undefined, nextOffset: cursor };
  }
  throw badRequest("不支持的通行密钥 CBOR 类型");
}

function extractPublicKeyFromCose(coseKey: unknown): { alg: PasskeyAlgorithm; publicKeySpki: string } {
  if (!(coseKey instanceof Map)) throw badRequest("通行密钥公钥结构无效");
  const kty = coseKey.get(1);
  const alg = coseKey.get(3);

  try {
    if (kty === 2 && alg === -7) {
      const crv = coseKey.get(-1);
      const x = coseKey.get(-2);
      const y = coseKey.get(-3);
      if (crv !== 1 || !Buffer.isBuffer(x) || !Buffer.isBuffer(y) || x.length !== 32 || y.length !== 32) {
        throw badRequest("通行密钥 P-256 公钥参数无效");
      }
      const pubKey = createPublicKey({
        key: { kty: "EC", crv: "P-256", x: x.toString("base64url"), y: y.toString("base64url") },
        format: "jwk",
      });
      return { alg: -7, publicKeySpki: pubKey.export({ type: "spki", format: "der" }).toString("base64url") };
    }

    if (kty === 1 && alg === -8) {
      const crv = coseKey.get(-1);
      const x = coseKey.get(-2);
      if (crv !== 6 || !Buffer.isBuffer(x) || x.length !== 32) {
        throw badRequest("通行密钥 Ed25519 公钥参数无效");
      }
      const pubKey = createPublicKey({
        key: { kty: "OKP", crv: "Ed25519", x: x.toString("base64url") },
        format: "jwk",
      });
      return { alg: -8, publicKeySpki: pubKey.export({ type: "spki", format: "der" }).toString("base64url") };
    }

    if (kty === 3 && alg === -257) {
      const n = coseKey.get(-1);
      const e = coseKey.get(-2);
      if (!Buffer.isBuffer(n) || !Buffer.isBuffer(e) || n.length < 256 || n.length > 1024 || e.length < 3 || e.length > 16) {
        throw badRequest("通行密钥 RSA 公钥参数无效");
      }
      const pubKey = createPublicKey({
        key: { kty: "RSA", n: n.toString("base64url"), e: e.toString("base64url") },
        format: "jwk",
      });
      return { alg: -257, publicKeySpki: pubKey.export({ type: "spki", format: "der" }).toString("base64url") };
    }
  } catch (error) {
    if ((error as { status?: number })?.status === 400) throw error;
    throw badRequest("通行密钥公钥解析失败");
  }

  throw badRequest("不支持的通行密钥算法");
}

function verifyClientData({
  clientDataBytes,
  expectedType,
  expectedChallenge,
  expectedOrigin,
}: {
  clientDataBytes: Buffer;
  expectedType: "webauthn.create" | "webauthn.get";
  expectedChallenge: string;
  expectedOrigin: string;
}) {
  let parsed: unknown;
  try {
    parsed = JSON.parse(clientDataBytes.toString("utf8"));
  } catch {
    throw badRequest("通行密钥客户端数据不是有效 JSON");
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw badRequest("通行密钥客户端数据结构无效");
  }
  const record = parsed as Record<string, unknown>;
  if (record.type !== expectedType) {
    throw badRequest("通行密钥操作类型不匹配");
  }
  if (typeof record.challenge !== "string" || !sameString(record.challenge, expectedChallenge)) {
    throw badRequest("通行密钥挑战校验失败");
  }
  if (record.origin !== expectedOrigin) {
    throw badRequest("通行密钥来源域名不匹配");
  }
  if (record.crossOrigin === true) {
    throw badRequest("不允许跨源通行密钥请求");
  }
}

export function verifyPasskeyRegistration({
  expectedChallenge,
  expectedOrigin,
  rpId,
  credential,
}: {
  expectedChallenge: string;
  expectedOrigin: string;
  rpId: string;
  credential: PasskeyRegistrationInput;
}): StoredPasskeyCredential & { signCount: bigint } {
  const credentialIdBytes = decodeBase64Url(credential.id, "通行密钥 ID ");
  if (credentialIdBytes.length < 16 || credentialIdBytes.length > 1023) {
    throw badRequest("通行密钥 ID 长度无效");
  }
  if (credential.rawId !== undefined && credential.rawId !== credential.id) {
    throw badRequest("通行密钥 ID 不一致");
  }
  const clientDataBytes = decodeBase64Url(credential.clientDataJSON, "通行密钥客户端数据");
  verifyClientData({
    clientDataBytes,
    expectedType: "webauthn.create",
    expectedChallenge,
    expectedOrigin,
  });

  const attestationBytes = decodeBase64Url(credential.attestationObject, "通行密钥认证数据");
  const { value: attObj } = decodeCborItem(attestationBytes, 0, 0);
  if (!(attObj instanceof Map)) {
    throw badRequest("通行密钥认证对象格式无效");
  }
  const authData = attObj.get("authData");
  if (!Buffer.isBuffer(authData) || authData.length < 55) {
    throw badRequest("通行密钥认证器数据无效");
  }

  const expectedRpIdHash = createHash("sha256").update(rpId, "utf8").digest();
  const rpIdHash = authData.subarray(0, 32);
  if (!timingSafeEqual(rpIdHash, expectedRpIdHash)) {
    throw badRequest("通行密钥信赖方标识不匹配");
  }

  const flags = authData[32]!;
  // UP (bit 0) 与 AT (bit 6) 必须同时置位。
  if ((flags & 0x01) === 0 || (flags & 0x40) === 0) {
    throw badRequest("通行密钥未完成用户在线确认或缺少凭据公钥");
  }

  const signCount = BigInt(authData.readUInt32BE(33));
  const credIdLen = authData.readUInt16BE(53);
  if (credIdLen < 16 || credIdLen > 1023 || authData.length <= 55 + credIdLen) {
    throw badRequest("通行密钥凭据长度异常");
  }
  const attestedCredIdBytes = authData.subarray(55, 55 + credIdLen);
  if (!timingSafeEqual(attestedCredIdBytes, credentialIdBytes)) {
    throw badRequest("通行密钥凭据标识不匹配");
  }

  const { value: coseKey } = decodeCborItem(authData, 55 + credIdLen, 0);
  const { alg, publicKeySpki } = extractPublicKeyFromCose(coseKey);

  const transports = Array.isArray(credential.transports)
    ? [...new Set(credential.transports.filter(item => typeof item === "string" && allowedTransports.has(item)))]
    : undefined;

  return {
    credentialId: credential.id,
    alg,
    publicKeySpki,
    ...(transports?.length ? { transports } : {}),
    createdAt: new Date().toISOString(),
    signCount,
  };
}

export function verifyPasskeyAssertion({
  expectedChallenge,
  expectedOrigin,
  rpId,
  stored,
  storedSignCount,
  rawAssertionJson,
}: {
  expectedChallenge: string;
  expectedOrigin: string;
  rpId: string;
  stored: StoredPasskeyCredential;
  storedSignCount: bigint | number | string | null | undefined;
  rawAssertionJson: string;
}): { matched: false; message: string } | { matched: true; signCount: bigint } {
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawAssertionJson);
  } catch {
    return { matched: false, message: "通行密钥验证数据格式无效" };
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return { matched: false, message: "通行密钥验证数据格式无效" };
  }
  const input = parsed as Record<string, unknown>;
  if (
    typeof input.id !== "string" ||
    typeof input.clientDataJSON !== "string" ||
    typeof input.authenticatorData !== "string" ||
    typeof input.signature !== "string"
  ) {
    return { matched: false, message: "通行密钥验证字段不完整" };
  }
  if (input.rawId !== undefined && input.rawId !== input.id) {
    return { matched: false, message: "通行密钥凭据标识不一致" };
  }
  if (!sameString(input.id, stored.credentialId)) {
    return { matched: false, message: "通行密钥与当前账号绑定凭据不匹配" };
  }

  let clientDataBytes: Buffer;
  let authData: Buffer;
  let signatureBytes: Buffer;
  try {
    clientDataBytes = decodeBase64Url(input.clientDataJSON, "客户端数据");
    authData = decodeBase64Url(input.authenticatorData, "认证器数据");
    signatureBytes = decodeBase64Url(input.signature, "签名数据");
    verifyClientData({
      clientDataBytes,
      expectedType: "webauthn.get",
      expectedChallenge,
      expectedOrigin,
    });
  } catch (error) {
    return { matched: false, message: error instanceof Error ? error.message : "通行密钥数据校验失败" };
  }

  if (authData.length < 37) {
    return { matched: false, message: "通行密钥认证器数据长度无效" };
  }
  const expectedRpIdHash = createHash("sha256").update(rpId, "utf8").digest();
  if (!timingSafeEqual(authData.subarray(0, 32), expectedRpIdHash)) {
    return { matched: false, message: "通行密钥信赖方标识不匹配" };
  }
  const flags = authData[32]!;
  if ((flags & 0x01) === 0) {
    return { matched: false, message: "通行密钥未完成用户在线确认" };
  }

  const signCount = BigInt(authData.readUInt32BE(33));
  const clientDataHash = createHash("sha256").update(clientDataBytes).digest();
  const signedData = Buffer.concat([authData, clientDataHash]);

  try {
    const publicKey = createPublicKey({
      key: Buffer.from(stored.publicKeySpki, "base64url"),
      format: "der",
      type: "spki",
    });
    const verified = stored.alg === -8
      ? verify(null, signedData, publicKey, signatureBytes)
      : verify("sha256", signedData, publicKey, signatureBytes);
    if (!verified) {
      return { matched: false, message: "通行密钥签名校验失败" };
    }
  } catch {
    return { matched: false, message: "通行密钥签名校验失败" };
  }

  const prevCount = storedSignCount !== null && storedSignCount !== undefined ? BigInt(storedSignCount) : 0n;
  if (prevCount > 0n || signCount > 0n) {
    if (signCount <= prevCount) {
      return { matched: false, message: "通行密钥签名计数异常，请使用恢复码登录并重新绑定" };
    }
    return { matched: true, signCount };
  }

  return { matched: true, signCount: 0n };
}
