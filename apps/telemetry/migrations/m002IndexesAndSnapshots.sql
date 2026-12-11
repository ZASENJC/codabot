-- 覆盖索引优化与每小时预汇总快照表：
-- 1. 删除未被查询使用的 sessionsFirstReceivedAt，减少上报写入放大；
-- 2. 用覆盖索引替代 sessionsAnonymousId 与 sessionsLastReceivedAt，使留存扫描与实时在线查询零回表；
-- 3. 为带画布会话新增部分索引，避免画布聚合扫描空画布记录；
-- 4. 新增 statsSnapshots 表保存 7/30/90 天预汇总结果，由每小时定时任务刷新，降低跨机房统计查询的 D1 行读取量。

DROP INDEX IF EXISTS sessionsFirstReceivedAt;
DROP INDEX IF EXISTS sessionsAnonymousId;
DROP INDEX IF EXISTS sessionsLastReceivedAt;

CREATE INDEX sessionsAnonymousId ON sessions (anonymousId, firstReceivedAt, lastReceivedAt);
CREATE INDEX sessionsLastReceivedAt ON sessions (lastReceivedAt, anonymousId);
CREATE INDEX sessionsCanvasLastReceived ON sessions (lastReceivedAt, anonymousId) WHERE canvas IS NOT NULL;

CREATE TABLE IF NOT EXISTS statsSnapshots (
  days INTEGER PRIMARY KEY,
  day INTEGER NOT NULL,
  generatedAt INTEGER NOT NULL,
  payload TEXT NOT NULL
) STRICT;
