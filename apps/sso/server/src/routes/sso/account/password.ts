import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  currentPassword: z.string().min(1, "请输入当前密码").max(128, "密码长度须为 8–128 位"),
  newPassword: z.string().min(8, "密码长度须为 8–128 位").max(128, "密码长度须为 8–128 位"),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  if (session.tenant !== "coda") throw Object.assign(new Error("仅 Coda Bot 账号支持修改密码"), { status: 403 });
  await runtime.codaProvider.changePassword(session.userId, session.id, schema.parse(req.body));
  res.json(success({ changed: true }));
});
