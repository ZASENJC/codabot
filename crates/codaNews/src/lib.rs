#![allow(non_snake_case, non_upper_case_globals)]

pub mod cloudSync;
pub mod companion;
pub mod db;
pub mod error;
pub mod outbound;
pub mod reader;
pub mod rss;

pub use db::NewsDb;
pub use error::{NewsError, NewsResult};
pub use outbound::NewsOutbound;

use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Coda News 前端模块包规格（与 `@coda/contracts/desktop` 的 `newsHostVersion = 1` 同步；N1 内置加载）。
pub const newsSpec: coda_core::update::ModuleSpec<'static> = coda_core::update::ModuleSpec {
    kind: "news",
    expectedHostVersion: 2,
    jsName: "news.js",
    cssName: "news.css",
};

pub const newsChannelIds: [&str; 6] = [
    "ai_frontier",
    "dev_oss",
    "cn_tech",
    "global_buzz",
    "x_radar",
    "fun_toys",
];

pub fn isNewsRoutePath(path: &str) -> bool {
    let normalized = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
    normalized == "/api/news" || normalized.starts_with("/api/news/")
}

pub fn nowMs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsTone {
    Gossip,
    Roast,
    Deep,
}

impl NewsTone {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Gossip => "gossip",
            Self::Roast => "roast",
            Self::Deep => "deep",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "gossip" => Some(Self::Gossip),
            "roast" => Some(Self::Roast),
            "deep" => Some(Self::Deep),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsArticleMode {
    Original,
    Bilingual,
    ZhDigest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsEditionSlot {
    Am,
    Pm,
}

impl NewsEditionSlot {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Am => "am",
            Self::Pm => "pm",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "am" => Some(Self::Am),
            "pm" => Some(Self::Pm),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsEditionSectionKey {
    Headline,
    ModelsTools,
    FunToys,
    CommunityBuzz,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsSourceKind {
    Rss,
    Atom,
    JsonFeed,
}

impl NewsSourceKind {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Rss => "rss",
            Self::Atom => "atom",
            Self::JsonFeed => "jsonFeed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "rss" | "rss2" => Some(Self::Rss),
            "atom" => Some(Self::Atom),
            "jsonFeed" => Some(Self::JsonFeed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsItemOrigin {
    Cloud,
    Local,
    CuratedX,
}

impl NewsItemOrigin {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Cloud => "cloud",
            Self::Local => "local",
            Self::CuratedX => "curatedX",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "cloud" => Some(Self::Cloud),
            "local" => Some(Self::Local),
            "curatedX" => Some(Self::CuratedX),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsExtractStatus {
    Pending,
    Ok,
    Fallback,
    Blocked,
}

impl NewsExtractStatus {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ok => "ok",
            Self::Fallback => "fallback",
            Self::Blocked => "blocked",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "pending" => Some(Self::Pending),
            "ok" => Some(Self::Ok),
            "fallback" => Some(Self::Fallback),
            "blocked" => Some(Self::Blocked),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsCommentaryKind {
    Commentary,
    Bilingual,
    Translate,
}

impl NewsCommentaryKind {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Commentary => "commentary",
            Self::Bilingual => "bilingual",
            Self::Translate => "translate",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "commentary" => Some(Self::Commentary),
            "bilingual" => Some(Self::Bilingual),
            "translate" => Some(Self::Translate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsPulseStatus {
    WaitingApproval,
    Running,
    Settled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewsPulseSource {
    Codacli,
    Bot,
    Acp,
    Remote,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsChannel {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub sourceCount: u32,
    pub official: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsSource {
    pub id: String,
    pub name: String,
    pub url: String,
    pub kind: NewsSourceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groupName: Option<String>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastModified: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastFetchedAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastError: Option<String>,
    pub failCount: u32,
    pub itemCount: u32,
    pub createdAt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsClusterLink {
    pub title: String,
    pub url: String,
    pub sourceName: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publishedAt: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsItem {
    pub id: String,
    pub origin: NewsItemOrigin,
    pub channelId: String,
    pub sourceId: String,
    pub sourceName: String,
    pub url: String,
    pub canonicalUrl: String,
    pub originalTitle: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zhTitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oneLiner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub publishedAt: i64,
    pub fetchedAt: i64,
    pub hotScore: f64,
    pub funScore: f64,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clusterId: Option<String>,
    pub clusterCount: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clusterLinks: Option<Vec<NewsClusterLink>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bookmarkedAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readLaterAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dismissedAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub userNote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cachedTones: Option<Vec<NewsTone>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsEditionSection {
    pub key: NewsEditionSectionKey,
    pub title: String,
    pub items: Vec<NewsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsEditionSummary {
    pub id: String,
    pub slot: NewsEditionSlot,
    pub publishedAt: i64,
    pub title: String,
    pub intro: String,
    pub itemCount: u32,
    pub readCount: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsEdition {
    pub id: String,
    pub slot: NewsEditionSlot,
    pub publishedAt: i64,
    pub title: String,
    pub intro: String,
    pub sections: Vec<NewsEditionSection>,
    pub itemCount: u32,
    pub readCount: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsArticle {
    pub itemId: String,
    pub url: String,
    pub extractStatus: NewsExtractStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanMarkdown: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bilingualMarkdown: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plainExcerpt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallbackReason: Option<String>,
    pub fetchedAt: i64,
    pub cached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsSettings {
    pub enabled: bool,
    pub useOfficialFeed: bool,
    pub disabledChannels: Vec<String>,
    pub defaultTone: NewsTone,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudBaseUrl: Option<String>,
}

impl Default for NewsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            useOfficialFeed: true,
            disabledChannels: Vec::new(),
            defaultTone: NewsTone::Gossip,
            cloudBaseUrl: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsUnreadStats {
    pub editionUnread: u32,
    pub feedUnread: u32,
    pub bookmarkedCount: u32,
    pub totalUnread: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsBootstrap {
    pub settings: NewsSettings,
    pub channels: Vec<NewsChannel>,
    pub sources: Vec<NewsSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latestEdition: Option<NewsEdition>,
    pub editionHistory: Vec<NewsEditionSummary>,
    pub unread: NewsUnreadStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastSyncedAt: Option<i64>,
    pub offlineFallback: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsEditionsLatestResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edition: Option<NewsEdition>,
    pub history: Vec<NewsEditionSummary>,
    pub offlineFallback: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsFeedQuery {
    pub channel: Option<String>,
    pub sourceId: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
    pub unreadOnly: Option<bool>,
    pub bookmarkedOnly: Option<bool>,
    pub readLaterOnly: Option<bool>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsFeedResponse {
    pub items: Vec<NewsItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nextCursor: Option<String>,
    pub total: u32,
    pub offlineFallback: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsRefreshRequest {
    pub force: Option<bool>,
    pub scope: Option<String>,
    pub sourceId: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsRefreshError {
    pub sourceId: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsRefreshResponse {
    pub cloudSynced: bool,
    pub cloudItemsUpdated: u32,
    pub localSourcesRefreshed: u32,
    pub localItemsAdded: u32,
    pub errors: Vec<NewsRefreshError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cooldownRemainingMs: Option<i64>,
    pub refreshedAt: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsReadStateRequest {
    pub read: Option<bool>,
    pub bookmarked: Option<bool>,
    pub readLater: Option<bool>,
    pub dismissed: Option<bool>,
    #[serde(default, deserialize_with = "deserializeDoubleOption")]
    pub userNote: Option<Option<String>>,
}

fn deserializeDoubleOption<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(deserializer)?))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsReadStateResponse {
    pub itemId: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bookmarkedAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readLaterAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dismissedAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub userNote: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsCommentaryRequest {
    pub kind: NewsCommentaryKind,
    pub tone: Option<NewsTone>,
    pub modelId: Option<String>,
    pub customProviderId: Option<String>,
    pub forceRefresh: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum NewsCommentaryEvent {
    #[serde(rename_all = "camelCase")]
    Start {
        itemId: String,
        kind: NewsCommentaryKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        tone: Option<NewsTone>,
        cached: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        modelId: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Delta { delta: String },
    #[serde(rename_all = "camelCase")]
    Done {
        itemId: String,
        kind: NewsCommentaryKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        tone: Option<NewsTone>,
        content: String,
        cached: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        modelId: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Error {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsRememberRequest {
    pub excerpt: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsRememberResponse {
    pub memoryId: String,
    pub content: String,
    pub created: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsSourcesResponse {
    pub channels: Vec<NewsChannel>,
    pub sources: Vec<NewsSource>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsSourceCreateRequest {
    pub name: Option<String>,
    pub url: String,
    pub kind: Option<NewsSourceKind>,
    pub groupName: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsSourcePatchRequest {
    pub name: Option<String>,
    pub groupName: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsOpmlImportRequest {
    pub opmlXml: String,
    pub groupName: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsOpmlImportFailure {
    pub url: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsOpmlImportResponse {
    pub imported: u32,
    pub skipped: u32,
    pub failed: Vec<NewsOpmlImportFailure>,
    pub sources: Vec<NewsSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsOpmlExportResponse {
    pub opmlXml: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsPulseTarget {
    pub route: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessionId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub botId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminalId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approvalId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requestId: Option<String>,
    /// ACP 条目所属的供应商（`agy` / `dsh` / `codex`）；其他来源为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsPulseItem {
    pub id: String,
    pub source: NewsPulseSource,
    pub status: NewsPulseStatus,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projectName: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startedAt: Option<i64>,
    pub updatedAt: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settledOutcome: Option<String>,
    pub target: NewsPulseTarget,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsPulseCounts {
    pub waitingApproval: u32,
    pub running: u32,
    pub settled: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsPulseSnapshot {
    pub items: Vec<NewsPulseItem>,
    pub counts: NewsPulseCounts,
    pub updatedAt: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum NewsPulseStreamEvent {
    #[serde(rename_all = "camelCase")]
    Hello { streamId: String },
    #[serde(rename = "pulse.snapshot", rename_all = "camelCase")]
    PulseSnapshot { snapshot: NewsPulseSnapshot },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}
