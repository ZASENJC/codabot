import { z } from "zod";
import type { CloudDatabase } from "@/utils/cloud/database";

export const cloudPreferencesSchema = z.strictObject({
  ui: z.strictObject({
    theme: z.enum(["light", "dark", "system"]).optional(),
    language: z.string().min(1).max(35).optional(),
    primaryColor: z.string().regex(/^#[a-f\d]{6}$/i).optional(),
    fontScale: z.number().min(50).max(200).optional(),
  }).optional(),
});

export function createCloudSettings({ db }: CloudDatabase) {
  function get(userId: string) {
    const row = db.query<{ revision: string; data: string }, [string]>("SELECT revision,data FROM userSettings WHERE userId=?").get(userId);
    return row ? { revision: row.revision, preferences: JSON.parse(row.data) } : { revision: "", preferences: {} };
  }

  function save(userId: string, preferences: z.infer<typeof cloudPreferencesSchema>, expectedRevision: string) {
    return db.transaction(() => {
      const previous = get(userId);
      if (previous.revision !== expectedRevision) throw Object.assign(new Error("设置已被修改，请刷新后再保存"), { status: 409 });
      const revision = crypto.randomUUID();
      db.query("INSERT INTO userSettings(userId,revision,data) VALUES(?,?,?) ON CONFLICT(userId) DO UPDATE SET revision=excluded.revision,data=excluded.data")
        .run(userId, revision, JSON.stringify(preferences));
      return { revision, preferences };
    })();
  }

  return { get, save };
}
