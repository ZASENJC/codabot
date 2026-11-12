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
// 目录单价以美元计；积分按 SSO 标准汇率换算（docs/cloudSso.md：1 积分 = 1 美元）。
// ACT: 桌面拿不到 SSO 后台配置的 pointsPerUsd，管理员改了汇率时这行积分会偏差；以后可由账号接口下发汇率。
const pointsPerUsd = 1;

function formatTokens(value: number) {
  if (value < 1000) return String(Math.round(value));
  return value < 1_000_000 ? `${trimmed(value / 1000, 1)}K` : `${trimmed(value / 1_000_000, 2)}M`;
}
function formatUsd(value: number) {
  if (value <= 0) return "$0.00";
  return value < 0.01 ? "<$0.01" : `$${value.toFixed(2)}`;
}
function formatPoints(value: number) {
  if (value <= 0) return "0";
  return value < 0.01 ? "<0.01" : value.toFixed(2);
}
// 没有单价的品项（自定义供应商、未定价模型）写「未计价」，不写 $0.00。
function amountText(item: { usd: number; tokens: number }) {
  return item.usd > 0 || !item.tokens ? formatUsd(item.usd) : "未计价";
}
function breakdown(model: DailyUsageModel) {
  const parts: [string, number][] = [["入", model.input], ["出", model.output], ["缓存读", model.cacheRead], ["缓存写", model.cacheWrite]];
  return parts.filter(([, value]) => value > 0).map(([label, value]) => `${label} ${formatTokens(value)}`).join("  ");
}

export function buildReceiptView(usage: DailyUsage, printedAt: Date, title = "昨日用量小票"): ReceiptView {
  const [year, month, day] = usage.date.split("-").map(Number);
  const modelCount = usage.vendors.reduce((sum, vendor) => sum + vendor.models.length, 0);
  return {
    date: usage.date,
    store: "CODA BOT",
    title,
    meta: [
      ["日期", `${usage.date} 周${weekdays[new Date(year!, month! - 1, day!).getDay()]}`],
      ["打印", `${printedAt.getFullYear()}-${pad(printedAt.getMonth() + 1)}-${pad(printedAt.getDate())} ${pad(printedAt.getHours())}:${pad(printedAt.getMinutes())}`],
    ],
    columns: ["品名 / 次数 × Token", "金额 USD"],
    vendors: usage.vendors.map(vendor => ({
      name: `【${vendor.vendor}】`,
      items: vendor.models.map(model => ({
        key: model.modelId,
        name: model.label,
        quantity: `${model.requests} 次 × ${formatTokens(model.tokens)}`,
        amount: amountText(model),
        detail: breakdown(model),
      })),
      subtotal: [`小计 ${formatTokens(vendor.tokens)} Token`, amountText(vendor)],
    })),
    totals: [
      ["品项", `${modelCount} 个模型`],
      ["请求", `${usage.totals.requests} 次`],
      ["合计", `${formatTokens(usage.totals.tokens)} Token`],
    ],
    due: ["合计金额", `≈ ${formatUsd(usage.totals.usd)}`],
    notes: [
      ...(usage.totals.unpricedTokens ? [`另有 ${formatTokens(usage.totals.unpricedTokens)} Token 来自自定义供应商或未定价模型，未计入金额。`] : []),
      "按模型目录单价估算，以实际结算为准。",
    ],
    pointsNote: `= ${formatPoints(usage.totals.usd * pointsPerUsd)} 积分（1 积分 = 1 美元）`,
    thanks: "*** 谢谢惠顾 ***",
    serial: `No.${usage.date.replaceAll("-", "")}-${String(usage.totals.requests).padStart(4, "0")}`,
  };
}
