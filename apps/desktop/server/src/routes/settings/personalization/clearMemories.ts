import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 删除本地记忆：先按 revision 清空置顶的 memory.md（版本不符返回 409，此时什么都没删），再清空记忆库
// （所有 Coda、群聊与主人的条目，含失效的历史）。清空记忆库失败时置顶已清空，再删一次即可，记忆库条目数仍会提示还有内容。
const inputSchema = z.object({ revision: z.string().regex(/^[a-f0-9]{64}$/) });

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { revision } = inputSchema.parse(req.body);
  const document = await u.personalization.saveDocument("memory", "", revision);
  await u.memoryStore.clearMemories();
  res.set("Cache-Control", "no-store");
  res.json(success({ ...document, entries: await u.memoryStore.countMemories() }, "已删除"));
});
