-- 用量记录保存上游返回的缓存读取、写入 Token，用于管理后台展示缓存率与调用详情；历史记录按 0 处理。
ALTER TABLE "usage"
  ADD COLUMN IF NOT EXISTS "cachedTokens" INTEGER NOT NULL DEFAULT 0,
  ADD COLUMN IF NOT EXISTS "cacheCreationTokens" INTEGER NOT NULL DEFAULT 0;
