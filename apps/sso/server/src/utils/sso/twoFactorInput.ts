import { z } from "zod";

// 已启用双重验证后，新增、替换或删除验证方式都要当前密码加任一已启用方式（或恢复码）核验。
export const stepUpSchema = z.strictObject({
  password: z.string().min(1).max(128),
  method: z.enum(["totp", "passkey", "recovery"]),
  code: z.string().trim().min(1).max(8192),
  challengeToken: z.string().min(16).max(2048).optional(),
});

export type StepUpInput = z.infer<typeof stepUpSchema>;
