import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { telemetryDays } from "@/utils/sso/adminTelemetry";
import u from "@/utils";

const schema = z.object({ days: z.enum(telemetryDays).default("30") });

export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  const { days } = schema.parse(req.query);
  res.json(success(await u.sso.runtime(req).adminTelemetry.read(u.sso.session(req), days)));
});
