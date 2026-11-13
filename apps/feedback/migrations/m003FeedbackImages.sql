-- 反馈附图：每张图片独立一行，通过高熵随机 token 在 GitHub issue 中安全展示，满保留期随报告一起清理。
CREATE TABLE reportImages (
  id TEXT PRIMARY KEY,
  reportId TEXT NOT NULL,
  token TEXT NOT NULL,
  receivedAt INTEGER NOT NULL,
  mimeType TEXT NOT NULL,
  width INTEGER NOT NULL,
  height INTEGER NOT NULL,
  data BLOB NOT NULL
) STRICT;

CREATE INDEX reportImagesReport ON reportImages (reportId);
CREATE INDEX reportImagesReceivedAt ON reportImages (receivedAt);
