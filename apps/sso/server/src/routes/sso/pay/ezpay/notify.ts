import { Router } from "express";
import u from "@/utils";

function extractCandidateOrderId(source: unknown): unknown {
  if (!source || typeof source !== "object" || Array.isArray(source)) return undefined;
  return (source as Record<string, unknown>).out_trade_no;
}

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const ip = req.ip || "unknown";
  const rawContentLength = Number(req.get("content-length") ?? "0");
  if (
    (Number.isFinite(rawContentLength) && rawContentLength > 0) ||
    Boolean(req.get("transfer-encoding")) ||
    (req.body && typeof req.body === "object" && Object.keys(req.body).length > 0)
  ) {
    await runtime.payments.auditRejectedNotification({
      ip,
      method: req.method,
      reason: "unexpected_get_body",
      orderId: extractCandidateOrderId(req.query),
    });
    res.locals.paymentNotificationAudited = true;
    res.status(400).type("text/plain").send("fail");
    return;
  }
  const params = u.sso.flatParams(req.query);
  if (!params) {
    await runtime.payments.auditRejectedNotification({
      ip,
      method: req.method,
      reason: "invalid_query_params",
      orderId: extractCandidateOrderId(req.query),
    });
    res.locals.paymentNotificationAudited = true;
    res.status(400).type("text/plain").send("fail");
    return;
  }
  const result = await runtime.payments.notify(params, ip);
  res.locals.paymentNotificationAudited = true;
  res.status(200).type("text/plain").send(result.body);
});
