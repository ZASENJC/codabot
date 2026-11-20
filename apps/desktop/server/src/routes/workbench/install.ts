import { Router } from "express";
import u from "@/utils";
import { error, success } from "@/lib/responseFormat";

// 从更新源下载与本版本一致的工作台签名包；立即返回状态，页面轮询直到下载结束。
export default Router().post("/", async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) return res.status(403).json(error("请在电脑本机下载工作台", null, 403));
  void u.workbench.startWorkbenchDownload();
  res.json(success(await u.workbench.getWorkbenchState()));
});
