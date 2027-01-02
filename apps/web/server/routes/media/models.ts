import { Router } from "express";
import { success } from "@coda/server-kit/response";
import { catalog, linkedCatalog } from "../../catalog";

// 关联账号的目录要等各站点答复，页面先取主账号的，再用 `linked` 取这一份。
export default Router().get("/", async (req, res) => {
  const { session } = res.locals;
  const entries = await (req.query.linked === undefined ? catalog({ session }) : linkedCatalog(session));
  res.json(success(entries.map(item => item.view)));
});
