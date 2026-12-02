CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS members (
  id TEXT PRIMARY KEY,
  displayName TEXT NOT NULL,
  role TEXT NOT NULL CHECK(role IN ('owner','admin','editor','viewer')),
  tokenHash TEXT NOT NULL UNIQUE,
  status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active','revoked')),
  createdAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS invites (
  id TEXT PRIMARY KEY,
  codeHash TEXT NOT NULL UNIQUE,
  role TEXT NOT NULL CHECK(role IN ('admin','editor','viewer')),
  createdBy TEXT NOT NULL,
  expiresAt INTEGER NOT NULL,
  maxUses INTEGER NOT NULL DEFAULT 1,
  usedCount INTEGER NOT NULL DEFAULT 0,
  revokedAt INTEGER,
  createdAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS agentTokens (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  tokenHash TEXT NOT NULL UNIQUE,
  scopesJson TEXT NOT NULL,
  createdBy TEXT NOT NULL,
  lastUsedAt INTEGER,
  revokedAt INTEGER,
  createdAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS spaces (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('general','docs','opsKb','research')),
  description TEXT NOT NULL DEFAULT '',
  sortOrder INTEGER NOT NULL DEFAULT 0,
  createdAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS documents (
  id TEXT PRIMARY KEY,
  spaceId TEXT NOT NULL,
  parentId TEXT,
  docType TEXT NOT NULL CHECK(docType IN ('doc','runbook','report')),
  title TEXT NOT NULL,
  contentMd TEXT NOT NULL DEFAULT '',
  contentJson TEXT NOT NULL DEFAULT '{}',
  revision INTEGER NOT NULL DEFAULT 1,
  metaJson TEXT NOT NULL DEFAULT '{}',
  publicSlug TEXT UNIQUE,
  publicConfigJson TEXT NOT NULL DEFAULT '{}',
  updatedBy TEXT NOT NULL,
  updatedAt INTEGER NOT NULL,
  createdAt INTEGER NOT NULL,
  deletedAt INTEGER
);

CREATE VIRTUAL TABLE IF NOT EXISTS documentsFts USING fts5(
  docId UNINDEXED,
  spaceId UNINDEXED,
  docType UNINDEXED,
  title,
  contentMd,
  metaText,
  tokenize = 'unicode61'
);

CREATE TABLE IF NOT EXISTS docLocks (
  docId TEXT PRIMARY KEY,
  holderId TEXT NOT NULL,
  holderName TEXT NOT NULL,
  acquiredAt INTEGER NOT NULL,
  expiresAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS docRevisions (
  id TEXT PRIMARY KEY,
  docId TEXT NOT NULL,
  revision INTEGER NOT NULL,
  title TEXT NOT NULL,
  contentMd TEXT NOT NULL,
  changeSummary TEXT NOT NULL DEFAULT '',
  authorId TEXT NOT NULL,
  authorName TEXT NOT NULL DEFAULT '',
  createdAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS kbProposals (
  id TEXT PRIMARY KEY,
  spaceId TEXT NOT NULL,
  targetDocId TEXT,
  baseRevision INTEGER,
  proposedTitle TEXT NOT NULL,
  proposedMd TEXT NOT NULL,
  metaJson TEXT NOT NULL DEFAULT '{}',
  sourceKind TEXT NOT NULL CHECK(sourceKind IN ('codaBot','localMcp','remoteMcp','manual')),
  sourceDetail TEXT NOT NULL DEFAULT '',
  secretScanFlagsJson TEXT NOT NULL DEFAULT '[]',
  status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','rejected')),
  submittedBy TEXT NOT NULL,
  reviewedBy TEXT,
  reviewNote TEXT NOT NULL DEFAULT '',
  publishedDocId TEXT,
  createdAt INTEGER NOT NULL,
  reviewedAt INTEGER
);

CREATE TABLE IF NOT EXISTS todos (
  id TEXT PRIMARY KEY,
  spaceId TEXT NOT NULL,
  title TEXT NOT NULL,
  bodyMd TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'todo' CHECK(status IN ('todo','doing','done','archived')),
  priority TEXT NOT NULL DEFAULT 'medium' CHECK(priority IN ('low','medium','high','urgent')),
  assigneeId TEXT,
  assigneeName TEXT NOT NULL DEFAULT '',
  tagsJson TEXT NOT NULL DEFAULT '[]',
  dueAt INTEGER,
  linkedDocId TEXT,
  revision INTEGER NOT NULL DEFAULT 1,
  sortOrder INTEGER NOT NULL DEFAULT 0,
  updatedBy TEXT NOT NULL DEFAULT '',
  updatedAt INTEGER NOT NULL,
  createdAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS surveys (
  id TEXT PRIMARY KEY,
  spaceId TEXT NOT NULL,
  title TEXT NOT NULL,
  introMd TEXT NOT NULL DEFAULT '',
  introJson TEXT NOT NULL DEFAULT '{}',
  schemaJson TEXT NOT NULL DEFAULT '[]',
  publicSlug TEXT UNIQUE,
  isOpen INTEGER NOT NULL DEFAULT 0,
  startsAt INTEGER,
  endsAt INTEGER,
  limitPerIp INTEGER NOT NULL DEFAULT 3,
  privacyNotice TEXT NOT NULL DEFAULT '本调研为匿名提交，系统仅记录提交来源 IP 用于防刷与去重保护。',
  allowAttachment INTEGER NOT NULL DEFAULT 0,
  maxFileBytes INTEGER NOT NULL DEFAULT 5242880,
  turnstileSiteKey TEXT NOT NULL DEFAULT '',
  linkedReportDocId TEXT,
  revision INTEGER NOT NULL DEFAULT 1,
  updatedAt INTEGER NOT NULL,
  createdAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS surveyResponses (
  id TEXT PRIMARY KEY,
  surveyId TEXT NOT NULL,
  answersJson TEXT NOT NULL,
  isInvalid INTEGER NOT NULL DEFAULT 0,
  submitterIp TEXT NOT NULL DEFAULT '',
  submitterIpHash TEXT NOT NULL DEFAULT '',
  submitterCountry TEXT NOT NULL DEFAULT '',
  userAgent TEXT NOT NULL DEFAULT '',
  submittedAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS attachments (
  id TEXT PRIMARY KEY,
  spaceId TEXT NOT NULL,
  ownerType TEXT NOT NULL CHECK(ownerType IN ('doc','todo','surveyResponse')),
  ownerId TEXT NOT NULL,
  fileName TEXT NOT NULL,
  mime TEXT NOT NULL,
  sizeBytes INTEGER NOT NULL,
  sha256 TEXT NOT NULL,
  storageKey TEXT NOT NULL,
  createdBy TEXT NOT NULL DEFAULT '',
  createdAt INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS rateLimits (
  bucketKey TEXT PRIMARY KEY,
  count INTEGER NOT NULL,
  resetAt INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idxMembersStatus ON members(status, role);
CREATE INDEX IF NOT EXISTS idxDocumentsSpace ON documents(spaceId, deletedAt, docType, updatedAt);
CREATE INDEX IF NOT EXISTS idxDocumentsParent ON documents(parentId);
CREATE INDEX IF NOT EXISTS idxDocRevisionsDoc ON docRevisions(docId, revision);
CREATE INDEX IF NOT EXISTS idxKbProposalsStatus ON kbProposals(status, createdAt);
CREATE INDEX IF NOT EXISTS idxTodosSpace ON todos(spaceId, status, sortOrder, updatedAt);
CREATE INDEX IF NOT EXISTS idxSurveysSpace ON surveys(spaceId, updatedAt);
CREATE INDEX IF NOT EXISTS idxSurveyResponsesSurvey ON surveyResponses(surveyId, submittedAt);
CREATE INDEX IF NOT EXISTS idxSurveyResponsesIpHash ON surveyResponses(surveyId, submitterIpHash);
CREATE INDEX IF NOT EXISTS idxAttachmentsOwner ON attachments(ownerType, ownerId);
CREATE INDEX IF NOT EXISTS idxRateLimitsReset ON rateLimits(resetAt);
