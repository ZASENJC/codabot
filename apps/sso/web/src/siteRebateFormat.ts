const discountLabels: Record<number, string> = {
  10000: "原价",
  9000: "九折",
  8000: "八折",
  7000: "七折",
  6000: "六折",
  5000: "五折",
  4000: "四折",
  3000: "三折",
  2000: "二折",
  1000: "一折",
};

export function formatBpsPercent(bps: number): string {
  const percent = bps / 100;
  return `${Number.isInteger(percent) ? percent : percent.toFixed(2)}%`;
}

export function formatBpsDiscount(bps: number): string {
  return discountLabels[bps] ?? `${formatBpsPercent(bps)} 折扣价`;
}

export function formatPromoDateTime(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "未配置";
  return date.toLocaleString("zh-CN", {
    year: "numeric",
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}
