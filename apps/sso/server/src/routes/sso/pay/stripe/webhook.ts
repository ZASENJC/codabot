import { Router } from "express";
import u from "@/utils";

// Stripe Webhook：按原始报文校验 Stripe-Signature；验签失败回 400，其余 200 确认收到。
export default Router().post("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const ip = req.ip || "unknown";
  const rawBody = u.sso.rawBodyText(req);
  const signature = req.get("stripe-signature") ?? "";
  if (rawBody === null || !signature || signature.length > 2048) {
    await runtime.payments.auditRejectedNotification({ ip, method: req.method, reason: "invalid_body" });
    res.locals.paymentNotificationAudited = true;
    res.status(400).json({ received: false });
    return;
  }
  const result = await runtime.payments.notifyStripe(signature, rawBody, ip);
  res.locals.paymentNotificationAudited = true;
  res.status(result.accepted ? 200 : 400).json({ received: result.accepted });
});
