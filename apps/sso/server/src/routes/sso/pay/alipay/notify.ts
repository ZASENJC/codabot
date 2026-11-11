import { Router } from "express";
import u from "@/utils";

// 支付宝异步通知：application/x-www-form-urlencoded 表单，处理成功回纯文本 success。
export default Router().post("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const ip = req.ip || "unknown";
  const params = u.sso.flatParams(req.body);
  if (!req.is("application/x-www-form-urlencoded") || !params) {
    await runtime.payments.auditRejectedNotification({ ip, method: req.method, reason: "invalid_body_params" });
    res.locals.paymentNotificationAudited = true;
    res.status(400).type("text/plain").send("fail");
    return;
  }
  const result = await runtime.payments.notifyAlipay(params, ip);
  res.locals.paymentNotificationAudited = true;
  res.status(200).type("text/plain").send(result.body);
});
