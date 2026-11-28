import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";
import { embeddingModelId, indexMemories } from "@/utils/memoryVector";

// 记忆检索可选的向量模型（账号模型与自定义供应商的向量模型），以及当前所选模型已为多少条有效记忆生成了向量。
// 设置页打开或刚换了模型时会读这里，顺带在后台补齐还没有向量的记忆（单飞，已在补或刚失败过时什么都不做）。
export default Router().get("/", async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  indexMemories();
  const controller = new AbortController();
  res.on("close", () => controller.abort());
  const { models, gatewayError } = await u.desktopAi.listDesktopEmbeddingModels(controller.signal);
  const selected = embeddingModelId();
  const stats = selected ? await u.memoryStore.embeddingStats(selected) : undefined;
  res.set("Cache-Control", "no-store");
  res.json(success({ models, selected: selected ?? null, ...(stats ? { indexed: stats.indexed ?? 0, total: stats.total } : {}), ...(gatewayError ? { gatewayError } : {}) }));
});
