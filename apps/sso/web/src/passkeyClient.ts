export interface PasskeyServerCreationOptions {
  challenge: string;
  rp: { id: string; name: string };
  user: { id: string; name: string; displayName: string };
  pubKeyCredParams: { type: "public-key"; alg: number }[];
  timeout: number;
  attestation: "none";
  authenticatorSelection: {
    residentKey: "preferred";
    userVerification: "preferred";
  };
}

export interface PasskeyServerRequestOptions {
  challenge: string;
  rpId: string;
  credentialIds: string[];
  transports?: string[];
  userVerification?: "required" | "preferred" | "discouraged";
}

export interface PasskeyCredentialPayload {
  id: string;
  rawId: string;
  clientDataJSON: string;
  attestationObject: string;
  transports?: string[];
}

export function isPasskeySupported(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.PublicKeyCredential !== "undefined" &&
    typeof navigator !== "undefined" &&
    typeof navigator.credentials?.create === "function" &&
    typeof navigator.credentials?.get === "function"
  );
}

function base64UrlToBuffer(base64url: string): ArrayBuffer {
  const padded = base64url.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((base64url.length + 3) % 4);
  const binary = window.atob(padded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes.buffer;
}

function bufferToBase64Url(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  for (const byte of bytes) {
    binary += String.fromCharCode(byte);
  }
  return window.btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function normalizeWebAuthnError(error: unknown, fallback: string): Error {
  if (error instanceof DOMException) {
    if (error.name === "NotAllowedError" || error.name === "AbortError") {
      return new Error("已取消通行密钥验证或等待超时");
    }
    if (error.name === "InvalidStateError") {
      return new Error("当前设备已绑定过此通行密钥");
    }
    if (error.name === "NotSupportedError") {
      return new Error("当前设备或浏览器不支持此通行密钥算法");
    }
    if (error.name === "SecurityError") {
      return new Error("当前访问域名不满足通行密钥安全要求");
    }
  }
  if (error instanceof Error && error.message) {
    return error;
  }
  return new Error(fallback);
}

export async function createPasskeyCredential(options: PasskeyServerCreationOptions): Promise<PasskeyCredentialPayload> {
  if (!isPasskeySupported()) {
    throw new Error("当前浏览器不支持通行密钥");
  }
  let created: Credential | null;
  try {
    created = await navigator.credentials.create({
      publicKey: {
        challenge: base64UrlToBuffer(options.challenge),
        rp: options.rp,
        user: {
          id: base64UrlToBuffer(options.user.id),
          name: options.user.name,
          displayName: options.user.displayName,
        },
        pubKeyCredParams: options.pubKeyCredParams,
        timeout: options.timeout,
        attestation: options.attestation,
        authenticatorSelection: options.authenticatorSelection,
      },
    });
  } catch (error) {
    throw normalizeWebAuthnError(error, "创建通行密钥失败");
  }

  if (!created || !(created instanceof PublicKeyCredential)) {
    throw new Error("未获取到有效的通行密钥凭据");
  }
  const response = created.response as AuthenticatorAttestationResponse;
  const rawTransports = typeof response.getTransports === "function" ? response.getTransports() : undefined;
  const transports = Array.isArray(rawTransports) && rawTransports.length > 0 ? rawTransports : undefined;

  return {
    id: created.id,
    rawId: bufferToBase64Url(created.rawId),
    clientDataJSON: bufferToBase64Url(response.clientDataJSON),
    attestationObject: bufferToBase64Url(response.attestationObject),
    ...(transports ? { transports } : {}),
  };
}

export async function getPasskeyAssertion(options: PasskeyServerRequestOptions): Promise<string> {
  if (!isPasskeySupported()) {
    throw new Error("当前浏览器不支持通行密钥，请切换为恢复码验证");
  }
  let assertion: Credential | null;
  try {
    assertion = await navigator.credentials.get({
      publicKey: {
        challenge: base64UrlToBuffer(options.challenge),
        rpId: options.rpId,
        allowCredentials: options.credentialIds.map(id => ({
          id: base64UrlToBuffer(id),
          type: "public-key" as const,
          ...(options.transports?.length ? { transports: options.transports as AuthenticatorTransport[] } : {}),
        })),
        userVerification: options.userVerification ?? "preferred",
        timeout: 120_000,
      },
    });
  } catch (error) {
    throw normalizeWebAuthnError(error, "通行密钥验证未完成");
  }

  if (!assertion || !(assertion instanceof PublicKeyCredential)) {
    throw new Error("未获取到有效的通行密钥签名");
  }
  const response = assertion.response as AuthenticatorAssertionResponse;
  return JSON.stringify({
    id: assertion.id,
    rawId: bufferToBase64Url(assertion.rawId),
    clientDataJSON: bufferToBase64Url(response.clientDataJSON),
    authenticatorData: bufferToBase64Url(response.authenticatorData),
    signature: bufferToBase64Url(response.signature),
  });
}
