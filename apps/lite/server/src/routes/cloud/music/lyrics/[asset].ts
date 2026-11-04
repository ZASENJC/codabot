import { Router } from "express";
import { z } from "zod";
import { sendFile } from "@coda/server-kit/files";
import u from "@/utils";

export default Router().get("/", (req, res) => {
  const asset = z.enum(["jaHomophones.txt", "jaReadingsV1.txt", "jaCostsV1.bin"]).parse(decodeURIComponent(new URL(req.originalUrl, "http://localhost").pathname.split("/").at(-1)!));
  res.set("Cache-Control", "public, max-age=3600");
  return sendFile(res, u.lyricsAssets.lyricsAssetPath(asset));
});
