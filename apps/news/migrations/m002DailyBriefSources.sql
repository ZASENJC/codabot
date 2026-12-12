-- 补入每日 AI 简报信源（橘鸦 AI 早报、TLDR AI）；已存在的同 id 信源保持原状，不覆盖线上启停。
INSERT OR IGNORE INTO sources (id, channelId, name, url, kind, enabled, pollIntervalMs, nextFetchAt, updatedAt) VALUES
  ('src_juya_daily', 'ai_frontier', '橘鸦 AI 早报', 'https://daily.juya.uk/rss.xml', 'rss', 1, 1800000, 0, 0),
  ('src_tldr_ai', 'ai_frontier', 'TLDR AI', 'https://tldr.tech/api/rss/ai', 'rss', 1, 7200000, 0, 0);
