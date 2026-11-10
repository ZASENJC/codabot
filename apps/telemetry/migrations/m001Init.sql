-- 每个会话一行，保存该会话 sequence 最大的一次累计上报；汇总时对会话直接求和。
-- 时间字段为毫秒时间戳：sessionStartedAt 来自客户端，firstReceivedAt / lastReceivedAt 为服务端接收时间。
CREATE TABLE sessions (
  sessionId TEXT PRIMARY KEY,
  anonymousId TEXT NOT NULL,
  sessionStartedAt INTEGER NOT NULL,
  firstReceivedAt INTEGER NOT NULL,
  lastReceivedAt INTEGER NOT NULL,
  sequence INTEGER NOT NULL,
  durationSeconds INTEGER NOT NULL,
  visibleDurationSeconds INTEGER NOT NULL,
  activeDurationSeconds INTEGER NOT NULL,
  activitySamples INTEGER NOT NULL,
  appVersion TEXT NOT NULL,
  client TEXT NOT NULL,
  platform TEXT NOT NULL,
  browser TEXT NOT NULL,
  language TEXT NOT NULL,
  projectCount INTEGER NOT NULL,
  projectOpen INTEGER NOT NULL,
  -- JSON：{ nodeCount, edgeCount, types }，上报时没有打开画布为 NULL
  canvas TEXT,
  -- JSON：{ "page.coda": 次数, ... }，未出现的事件不写入
  events TEXT NOT NULL,
  -- JSON：{ coda: { started, success, failed, cancelled, durationMs: {...} }, work: {...} }
  agent TEXT NOT NULL
) STRICT;

CREATE INDEX sessionsAnonymousId ON sessions (anonymousId);
CREATE INDEX sessionsLastReceivedAt ON sessions (lastReceivedAt);
CREATE INDEX sessionsFirstReceivedAt ON sessions (firstReceivedAt);
