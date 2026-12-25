const amapToolPrefixes = [
  "mcp_maps_geo",
  "mcp_maps_regeocode",
  "mcp_maps_text_search",
  "mcp_maps_around_search",
  "mcp_maps_search_detail",
  "mcp_maps_direction_driving",
  "mcp_maps_direction_transit_integrated",
  "mcp_maps_weather",
  "mcp_maps_distance",
  "mcp_maps_direction_walking",
  "mcp_maps_direction_bicycling",
];

/** 由手机系统地图执行的同类工具，按各自的结果字段判断有没有可显示的内容。 */
const phoneToolFields: Record<string, string> = { nearbyPlaces: "pois", planRoute: "routes", localWeather: "forecasts" };

export function isAmapMapsToolName(name: string, result?: unknown): boolean {
  const field = phoneToolFields[name];
  if (field) {
    try {
      const raw = typeof result === "string" ? JSON.parse(result) : result;
      const rows = (raw?.details ?? raw)?.[field];
      return Array.isArray(rows) && rows.length > 0;
    } catch { return false; }
  }
  if (!name.startsWith("mcp_maps_")) return false;
  if (amapToolPrefixes.some(prefix => name.startsWith(`${prefix}_`))) return true;
  try {
    const raw = typeof result === "string" ? JSON.parse(result) : result;
    const toolName = raw && typeof raw === "object" && "details" in raw && raw.details && typeof raw.details === "object" && "toolName" in raw.details ? raw.details.toolName : undefined;
    return typeof toolName === "string" && toolName.startsWith("maps_");
  } catch { return false; }
}
