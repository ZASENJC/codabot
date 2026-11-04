import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const querySchema = z.object({
  orderId: z.string().trim().toLowerCase().regex(/^[0-9a-f]{32}$/, "订单号格式无效"),
});

export default Router().get("/", validateFields(querySchema.shape, "query"), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  const { orderId } = querySchema.parse(req.query);
  const order = await runtime.payments.getOrderForUser(session, orderId);
  res.json(success(order));
});
