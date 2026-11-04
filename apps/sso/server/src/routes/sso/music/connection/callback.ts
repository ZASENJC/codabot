import { Router } from "express";
import { formatSafeErrorSummary } from "@/lib/responseFormat";
import u from "@/utils";

const allowedQueryKeys = new Set(["state", "code", "error", "error_description"]);
const maxQueryLengths: Record<string, number> = {
  state: 512,
  code: 512,
  error: 128,
  error_description: 512,
};

function validateCallbackQuery(query: Record<string, unknown>): {
  valid: boolean;
  state?: string;
  code?: string;
  error?: string;
} {
  const keys = Object.keys(query);
  for (const key of keys) {
    if (!allowedQueryKeys.has(key)) {
      return { valid: false };
    }
    const value = query[key];
    if (typeof value !== "string" || value.length > maxQueryLengths[key]) {
      return { valid: false };
    }
  }
  const state = typeof query.state === "string" ? query.state : undefined;
  const code = typeof query.code === "string" ? query.code : undefined;
  const error = typeof query.error === "string" ? query.error : undefined;
  return { valid: true, state, code, error };
}

export default Router().get("/", async (req, res) => {
  const parsed = validateCallbackQuery(req.query as Record<string, unknown>);
  let completed = false;
  if (parsed.valid && typeof parsed.state === "string" && parsed.state.length > 0) {
    try {
      await u.sso.runtime(req).musicPartner.callback(parsed.state, parsed.code, parsed.error);
      completed = true;
    } catch (error) {
      if (((error as { status?: number })?.status ?? 500) >= 500) {
        console.error("音乐授权回调处理失败", formatSafeErrorSummary(error));
      }
    }
  }
  res
    .set({
      "Referrer-Policy": "no-referrer",
      "Content-Security-Policy": "default-src 'none'",
      "X-Content-Type-Options": "nosniff",
      "Cache-Control": "no-store",
    })
    .status(completed ? 200 : 400)
    .type("text/plain; charset=utf-8")
    .send(completed ? "音乐连接已完成，可以返回原页面。" : "音乐连接未完成，请返回原页面重试。");
});
