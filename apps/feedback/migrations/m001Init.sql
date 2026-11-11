-- 每次反馈一行；完整日志只存在这里，GitHub issue 里只放描述、环境与错误摘要。时间字段为服务端接收时的毫秒时间戳。
CREATE TABLE reports (
  id TEXT PRIMARY KEY,
  receivedAt INTEGER NOT NULL,
  -- 带错误的反馈按错误指纹归到 problems；从菜单发起、不带错误的反馈为 NULL
  fingerprint TEXT,
  description TEXT NOT NULL,
  steps TEXT NOT NULL,
  appVersion TEXT NOT NULL,
  client TEXT NOT NULL,
  platform TEXT NOT NULL,
  browser TEXT NOT NULL,
  language TEXT NOT NULL,
  route TEXT NOT NULL,
  -- JSON：{ source, name, message, stack }
  error TEXT,
  -- JSON：[{ at, level, message }]，用户取消“附带运行日志”时为 []
  logs TEXT NOT NULL,
  -- pending 等待同步 GitHub；synced 已建 issue 或已评论；skipped 超出上限只入库；failed 多次同步失败
  syncState TEXT NOT NULL,
  syncAttempts INTEGER NOT NULL DEFAULT 0,
  issueNumber INTEGER
) STRICT;

CREATE INDEX reportsReceivedAt ON reports (receivedAt);
CREATE INDEX reportsSync ON reports (syncState, receivedAt);
CREATE INDEX reportsFingerprint ON reports (fingerprint);

-- 同一错误指纹对应一个 issue；后续同类反馈在该 issue 下评论，评论数有上限。
CREATE TABLE problems (
  fingerprint TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  reportCount INTEGER NOT NULL,
  commentCount INTEGER NOT NULL DEFAULT 0,
  firstReceivedAt INTEGER NOT NULL,
  lastReceivedAt INTEGER NOT NULL,
  issueNumber INTEGER,
  -- 正在建 issue 的占位时间，防止同一错误同时建出两个 issue；超时视为放弃
  issueClaimedAt INTEGER
) STRICT;

-- 按北京时间每天计数，用于全局上限（反馈条数、新建 issue、评论）。
CREATE TABLE dailyCounters (
  day TEXT NOT NULL,
  name TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (day, name)
) STRICT;
