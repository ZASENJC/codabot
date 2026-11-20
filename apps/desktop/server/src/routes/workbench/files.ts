import { Router } from "express";
import { z } from "zod";
import { workbenchFileNames, type workbenchFileName } from "@coda/contracts/desktop";
import u from "@/utils";
import { sendFile } from "@/utils/fileHttp";
import { validateFields } from "@/lib/middleware";
import { error } from "@/lib/responseFormat";

// 已安装工作台的脚本与样式，页面按 revision 参数区分版本；设备互联与接力页面同样从这里加载。
export default Router().get("/", validateFields({ name: z.enum(workbenchFileNames) }, "query"), async (req, res) => {
  const name = req.query.name as workbenchFileName;
  const file = await u.workbench.installedWorkbenchFile(name);
  if (!file) return res.status(404).json(error("工作台尚未下载", null, 404));
  res.set("Cache-Control", "no-cache");
  res.type(name.endsWith(".js") ? "text/javascript" : "text/css");
  await sendFile(res, file);
});
