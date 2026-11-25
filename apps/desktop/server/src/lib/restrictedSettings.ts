import { isDeepStrictEqual } from "node:util";
import { redactSecrets } from "@/utils/mcp/operations";

// 这些设置会影响主人的后续会话、本机程序或全局记忆，设备只可原样带回。
const protectedSettings = {
  mcp: "MCP 配置只能在电脑本机上修改",
  agentSystemPrompt: "系统提示词只能在电脑本机上修改",
  agent: "对话内核只能在电脑本机上切换",
  botPermissionMode: "权限模式只能在电脑本机上切换",
  desktopUpdateSource: "更新源只能在电脑本机上修改",
  desktopUpdateCustomUrl: "更新源只能在电脑本机上修改",
  personalization: "全局个性化配置只能在电脑本机上修改",
  ffmpeg: "FFmpeg 运行环境只能在电脑本机上修改",
  workbench: "工作台开关只能在电脑本机上修改",
};
const secretKey = /(?:api.?key|access.?token|refresh.?token|password|secret|authorization|cookie)$|^token$/i;
const recordValue = (value: unknown): Record<string, unknown> | undefined =>
  value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : undefined;

export function deviceSettings(settings: Record<string, unknown>): Record<string, unknown> {
  return redactSecrets(settings) as Record<string, unknown>;
}

function restoreSecrets(incoming: unknown, current: unknown): unknown {
  if (isDeepStrictEqual(incoming, redactSecrets(current))) return current;
  if (!isDeepStrictEqual(redactSecrets(current), current)
    && (Array.isArray(incoming) !== Array.isArray(current) || Boolean(recordValue(incoming)) !== Boolean(recordValue(current)))) {
    throw Object.assign(new Error("本机凭据只能在电脑本机上修改"), { status: 403 });
  }
  if (Array.isArray(incoming)) {
    const previous = Array.isArray(current) ? current : [];
    for (const old of previous.slice(incoming.length)) restoreSecrets(undefined, old);
    return incoming.map((value, index) => restoreSecrets(value, previous[index]));
  }
  const record = recordValue(incoming);
  const previous = recordValue(current);
  if (!record) {
    if (!isDeepStrictEqual(redactSecrets(current), current) && !isDeepStrictEqual(incoming, current)) {
      throw Object.assign(new Error("本机凭据只能在电脑本机上修改"), { status: 403 });
    }
    return incoming;
  }
  const keys = new Set([...Object.keys(record), ...Object.keys(previous ?? {})]);
  return Object.fromEntries([...keys].flatMap(key => {
    const value = record[key];
    const old = previous?.[key];
    if (secretKey.test(key)) {
      if (!isDeepStrictEqual(value, old) && !isDeepStrictEqual(value, old ? "[REDACTED]" : "")) {
        throw Object.assign(new Error("本机凭据只能在电脑本机上修改"), { status: 403 });
      }
      return previous && Object.hasOwn(previous, key) ? [[key, old]] : [];
    }
    const restored = restoreSecrets(value, old);
    return Object.hasOwn(record, key) ? [[key, restored]] : [];
  }));
}

// 同账号接力可修改全部设置。通用设置读取时凭据脱敏（页面用不到明文），回存时按原值保留，避免整份回存把凭据写成脱敏占位；
// 这不是凭据的信任边界，插件、MCP 服务器、A2A 等管理接口对接力与电脑本机一致。
export function keepDeviceSecrets(incoming: Record<string, unknown>, current: Record<string, unknown>): Record<string, unknown> {
  return restoreSecrets(incoming, current) as Record<string, unknown>;
}

export function protectDeviceSettings(incoming: Record<string, unknown>, current: Record<string, unknown>): Record<string, unknown> {
  const visible = deviceSettings(current);
  for (const [key, message] of Object.entries(protectedSettings)) {
    if (!isDeepStrictEqual(incoming[key], visible[key]) && !isDeepStrictEqual(incoming[key], current[key])) {
      throw Object.assign(new Error(message), { status: 403 });
    }
  }
  const restored = keepDeviceSecrets(incoming, current);
  return Object.fromEntries(Object.entries(restored).map(([key, value]) => [key, Object.hasOwn(protectedSettings, key) ? current[key] : value]));
}
