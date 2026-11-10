-- 模型调用计量遥测：记录流/非流、请求路径、推理强度、首字与总耗时、分组及站点价格摘要（不含凭据或请求正文）。
ALTER TABLE "usage"
  ADD COLUMN IF NOT EXISTS "telemetry" JSONB;

GRANT INSERT ("channelId", "telemetry"), UPDATE ("telemetry") ON "usage" TO "codaGateway";
