use crate::error::WorkResult;
use rusqlite::Connection;

pub const workspaceSchemaVersion: u32 = 1;

pub fn workspaceSchemaSql() -> &'static str {
    "
    CREATE TABLE IF NOT EXISTS meta (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );

    CREATE TABLE IF NOT EXISTS members (
        id TEXT PRIMARY KEY,
        displayName TEXT NOT NULL,
        role TEXT NOT NULL CHECK(role IN ('owner', 'admin', 'editor', 'viewer')),
        tokenHash TEXT NOT NULL UNIQUE,
        status TEXT NOT NULL CHECK(status IN ('active', 'revoked')),
        createdAt INTEGER NOT NULL
    );

    CREATE TABLE IF NOT EXISTS invites (
        id TEXT PRIMARY KEY,
        codeHash TEXT NOT NULL UNIQUE,
        role TEXT NOT NULL CHECK(role IN ('owner', 'admin', 'editor', 'viewer')),
        createdBy TEXT NOT NULL,
        expiresAt INTEGER,
        maxUses INTEGER NOT NULL DEFAULT 1,
        usedCount INTEGER NOT NULL DEFAULT 0,
        createdAt INTEGER NOT NULL,
        revokedAt INTEGER
    );

    CREATE TABLE IF NOT EXISTS agentTokens (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        tokenHash TEXT NOT NULL UNIQUE,
        scopesJson TEXT NOT NULL,
        createdBy TEXT NOT NULL,
        createdAt INTEGER NOT NULL,
        lastUsedAt INTEGER,
        revokedAt INTEGER
    );

    CREATE TABLE IF NOT EXISTS spaces (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        kind TEXT NOT NULL CHECK(kind IN ('general', 'docs', 'opsKb', 'research')),
        description TEXT NOT NULL DEFAULT '',
        sortOrder INTEGER NOT NULL DEFAULT 0,
        createdAt INTEGER NOT NULL
    );

    CREATE TABLE IF NOT EXISTS documents (
        id TEXT PRIMARY KEY,
        spaceId TEXT NOT NULL,
        parentId TEXT,
        docType TEXT NOT NULL CHECK(docType IN ('doc', 'runbook', 'report')),
        title TEXT NOT NULL,
        contentMd TEXT NOT NULL DEFAULT '',
        contentJson TEXT,
        revision INTEGER NOT NULL DEFAULT 1,
        metaJson TEXT NOT NULL DEFAULT '{}',
        publicSlug TEXT UNIQUE,
        publicConfigJson TEXT,
        updatedBy TEXT NOT NULL,
        createdAt INTEGER NOT NULL,
        updatedAt INTEGER NOT NULL,
        deletedAt INTEGER
    );
    CREATE INDEX IF NOT EXISTS documentsSpaceIdx ON documents (spaceId, docType, deletedAt);

    CREATE VIRTUAL TABLE IF NOT EXISTS documentsFts USING fts5 (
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
    CREATE INDEX IF NOT EXISTS docRevisionsDocIdx ON docRevisions (docId, revision DESC);

    CREATE TABLE IF NOT EXISTS kbProposals (
        id TEXT PRIMARY KEY,
        spaceId TEXT NOT NULL,
        targetDocId TEXT,
        publishedDocId TEXT,
        baseRevision INTEGER,
        proposedTitle TEXT NOT NULL,
        proposedMd TEXT NOT NULL,
        metaJson TEXT NOT NULL DEFAULT '{}',
        sourceKind TEXT NOT NULL CHECK(sourceKind IN ('codaBot', 'localMcp', 'remoteMcp', 'manual')),
        sourceDetail TEXT NOT NULL DEFAULT '',
        secretScanFlagsJson TEXT NOT NULL DEFAULT '[]',
        status TEXT NOT NULL CHECK(status IN ('pending', 'approved', 'rejected')),
        submittedBy TEXT NOT NULL,
        reviewedBy TEXT,
        reviewNote TEXT,
        createdAt INTEGER NOT NULL,
        reviewedAt INTEGER
    );
    CREATE INDEX IF NOT EXISTS kbProposalsStatusIdx ON kbProposals (spaceId, status, createdAt DESC);

    CREATE TABLE IF NOT EXISTS todos (
        id TEXT PRIMARY KEY,
        spaceId TEXT NOT NULL,
        title TEXT NOT NULL,
        bodyMd TEXT NOT NULL DEFAULT '',
        status TEXT NOT NULL CHECK(status IN ('todo', 'doing', 'done', 'archived')),
        priority TEXT NOT NULL CHECK(priority IN ('low', 'medium', 'high', 'urgent')),
        assigneeId TEXT,
        assigneeName TEXT NOT NULL DEFAULT '',
        tagsJson TEXT NOT NULL DEFAULT '[]',
        dueAt INTEGER,
        linkedDocId TEXT,
        revision INTEGER NOT NULL DEFAULT 1,
        sortOrder INTEGER NOT NULL DEFAULT 0,
        updatedBy TEXT NOT NULL DEFAULT '',
        createdAt INTEGER NOT NULL,
        updatedAt INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS todosSpaceIdx ON todos (spaceId, status, sortOrder);

    CREATE TABLE IF NOT EXISTS surveys (
        id TEXT PRIMARY KEY,
        spaceId TEXT NOT NULL,
        title TEXT NOT NULL,
        introMd TEXT NOT NULL DEFAULT '',
        introJson TEXT NOT NULL DEFAULT '{}',
        schemaJson TEXT NOT NULL DEFAULT '[]',
        publicSlug TEXT UNIQUE,
        isOpen INTEGER NOT NULL DEFAULT 1,
        startsAt INTEGER,
        endsAt INTEGER,
        limitPerIp INTEGER NOT NULL DEFAULT 0,
        privacyNotice TEXT NOT NULL DEFAULT '',
        allowAttachment INTEGER NOT NULL DEFAULT 0,
        maxFileBytes INTEGER NOT NULL DEFAULT 10485760,
        turnstileSiteKey TEXT NOT NULL DEFAULT '',
        linkedReportDocId TEXT,
        revision INTEGER NOT NULL DEFAULT 1,
        createdAt INTEGER NOT NULL,
        updatedAt INTEGER NOT NULL
    );

    CREATE TABLE IF NOT EXISTS surveyResponses (
        id TEXT PRIMARY KEY,
        surveyId TEXT NOT NULL,
        answersJson TEXT NOT NULL,
        submitterIp TEXT,
        submitterIpHash TEXT,
        submitterCountry TEXT,
        userAgent TEXT,
        isInvalid INTEGER NOT NULL DEFAULT 0,
        submittedAt INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS surveyResponsesSurveyIdx ON surveyResponses (surveyId, submittedAt DESC);

    CREATE TABLE IF NOT EXISTS attachments (
        id TEXT PRIMARY KEY,
        spaceId TEXT NOT NULL DEFAULT 'sp-general',
        ownerType TEXT NOT NULL CHECK(ownerType IN ('doc', 'todo', 'surveyResponse')),
        ownerId TEXT NOT NULL,
        fileName TEXT NOT NULL,
        mime TEXT NOT NULL,
        sizeBytes INTEGER NOT NULL,
        sha256 TEXT NOT NULL,
        storageKey TEXT NOT NULL,
        createdBy TEXT NOT NULL,
        createdAt INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS attachmentsOwnerIdx ON attachments (ownerType, ownerId);
    "
}

pub fn applySchema(conn: &Connection) -> WorkResult<()> {
    conn.execute_batch(workspaceSchemaSql())?;
    Ok(())
}
