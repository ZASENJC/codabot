import { createHash, randomBytes, timingSafeEqual } from "node:crypto";

export function createDeviceProof() {
  const verifier = randomBytes(48).toString("base64url");
  return { verifier, challenge: createHash("sha256").update(verifier).digest("base64url") };
}
export function verifyDeviceProof(verifier: string, challenge: string) {
  const actual = createHash("sha256").update(verifier).digest();
  const expected = Buffer.from(challenge, "base64url");
  return expected.length === actual.length && timingSafeEqual(actual, expected);
}
export function deviceUserCode(id: string) { return id.slice(0, 8).toUpperCase(); }
