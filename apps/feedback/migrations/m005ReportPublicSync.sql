-- 仅当新版客户端明确声明已知悉公开 Issue 同步（publicIssueSync = 1）时才同步到公开仓库；
-- 升级前留存的历史记录与旧版客户端提交默认保持 0，仅在私有 D1 留存，历史待同步行统一收敛为 skipped。
ALTER TABLE reports ADD COLUMN publicIssueSync INTEGER NOT NULL DEFAULT 0;
UPDATE reports SET syncState = 'skipped', syncClaimedAt = NULL WHERE publicIssueSync = 0 AND syncState IN ('pending', 'syncing');
