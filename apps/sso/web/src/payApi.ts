export type WalletLedgerItem = {
  id: string;
  type: string;
  delta: string;
  balanceAfter: string;
  referenceType: string;
  referenceId: string;
  note: string;
  createdAt: number;
};

export type WalletOverview = {
  balance: string;
  ledger: WalletLedgerItem[];
};

export type RechargePackageItem = {
  id: string;
  name: string;
  amountCents: string;
  points: string;
  bonusPoints: string;
  totalPoints: string;
  sortOrder: number;
  expiryDays: number | null;
};

export type PayType = "alipay" | "wxpay" | "stripe";
export type PayProvider = "ezpay" | "alipay" | "wechatPay" | "stripe";

export type PayMethodItem = { payType: PayType; provider: PayProvider; checkout: "redirect" | "qrCode" };

export type RechargeOptions = {
  methods: PayMethodItem[];
  pointsPerYuan: string;
  expiryDays: number | null;
  presetYuan: number[];
  customEnabled: boolean;
  customMinYuan: number;
  customMaxYuan: number;
};

export type SsoOrderItem = {
  id: string;
  packageId: string | null;
  amountCents: string;
  points: string;
  expiryDays: number | null;
  payType: PayType;
  provider: PayProvider;
  state: "pending" | "paid" | "expired" | "disputed";
  channelTradeNo: string | null;
  expiresAt: string;
  paidAt: string | null;
  createdAt: string;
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
    throw Object.assign(new Error(body?.message || "请求失败"), { status: response.status });
  }
  return body.data as T;
}

export const payApi = {
  wallet: () => request<WalletOverview>("/account/wallet"),
  listPackages: () => request<RechargePackageItem[]>("/pay/packages"),
  options: () => request<RechargeOptions>("/pay/options"),
  createOrder: (input: { packageId?: string; amountYuan?: number; payType: PayType; requestId: string }) =>
    request<{ order: SsoOrderItem; checkoutUrl: string; checkoutKind: "redirect" | "qrCode" }>("/pay/create", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  listOrders: () => request<SsoOrderItem[]>("/pay/orders"),
  getOrder: (orderId: string) => {
    const qs = new URLSearchParams({ orderId }).toString();
    return request<SsoOrderItem>(`/pay/order?${qs}`);
  },
};
