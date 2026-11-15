import type { CloudDatabase } from "@/utils/cloud/database";

// 线上 Web 工作台设置：与桌面设置同一结构，按用户整份保存。只在本机有意义的字段不保存，避免误导页面。
const localOnlyKeys = ["mcp", "desktopUpdateSource", "desktopUpdateCustomUrl", "agentSystemPrompt", "tide"];
const preservedMetaKeys = ["relayDevicesMeta", "relayClientsMeta"] as const;
export const maxWorkbenchSettingsBytes = 512 * 1024;

export function createWorkbenchSettings({ db, upsertShadowUser }: CloudDatabase) {
  function get(userId: string): Record<string, unknown> {
    const row = db.query<{ data: string }, [string]>("SELECT data FROM workbenchSettings WHERE userId=?").get(userId);
    const parsed = row ? JSON.parse(row.data) as Record<string, unknown> : {};
    delete parsed.tide;
    return parsed;
  }

  function save(userId: string, settings: Record<string, unknown>) {
    return db.transaction(() => {
      const existing = get(userId);
      const value = Object.fromEntries(Object.entries(settings).filter(([key]) => !localOnlyKeys.includes(key)));
      for (const key of preservedMetaKeys) {
        if (!Object.hasOwn(value, key) && Object.hasOwn(existing, key)) {
          value[key] = existing[key];
        }
      }
      const data = JSON.stringify(value);
      if (Buffer.byteLength(data) > maxWorkbenchSettingsBytes) throw Object.assign(new Error("设置内容过大，请清理后再保存"), { status: 413 });
      upsertShadowUser(userId);
      db.query("INSERT INTO workbenchSettings(userId,data,updatedAt) VALUES(?,?,?) ON CONFLICT(userId) DO UPDATE SET data=excluded.data,updatedAt=excluded.updatedAt")
        .run(userId, data, Date.now());
      return value;
    })();
  }

  return { get, save };
}
