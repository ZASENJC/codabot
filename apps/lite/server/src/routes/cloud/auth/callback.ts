import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import type { CallbackErrorCode } from "@/utils/cloud/identity";

const querySchema = z.strictObject({
  code: z.string().min(1).max(256).optional(),
  state: z.string().min(1).max(512).optional(),
  iss: z.string().min(1).max(512).optional(),
  error: z.string().min(1).max(128).optional(),
  error_description: z.string().min(1).max(512).optional(),
});

const allowedReasonCodes = new Set<CallbackErrorCode>(["invalid_callback", "expired", "access_denied", "upstream_error"]);

export default Router().get("/", async (req, res) => {
  const runtime = u.cloud.runtime(req);
  const parsed = querySchema.safeParse(req.query ?? {});
  if (!parsed.success) {
    res.redirect(302, "/?auth_error=invalid_callback");
    return;
  }
  try {
    const { commitTicket } = await runtime.identity.completeCallback(parsed.data);
    res.redirect(302, "/?auth_ticket=" + encodeURIComponent(commitTicket));
  } catch (error) {
    const rawReason = (error as { reasonCode?: CallbackErrorCode })?.reasonCode;
    const code: CallbackErrorCode = rawReason && allowedReasonCodes.has(rawReason) ? rawReason : "upstream_error";
    res.redirect(302, "/?auth_error=" + code);
  }
});
