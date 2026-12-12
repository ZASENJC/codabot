import type { HarnessAccountQuota, HarnessQuotaBucket, HarnessQuotaGroup } from "@coda/contracts/harnessAcp";

export type QuotaTone = "normal" | "warning" | "danger" | "muted";

export interface QuotaPillSummary {
  percent: number;
  tone: QuotaTone;
  bucketName: string;
  groupName: string;
}

const groupLabelMap: Record<string, string> = {
  "gemini models": "Gemini 模型",
  "claude and gpt models": "Claude 与 GPT 模型",
};

const bucketLabelMap: Record<string, string> = {
  "five hour limit remaining": "5 小时窗口",
  "weekly limit remaining": "每周限额",
  "current session": "5 小时窗口",
  "current week": "每周限额",
  "current week (all models)": "每周限额（全部模型）",
  "current week (sonnet only)": "每周限额（Sonnet）",
  "current week (opus only)": "每周限额（Opus）",
  "extra usage": "额外用量",
};

const readableLabelRe = /[\p{L}\p{N}]/u;

function fallbackWindowLabel(window: string): string {
  if (window === "5h") return "5 小时窗口";
  if (window === "weekly") return "每周限额";
  if (window === "extra") return "额外用量";
  return "额度窗口";
}

export function formatGroupName(name: string): string {
  const key = name.trim().toLowerCase();
  return groupLabelMap[key] ?? name;
}

export function formatBucketName(bucket: HarnessQuotaBucket): string {
  const raw = bucket.name.trim();
  const key = raw.toLowerCase();
  if (bucketLabelMap[key]) return bucketLabelMap[key];
  if (/^current week\s*\((.+)\)$/i.test(raw)) {
    const inner = raw
      .replace(/^current week\s*\((.+)\)$/i, "$1")
      .trim()
      .replace(/\s+only$/i, "");
    return `每周限额（${inner}）`;
  }
  if (!readableLabelRe.test(raw)) {
    return fallbackWindowLabel(bucket.window);
  }
  return raw;
}

export function remainingPercentOf(bucket: HarnessQuotaBucket): number | null {
  if (bucket.disabled) return null;
  if (typeof bucket.remainingFraction === "number" && Number.isFinite(bucket.remainingFraction)) {
    return Math.round(Math.min(1, Math.max(0, bucket.remainingFraction)) * 100);
  }
  if (typeof bucket.usedPercent === "number" && Number.isFinite(bucket.usedPercent)) {
    return Math.round(Math.min(100, Math.max(0, 100 - bucket.usedPercent)));
  }
  return null;
}

export function usedPercentOf(bucket: HarnessQuotaBucket): number | null {
  if (bucket.disabled) return null;
  if (typeof bucket.usedPercent === "number" && Number.isFinite(bucket.usedPercent)) {
    return Math.round(Math.min(100, Math.max(0, bucket.usedPercent)));
  }
  const rem = remainingPercentOf(bucket);
  return rem === null ? null : 100 - rem;
}

export function bucketTone(bucket: HarnessQuotaBucket): QuotaTone {
  if (bucket.disabled) return "muted";
  const rem = remainingPercentOf(bucket);
  if (rem === null) return "muted";
  if (rem <= 5) return "danger";
  if (rem <= 20) return "warning";
  return "normal";
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function formatLocalClock(ms: number, nowMs: number): string {
  const target = new Date(ms);
  const now = new Date(nowMs);
  const clock = `${pad2(target.getHours())}:${pad2(target.getMinutes())}`;
  const sameDay =
    target.getFullYear() === now.getFullYear() &&
    target.getMonth() === now.getMonth() &&
    target.getDate() === now.getDate();
  if (sameDay) return clock;
  return `${target.getMonth() + 1}/${target.getDate()} ${clock}`;
}

export function formatResetLabel(bucket: HarnessQuotaBucket, nowMs = Date.now()): string {
  if (bucket.resetTime) {
    const ms = Date.parse(bucket.resetTime);
    if (Number.isFinite(ms)) {
      const diffMs = ms - nowMs;
      if (diffMs <= 60_000) return "即将重置";
      const totalMins = Math.ceil(diffMs / 60_000);
      const days = Math.floor(totalMins / (60 * 24));
      const hours = Math.floor((totalMins % (60 * 24)) / 60);
      const mins = totalMins % 60;
      const clock = formatLocalClock(ms, nowMs);
      if (days > 0) {
        return hours > 0 ? `${days} 天 ${hours} 小时后重置 · ${clock}` : `${days} 天后重置 · ${clock}`;
      }
      if (hours > 0) {
        return mins > 0 ? `${hours} 小时 ${mins} 分钟后重置 · ${clock}` : `${hours} 小时后重置 · ${clock}`;
      }
      return `${mins} 分钟后重置 · ${clock}`;
    }
  }
  if (bucket.resetText) {
    return bucket.resetText.replace(/^(?:resets|refreshes|renews)\s+/i, "重置于 ");
  }
  return "";
}

export function formatFetchedAt(fetchedAt: number, nowMs = Date.now()): string {
  if (!fetchedAt) return "";
  const diffSec = Math.max(0, Math.floor((nowMs - fetchedAt) / 1000));
  if (diffSec < 15) return "刚刚更新";
  if (diffSec < 60) return `${diffSec} 秒前更新`;
  const target = new Date(fetchedAt);
  return `更新于 ${pad2(target.getHours())}:${pad2(target.getMinutes())}`;
}

function preferGroupForModel(
  groups: readonly HarnessQuotaGroup[],
  source: string,
  activeModel: string,
): HarnessQuotaGroup | undefined {
  if (!groups.length) return undefined;
  const lower = activeModel.trim().toLowerCase();
  if (source === "acp:agy") {
    return groups.find(g => g.name.toLowerCase().includes("gemini")) ?? groups[0];
  }
  if (source === "tui:agy") {
    if (lower.includes("claude") || lower.includes("opus") || lower.includes("sonnet") || lower.includes("haiku") || lower.includes("gpt")) {
      return groups.find(g => {
        const n = g.name.toLowerCase();
        return n.includes("claude") || n.includes("gpt");
      }) ?? groups[0];
    }
    if (lower.includes("gemini") || lower.includes("orchestrator") || !lower) {
      return groups.find(g => g.name.toLowerCase().includes("gemini")) ?? groups[0];
    }
  }
  return groups[0];
}

/** 挑出最适合展示在顶栏紧凑胶囊里的关键额度百分比（按当前模型分组取最紧窗口）。 */
export function primaryPillSummary(
  quota: HarnessAccountQuota | null | undefined,
  activeModel = "",
): QuotaPillSummary | null {
  if (!quota || !quota.groups.length) return null;
  const preferred = preferGroupForModel(quota.groups, quota.source, activeModel);
  const candidates = preferred ? [preferred, ...quota.groups.filter(g => g !== preferred)] : quota.groups;

  for (const group of candidates) {
    let chosen: { bucket: HarnessQuotaBucket; rem: number } | null = null;
    for (const bucket of group.buckets) {
      if (bucket.window === "extra") continue;
      const rem = remainingPercentOf(bucket);
      if (rem === null) continue;
      if (!chosen || rem < chosen.rem) {
        chosen = { bucket, rem };
      }
    }
    if (chosen) {
      return {
        percent: chosen.rem,
        tone: bucketTone(chosen.bucket),
        bucketName: formatBucketName(chosen.bucket),
        groupName: formatGroupName(group.name),
      };
    }
  }

  // 兜底：若分组内仅剩额外用量或全部窗口停用
  for (const group of candidates) {
    for (const bucket of group.buckets) {
      const rem = remainingPercentOf(bucket);
      if (rem !== null) {
        return {
          percent: rem,
          tone: bucketTone(bucket),
          bucketName: formatBucketName(bucket),
          groupName: formatGroupName(group.name),
        };
      }
    }
  }
  return null;
}
