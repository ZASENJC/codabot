import { Router } from "express";

export default Router().post("/", () => {
  throw Object.assign(new Error("当前站点尚未提供音乐来源上传能力"), { status: 501 });
});
