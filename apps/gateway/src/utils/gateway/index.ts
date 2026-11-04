import type { Request } from "express";
import type { Gateway } from "./service";

export { createGateway, type Gateway } from "./service";
export type { GatewayHost } from "./host";

export function runtime(req: Request): Gateway {
  const value = req.app.locals.codaGateway as Gateway | undefined;
  if (!value) throw Object.assign(new Error("模型网关未初始化"), { status: 503 });
  return value;
}
