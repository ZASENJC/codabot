import { Router } from "express";
import u from "@/utils";
import { error, success } from "@/lib/responseFormat";

// 删除本机已下载的工作台；工程文件、会话与设置保留。
export default Router().post("/", async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) return res.status(403).json(error("请在电脑本机删除工作台", null, 403));
  await u.workbench.removeWorkbench();
  res.json(success(await u.workbench.getWorkbenchState()));
});
