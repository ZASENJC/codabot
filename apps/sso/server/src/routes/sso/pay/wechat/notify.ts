import { Router } from "express";
import u from "@/utils";

// 微信支付回调：按原始报文验签与解密；成功回 204，失败回 4xx 让微信支付按策略重发。
export default Router().post("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const ip = req.ip || "unknown";
  const rawBody = u.sso.rawBodyText(req);
  if (rawBody === null) {
    await runtime.payments.auditRejectedNotification({ ip, method: req.method, reason: "invalid_body" });
    res.locals.paymentNotificationAudited = true;
    res.status(400).json({ code: "FAIL", message: "invalid body" });
    return;
  }
  const headers = new Headers();
  for (const name of ["wechatpay-timestamp", "wechatpay-nonce", "wechatpay-signature", "wechatpay-serial"]) {
    const value = req.get(name);
    if (value) headers.set(name, value);
  }
  const result = await runtime.payments.notifyWechat(headers, rawBody, ip);
  res.locals.paymentNotificationAudited = true;
  if (result.accepted) res.status(204).end();
  else res.status(401).json({ code: "FAIL", message: "verification failed" });
});
