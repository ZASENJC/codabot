import { tenantLabels } from "@coda/identity/types";
import type { SsoAdminTenantId, SsoAdminUsageItem, SsoAdminUsageRate } from "./adminApi";

export type UsageTone = "success" | "info" | "warning" | "danger" | "neutral";

// 任务用量单价（视频按秒、按次、按分辨率分档），unit 为「积分」或「美元」，scale 为积分换算比例。
export function formatUsageRates(rates: SsoAdminUsageRate[], unit: string, scale = 1): string {
  const value = (raw: number) => Number((raw * scale).toPrecision(12));
  return rates.map(rate => {
    const terms = [
      ...(rate.base !== undefined ? [`${value(rate.base)} ${unit}`] : []),
      ...(rate.perSecond !== undefined ? [`${value(rate.perSecond)} ${unit}/秒`] : []),
      ...(rate.perRequest !== undefined ? [`${value(rate.perRequest)} ${unit}/次`] : []),
    ];
    return `${rate.tier === "base" ? "" : `${rate.tier} `}${terms.join(" + ")}`;
  }).join(" · ");
}

export const mediaTypeLabels: Record<string, string> = {
  text: "文本",
  image: "图片",
  video: "视频",
  audio: "音频",
  music: "音乐",
};

export function tenantLabelOf(tenant: SsoAdminTenantId | string): string {
  if (tenant === "coda" || tenant === "siteA" || tenant === "siteB") return tenantLabels[tenant];
  return tenant || "-";
}

// 接口时间为 UTC ISO 字符串，按浏览器本地时区显示为 YYYY-MM-DD HH:mm:ss。
export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return "-";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return String(iso);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} `
    + `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function formatInt(value: number | null | undefined): string {
  const num = Number(value ?? 0);
  if (!Number.isFinite(num)) return "0";
  return Math.trunc(num).toLocaleString("en-US");
}

export function usageStateMeta(row: SsoAdminUsageItem): { label: string; tone: UsageTone } {
  switch (row.state) {
    case "succeeded":
      return { label: "消耗", tone: "success" };
    case "running":
      return { label: "进行中", tone: "info" };
    case "failed":
      return { label: "失败", tone: "danger" };
    case "cancelled":
      return { label: "已取消", tone: "neutral" };
    case "unknown":
      return { label: row.resolvable ? "待处置" : "待核实", tone: "warning" };
    default:
      return { label: row.state || "-", tone: "neutral" };
  }
}

export function extractOriginHost(origin: string | null | undefined): string {
  if (!origin) return "";
  try {
    return new URL(origin).host;
  } catch {
    return origin;
  }
}

export function formatUsageChannel(row: SsoAdminUsageItem): {
  primary: string;
  secondary: string;
  full: string;
} {
  const host = extractOriginHost(row.upstreamOrigin);
  if (row.tenant !== "coda") {
    const siteName = tenantLabelOf(row.tenant);
    return {
      primary: siteName,
      secondary: host || "站点直连",
      full: host ? `${siteName} (${host})` : siteName,
    };
  }
  const shortId = row.channelId ? `#${row.channelId.slice(0, 6)}` : "";
  const primary = row.channelName || shortId || "-";
  const secondary = row.channelName ? (host || shortId) : host;
  const fullParts = [row.channelName, shortId, host ? `(${host})` : ""].filter(Boolean);
  return {
    primary,
    secondary,
    full: fullParts.join(" ") || "-",
  };
}

export function formatUsageUser(row: SsoAdminUsageItem): {
  name: string;
  initial: string;
  shortTag: string;
  tooltip: string;
} {
  const rawName = row.user?.username?.trim() || row.user?.displayName?.trim() || "";
  const name = rawName || row.userId.slice(0, 8);
  const firstChar = Array.from(name)[0] ?? "U";
  const initial = firstChar.toUpperCase();
  const numericSubject = row.user?.subject && /^\d+$/.test(row.user.subject) ? row.user.subject : "";
  const shortTag = numericSubject ? `#${numericSubject}` : `#${row.userId.slice(0, 6)}`;
  const tooltipParts = [
    rawName ? `用户：${rawName}` : "",
    row.user?.displayName && row.user.displayName !== rawName ? `显示名：${row.user.displayName}` : "",
    row.user?.email ? `邮箱：${row.user.email}` : "",
    `站点：${tenantLabelOf(row.tenant)}`,
    `用户 ID：${row.userId}`,
  ].filter(Boolean);
  return {
    name,
    initial,
    shortTag,
    tooltip: tooltipParts.join("\n"),
  };
}

export function formatUsageGroup(row: SsoAdminUsageItem): {
  badge: string;
  subGroup: string;
  ratioText: string;
  fixedRatioText: string;
} {
  const localLabel = row.groupLabel?.trim() || "";
  const upstream = row.upstreamGroup?.trim() || "";
  const badge = localLabel || upstream || (row.tenant === "coda" ? "-" : tenantLabelOf(row.tenant));
  const subGroup = upstream && upstream !== badge ? upstream : "";
  const hasRatio = typeof row.groupRatio === "number" && Number.isFinite(row.groupRatio);
  const cleanRatio = hasRatio ? `${Number(row.groupRatio!.toFixed(4))}x` : "";
  const fixedRatio = hasRatio ? `${row.groupRatio!.toFixed(4)}x` : "-";
  return {
    badge,
    subGroup,
    ratioText: cleanRatio,
    fixedRatioText: fixedRatio,
  };
}

export function formatUsageStream(row: SsoAdminUsageItem): {
  label: string;
  isStream: boolean;
  tps: string;
} {
  const isStream = row.stream === true;
  const label = row.stream === true ? "流" : row.stream === false ? "非流" : "-";
  let tps = "";
  if (row.outputTokens > 0 && row.durationMs && row.durationMs > 0) {
    const rate = row.outputTokens / (row.durationMs / 1000);
    if (Number.isFinite(rate) && rate > 0) {
      tps = rate >= 10 ? `${Math.round(rate)} t/s` : `${rate.toFixed(1)} t/s`;
    }
  }
  return { label, isStream, tps };
}

export function formatCacheRateBadge(row: SsoAdminUsageItem): string {
  if (!(row.inputTokens > 0) || !(row.cachedTokens > 0)) return "";
  const pct = Math.min(row.cachedTokens, row.inputTokens) / row.inputTokens * 100;
  return `${Number(pct.toFixed(2))}%`;
}

export function formatSeconds(ms: number | null | undefined): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms <= 0) return "-";
  const sec = ms / 1000;
  return sec < 1 ? `${sec.toFixed(2)}s` : `${sec.toFixed(1)}s`;
}

export function latencyToneOf(durationMs: number | null | undefined): "fast" | "warn" | "slow" | "idle" {
  if (typeof durationMs !== "number" || !(durationMs > 0)) return "idle";
  if (durationMs <= 10_000) return "fast";
  if (durationMs <= 30_000) return "warn";
  return "slow";
}

export function formatRateNumber(value: number | null | undefined, padDecimals = false): string {
  if (typeof value !== "number" || !Number.isFinite(value)) return "-";
  if (!padDecimals) return String(Number(value.toPrecision(12)));
  const clean = Number(value.toPrecision(12));
  const parts = String(clean).split(".");
  if ((parts[1]?.length ?? 0) >= 4) return String(clean);
  return clean.toFixed(4);
}

export function formatInlinePricingSummary(row: SsoAdminUsageItem): {
  main: string;
  extra: string;
} {
  const p = row.pricing;
  if (!p) return { main: "-", extra: "" };
  if (p.mode === "perCall") {
    if (p.callPrice !== null) {
      return {
        main: `按次 · 积分 ${formatRateNumber(p.callPrice)}/次`,
        extra: p.requestedCount && p.requestedCount > 1 ? `×${p.requestedCount}` : "",
      };
    }
    return { main: "按次计费", extra: "" };
  }
  if (p.inputPer1m !== null && p.outputPer1m !== null) {
    const prefix = p.matchedTier ? `${p.matchedTier} · ` : "";
    const extraItems =
      (p.cacheReadPer1m !== null ? 1 : 0) +
      (p.cacheWritePer1m !== null ? 1 : 0) +
      (p.tiers.length > 1 ? 1 : 0) +
      (p.timeBased ? 1 : 0);
    return {
      main: `${prefix}积分 ${formatRateNumber(p.inputPer1m)} / 积分 ${formatRateNumber(p.outputPer1m)}/M`,
      extra: extraItems > 0 ? `+${extraItems}` : "",
    };
  }
  if (row.tenant !== "coda") {
    return { main: `${tenantLabelOf(row.tenant)} 实时计费`, extra: "" };
  }
  return { main: "-", extra: "" };
}

export function billingModeTitle(row: SsoAdminUsageItem): string {
  switch (row.pricing?.mode) {
    case "dynamic": return "动态计费";
    case "tokens": return "按量计费";
    case "perCall": return "按次计费";
    case "perSecond": return "按时长计费";
    case "site": return "站点实时计费";
    default: return "-";
  }
}
