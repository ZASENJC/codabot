import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { success } from "@/lib/responseFormat";
import { validateFields } from "@/lib/middleware";

const schema = z.object({
  packageId: z.string().uuid("套餐 ID 格式无效").optional(),
  amountYuan: z.number().int("充值金额必须为整数元").min(1, "充值金额至少 1 元").max(10_000_000, "充值金额超出上限").optional(),
  payType: z.enum(["alipay", "wxpay", "stripe"], { message: "不支持的支付方式" }),
  requestId: z.string().uuid("requestId 必须是合法的 UUID"),
}).strict();

export default Router().post(
  "/",
  validateFields(schema.shape),
  async (req, res) => {
    const runtime = u.sso.runtime(req);
    const session = u.sso.session(req);
    const input = schema.parse(req.body);
    if ((input.packageId === undefined) === (input.amountYuan === undefined)) {
      throw Object.assign(new Error("请选择一个套餐或输入充值金额"), { status: 400 });
    }
    const result = await runtime.payments.createOrder(session, input);
    res.json(success(result));
  },
);
