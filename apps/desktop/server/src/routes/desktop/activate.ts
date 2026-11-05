import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

// Windows 再次启动时由启动器调用：应用已在后台运行就显示窗口，不开第二个实例。
export default Router().post("/", (req, res) => {
  u.desktop.getDesktopRuntime(req).activateWindow?.();
  res.json(success(null));
});
