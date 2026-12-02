export function getVersionStageLabel(version?: string, channel?: string) {
  if (channel === "dev" || !version || /-dev\.\d+$/.test(version)) return "内测开发版";
  if (/-alpha\.\d+$/.test(version)) return "Alpha 内测版";
  if (/-beta\.\d+$/.test(version)) return "Beta 公测版";
  if (/-rc\.\d+$/.test(version)) return "RC 候选版";
  if (/^0\.\d+\.\d+$/.test(version)) return "内测开发版";
  return "正式版";
}
