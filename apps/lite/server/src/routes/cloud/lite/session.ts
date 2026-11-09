import { createHash } from "node:crypto";
import { Router } from "express";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

// 轻量版 Coda：每个账号只有一个会话，落在一个按用户固定标识的线上工程里；对话、生成任务与结果素材都挂在这个工程下。
// ACT: 单会话由固定工程标识保证，前端只使用这一个工程；以后开放多会话时改为按会话列表分配工程。
function liteProjectId(userId: string) {
  const bytes = createHash("sha256").update(`liteCoda:${userId}`).digest().subarray(0, 16);
  bytes[6] = (bytes[6]! & 15) | 64;
  bytes[8] = (bytes[8]! & 63) | 128;
  const hex = bytes.toString("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

export default Router().post("/", (req, res) => {
  const access = u.cloud.access(req, "manage");
  if (access.channel !== "web") throw Object.assign(new Error("轻量版只在线上 Web 使用"), { status: 403 });
  const project = u.cloud.runtime(req).projects.create(u.cloud.session(req).userId, "Coda 轻量版", { id: liteProjectId(u.cloud.session(req).userId), origin: "cloud", channel: "web" });
  res.json(success({ projectId: project.id }));
});
