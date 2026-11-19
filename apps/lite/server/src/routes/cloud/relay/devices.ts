import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

// 浏览器接力入口的电脑列表：用当前工作台会话直接读中继服务，设备状态与元数据都保存在中继服务。
export default Router().get("/", async (req, res) => {
  res.json(success(await u.cloud.runtime(req).relay.list(u.cloud.session(req).credentials.accessToken)));
});
