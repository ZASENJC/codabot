import { createPrivateKey, createPublicKey, sign, type KeyObject } from "node:crypto";
import type { desktopReleaseSignature } from "@coda/contracts/desktop";

// 更新签名私钥只从 CODA_UPDATE_SIGNING_KEY（PEM 格式 Ed25519）读取；桌面更新与工作台包共用这把密钥。
export function loadSigningKey() {
  const signingKey = process.env.CODA_UPDATE_SIGNING_KEY?.trim();
  if (!signingKey) throw new Error("请通过 CODA_UPDATE_SIGNING_KEY 提供 PEM 格式的 Ed25519 私钥。");
  const privateKey = createPrivateKey(signingKey);
  if (privateKey.asymmetricKeyType !== "ed25519") throw new Error("更新签名私钥必须是 Ed25519。");
  const publicKey = createPublicKey(privateKey).export({ format: "jwk" }).x!;
  const trustedKeys = (process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "").split(",").map(key => key.trim()).filter(Boolean);
  // 构建与签名读取同一配置，提前拦下客户端无法验证的签名。
  if (process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS !== undefined && !trustedKeys.includes(publicKey)) {
    throw new Error("签名私钥对应的公钥不在 CODA_DESKTOP_UPDATE_PUBLIC_KEYS 中，客户端将拒绝此签名。");
  }
  return privateKey;
}

// 签名声明：payload 为 JSON 原文，signature 为 Ed25519 对其 UTF-8 字节签名的 Base64。
export function signPayload(payload: object, privateKey: KeyObject): desktopReleaseSignature {
  const text = JSON.stringify(payload);
  return { schemaVersion: 1, payload: text, signature: sign(null, Buffer.from(text), privateKey).toString("base64") };
}
