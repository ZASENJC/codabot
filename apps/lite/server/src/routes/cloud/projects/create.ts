import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema, projectNameSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ name: projectNameSchema, id: cloudIdSchema.optional() });

export default Router().post("/", validateFields(schema.shape), (req, res) => {
  const input = schema.parse(req.body);
  const access = u.cloud.access(req, "manage");
  // 来源只由真实渠道决定：网页建线上工程，设备建桌面工程；客户端不能指定来源提升权限。
  const origin = access.channel === "web" ? "cloud" : "desktop";
  res.status(201).json(success(u.cloud.runtime(req).projects.create(u.cloud.session(req).userId, input.name, { id: input.id, origin, channel: access.channel })));
});
