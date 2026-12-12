-- 旧客户端及当日心跳为 NULL，跨日结算后保存归属时间，不再计作在线。
ALTER TABLE sessions ADD COLUMN settledSessionAt INTEGER;
DROP INDEX sessionsLastReceivedAt;
CREATE INDEX sessionsLastReceivedAt ON sessions (lastReceivedAt, anonymousId, settledSessionAt);

-- 与 stats.ts 的 activeSession 条件一致，纯心跳不入索引。
CREATE INDEX sessionsActiveFirstReceived ON sessions (coalesce(settledSessionAt, firstReceivedAt), anonymousId)
WHERE activitySamples > 0 OR json_extract(agent, '$.coda.started') > 0
   OR json_extract(agent, '$.work.started') > 0 OR json_extract(agent, '$.harness.started') > 0;
