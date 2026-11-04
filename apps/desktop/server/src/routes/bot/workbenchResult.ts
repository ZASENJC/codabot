import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const inputSchema = z.object({
  callId: z.uuid(),
  result: z.json().optional(),
  error: z.string().min(1).max(8000).optional(),
});

// 页面回传 Coda 工作台调用的结果；调用号只随本轮对话流下发给发起对话的页面。
export default Router().post("/", validateFields(inputSchema.shape), (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { callId, ...response } = req.body as z.infer<typeof inputSchema>;
  u.bot.finishWorkbenchCall(callId, response);
  res.json(success());
});
