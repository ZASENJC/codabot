import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { success } from "@/lib/responseFormat";
import { validateFields } from "@/lib/middleware";

const schema = z.object({
  packageId: z.string().uuid("套餐 ID 格式无效"),
  payType: z.enum(["alipay", "wxpay"], { message: "不支持的支付方式" }),
  requestId: z.string().uuid("requestId 必须是合法的 UUID"),
}).strict();

export default Router().post(
  "/",
  validateFields(schema.shape),
  async (req, res) => {
    const runtime = u.sso.runtime(req);
    const session = u.sso.session(req);
    const input = schema.parse(req.body);
    const result = await runtime.payments.createOrder(session, input);
    res.json(success(result));
  },
);
