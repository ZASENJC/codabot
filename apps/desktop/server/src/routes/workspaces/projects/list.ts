import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

// 本机最近项目：接力页面全部可见；设备互联只看到共享目录内的项目，打开时仍逐目录校验。
export default Router().get("/", async (req, res) => {
  const projects = u.workspaceProjects.getKnownProjects();
  const visible = [];
  for (const project of projects) {
    if (await u.workspace.resolveWorkspace(req, project.directory).then(() => true, () => false)) visible.push(project);
  }
  res.set("Cache-Control", "no-store").json(success(visible));
});
