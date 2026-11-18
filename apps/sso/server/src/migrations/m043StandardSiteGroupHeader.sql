-- 站点分组路由只使用合作站点协议标准头 X-Coda-Group。

UPDATE "upstreamSiteSettings"
SET "groupHeaders" = ARRAY['X-Coda-Group']::text[],
    "revision" = "revision" + 1,
    "updatedAt" = now()
WHERE "groupHeaders" <> ARRAY['X-Coda-Group']::text[];

ALTER TABLE "upstreamSiteSettings"
  DROP CONSTRAINT "upstreamSiteSettings_groupHeaders_check";

ALTER TABLE "upstreamSiteSettings"
  ALTER COLUMN "groupHeaders" SET DEFAULT ARRAY['X-Coda-Group']::text[],
  ADD CONSTRAINT "upstreamSiteSettingsStandardGroupHeader"
  CHECK ("groupHeaders" = ARRAY['X-Coda-Group']::text[]);
