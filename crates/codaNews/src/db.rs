use crate::{
    NewsArticle, NewsBootstrap, NewsChannel, NewsClusterLink, NewsCommentaryKind, NewsEdition,
    NewsEditionSection, NewsEditionSectionKey, NewsEditionSlot, NewsEditionSummary,
    NewsExtractStatus, NewsFeedQuery, NewsFeedResponse, NewsItem, NewsItemOrigin,
    NewsReadStateRequest, NewsReadStateResponse, NewsSettings, NewsSource, NewsSourceKind,
    NewsTone, NewsUnreadStats,
    error::{NewsError, NewsResult},
    nowMs,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::{
    collections::{HashMap, HashSet},
    fs,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const schemaVersion: &str = "1";
const maxArticleCacheBytes: usize = 64 * 1024 * 1024;
const maxArticleCacheEntries: usize = 500;
const cloudRetentionMs: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone)]
pub struct NewsDb {
    dataRoot: PathBuf,
}

struct NewsDbConn {
    conn: Connection,
    #[cfg(windows)]
    _guard: Option<coda_core::storage::UncSqliteGuard>,
}

impl Deref for NewsDbConn {
    type Target = Connection;
    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl DerefMut for NewsDbConn {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.conn
    }
}

#[derive(Debug, Clone)]
pub struct NewLocalSource {
    pub name: String,
    pub url: String,
    pub kind: NewsSourceKind,
    pub groupName: Option<String>,
    pub enabled: bool,
    pub etag: Option<String>,
    pub lastModified: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewLocalItem {
    pub id: String,
    pub sourceId: String,
    pub sourceName: String,
    pub url: String,
    pub canonicalUrl: String,
    pub originalTitle: String,
    pub summary: Option<String>,
    pub author: Option<String>,
    pub publishedAt: i64,
    pub fetchedAt: i64,
}

#[derive(Debug, Clone, Default)]
pub struct CloudSyncMetaPatch {
    pub channelsEtag: Option<String>,
    pub editionEtag: Option<String>,
    pub feedEtag: Option<String>,
    pub lastSyncedAt: Option<i64>,
}

fn rejectLink(path: &Path) -> NewsResult<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(NewsError::forbidden("拒绝访问包含符号链接的资讯存储路径"))
        }
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn ensureDirectory(path: &Path) -> NewsResult<PathBuf> {
    rejectLink(path)?;
    fs::create_dir_all(path)?;
    rejectLink(path)?;
    Ok(coda_core::path::canonicalizePath(path)?)
}

fn openConn(dataRoot: &Path) -> NewsResult<NewsDbConn> {
    let root = ensureDirectory(dataRoot)?;
    let newsDir = root.join("news");
    rejectLink(&newsDir)?;
    fs::create_dir_all(&newsDir)?;
    rejectLink(&newsDir)?;
    for name in [
        "news.db",
        "news.db-wal",
        "news.db-shm",
        "news.db-journal",
    ] {
        rejectLink(&newsDir.join(name))?;
    }

    let dbPath = newsDir.join("news.db");
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;

    #[cfg(windows)]
    let conn = if coda_core::path::isUncPath(&newsDir) {
        let (vfs, guard) = coda_core::storage::acquireUncSqliteLock(&dbPath)?;
        let db = Connection::open_with_flags_and_vfs(&dbPath, flags, vfs)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let mode: String = db.query_row("pragma journal_mode = delete", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("delete") && !mode.eq_ignore_ascii_case("wal") {
            return Err(NewsError::unavailable("DB_UNAVAILABLE", "资讯数据库无法设置日志模式"));
        }
        NewsDbConn {
            conn: db,
            _guard: Some(guard),
        }
    } else {
        let db = Connection::open_with_flags(&dbPath, flags)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let mode: String = db.query_row("pragma journal_mode = wal", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(NewsError::unavailable("DB_UNAVAILABLE", "资讯数据库无法启用 WAL 模式"));
        }
        NewsDbConn {
            conn: db,
            _guard: None,
        }
    };

    #[cfg(target_os = "linux")]
    let conn = {
        let db = Connection::open_with_flags(&dbPath, flags)?;
        db.busy_timeout(Duration::from_secs(5))?;
        if coda_core::linuxEnv::isNetworkOrFuseFs(&dbPath) {
            let mode: String = db.query_row("pragma journal_mode = delete", [], |r| r.get(0))?;
            if !mode.eq_ignore_ascii_case("delete") && !mode.eq_ignore_ascii_case("wal") {
                return Err(NewsError::unavailable("DB_UNAVAILABLE", "资讯数据库无法设置日志模式"));
            }
        } else {
            let mode: String = db.query_row("pragma journal_mode = wal", [], |r| r.get(0))?;
            if !mode.eq_ignore_ascii_case("wal") {
                return Err(NewsError::unavailable("DB_UNAVAILABLE", "资讯数据库无法启用 WAL 模式"));
            }
        }
        NewsDbConn { conn: db }
    };

    #[cfg(not(any(windows, target_os = "linux")))]
    let conn = {
        let db = Connection::open_with_flags(&dbPath, flags)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let mode: String = db.query_row("pragma journal_mode = wal", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(NewsError::unavailable("DB_UNAVAILABLE", "资讯数据库无法启用 WAL 模式"));
        }
        NewsDbConn { conn: db }
    };

    conn.execute_batch("pragma synchronous = normal; pragma foreign_keys = on;")?;
    Ok(conn)
}

fn initSchema(conn: &mut NewsDbConn) -> NewsResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "
        create table if not exists sync_meta (
            key text primary key,
            value text not null,
            updated_at integer not null
        );

        create table if not exists cloud_channels (
            id text primary key,
            name text not null,
            description text not null,
            sort_order integer not null,
            enabled integer not null default 1,
            source_count integer not null default 0,
            official integer not null default 1,
            updated_at integer not null
        );

        create table if not exists cloud_editions (
            id text primary key,
            slot text not null,
            published_at integer not null,
            title text not null,
            intro text not null,
            payload_json text not null,
            fetched_at integer not null
        );
        create index if not exists idx_cloud_editions_published
            on cloud_editions (published_at desc);

        create table if not exists cloud_items (
            id text primary key,
            origin text not null default 'cloud',
            channel_id text not null,
            source_id text not null,
            source_name text not null,
            url text not null,
            canonical_url text not null,
            original_title text not null,
            zh_title text,
            one_liner text,
            summary text,
            author text,
            published_at integer not null,
            fetched_at integer not null,
            hot_score real not null default 0,
            fun_score real not null default 0,
            tags_json text not null,
            cluster_id text,
            cluster_count integer not null default 1,
            cluster_links_json text
        );
        create index if not exists idx_cloud_items_channel_pub
            on cloud_items (channel_id, published_at desc);
        create index if not exists idx_cloud_items_canonical
            on cloud_items (canonical_url);

        create table if not exists local_sources (
            id text primary key,
            name text not null,
            url text not null unique,
            kind text not null,
            group_name text,
            enabled integer not null default 1,
            etag text,
            last_modified text,
            last_fetched_at integer,
            last_error text,
            fail_count integer not null default 0,
            item_count integer not null default 0,
            created_at integer not null,
            updated_at integer not null
        );

        create table if not exists local_items (
            id text primary key,
            source_id text not null references local_sources(id) on delete cascade,
            source_name text not null,
            url text not null,
            canonical_url text not null,
            original_title text not null,
            summary text,
            author text,
            published_at integer not null,
            fetched_at integer not null
        );
        create index if not exists idx_local_items_source_pub
            on local_items (source_id, published_at desc);
        create index if not exists idx_local_items_canonical
            on local_items (canonical_url);

        create table if not exists item_states (
            item_id text primary key,
            read_at integer,
            bookmarked_at integer,
            read_later_at integer,
            dismissed_at integer,
            user_note text,
            updated_at integer not null
        );

        create table if not exists article_cache (
            item_id text primary key,
            url text not null,
            extract_status text not null,
            clean_markdown text,
            bilingual_markdown text,
            plain_excerpt text,
            fallback_reason text,
            byte_size integer not null,
            fetched_at integer not null,
            last_accessed_at integer not null
        );
        create index if not exists idx_article_cache_lru
            on article_cache (last_accessed_at asc);

        create table if not exists ai_cache (
            item_id text not null,
            kind text not null,
            tone text not null,
            model_id text not null,
            content text not null,
            created_at integer not null,
            primary key (item_id, kind, tone)
        );
        ",
    )?;

    let now = nowMs();
    tx.execute(
        "insert into sync_meta (key, value, updated_at) values ('schemaVersion', ?, ?)
         on conflict(key) do update set value = excluded.value, updated_at = excluded.updated_at",
        params![schemaVersion, now],
    )?;

    ensureSeedChannels(&tx, now)?;
    tx.commit()?;
    Ok(())
}

fn ensureSeedChannels(conn: &Connection, now: i64) -> NewsResult<()> {
    let count: i64 = conn.query_row("select count(*) from cloud_channels", [], |r| r.get(0))?;
    if count > 0 {
        return Ok(());
    }
    let defaults = [
        ("ai_frontier", "AI 模型与前沿", "主流 AI 实验室博客、模型发布与论文前沿", 1),
        ("dev_oss", "开源与开发", "Hacker News、GitHub 高星趋势与工程实践", 2),
        ("cn_tech", "中文科技与开发", "中文开发者社区、科技媒体与深度专栏", 3),
        ("global_buzz", "海外社区热议", "全球技术社区讨论与工程观点聚合", 4),
        ("x_radar", "X 圈 AI 热点", "云端合规精选的 X 科技与 AI 动态", 5),
        ("fun_toys", "今日玩具与梗", "轻量好玩的开源小项目与极客科技梗", 6),
    ];
    for (id, name, desc, order) in defaults {
        conn.execute(
            "insert or ignore into cloud_channels (id, name, description, sort_order, enabled, source_count, official, updated_at)
             values (?, ?, ?, ?, 1, 0, 1, ?)",
            params![id, name, desc, order, now],
        )?;
    }
    Ok(())
}

fn offlineStubEdition(now: i64) -> NewsEdition {
    NewsEdition {
        id: "offline-seed".to_owned(),
        slot: NewsEditionSlot::Am,
        publishedAt: now,
        title: "暂未连接 Coda News 云端".to_owned(),
        intro: "官方早晚报来自 Coda News 云端，连上后会自动同步；也可以稍后点刷新重试。".to_owned(),
        sections: vec![NewsEditionSection {
            key: NewsEditionSectionKey::Headline,
            title: "等待云端同步".to_owned(),
            items: Vec::new(),
        }],
        itemCount: 0,
        readCount: 0,
        degraded: Some(true),
    }
}

#[derive(Default)]
struct StateRow {
    readAt: Option<i64>,
    bookmarkedAt: Option<i64>,
    readLaterAt: Option<i64>,
    dismissedAt: Option<i64>,
    userNote: Option<String>,
}

fn loadItemStates(conn: &Connection, ids: &[String]) -> NewsResult<HashMap<String, StateRow>> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let mut stmt = conn.prepare(
        "select item_id, read_at, bookmarked_at, read_later_at, dismissed_at, user_note from item_states where item_id = ?",
    )?;
    for id in ids {
        if let Some(row) = stmt
            .query_row([id], |r| {
                Ok(StateRow {
                    readAt: r.get(1)?,
                    bookmarkedAt: r.get(2)?,
                    readLaterAt: r.get(3)?,
                    dismissedAt: r.get(4)?,
                    userNote: r.get(5)?,
                })
            })
            .optional()?
        {
            out.insert(id.clone(), row);
        }
    }
    Ok(out)
}

fn loadCachedTones(conn: &Connection, ids: &[String]) -> NewsResult<HashMap<String, Vec<NewsTone>>> {
    let mut out: HashMap<String, Vec<NewsTone>> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let mut stmt = conn.prepare(
        "select tone from ai_cache where item_id = ? and kind = 'commentary'",
    )?;
    for id in ids {
        let tones: Vec<NewsTone> = stmt
            .query_map([id], |r| r.get::<_, String>(0))?
            .filter_map(|res| res.ok().and_then(|s| NewsTone::parse(&s)))
            .collect();
        if !tones.is_empty() {
            out.insert(id.clone(), tones);
        }
    }
    Ok(out)
}

fn enrichItems(conn: &Connection, items: &mut [NewsItem]) -> NewsResult<()> {
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let states = loadItemStates(conn, &ids)?;
    let tones = loadCachedTones(conn, &ids)?;
    for item in items.iter_mut() {
        if let Some(st) = states.get(&item.id) {
            item.readAt = st.readAt;
            item.bookmarkedAt = st.bookmarkedAt;
            item.readLaterAt = st.readLaterAt;
            item.dismissedAt = st.dismissedAt;
            item.userNote = st.userNote.clone();
        }
        if let Some(t) = tones.get(&item.id) {
            item.cachedTones = Some(t.clone());
        }
    }
    Ok(())
}

fn hydrateEdition(conn: &Connection, mut edition: NewsEdition) -> NewsResult<NewsEdition> {
    let mut ids = Vec::new();
    for sec in &edition.sections {
        for item in &sec.items {
            ids.push(item.id.clone());
        }
    }
    let states = loadItemStates(conn, &ids)?;
    let tones = loadCachedTones(conn, &ids)?;
    let mut total = 0u32;
    let mut readCount = 0u32;
    for sec in &mut edition.sections {
        for item in &mut sec.items {
            total = total.saturating_add(1);
            if let Some(st) = states.get(&item.id) {
                item.readAt = st.readAt;
                item.bookmarkedAt = st.bookmarkedAt;
                item.readLaterAt = st.readLaterAt;
                item.dismissedAt = st.dismissedAt;
                item.userNote = st.userNote.clone();
                if st.readAt.is_some() {
                    readCount = readCount.saturating_add(1);
                }
            }
            if let Some(t) = tones.get(&item.id) {
                item.cachedTones = Some(t.clone());
            }
        }
    }
    edition.itemCount = total;
    edition.readCount = readCount;
    Ok(edition)
}

fn listChannelsSync(conn: &Connection, disabledChannels: &[String]) -> NewsResult<Vec<NewsChannel>> {
    let disabled: HashSet<&str> = disabledChannels.iter().map(String::as_str).collect();
    let hasXRadar: bool = conn.query_row(
        "select exists(
            select 1
            from cloud_items ci
            left join item_states s on s.item_id = ci.id
            where ci.channel_id = 'x_radar'
              and s.dismissed_at is null
        )",
        [],
        |r| r.get::<_, i64>(0),
    )? != 0;
    let mut stmt = conn.prepare(
        "select id, name, description, enabled, source_count, official from cloud_channels order by sort_order asc, id asc",
    )?;
    let rows = stmt
        .query_map([], |r| {
            let id: String = r.get(0)?;
            let enabledInt: i64 = r.get(3)?;
            let sourceCount: i64 = r.get(4)?;
            let officialInt: i64 = r.get(5)?;
            Ok(NewsChannel {
                enabled: enabledInt != 0 && !disabled.contains(id.as_str()),
                id,
                name: r.get(1)?,
                description: r.get(2)?,
                sourceCount: u32::try_from(sourceCount).unwrap_or(0),
                official: officialInt != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|ch| hasXRadar || ch.id != "x_radar")
        .collect();
    Ok(rows)
}

fn mapSourceRow(r: &rusqlite::Row<'_>) -> rusqlite::Result<NewsSource> {
    let kindRaw: String = r.get(3)?;
    let enabledInt: i64 = r.get(5)?;
    let failCount: i64 = r.get(10)?;
    let itemCount: i64 = r.get(11)?;
    Ok(NewsSource {
        id: r.get(0)?,
        name: r.get(1)?,
        url: r.get(2)?,
        kind: NewsSourceKind::parse(&kindRaw).unwrap_or(NewsSourceKind::Rss),
        groupName: r.get(4)?,
        enabled: enabledInt != 0,
        etag: r.get(6)?,
        lastModified: r.get(7)?,
        lastFetchedAt: r.get(8)?,
        lastError: r.get(9)?,
        failCount: u32::try_from(failCount).unwrap_or(0),
        itemCount: u32::try_from(itemCount).unwrap_or(0),
        createdAt: r.get(12)?,
    })
}

fn listSourcesSync(conn: &Connection) -> NewsResult<Vec<NewsSource>> {
    let mut stmt = conn.prepare(
        "select id, name, url, kind, group_name, enabled, etag, last_modified, last_fetched_at, last_error, fail_count, item_count, created_at
         from local_sources order by created_at asc, name asc",
    )?;
    let rows = stmt.query_map([], mapSourceRow)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn editionHistorySync(conn: &Connection, limit: usize) -> NewsResult<Vec<NewsEditionSummary>> {
    let mut stmt = conn.prepare(
        "select id, payload_json from cloud_editions order by published_at desc limit ?",
    )?;
    let rows = stmt
        .query_map([limit as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut summaries = Vec::with_capacity(rows.len());
    for (_, payloadJson) in rows {
        if let Ok(parsed) = serde_json::from_str::<NewsEdition>(&payloadJson) {
            let hydrated = hydrateEdition(conn, parsed)?;
            summaries.push(NewsEditionSummary {
                id: hydrated.id,
                slot: hydrated.slot,
                publishedAt: hydrated.publishedAt,
                title: hydrated.title,
                intro: hydrated.intro,
                itemCount: hydrated.itemCount,
                readCount: hydrated.readCount,
            });
        }
    }
    Ok(summaries)
}

fn latestEditionSync(
    conn: &Connection,
    slot: Option<NewsEditionSlot>,
) -> NewsResult<Option<NewsEdition>> {
    let payload: Option<String> = match slot {
        Some(s) => conn
            .query_row(
                "select payload_json from cloud_editions where slot = ? order by published_at desc limit 1",
                [s.asStr()],
                |r| r.get(0),
            )
            .optional()?,
        None => conn
            .query_row(
                "select payload_json from cloud_editions order by published_at desc limit 1",
                [],
                |r| r.get(0),
            )
            .optional()?,
    };
    let Some(raw) = payload else {
        return Ok(None);
    };
    let parsed: NewsEdition = serde_json::from_str(&raw)?;
    Ok(Some(hydrateEdition(conn, parsed)?))
}

fn loadAllItemsSync(conn: &Connection, includeCloud: bool) -> NewsResult<Vec<NewsItem>> {
    let mut items = Vec::new();
    if includeCloud {
        let mut stmt = conn.prepare(
            "select id, origin, channel_id, source_id, source_name, url, canonical_url, original_title, zh_title, one_liner, summary, author, published_at, fetched_at, hot_score, fun_score, tags_json, cluster_id, cluster_count, cluster_links_json
             from cloud_items",
        )?;
        let rows = stmt.query_map([], |r| {
            let originStr: String = r.get(1)?;
            let tagsJson: String = r.get(16)?;
            let clusterLinksJson: Option<String> = r.get(19)?;
            let clusterCount: i64 = r.get(18)?;
            Ok(NewsItem {
                id: r.get(0)?,
                origin: NewsItemOrigin::parse(&originStr).unwrap_or(NewsItemOrigin::Cloud),
                channelId: r.get(2)?,
                sourceId: r.get(3)?,
                sourceName: r.get(4)?,
                url: r.get(5)?,
                canonicalUrl: r.get(6)?,
                originalTitle: r.get(7)?,
                zhTitle: r.get(8)?,
                oneLiner: r.get(9)?,
                summary: r.get(10)?,
                author: r.get(11)?,
                publishedAt: r.get(12)?,
                fetchedAt: r.get(13)?,
                hotScore: r.get(14)?,
                funScore: r.get(15)?,
                tags: serde_json::from_str(&tagsJson).unwrap_or_default(),
                clusterId: r.get(17)?,
                clusterCount: u32::try_from(clusterCount).unwrap_or(1),
                clusterLinks: clusterLinksJson
                    .and_then(|raw| serde_json::from_str::<Vec<NewsClusterLink>>(&raw).ok()),
                readAt: None,
                bookmarkedAt: None,
                readLaterAt: None,
                dismissedAt: None,
                userNote: None,
                cachedTones: None,
            })
        })?;
        for row in rows {
            items.push(row?);
        }
    }

    let mut localStmt = conn.prepare(
        "select li.id, li.source_id, li.source_name, li.url, li.canonical_url, li.original_title, li.summary, li.author, li.published_at, li.fetched_at
         from local_items li
         join local_sources ls on ls.id = li.source_id
         where ls.enabled = 1",
    )?;
    let localRows = localStmt.query_map([], |r| {
        Ok(NewsItem {
            id: r.get(0)?,
            origin: NewsItemOrigin::Local,
            channelId: "local".to_owned(),
            sourceId: r.get(1)?,
            sourceName: r.get(2)?,
            url: r.get(3)?,
            canonicalUrl: r.get(4)?,
            originalTitle: r.get(5)?,
            zhTitle: None,
            oneLiner: None,
            summary: r.get(6)?,
            author: r.get(7)?,
            publishedAt: r.get(8)?,
            fetchedAt: r.get(9)?,
            hotScore: 0.0,
            funScore: 0.0,
            tags: Vec::new(),
            clusterId: None,
            clusterCount: 1,
            clusterLinks: None,
            readAt: None,
            bookmarkedAt: None,
            readLaterAt: None,
            dismissedAt: None,
            userNote: None,
            cachedTones: None,
        })
    })?;
    for row in localRows {
        items.push(row?);
    }

    enrichItems(conn, &mut items)?;
    Ok(items)
}

fn findItemByIdSync(conn: &Connection, itemId: &str) -> NewsResult<Option<NewsItem>> {
    if let Some(mut item) = conn
        .query_row(
            "select id, origin, channel_id, source_id, source_name, url, canonical_url, original_title, zh_title, one_liner, summary, author, published_at, fetched_at, hot_score, fun_score, tags_json, cluster_id, cluster_count, cluster_links_json
             from cloud_items where id = ?",
            [itemId],
            |r| {
                let originStr: String = r.get(1)?;
                let tagsJson: String = r.get(16)?;
                let clusterLinksJson: Option<String> = r.get(19)?;
                let clusterCount: i64 = r.get(18)?;
                Ok(NewsItem {
                    id: r.get(0)?,
                    origin: NewsItemOrigin::parse(&originStr).unwrap_or(NewsItemOrigin::Cloud),
                    channelId: r.get(2)?,
                    sourceId: r.get(3)?,
                    sourceName: r.get(4)?,
                    url: r.get(5)?,
                    canonicalUrl: r.get(6)?,
                    originalTitle: r.get(7)?,
                    zhTitle: r.get(8)?,
                    oneLiner: r.get(9)?,
                    summary: r.get(10)?,
                    author: r.get(11)?,
                    publishedAt: r.get(12)?,
                    fetchedAt: r.get(13)?,
                    hotScore: r.get(14)?,
                    funScore: r.get(15)?,
                    tags: serde_json::from_str(&tagsJson).unwrap_or_default(),
                    clusterId: r.get(17)?,
                    clusterCount: u32::try_from(clusterCount).unwrap_or(1),
                    clusterLinks: clusterLinksJson
                        .and_then(|raw| serde_json::from_str::<Vec<NewsClusterLink>>(&raw).ok()),
                    readAt: None,
                    bookmarkedAt: None,
                    readLaterAt: None,
                    dismissedAt: None,
                    userNote: None,
                    cachedTones: None,
                })
            },
        )
        .optional()?
    {
        enrichItems(conn, std::slice::from_mut(&mut item))?;
        return Ok(Some(item));
    }

    if let Some(mut item) = conn
        .query_row(
            "select id, source_id, source_name, url, canonical_url, original_title, summary, author, published_at, fetched_at
             from local_items where id = ?",
            [itemId],
            |r| {
                Ok(NewsItem {
                    id: r.get(0)?,
                    origin: NewsItemOrigin::Local,
                    channelId: "local".to_owned(),
                    sourceId: r.get(1)?,
                    sourceName: r.get(2)?,
                    url: r.get(3)?,
                    canonicalUrl: r.get(4)?,
                    originalTitle: r.get(5)?,
                    zhTitle: None,
                    oneLiner: None,
                    summary: r.get(6)?,
                    author: r.get(7)?,
                    publishedAt: r.get(8)?,
                    fetchedAt: r.get(9)?,
                    hotScore: 0.0,
                    funScore: 0.0,
                    tags: Vec::new(),
                    clusterId: None,
                    clusterCount: 1,
                    clusterLinks: None,
                    readAt: None,
                    bookmarkedAt: None,
                    readLaterAt: None,
                    dismissedAt: None,
                    userNote: None,
                    cachedTones: None,
                })
            },
        )
        .optional()?
    {
        enrichItems(conn, std::slice::from_mut(&mut item))?;
        return Ok(Some(item));
    }

    // 也检查最新若干期早晚报内嵌条目（防止早晚报条目未被单独写入 cloud_items 时无法读取详情）。
    let mut stmt = conn.prepare("select payload_json from cloud_editions order by published_at desc limit 14")?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for raw in rows {
        if let Ok(edition) = serde_json::from_str::<NewsEdition>(&raw) {
            for sec in edition.sections {
                if let Some(mut found) = sec.items.into_iter().find(|i| i.id == itemId) {
                    enrichItems(conn, std::slice::from_mut(&mut found))?;
                    return Ok(Some(found));
                }
            }
        }
    }

    Ok(None)
}

fn getSyncMetaIntSync(conn: &Connection, key: &str) -> NewsResult<Option<i64>> {
    let raw: Option<String> = conn
        .query_row("select value from sync_meta where key = ?", [key], |r| r.get(0))
        .optional()?;
    Ok(raw.and_then(|s| s.trim().parse::<i64>().ok()))
}

fn getSyncMetaSync(conn: &Connection, key: &str) -> NewsResult<Option<String>> {
    Ok(conn
        .query_row("select value from sync_meta where key = ?", [key], |r| r.get(0))
        .optional()?)
}

fn pruneArticleCache(tx: &Connection, protectedItemId: &str) -> NewsResult<()> {
    loop {
        let (totalCount, totalBytes): (i64, i64) = tx.query_row(
            "select count(*), coalesce(sum(byte_size), 0) from article_cache",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if totalCount <= maxArticleCacheEntries as i64 && totalBytes <= maxArticleCacheBytes as i64 {
            break;
        }
        let deleted = tx.execute(
            "delete from article_cache where item_id = (
                select item_id from article_cache
                where item_id != ?
                order by last_accessed_at asc, item_id asc
                limit 1
            )",
            [protectedItemId],
        )?;
        if deleted == 0 {
            if totalBytes > maxArticleCacheBytes as i64 {
                tx.execute(
                    "delete from article_cache where item_id = ?",
                    [protectedItemId],
                )?;
            }
            break;
        }
    }
    Ok(())
}

fn pruneOldCloudItems(tx: &Connection, now: i64) -> NewsResult<()> {
    let cutoff = now.saturating_sub(cloudRetentionMs);
    let mut protectedIds = HashSet::new();
    {
        let mut stmt = tx.prepare(
            "select payload_json from cloud_editions order by published_at desc limit 14",
        )?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for raw in rows {
            if let Ok(edition) = serde_json::from_str::<NewsEdition>(&raw) {
                for sec in edition.sections {
                    for item in sec.items {
                        protectedIds.insert(item.id);
                    }
                }
            }
        }
    }

    let mut stmt = tx.prepare(
        "select ci.id from cloud_items ci
         left join item_states s on s.item_id = ci.id
         where ci.fetched_at < ?
           and s.bookmarked_at is null
           and s.read_later_at is null
           and s.user_note is null",
    )?;
    let candidates: Vec<String> = stmt
        .query_map([cutoff], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    for id in candidates {
        if !protectedIds.contains(&id) {
            tx.execute("delete from cloud_items where id = ?", [id])?;
        }
    }
    Ok(())
}

impl NewsDb {
    /// 打开并初始化 `<dataRoot>/news/news.db`；应在阻塞线程（`spawn_blocking`）内调用。
    pub fn open(dataRoot: &Path) -> NewsResult<Self> {
        let mut conn = openConn(dataRoot)?;
        initSchema(&mut conn)?;
        Ok(Self {
            dataRoot: dataRoot.to_path_buf(),
        })
    }

    async fn withConn<T, F>(&self, func: F) -> NewsResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut NewsDbConn) -> NewsResult<T> + Send + 'static,
    {
        let dataRoot = self.dataRoot.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = openConn(&dataRoot)?;
            func(&mut conn)
        })
        .await
        .map_err(|_| NewsError::unavailable("DB_UNAVAILABLE", "资讯数据库后台任务被中断"))?
    }

    pub async fn bootstrap(&self, settings: NewsSettings) -> NewsResult<NewsBootstrap> {
        self.withConn(move |conn| {
            let channels = listChannelsSync(conn, &settings.disabledChannels)?;
            let sources = listSourcesSync(conn)?;
            let history = editionHistorySync(conn, 14)?;
            let lastSyncedAt = getSyncMetaIntSync(conn, "lastSyncedAt")?;
            let (latestEdition, offlineFallback) = match latestEditionSync(conn, None)? {
                Some(edition) => (Some(edition), lastSyncedAt.is_none()),
                None => (Some(offlineStubEdition(nowMs())), true),
            };

            let editionUnread = latestEdition
                .as_ref()
                .map(|e| e.itemCount.saturating_sub(e.readCount))
                .unwrap_or(0);

            let disabledSet: HashSet<&str> =
                settings.disabledChannels.iter().map(String::as_str).collect();
            let allItems = loadAllItemsSync(conn, settings.useOfficialFeed)?;
            let mut feedUnread = 0u32;
            let mut bookmarkedCount = 0u32;
            for item in &allItems {
                if item.bookmarkedAt.is_some() {
                    bookmarkedCount = bookmarkedCount.saturating_add(1);
                }
                if item.dismissedAt.is_none()
                    && item.readAt.is_none()
                    && (item.origin == NewsItemOrigin::Local
                        || !disabledSet.contains(item.channelId.as_str()))
                {
                    feedUnread = feedUnread.saturating_add(1);
                }
            }

            Ok(NewsBootstrap {
                settings,
                channels,
                sources,
                latestEdition,
                editionHistory: history,
                unread: NewsUnreadStats {
                    editionUnread,
                    feedUnread,
                    bookmarkedCount,
                    totalUnread: editionUnread.max(feedUnread),
                },
                lastSyncedAt,
                offlineFallback,
            })
        })
        .await
    }

    pub async fn latestEdition(
        &self,
        slot: Option<NewsEditionSlot>,
        settings: &NewsSettings,
    ) -> NewsResult<(Option<NewsEdition>, Vec<NewsEditionSummary>, bool)> {
        let disabledChannels = settings.disabledChannels.clone();
        self.withConn(move |conn| {
            let _ = &disabledChannels;
            let history = editionHistorySync(conn, 14)?;
            let lastSyncedAt = getSyncMetaIntSync(conn, "lastSyncedAt")?;
            match latestEditionSync(conn, slot)? {
                // offline 只表示从未连上云端；degraded（云端未用模型预处理）的期次内容是真实的，不算离线。
                Some(edition) => Ok((Some(edition), history, lastSyncedAt.is_none())),
                None => Ok((Some(offlineStubEdition(nowMs())), history, true)),
            }
        })
        .await
    }

    pub async fn getEdition(&self, id: String) -> NewsResult<NewsEdition> {
        self.withConn(move |conn| {
            if id == "offline-seed" {
                return Ok(offlineStubEdition(nowMs()));
            }
            let raw: Option<String> = conn
                .query_row(
                    "select payload_json from cloud_editions where id = ?",
                    [&id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(raw) = raw else {
                return Err(NewsError::notFound("EDITION_NOT_FOUND", "找不到指定的早晚报期次"));
            };
            let parsed: NewsEdition = serde_json::from_str(&raw)?;
            hydrateEdition(conn, parsed)
        })
        .await
    }

    pub async fn queryFeed(
        &self,
        query: NewsFeedQuery,
        settings: NewsSettings,
    ) -> NewsResult<NewsFeedResponse> {
        self.withConn(move |conn| {
            let mut items = loadAllItemsSync(conn, settings.useOfficialFeed)?;
            let disabledSet: HashSet<&str> =
                settings.disabledChannels.iter().map(String::as_str).collect();
            let qLower = query
                .q
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase());

            items.retain(|item| {
                if item.dismissedAt.is_some() {
                    return false;
                }
                if query.unreadOnly.unwrap_or(false) && item.readAt.is_some() {
                    return false;
                }
                if query.bookmarkedOnly.unwrap_or(false) && item.bookmarkedAt.is_none() {
                    return false;
                }
                if query.readLaterOnly.unwrap_or(false) && item.readLaterAt.is_none() {
                    return false;
                }
                if let Some(ref srcId) = query.sourceId
                    && &item.sourceId != srcId
                {
                    return false;
                }
                if let Some(ref ch) = query.channel {
                    if ch == "local" {
                        if item.origin != NewsItemOrigin::Local {
                            return false;
                        }
                    } else if &item.channelId != ch {
                        return false;
                    }
                } else if item.origin != NewsItemOrigin::Local
                    && disabledSet.contains(item.channelId.as_str())
                {
                    return false;
                }
                if let Some(ref needle) = qLower {
                    let hit = item.originalTitle.to_ascii_lowercase().contains(needle)
                        || item
                            .zhTitle
                            .as_deref()
                            .is_some_and(|t| t.to_ascii_lowercase().contains(needle))
                        || item
                            .oneLiner
                            .as_deref()
                            .is_some_and(|t| t.to_ascii_lowercase().contains(needle))
                        || item
                            .summary
                            .as_deref()
                            .is_some_and(|t| t.to_ascii_lowercase().contains(needle))
                        || item.sourceName.to_ascii_lowercase().contains(needle)
                        || item
                            .tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(needle));
                    if !hit {
                        return false;
                    }
                }
                true
            });

            let sortHot = matches!(query.sort.as_deref(), Some("hot"));
            if sortHot {
                items.sort_by(|a, b| {
                    b.hotScore
                        .partial_cmp(&a.hotScore)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| b.publishedAt.cmp(&a.publishedAt))
                });
            } else {
                items.sort_by(|a, b| {
                    b.publishedAt
                        .cmp(&a.publishedAt)
                        .then_with(|| b.fetchedAt.cmp(&a.fetchedAt))
                });
            }

            let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
            let offset = query
                .cursor
                .as_deref()
                .and_then(|c| c.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let limit = query.limit.unwrap_or(30).clamp(1, 100);
            let page: Vec<NewsItem> = items.into_iter().skip(offset).take(limit).collect();
            let nextOffset = offset.saturating_add(page.len());
            let nextCursor = ((nextOffset as u32) < total).then(|| nextOffset.to_string());
            let lastSyncedAt = getSyncMetaIntSync(conn, "lastSyncedAt")?;

            Ok(NewsFeedResponse {
                items: page,
                nextCursor,
                total,
                offlineFallback: lastSyncedAt.is_none(),
            })
        })
        .await
    }

    pub async fn getItem(&self, itemId: String) -> NewsResult<NewsItem> {
        self.withConn(move |conn| {
            findItemByIdSync(conn, &itemId)?
                .ok_or_else(|| NewsError::notFound("ITEM_NOT_FOUND", "找不到指定的资讯条目"))
        })
        .await
    }

    pub async fn updateReadState(
        &self,
        itemId: String,
        req: NewsReadStateRequest,
    ) -> NewsResult<NewsReadStateResponse> {
        self.withConn(move |conn| {
            if findItemByIdSync(conn, &itemId)?.is_none() {
                return Err(NewsError::notFound("ITEM_NOT_FOUND", "找不到指定的资讯条目"));
            }
            let now = nowMs();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current = tx
                .query_row(
                    "select read_at, bookmarked_at, read_later_at, dismissed_at, user_note from item_states where item_id = ?",
                    [&itemId],
                    |r| {
                        Ok(StateRow {
                            readAt: r.get(0)?,
                            bookmarkedAt: r.get(1)?,
                            readLaterAt: r.get(2)?,
                            dismissedAt: r.get(3)?,
                            userNote: r.get(4)?,
                        })
                    },
                )
                .optional()?
                .unwrap_or_default();

            let readAt = match req.read {
                Some(true) => Some(current.readAt.unwrap_or(now)),
                Some(false) => None,
                None => current.readAt,
            };
            let bookmarkedAt = match req.bookmarked {
                Some(true) => Some(current.bookmarkedAt.unwrap_or(now)),
                Some(false) => None,
                None => current.bookmarkedAt,
            };
            let readLaterAt = match req.readLater {
                Some(true) => Some(current.readLaterAt.unwrap_or(now)),
                Some(false) => None,
                None => current.readLaterAt,
            };
            let dismissedAt = match req.dismissed {
                Some(true) => Some(current.dismissedAt.unwrap_or(now)),
                Some(false) => None,
                None => current.dismissedAt,
            };
            let userNote = match req.userNote {
                Some(Some(note)) => {
                    let trimmed = note.trim();
                    if trimmed.is_empty() {
                        None
                    } else if trimmed.chars().count() > 2000 {
                        return Err(NewsError::bad("笔记内容不能超过 2000 字符"));
                    } else {
                        Some(trimmed.to_owned())
                    }
                }
                Some(None) => None,
                None => current.userNote,
            };

            tx.execute(
                "insert into item_states (item_id, read_at, bookmarked_at, read_later_at, dismissed_at, user_note, updated_at)
                 values (?, ?, ?, ?, ?, ?, ?)
                 on conflict(item_id) do update set
                   read_at = excluded.read_at,
                   bookmarked_at = excluded.bookmarked_at,
                   read_later_at = excluded.read_later_at,
                   dismissed_at = excluded.dismissed_at,
                   user_note = excluded.user_note,
                   updated_at = excluded.updated_at",
                params![
                    itemId,
                    readAt,
                    bookmarkedAt,
                    readLaterAt,
                    dismissedAt,
                    userNote,
                    now
                ],
            )?;
            tx.commit()?;

            Ok(NewsReadStateResponse {
                itemId,
                readAt,
                bookmarkedAt,
                readLaterAt,
                dismissedAt,
                userNote,
            })
        })
        .await
    }

    pub async fn getArticleCache(&self, itemId: String) -> NewsResult<Option<NewsArticle>> {
        self.withConn(move |conn| {
            let now = nowMs();
            let row = conn
                .query_row(
                    "select item_id, url, extract_status, clean_markdown, bilingual_markdown, plain_excerpt, fallback_reason, fetched_at
                     from article_cache where item_id = ?",
                    [&itemId],
                    |r| {
                        let statusStr: String = r.get(2)?;
                        Ok(NewsArticle {
                            itemId: r.get(0)?,
                            url: r.get(1)?,
                            extractStatus: NewsExtractStatus::parse(&statusStr)
                                .unwrap_or(NewsExtractStatus::Fallback),
                            cleanMarkdown: r.get(3)?,
                            bilingualMarkdown: r.get(4)?,
                            plainExcerpt: r.get(5)?,
                            fallbackReason: r.get(6)?,
                            fetchedAt: r.get(7)?,
                            cached: true,
                        })
                    },
                )
                .optional()?;
            if row.is_some() {
                let _ = conn.execute(
                    "update article_cache set last_accessed_at = ? where item_id = ?",
                    params![now, itemId],
                );
            }
            Ok(row)
        })
        .await
    }

    pub async fn putArticleCache(&self, article: NewsArticle) -> NewsResult<()> {
        self.withConn(move |conn| {
            let now = nowMs();
            let byteSize = article
                .cleanMarkdown
                .as_ref()
                .map_or(0, String::len)
                + article.bilingualMarkdown.as_ref().map_or(0, String::len)
                + article.plainExcerpt.as_ref().map_or(0, String::len);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "insert into article_cache (item_id, url, extract_status, clean_markdown, bilingual_markdown, plain_excerpt, fallback_reason, byte_size, fetched_at, last_accessed_at)
                 values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 on conflict(item_id) do update set
                   url = excluded.url,
                   extract_status = excluded.extract_status,
                   clean_markdown = excluded.clean_markdown,
                   bilingual_markdown = coalesce(excluded.bilingual_markdown, article_cache.bilingual_markdown),
                   plain_excerpt = excluded.plain_excerpt,
                   fallback_reason = excluded.fallback_reason,
                   byte_size = excluded.byte_size,
                   fetched_at = excluded.fetched_at,
                   last_accessed_at = excluded.last_accessed_at",
                params![
                    article.itemId,
                    article.url,
                    article.extractStatus.asStr(),
                    article.cleanMarkdown,
                    article.bilingualMarkdown,
                    article.plainExcerpt,
                    article.fallbackReason,
                    byteSize as i64,
                    article.fetchedAt,
                    now
                ],
            )?;
            pruneArticleCache(&tx, &article.itemId)?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn getAiCache(
        &self,
        itemId: String,
        kind: NewsCommentaryKind,
        tone: Option<NewsTone>,
    ) -> NewsResult<Option<(String, String)>> {
        let toneKey = tone.map(|t| t.asStr()).unwrap_or("");
        self.withConn(move |conn| {
            Ok(conn
                .query_row(
                    "select model_id, content from ai_cache where item_id = ? and kind = ? and tone = ?",
                    params![itemId, kind.asStr(), toneKey],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })
        .await
    }

    pub async fn putAiCache(
        &self,
        itemId: String,
        kind: NewsCommentaryKind,
        tone: Option<NewsTone>,
        modelId: String,
        content: String,
    ) -> NewsResult<()> {
        let toneKey = tone.map(|t| t.asStr()).unwrap_or("");
        self.withConn(move |conn| {
            let now = nowMs();
            conn.execute(
                "insert into ai_cache (item_id, kind, tone, model_id, content, created_at)
                 values (?, ?, ?, ?, ?, ?)
                 on conflict(item_id, kind, tone) do update set
                   model_id = excluded.model_id,
                   content = excluded.content,
                   created_at = excluded.created_at",
                params![itemId, kind.asStr(), toneKey, modelId, content, now],
            )?;
            if kind == NewsCommentaryKind::Bilingual {
                let _ = conn.execute(
                    "update article_cache set bilingual_markdown = ?, last_accessed_at = ? where item_id = ?",
                    params![content, now, itemId],
                );
            }
            Ok(())
        })
        .await
    }

    pub async fn listSources(
        &self,
        disabledChannels: Vec<String>,
    ) -> NewsResult<(Vec<NewsChannel>, Vec<NewsSource>)> {
        self.withConn(move |conn| {
            let channels = listChannelsSync(conn, &disabledChannels)?;
            let sources = listSourcesSync(conn)?;
            Ok((channels, sources))
        })
        .await
    }

    pub async fn getSource(&self, id: String) -> NewsResult<NewsSource> {
        self.withConn(move |conn| {
            conn.query_row(
                "select id, name, url, kind, group_name, enabled, etag, last_modified, last_fetched_at, last_error, fail_count, item_count, created_at
                 from local_sources where id = ?",
                [&id],
                mapSourceRow,
            )
            .optional()?
            .ok_or_else(|| NewsError::notFound("SOURCE_NOT_FOUND", "找不到指定的订阅源"))
        })
        .await
    }

    pub async fn findSourceByUrl(&self, url: String) -> NewsResult<Option<NewsSource>> {
        self.withConn(move |conn| {
            Ok(conn
                .query_row(
                    "select id, name, url, kind, group_name, enabled, etag, last_modified, last_fetched_at, last_error, fail_count, item_count, created_at
                     from local_sources where url = ?",
                    [&url],
                    mapSourceRow,
                )
                .optional()?)
        })
        .await
    }

    pub async fn createSource(&self, input: NewLocalSource) -> NewsResult<NewsSource> {
        self.withConn(move |conn| {
            let id = format!("src_{}", Uuid::new_v4().simple());
            let now = nowMs();
            conn.execute(
                "insert into local_sources (id, name, url, kind, group_name, enabled, etag, last_modified, last_fetched_at, last_error, fail_count, item_count, created_at, updated_at)
                 values (?, ?, ?, ?, ?, ?, ?, ?, null, null, 0, 0, ?, ?)",
                params![
                    id,
                    input.name,
                    input.url,
                    input.kind.asStr(),
                    input.groupName,
                    if input.enabled { 1 } else { 0 },
                    input.etag,
                    input.lastModified,
                    now,
                    now
                ],
            )?;
            conn.query_row(
                "select id, name, url, kind, group_name, enabled, etag, last_modified, last_fetched_at, last_error, fail_count, item_count, created_at
                 from local_sources where id = ?",
                [&id],
                mapSourceRow,
            )
            .map_err(Into::into)
        })
        .await
    }

    pub async fn patchSource(
        &self,
        id: String,
        name: Option<String>,
        groupName: Option<Option<String>>,
        enabled: Option<bool>,
    ) -> NewsResult<NewsSource> {
        self.withConn(move |conn| {
            let now = nowMs();
            let existing = conn
                .query_row(
                    "select id, name, url, kind, group_name, enabled, etag, last_modified, last_fetched_at, last_error, fail_count, item_count, created_at
                     from local_sources where id = ?",
                    [&id],
                    mapSourceRow,
                )
                .optional()?
                .ok_or_else(|| NewsError::notFound("SOURCE_NOT_FOUND", "找不到指定的订阅源"))?;

            let nextName = name.unwrap_or(existing.name);
            let nextGroup = match groupName {
                Some(next) => next
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty()),
                None => existing.groupName,
            };
            let nextEnabled = enabled.unwrap_or(existing.enabled);

            conn.execute(
                "update local_sources set name = ?, group_name = ?, enabled = ?, updated_at = ? where id = ?",
                params![
                    nextName,
                    nextGroup,
                    if nextEnabled { 1 } else { 0 },
                    now,
                    id
                ],
            )?;
            conn.query_row(
                "select id, name, url, kind, group_name, enabled, etag, last_modified, last_fetched_at, last_error, fail_count, item_count, created_at
                 from local_sources where id = ?",
                [&id],
                mapSourceRow,
            )
            .map_err(Into::into)
        })
        .await
    }

    pub async fn deleteSource(&self, id: String) -> NewsResult<()> {
        self.withConn(move |conn| {
            let deleted = conn.execute("delete from local_sources where id = ?", [&id])?;
            if deleted == 0 {
                return Err(NewsError::notFound("SOURCE_NOT_FOUND", "找不到指定的订阅源"));
            }
            Ok(())
        })
        .await
    }

    pub async fn upsertLocalItems(
        &self,
        sourceId: String,
        kind: Option<NewsSourceKind>,
        etag: Option<String>,
        lastModified: Option<String>,
        items: Vec<NewLocalItem>,
    ) -> NewsResult<u32> {
        self.withConn(move |conn| {
            let now = nowMs();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut added = 0u32;
            for item in &items {
                let existed: i64 = tx.query_row(
                    "select count(*) from local_items where id = ?",
                    [&item.id],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "insert into local_items (id, source_id, source_name, url, canonical_url, original_title, summary, author, published_at, fetched_at)
                     values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                     on conflict(id) do update set
                       source_name = excluded.source_name,
                       url = excluded.url,
                       canonical_url = excluded.canonical_url,
                       original_title = excluded.original_title,
                       summary = excluded.summary,
                       author = excluded.author,
                       published_at = excluded.published_at,
                       fetched_at = excluded.fetched_at",
                    params![
                        item.id,
                        item.sourceId,
                        item.sourceName,
                        item.url,
                        item.canonicalUrl,
                        item.originalTitle,
                        item.summary,
                        item.author,
                        item.publishedAt,
                        item.fetchedAt
                    ],
                )?;
                if existed == 0 {
                    added = added.saturating_add(1);
                }
            }
            let totalCount: i64 = tx.query_row(
                "select count(*) from local_items where source_id = ?",
                [&sourceId],
                |r| r.get(0),
            )?;
            if let Some(k) = kind {
                tx.execute(
                    "update local_sources set kind = ?, etag = coalesce(?, etag), last_modified = coalesce(?, last_modified), last_fetched_at = ?, last_error = null, fail_count = 0, item_count = ?, updated_at = ? where id = ?",
                    params![k.asStr(), etag, lastModified, now, totalCount, now, sourceId],
                )?;
            } else {
                tx.execute(
                    "update local_sources set etag = coalesce(?, etag), last_modified = coalesce(?, last_modified), last_fetched_at = ?, last_error = null, fail_count = 0, item_count = ?, updated_at = ? where id = ?",
                    params![etag, lastModified, now, totalCount, now, sourceId],
                )?;
            }
            tx.commit()?;
            Ok(added)
        })
        .await
    }

    pub async fn markSourceNotModified(&self, sourceId: String) -> NewsResult<()> {
        self.withConn(move |conn| {
            let now = nowMs();
            conn.execute(
                "update local_sources set last_fetched_at = ?, last_error = null, fail_count = 0, updated_at = ? where id = ?",
                params![now, now, sourceId],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn markSourceError(&self, sourceId: String, error: String) -> NewsResult<()> {
        self.withConn(move |conn| {
            let now = nowMs();
            conn.execute(
                "update local_sources set last_fetched_at = ?, last_error = ?, fail_count = fail_count + 1, updated_at = ? where id = ?",
                params![now, error, now, sourceId],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn getSyncMeta(&self, key: String) -> NewsResult<Option<String>> {
        self.withConn(move |conn| getSyncMetaSync(conn, &key)).await
    }

    pub async fn getSyncMetaInt(&self, key: String) -> NewsResult<Option<i64>> {
        self.withConn(move |conn| getSyncMetaIntSync(conn, &key)).await
    }

    pub async fn hasCloudContent(&self) -> NewsResult<bool> {
        self.withConn(|conn| {
            let edCount: i64 =
                conn.query_row("select count(*) from cloud_editions", [], |r| r.get(0))?;
            let itemCount: i64 =
                conn.query_row("select count(*) from cloud_items", [], |r| r.get(0))?;
            Ok(edCount > 0 || itemCount > 0)
        })
        .await
    }

    pub async fn applyCloudSync(
        &self,
        channels: Option<Vec<NewsChannel>>,
        edition: Option<NewsEdition>,
        items: Option<Vec<NewsItem>>,
        metaPatch: CloudSyncMetaPatch,
    ) -> NewsResult<u32> {
        self.withConn(move |conn| {
            let now = nowMs();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut updated = 0u32;

            if let Some(channelList) = channels {
                for (idx, ch) in channelList.iter().enumerate() {
                    tx.execute(
                        "insert into cloud_channels (id, name, description, sort_order, enabled, source_count, official, updated_at)
                         values (?, ?, ?, ?, ?, ?, ?, ?)
                         on conflict(id) do update set
                           name = excluded.name,
                           description = excluded.description,
                           sort_order = excluded.sort_order,
                           source_count = excluded.source_count,
                           official = excluded.official,
                           updated_at = excluded.updated_at",
                        params![
                            ch.id,
                            ch.name,
                            ch.description,
                            idx as i64,
                            if ch.enabled { 1 } else { 0 },
                            ch.sourceCount as i64,
                            if ch.official { 1 } else { 0 },
                            now
                        ],
                    )?;
                }
            }

            if let Some(ed) = edition {
                let payloadJson = serde_json::to_string(&ed)?;
                tx.execute(
                    "insert into cloud_editions (id, slot, published_at, title, intro, payload_json, fetched_at)
                     values (?, ?, ?, ?, ?, ?, ?)
                     on conflict(id) do update set
                       slot = excluded.slot,
                       published_at = excluded.published_at,
                       title = excluded.title,
                       intro = excluded.intro,
                       payload_json = excluded.payload_json,
                       fetched_at = excluded.fetched_at",
                    params![
                        ed.id,
                        ed.slot.asStr(),
                        ed.publishedAt,
                        ed.title,
                        ed.intro,
                        payloadJson,
                        now
                    ],
                )?;
                for sec in &ed.sections {
                    for item in &sec.items {
                        upsertCloudItem(&tx, item, now)?;
                        updated = updated.saturating_add(1);
                    }
                }
            }

            if let Some(itemList) = items {
                for item in &itemList {
                    upsertCloudItem(&tx, item, now)?;
                    updated = updated.saturating_add(1);
                }
            }

            if let Some(etag) = metaPatch.channelsEtag {
                setSyncMetaTx(&tx, "channelsEtag", &etag, now)?;
            }
            if let Some(etag) = metaPatch.editionEtag {
                setSyncMetaTx(&tx, "editionEtag", &etag, now)?;
            }
            if let Some(etag) = metaPatch.feedEtag {
                setSyncMetaTx(&tx, "feedEtag", &etag, now)?;
            }
            if let Some(ts) = metaPatch.lastSyncedAt {
                setSyncMetaTx(&tx, "lastSyncedAt", &ts.to_string(), now)?;
            }

            pruneOldCloudItems(&tx, now)?;
            tx.commit()?;
            Ok(updated)
        })
        .await
    }
}

fn setSyncMetaTx(tx: &Connection, key: &str, value: &str, now: i64) -> NewsResult<()> {
    tx.execute(
        "insert into sync_meta (key, value, updated_at) values (?, ?, ?)
         on conflict(key) do update set value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now],
    )?;
    Ok(())
}

fn upsertCloudItem(tx: &Connection, item: &NewsItem, now: i64) -> NewsResult<()> {
    let tagsJson = serde_json::to_string(&item.tags)?;
    let clusterLinksJson = item
        .clusterLinks
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let fetchedAt = if item.fetchedAt > 0 { item.fetchedAt } else { now };
    tx.execute(
        "insert into cloud_items (id, origin, channel_id, source_id, source_name, url, canonical_url, original_title, zh_title, one_liner, summary, author, published_at, fetched_at, hot_score, fun_score, tags_json, cluster_id, cluster_count, cluster_links_json)
         values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         on conflict(id) do update set
           origin = excluded.origin,
           channel_id = excluded.channel_id,
           source_id = excluded.source_id,
           source_name = excluded.source_name,
           url = excluded.url,
           canonical_url = excluded.canonical_url,
           original_title = excluded.original_title,
           zh_title = coalesce(excluded.zh_title, cloud_items.zh_title),
           one_liner = coalesce(excluded.one_liner, cloud_items.one_liner),
           summary = coalesce(excluded.summary, cloud_items.summary),
           author = coalesce(excluded.author, cloud_items.author),
           published_at = excluded.published_at,
           fetched_at = excluded.fetched_at,
           hot_score = excluded.hot_score,
           fun_score = excluded.fun_score,
           tags_json = excluded.tags_json,
           cluster_id = excluded.cluster_id,
           cluster_count = excluded.cluster_count,
           cluster_links_json = excluded.cluster_links_json",
        params![
            item.id,
            item.origin.asStr(),
            item.channelId,
            item.sourceId,
            item.sourceName,
            item.url,
            item.canonicalUrl,
            item.originalTitle,
            item.zhTitle,
            item.oneLiner,
            item.summary,
            item.author,
            item.publishedAt,
            fetchedAt,
            item.hotScore,
            item.funScore,
            tagsJson,
            item.clusterId,
            item.clusterCount as i64,
            clusterLinksJson
        ],
    )?;
    Ok(())
}
