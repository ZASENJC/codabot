import { dirname, resolve } from "node:path";
import { z } from "zod";
import { readFile, writeAtomic } from "@coda/file";
import { hasMediaModelPrice } from "@coda/media/types";
import type { SiteModelPricing } from "@coda/identity/types";
import type { DailyUsage } from "@coda/contracts/desktop";
import conf from "@/utils/conf";

// 每日模型用量账本：按本机日期累计每个文本模型的请求数、Token 与按目录单价估算的美元金额，供「昨日用量」小票与应用操作 readDailyUsage 查询。
// ACT: 只记录经 fetchDesktopAi 的文本模型调用，媒体生成与上线前的历史用量不在内；金额按目录基础单价（美元/1M Token 或美元/次，乘分组倍率）估算，不含长上下文分档与时段加价，以实际结算为准。
const ledgerPath = resolve(dirname(conf.path), "dailyUsage.json");
const keepDays = 62;
export const usageDateSchema = z.string().regex(/^\d{4}-\d{2}-\d{2}$/, "日期格式应为 YYYY-MM-DD");
const amount = z.number().finite().nonnegative();
const entrySchema = z.strictObject({
  vendor: z.string(), label: z.string(),
  requests: amount, input: amount, output: amount, cacheRead: amount, cacheWrite: amount,
  // 没有目录单价（自定义供应商或站点未定价）的 Token 不计入 usd，单独记在 unpricedTokens。
  usd: amount, unpricedTokens: amount,
});
const ledgerSchema = z.strictObject({ days: z.record(usageDateSchema, z.record(z.string(), entrySchema)) });
type Ledger = z.infer<typeof ledgerSchema>;
type UsageEntry = z.infer<typeof entrySchema>;
export type UsageModel = { modelId: string; label: string; vendor: string; pricing?: SiteModelPricing };
export type TokenUsage = { input: number; output: number; cacheRead: number; cacheWrite: number };

export function localDateKey(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

let cached: Promise<Ledger> | undefined;
function loadLedger(): Promise<Ledger> {
  if (cached) return cached;
  const loading = readFile(ledgerPath, "utf8").then(
    text => ledgerSchema.parse(JSON.parse(text)),
    (error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return { days: {} };
      throw error;
    },
  );
  // 读取或校验失败不缓存，下次重新读取；账本损坏时不覆盖原文件。
  loading.catch(() => { if (cached === loading) cached = undefined; });
  cached = loading;
  return loading;
}

function estimateUsd(pricing: SiteModelPricing | undefined, usage: TokenUsage): number | undefined {
  if (!pricing || pricing.unsupportedReason || !hasMediaModelPrice(pricing)) return undefined;
  const ratio = typeof pricing.groupRatio === "number" && Number.isFinite(pricing.groupRatio) && pricing.groupRatio > 0 ? pricing.groupRatio : 1;
  if (pricing.quotaType === 1) return pricing.callPrice === undefined ? undefined : pricing.callPrice * ratio;
  const rates = pricing.tokenPrices!;
  const perMillion = usage.input * rates.input + usage.output * rates.output
    + usage.cacheRead * (rates.cacheRead ?? rates.input) + usage.cacheWrite * (rates.cacheWrite ?? rates.input);
  return perMillion / 1_000_000 * ratio;
}

function accumulate(previous: UsageEntry | undefined, model: UsageModel, usage: TokenUsage): UsageEntry {
  const tokens = usage.input + usage.output + usage.cacheRead + usage.cacheWrite;
  const usd = estimateUsd(model.pricing, usage);
  return {
    vendor: model.vendor,
    label: model.label,
    requests: (previous?.requests ?? 0) + 1,
    input: (previous?.input ?? 0) + usage.input,
    output: (previous?.output ?? 0) + usage.output,
    cacheRead: (previous?.cacheRead ?? 0) + usage.cacheRead,
    cacheWrite: (previous?.cacheWrite ?? 0) + usage.cacheWrite,
    usd: (previous?.usd ?? 0) + (usd ?? 0),
    unpricedTokens: (previous?.unpricedTokens ?? 0) + (usd === undefined ? tokens : 0),
  };
}

const validCount = (value: unknown) => typeof value === "number" && Number.isFinite(value) && value > 0 ? value : 0;

let queue: Promise<void> = Promise.resolve();
// 记账失败只记日志，不影响模型回复；写入按调用顺序串行，进程内单例（与工作区写入相同，不支持多进程并发）。
export function recordModelUsage(model: UsageModel, usage: Partial<TokenUsage> | undefined): void {
  const tokens: TokenUsage = {
    input: validCount(usage?.input), output: validCount(usage?.output),
    cacheRead: validCount(usage?.cacheRead), cacheWrite: validCount(usage?.cacheWrite),
  };
  if (tokens.input + tokens.output + tokens.cacheRead + tokens.cacheWrite <= 0) return;
  const now = new Date();
  const day = localDateKey(now);
  const oldest = localDateKey(new Date(now.getFullYear(), now.getMonth(), now.getDate() - keepDays));
  queue = queue.then(async () => {
    const current = await loadLedger();
    const entries = current.days[day] ?? {};
    const days = Object.fromEntries(Object.entries({
      ...current.days,
      [day]: { ...entries, [model.modelId]: accumulate(entries[model.modelId], model, tokens) },
    }).filter(([key]) => key >= oldest));
    const next: Ledger = { days };
    await writeAtomic(ledgerPath, JSON.stringify(next), { mode: 0o600 });
    cached = Promise.resolve(next);
  }).catch(error => console.error("记录每日模型用量失败", error));
}

// 某天的用量按厂商分组，厂商与模型都按 Token 从多到少排列。
export async function readDailyUsage(date: string): Promise<DailyUsage> {
  const entries = (await loadLedger()).days[date] ?? {};
  const models = Object.entries(entries)
    .map(([modelId, entry]) => ({ ...entry, modelId, tokens: entry.input + entry.output + entry.cacheRead + entry.cacheWrite }))
    .sort((a, b) => b.tokens - a.tokens);
  const vendors = [...new Set(models.map(model => model.vendor))].map(vendor => {
    const own = models.filter(model => model.vendor === vendor);
    return {
      vendor,
      tokens: own.reduce((sum, model) => sum + model.tokens, 0),
      usd: own.reduce((sum, model) => sum + model.usd, 0),
      models: own,
    };
  }).sort((a, b) => b.tokens - a.tokens);
  return {
    date,
    vendors,
    totals: {
      requests: models.reduce((sum, model) => sum + model.requests, 0),
      tokens: models.reduce((sum, model) => sum + model.tokens, 0),
      usd: models.reduce((sum, model) => sum + model.usd, 0),
      unpricedTokens: models.reduce((sum, model) => sum + model.unpricedTokens, 0),
    },
  };
}
