import type { Request } from "express";
import { neteaseConfig, type NeteaseConfig } from "@coda/music-server/netease";
import { session } from "../cloud";

export { neteaseHttpError, prepareNeteaseLyrics, searchNeteaseLyrics } from "@coda/music-server/netease";

export function cloudNeteaseConfig(req: Request): NeteaseConfig {
  const current = session(req);
  return neteaseConfig(current.profile.issuer, current.userId);
}
