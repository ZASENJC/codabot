-- Coda News 云端聚合 D1 初始表结构与官方默认信源种子。

CREATE TABLE IF NOT EXISTS sources (
  id TEXT PRIMARY KEY,
  channelId TEXT NOT NULL,
  name TEXT NOT NULL,
  url TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  pollIntervalMs INTEGER NOT NULL DEFAULT 1800000,
  etag TEXT,
  lastModified TEXT,
  lastFetchedAt INTEGER,
  nextFetchAt INTEGER NOT NULL DEFAULT 0,
  failCount INTEGER NOT NULL DEFAULT 0,
  lastError TEXT,
  updatedAt INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS sourcesDue ON sources (enabled, nextFetchAt);

CREATE TABLE IF NOT EXISTS clusters (
  id TEXT PRIMARY KEY,
  repItemId TEXT NOT NULL,
  topicKey TEXT NOT NULL,
  linkCount INTEGER NOT NULL DEFAULT 1,
  linksJson TEXT NOT NULL DEFAULT '[]',
  updatedAt INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS clustersUpdated ON clusters (updatedAt DESC);

CREATE TABLE IF NOT EXISTS items (
  id TEXT PRIMARY KEY,
  origin TEXT NOT NULL,
  channelId TEXT NOT NULL,
  sourceId TEXT NOT NULL,
  sourceName TEXT NOT NULL,
  url TEXT NOT NULL,
  canonicalUrl TEXT NOT NULL UNIQUE,
  originalTitle TEXT NOT NULL,
  zhTitle TEXT,
  oneLiner TEXT,
  summary TEXT,
  author TEXT,
  publishedAt INTEGER NOT NULL,
  fetchedAt INTEGER NOT NULL,
  hotScore REAL NOT NULL DEFAULT 0,
  funScore REAL NOT NULL DEFAULT 0,
  tagsJson TEXT NOT NULL DEFAULT '[]',
  clusterId TEXT,
  clusterCount INTEGER NOT NULL DEFAULT 1,
  clusterLinksJson TEXT,
  llmEnriched INTEGER NOT NULL DEFAULT 0,
  updatedAt INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS itemsChannelPub ON items (channelId, publishedAt DESC);
CREATE INDEX IF NOT EXISTS itemsPublished ON items (publishedAt DESC);
CREATE INDEX IF NOT EXISTS itemsHot ON items (hotScore DESC, publishedAt DESC);
CREATE INDEX IF NOT EXISTS itemsCluster ON items (clusterId);
CREATE INDEX IF NOT EXISTS itemsEnriched ON items (llmEnriched, hotScore DESC);

CREATE TABLE IF NOT EXISTS editions (
  id TEXT PRIMARY KEY,
  slot TEXT NOT NULL,
  dayKey TEXT NOT NULL,
  publishedAt INTEGER NOT NULL,
  title TEXT NOT NULL,
  intro TEXT NOT NULL,
  payloadJson TEXT NOT NULL,
  itemCount INTEGER NOT NULL,
  degraded INTEGER NOT NULL DEFAULT 0,
  createdAt INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS editionsPublished ON editions (publishedAt DESC);

CREATE TABLE IF NOT EXISTS curated_x_items (
  id TEXT PRIMARY KEY,
  canonicalUrl TEXT NOT NULL UNIQUE,
  url TEXT NOT NULL,
  author TEXT,
  originalTitle TEXT NOT NULL,
  zhTitle TEXT,
  oneLiner TEXT,
  summary TEXT,
  hotScore REAL NOT NULL DEFAULT 80,
  funScore REAL NOT NULL DEFAULT 30,
  tagsJson TEXT NOT NULL DEFAULT '[]',
  publishedAt INTEGER NOT NULL,
  ingestedAt INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS curatedXPublished ON curated_x_items (publishedAt DESC);

CREATE TABLE IF NOT EXISTS daily_llm_usage (
  day TEXT PRIMARY KEY,
  calls INTEGER NOT NULL DEFAULT 0,
  tokens INTEGER NOT NULL DEFAULT 0,
  updatedAt INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  updatedAt INTEGER NOT NULL
) STRICT;

INSERT OR IGNORE INTO sources (id, channelId, name, url, kind, enabled, pollIntervalMs, nextFetchAt, updatedAt) VALUES
  ('src_hf_daily_papers', 'ai_frontier', 'Hugging Face Daily Papers', 'https://huggingface.co/api/daily_papers', 'hfPapers', 1, 3600000, 0, 0),
  ('src_openai_news', 'ai_frontier', 'OpenAI News', 'https://openai.com/news/rss.xml', 'rss', 1, 1800000, 0, 0),
  ('src_anthropic_news', 'ai_frontier', 'Anthropic News', 'https://www.anthropic.com/rss.xml', 'rss', 1, 3600000, 0, 0),
  ('src_deepmind_blog', 'ai_frontier', 'Google DeepMind Blog', 'https://deepmind.google/blog/rss.xml', 'rss', 1, 3600000, 0, 0),
  ('src_simon_willison', 'ai_frontier', 'Simon Willison', 'https://simonwillison.net/atom/everything/', 'atom', 1, 1800000, 0, 0),
  ('src_hn_top', 'dev_oss', 'Hacker News', 'https://hacker-news.firebaseio.com/v0/topstories.json', 'hnApi', 1, 1800000, 0, 0),
  ('src_github_ai_oss', 'dev_oss', 'GitHub AI & Dev Repos', 'https://api.github.com/search/repositories?q=topic:ai+stars:%3E100&sort=updated&order=desc&per_page=15', 'githubApi', 1, 3600000, 0, 0),
  ('src_lobsters', 'dev_oss', 'Lobsters', 'https://lobste.rs/hottest.json', 'lobstersJson', 1, 1800000, 0, 0),
  ('src_product_hunt', 'dev_oss', 'Product Hunt', 'https://www.producthunt.com/feed', 'atom', 1, 3600000, 0, 0),
  ('src_v2ex_hot', 'cn_tech', 'V2EX Hot', 'https://www.v2ex.com/api/topics/hot.json', 'v2exJson', 1, 1800000, 0, 0),
  ('src_sspai', 'cn_tech', '少数派', 'https://sspai.com/feed', 'rss', 1, 3600000, 0, 0),
  ('src_jiqizhixin', 'cn_tech', '机器之心', 'https://www.jiqizhixin.com/rss', 'rss', 1, 3600000, 0, 0),
  ('src_36kr', 'cn_tech', '36Kr', 'https://36kr.com/feed', 'rss', 1, 3600000, 0, 0),
  ('src_bilibili_tech', 'cn_tech', 'Bilibili Tech', 'https://api.bilibili.com/x/web-interface/ranking/v2?rid=188&type=all', 'bilibiliJson', 1, 3600000, 0, 0),
  ('src_reddit_localllama', 'global_buzz', 'r/LocalLLaMA', 'https://www.reddit.com/r/LocalLLaMA/hot.json?limit=15', 'redditJson', 1, 1800000, 0, 0),
  ('src_reddit_ml', 'global_buzz', 'r/MachineLearning', 'https://www.reddit.com/r/MachineLearning/hot.json?limit=15', 'redditJson', 1, 3600000, 0, 0),
  ('src_latent_space', 'global_buzz', 'Latent Space', 'https://www.latent.space/feed', 'rss', 1, 3600000, 0, 0),
  ('src_curated_x', 'x_radar', 'X 精选雷达', 'https://news.codabot.app/curated-x', 'curatedX', 1, 86400000, 0, 0),
  ('src_hn_show', 'fun_toys', 'Show HN', 'https://hacker-news.firebaseio.com/v0/showstories.json', 'hnApi', 1, 1800000, 0, 0),
  ('src_github_toys', 'fun_toys', 'GitHub Fun Toys', 'https://api.github.com/search/repositories?q=topic:fun+OR+topic:cli+stars:%3E50&sort=updated&order=desc&per_page=12', 'githubApi', 1, 3600000, 0, 0);
