import type { SiteEntitlement, TenantId } from "@coda/identity/types";
import type {
  PasskeyCredentialPayload,
  PasskeyServerCreationOptions,
  PasskeyServerRequestOptions,
} from "./passkeyClient";
import type { SsoPublicCaptcha } from "./turnstile";

export type SsoTenantEntry = {
  id: TenantId;
  label: string;
  available: boolean;
  options: {
    passwordLogin: boolean;
    registration: boolean;
    emailVerification: boolean;
    turnstileSiteKey?: string;
    captcha?: SsoPublicCaptcha;
    federatedLogin?: boolean;
  } | null;
};

export type SsoMe = {
  id: string;
  tenant: TenantId;
  username: string;
  displayName: string;
  email: string | null;
  emailVerified: boolean;
  role: "user" | "admin" | "root";
  totpEnabled: boolean;
  twoFactor: { totp: boolean; passkey: boolean };
};

export type SsoStepUp = { password: string; method: "totp" | "passkey" | "recovery"; code: string; challengeToken?: string };

export type SsoLoginReply =
  | { kind: "authenticated"; tenant: TenantId; expiresAt: number; user: { id: string; username: string; displayName: string } }
  | { kind: "challenge"; tenant: TenantId; expiresAt: number; methods: { id: string; label: string }[]; passkey?: PasskeyServerRequestOptions };

export type SsoConsentInfo = {
  clientId: string;
  clientName: string;
  scope: string[];
  requireConsent: boolean;
  consented: boolean;
  mustPrompt: boolean;
};

export type SsoUsageState = "running" | "succeeded" | "failed" | "cancelled" | "unknown";

export type SsoUsageItem = {
  id: string;
  requestId: string;
  modelId: string;
  mediaType: string;
  state: SsoUsageState;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  cacheCreationTokens: number;
  pointsCharged: string;
  platformSubsidyPoints: string;
  heldPoints: string | null;
  createdAt: number;
  updatedAt: number;
};

export type SsoUsagePage = {
  items: SsoUsageItem[];
  hasMore: boolean;
  models: string[];
};

export type SiteRebatePromoConfig = {
  enabled: boolean;
  activeNow: boolean;
  startsAt: string;
  endsAt: string;
  codaEnabled: boolean;
  codaModelIds: string[];
  codaDiscountBps: number;
  siteAEnabled: boolean;
  siteAGroupId: string;
  siteBEnabled: boolean;
  siteBGroupId: string;
  rebateBps: number;
};

export type SiteRebateLinkedCoda = {
  codaUserId: string;
  email: string | null;
  username: string;
  displayName: string;
  linkedAt: string;
};

export type SiteRebateLinkedSite = {
  siteTenant: "siteA" | "siteB";
  siteUsername: string;
  linkedAt: string;
};

export type SiteRebateRecord = {
  usageId: string;
  siteTenant: "siteA" | "siteB";
  siteUsername: string;
  modelId: string;
  groupId: string;
  estimatedSitePoints: string;
  rebatePoints: string;
  createdAt: string;
};

export type SiteRebateAccountStatus = {
  tenant: TenantId;
  siteUsername?: string;
  linkToken?: string;
  promo: SiteRebatePromoConfig;
  suggestedUsername?: string;
  turnstileSiteKey?: string;
  captcha?: SsoPublicCaptcha;
  registrationEnabled?: boolean;
  linkedCoda?: SiteRebateLinkedCoda | null;
  linkedSites?: SiteRebateLinkedSite[];
  summary: {
    totalRebatePoints: string;
    creditedCount: number;
  };
  recentRebates: SiteRebateRecord[];
};

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`/api/sso${path}`, {
    ...init,
    credentials: "same-origin",
    headers: {
      Accept: "application/json",
      ...(init?.body ? { "Content-Type": "application/json" } : {}),
      ...(init?.headers ?? {}),
    },
  });
  const body = await response.json().catch(() => null) as { code?: number; data?: T; message?: string } | null;
  if (!response.ok || !body || body.code !== 200) {
    const errorCode =
      body?.data && typeof body.data === "object" && "code" in body.data && typeof (body.data as { code?: unknown }).code === "string"
        ? (body.data as { code: string }).code
        : undefined;
    throw Object.assign(new Error(body?.message || "请求失败"), {
      status: response.status,
      ...(errorCode ? { code: errorCode } : {}),
    });
  }
  return body.data as T;
}

export const ssoApi = {
  listTenants: () => request<SsoTenantEntry[]>("/sites/list"),
  me: () => request<SsoMe>("/auth/me"),
  entitlement: () => request<SiteEntitlement>("/account/entitlement"),
  usage: (query: { limit?: number; offset: number; state?: SsoUsageState; modelId?: string }) => {
    const params = new URLSearchParams({ offset: String(query.offset) });
    if (query.limit !== undefined) params.set("limit", String(query.limit));
    if (query.state) params.set("state", query.state);
    if (query.modelId) params.set("modelId", query.modelId);
    return request<SsoUsagePage>(`/account/usage?${params}`);
  },
  login: (input: { tenant_hint: TenantId; username: string; password: string; turnstileToken?: string }) =>
    request<SsoLoginReply>("/auth/login", { method: "POST", body: JSON.stringify(input) }),
  startFederatedLogin: (input: { tenant_hint: Exclude<TenantId, "coda">; returnQuery: string }) =>
    request<{ authorizationUrl: string }>("/sites/federation/start", { method: "POST", body: JSON.stringify(input) }),
  verify: (input: { tenant_hint: TenantId; method: string; code: string }) =>
    request<SsoLoginReply>("/auth/verify", { method: "POST", body: JSON.stringify(input) }),
  sendCode: (input: { tenant_hint: TenantId; email: string; turnstileToken?: string }) =>
    request<{ sent: boolean }>("/auth/sendCode", { method: "POST", body: JSON.stringify(input) }),
  siteRebateStatus: (linkToken?: string) => {
    const qs = linkToken ? `?${new URLSearchParams({ linkToken }).toString()}` : "";
    return request<SiteRebateAccountStatus>(`/account/siteRebate/status${qs}`);
  },
  createSiteRebateCoda: (input: { linkToken: string; username: string; email: string; verificationCode: string; password: string; turnstileToken: string }) =>
    request<SiteRebateAccountStatus>("/account/siteRebate/createCoda", { method: "POST", body: JSON.stringify(input) }),
  bindSiteRebateCoda: (input: { linkToken: string; email: string; password: string; twoFactorCode?: string; turnstileToken: string }) =>
    request<SiteRebateAccountStatus>("/account/siteRebate/bindCoda", { method: "POST", body: JSON.stringify(input) }),
  register: (input: { tenant_hint: TenantId; username: string; password: string; email?: string; verificationCode?: string; turnstileToken?: string }) =>
    request<{ registered: boolean }>("/auth/register", { method: "POST", body: JSON.stringify(input) }),
  sendResetCode: (input: { email: string; turnstileToken?: string }) =>
    request<{ sent: boolean }>("/auth/sendResetCode", { method: "POST", body: JSON.stringify(input) }),
  resetPassword: (input: { email: string; code: string; password: string }) =>
    request<{ reset: boolean }>("/auth/resetPassword", { method: "POST", body: JSON.stringify(input) }),
  logout: (logoutTicket?: string) =>
    request<{ upstreamSignedOut: boolean; redirectTo?: string }>("/auth/logout", {
      method: "POST",
      body: JSON.stringify(logoutTicket ? { logoutTicket } : {}),
    }),
  oidcInfo: (query: Record<string, string>) => {
    const qs = new URLSearchParams(query).toString();
    return request<SsoConsentInfo>(`/oidc/info?${qs}`);
  },
  oidcConsent: (decision: "approve" | "deny", authorizeQuery: Record<string, string>) =>
    request<{ redirectTo: string }>("/oidc/consent", { method: "POST", body: JSON.stringify({ decision, authorizeQuery }) }),
  setupTotp: () => request<{ secret: string; otpauthUri: string; setupToken: string }>("/account/totp/setup", { method: "POST", body: JSON.stringify({}) }),
  enableTotp: (input: { setupToken: string; code: string; stepUp?: SsoStepUp }) =>
    request<{ recoveryCodes: string[] }>("/account/totp/enable", { method: "POST", body: JSON.stringify(input) }),
  setupPasskey: () => request<{ setupToken: string; publicKey: PasskeyServerCreationOptions }>("/account/passkey/setup", { method: "POST", body: JSON.stringify({}) }),
  enablePasskey: (input: { setupToken: string; credential: PasskeyCredentialPayload; stepUp?: SsoStepUp }) =>
    request<{ recoveryCodes: string[] }>("/account/passkey/enable", { method: "POST", body: JSON.stringify(input) }),
  challengePasskeyStepUp: () =>
    request<{ challengeToken: string; publicKey: PasskeyServerRequestOptions }>("/account/passkey/stepUp", { method: "POST", body: JSON.stringify({}) }),
  removeTwoFactor: (target: "totp" | "passkey", input: SsoStepUp) =>
    request<{ removed: boolean }>(`/account/${target}/disable`, { method: "POST", body: JSON.stringify(input) }),
  changePassword: (input: { currentPassword: string; newPassword: string }) =>
    request<{ changed: boolean }>("/account/password", { method: "POST", body: JSON.stringify(input) }),
};
