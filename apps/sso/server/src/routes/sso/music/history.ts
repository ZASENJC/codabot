import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

const bodySchema = z.strictObject({
  path: z.string().min(1).max(1024),
});

const passthroughHeaders = ["retry-after", "x-partner-no-charge"];

export default Router().post("/", validateFields(bodySchema.shape), async (req, res) => {
  const { path } = bodySchema.parse(req.body);
  const response = await u.sso.runtime(req).musicPartner.request(u.sso.session(req), path);
  const contentType = response.headers.get("content-type") || "application/json; charset=utf-8";
  res.set("Content-Type", contentType);
  for (const header of passthroughHeaders) {
    const value = response.headers.get(header);
    if (value) {
      res.set(header, value);
    }
  }
  res.status(response.status).send(await response.text());
});
