import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

// 工作台的来源、安装与下载状态；首次读取时按需在后台更新或自动下载。
export default Router().get("/", async (_req, res) => {
  res.json(success(await u.workbench.getWorkbenchState()));
});
