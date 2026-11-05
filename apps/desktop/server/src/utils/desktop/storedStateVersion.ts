type StateStep = (raw: Record<string, unknown>) => Record<string, unknown>;

// 本机加密记录的结构版本升级：没有 version 字段的记录视为 0，逐级套用转换后写上当前版本。
// 记录来自更新版本的应用（降级使用）时直接抛错，不当作旧记录处理。
// 改动记录结构时：递增当前版本，并在 steps 里补上"旧版本 → 下一版本"的转换。
export function upgradeStoredState(raw: unknown, current: number, steps: Record<number, StateStep>, label: string): unknown {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return raw;
  let next = raw as Record<string, unknown>;
  const found = typeof next.version === "number" ? next.version : 0;
  if (found > current) throw new Error(`${label}来自更新版本的应用，请升级应用后再使用；记录未改动`);
  for (let version = found; version < current; version++) {
    const step = steps[version];
    if (step) next = step(next);
  }
  return { ...next, version: current };
}
