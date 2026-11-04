import { Readable } from "node:stream";
import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

const schema = z.strictObject({
  projectId: cloudIdSchema,
  id: cloudIdSchema,
  download: z.literal("1").optional(),
});

export default Router().get("/", validateFields(schema.shape, "query"), async (req, res, next) => {
  const input = schema.parse(req.query);
  if (input.download !== "1") {
    const file = await u.cloud.runtime(req).assets.read(u.cloud.session(req).userId, input.projectId, input.id, u.cloud.access(req, "read"));
    res.set("Cache-Control", "no-store").redirect(302, file.url);
    return;
  }
  const { asset, response: upstream } = await u.cloud.runtime(req).assets.download(
    u.cloud.session(req).userId,
    input.projectId,
    input.id,
    req.get("range"),
    u.cloud.access(req, "read"),
  );
  if (upstream.status === 416) {
    await upstream.body?.cancel();
    res.setHeader("Content-Range", upstream.headers.get("content-range") ?? `bytes */${asset.size}`);
    res.status(416).end();
    return;
  }
  if (![200, 206].includes(upstream.status)) {
    await upstream.body?.cancel();
    throw Object.assign(new Error("S3 下载未完成"), { status: 502 });
  }
  res.status(upstream.status);
  for (const name of ["content-length", "content-range", "accept-ranges", "etag"]) {
    const value = upstream.headers.get(name);
    if (value) res.setHeader(name, value);
  }
  res.attachment(asset.name).type(asset.mimeType).set("Cache-Control", "no-store");
  if (req.method === "HEAD") { await upstream.body?.cancel(); res.end(); return; }
  if (!upstream.body) throw new Error("S3 下载响应为空");
  const body = Readable.fromWeb(upstream.body as import("node:stream/web").ReadableStream<Uint8Array>);
  body.on("error", next);
  body.pipe(res);
});
