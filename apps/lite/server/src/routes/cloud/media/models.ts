import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

export default Router().get("/", async (req, res) => {
  u.cloud.runtime(req);
  u.cloud.session(req);
  // ACT: Rust 网关 MVP 仅开放文本模型，图片、视频、语音与音乐接口待第二期补齐；返回空列表以便 Web 前端隐藏不可用模式。
  res.json(success([]));
});
