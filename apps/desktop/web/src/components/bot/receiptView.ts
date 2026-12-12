import type { DailyUsage, DailyUsageModel } from "@coda/contracts/desktop";

// 小票的内容与数字格式：页面上的小票（usageReceipt.vue）与分享图（receiptImage.ts）共用这一份，两边印出来一样。
export type ReceiptPair = [label: string, value: string];
export type ReceiptItem = { key: string; name: string; quantity: string; amount: string; detail: string };
export type ReceiptView = {
  date: string; store: string; title: string; meta: ReceiptPair[]; columns: ReceiptPair;
  vendors: { name: string; items: ReceiptItem[]; subtotal: ReceiptPair }[];
  totals: ReceiptPair[]; due: ReceiptPair; notes: string[]; pointsNote: string; thanks: string; serial: string;
};

// 在任意 Coda 对话里发送这句口令即可打印今天到目前为止的用量小票；允许前后空格与句末标点。分享页的小字说明也用这句。
export const printTodayCommand = "打印我今天的用量小票";
export function isPrintTodayCommand(prompt: string) {
  return prompt.trim().replace(/[。.!！~～]+$/u, "") === printTodayCommand;
}

const weekdays = ["日", "一", "二", "三", "四", "五", "六"];
const pad = (value: number) => String(value).padStart(2, "0");
const trimmed = (value: number, digits: number) => Number(value.toFixed(digits)).toString();
function formatTokens(value: number) {
  if (value < 1000) return String(Math.round(value));
  return value < 1_000_000 ? `${trimmed(value / 1000, 1)}K` : `${trimmed(value / 1_000_000, 2)}M`;
}
function receiptCost({ usd, tokens, unpricedTokens }: Pick<DailyUsageModel, "usd" | "tokens" | "unpricedTokens">): { amount: string; due: ReceiptPair } {
  if (tokens === 0) return { amount: "无用量", due: ["合计金额", "无用量"] };
  if (!Number.isFinite(usd) || usd < 0 || !Number.isFinite(unpricedTokens) || unpricedTokens < 0 || unpricedTokens >= tokens) {
    return { amount: "未计价", due: ["合计金额", "费用未知"] };
  }
  const amount = usd === 0 ? "免费" : usd < 0.01 ? "<$0.01" : `$${usd.toFixed(2)}`;
  const partial = unpricedTokens > 0;
  return {
    amount: partial ? `已计价部分 ${amount}` : amount,
    due: [partial ? "已计价部分" : "合计金额", usd >= 0.01 ? `≈ ${amount}` : amount],
  };
}
function unpricedPart(tokens: number, unpricedTokens: number) {
  return unpricedTokens > 0 && unpricedTokens < tokens ? `  其中 ${formatTokens(unpricedTokens)} 未计价` : "";
}
function breakdown(model: DailyUsageModel) {
  const parts: [string, number][] = [["入", model.input], ["出", model.output], ["缓存读", model.cacheRead], ["缓存写", model.cacheWrite]];
  return parts.filter(([, value]) => value > 0).map(([label, value]) => `${label} ${formatTokens(value)}`).join("  ")
    + unpricedPart(model.tokens, model.unpricedTokens);
}

export function buildReceiptView(usage: DailyUsage, printedAt: Date, title = "昨日用量小票"): ReceiptView {
  const [year, month, day] = usage.date.split("-").map(Number);
  const modelCount = usage.vendors.reduce((sum, vendor) => sum + vendor.models.length, 0);
  const { unpricedTokens } = usage.totals;
  return {
    date: usage.date,
    store: "CODA BOT",
    title,
    meta: [
      ["日期", `${usage.date} 周${weekdays[new Date(year!, month! - 1, day!).getDay()]}`],
      ["打印", `${printedAt.getFullYear()}-${pad(printedAt.getMonth() + 1)}-${pad(printedAt.getDate())} ${pad(printedAt.getHours())}:${pad(printedAt.getMinutes())}`],
    ],
    columns: ["品名 / 次数 × Token", "金额 USD"],
    vendors: usage.vendors.map(vendor => {
      const unpriced = vendor.models.reduce((sum, model) => sum + model.unpricedTokens, 0);
      return {
        name: `【${vendor.vendor}】`,
        items: vendor.models.map(model => ({
          key: model.modelId,
          name: model.label,
          quantity: `${model.requests} 次 × ${formatTokens(model.tokens)}`,
          amount: receiptCost(model).amount,
          detail: breakdown(model),
        })),
        subtotal: [
          `小计 ${formatTokens(vendor.tokens)} Token${unpricedPart(vendor.tokens, unpriced)}`,
          receiptCost({ ...vendor, unpricedTokens: unpriced }).amount,
        ],
      };
    }),
    totals: [
      ["品项", `${modelCount} 个模型`],
      ["请求", `${usage.totals.requests} 次`],
      ["合计", `${formatTokens(usage.totals.tokens)} Token`],
    ],
    due: receiptCost(usage.totals).due,
    notes: [
      ...(unpricedTokens > 0 ? [`${formatTokens(unpricedTokens)} Token 未计价，未计入金额。`] : []),
      "仅按文本模型目录单价估算，不含媒体生成费用。",
      "外部供应商的费用以其账单为准。",
    ],
    pointsNote: "积分扣减请以账号实际结算为准",
    thanks: "*** 谢谢惠顾 ***",
    serial: `No.${usage.date.replaceAll("-", "")}-${String(usage.totals.requests).padStart(4, "0")}`,
  };
}
