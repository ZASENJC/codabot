use crate::{
    NewsChannel, NewsEdition, NewsItem, NewsRefreshError, NewsRefreshResponse, NewsSettings,
    NewsSource,
    db::{CloudSyncMetaPatch, NewsDb},
    error::NewsResult,
    nowMs,
    outbound::{FetchHeaders, FetchOutcome, NewsOutbound},
    rss::parseFeed,
};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

pub const defaultCloudBaseUrl: &str = "https://news.codabot.app";
const cloudSyncDebounceMs: i64 = 15_000;
const maxFeedSyncPages: usize = 3;

pub fn resolveCloudBaseUrl(settingsOverride: Option<&str>) -> String {
    if let Ok(envUrl) = std::env::var("CODA_NEWS_CLOUD_URL") {
        let trimmed = envUrl.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if let Some(overrideUrl) = settingsOverride {
        let trimmed = overrideUrl.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    defaultCloudBaseUrl.to_owned()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloudChannelsResponse {
    channels: Vec<NewsChannel>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloudEditionResponse {
    edition: Option<NewsEdition>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloudFeedResponse {
    items: Vec<NewsItem>,
    #[serde(default)]
    nextCursor: Option<String>,
}

#[derive(Debug, Default)]
pub struct CloudSyncReport {
    pub synced: bool,
    pub itemsUpdated: u32,
    pub offlineFallback: bool,
    pub warnings: Vec<NewsRefreshError>,
}

pub async fn syncCloud(
    db: &NewsDb,
    outbound: &NewsOutbound,
    cloudBaseUrl: &str,
    force: bool,
    cancel: &CancellationToken,
) -> NewsResult<CloudSyncReport> {
    let now = nowMs();
    let hasContent = db.hasCloudContent().await?;
    let lastSyncedAt = db.getSyncMetaInt("lastSyncedAt".to_owned()).await?;
    if !force
        && hasContent
        && let Some(last) = lastSyncedAt
        && now.saturating_sub(last) < cloudSyncDebounceMs
    {
        return Ok(CloudSyncReport {
            synced: false,
            itemsUpdated: 0,
            offlineFallback: false,
            warnings: Vec::new(),
        });
    }

    let mut report = CloudSyncReport::default();
    let mut channels = None;
    let mut edition = None;
    let mut feedItems = None;
    let mut metaPatch = CloudSyncMetaPatch::default();
    let mut anyReachable = false;

    let channelsEtag = db.getSyncMeta("channelsEtag".to_owned()).await?;
    match outbound
        .fetchCloud(
            cloudBaseUrl,
            "/v1/channels",
            FetchHeaders {
                accept: Some("application/json"),
                ifNoneMatch: channelsEtag.as_deref(),
                ifModifiedSince: None,
            },
            cancel,
        )
        .await
    {
        Ok(FetchOutcome::Ok { bytes, etag, .. }) => {
            anyReachable = true;
            if let Ok(parsed) = serde_json::from_slice::<CloudChannelsResponse>(&bytes) {
                channels = Some(parsed.channels);
                metaPatch.channelsEtag = etag;
            } else if let Ok(list) = serde_json::from_slice::<Vec<NewsChannel>>(&bytes) {
                channels = Some(list);
                metaPatch.channelsEtag = etag;
            }
        }
        Ok(FetchOutcome::NotModified) => {
            anyReachable = true;
        }
        Err(err) if err.status == 499 => return Err(err),
        Err(err) => {
            report.warnings.push(NewsRefreshError {
                sourceId: "cloud:channels".to_owned(),
                message: err.message,
            });
        }
    }

    let editionEtag = db.getSyncMeta("editionEtag".to_owned()).await?;
    match outbound
        .fetchCloud(
            cloudBaseUrl,
            "/v1/edition/latest",
            FetchHeaders {
                accept: Some("application/json"),
                ifNoneMatch: editionEtag.as_deref(),
                ifModifiedSince: None,
            },
            cancel,
        )
        .await
    {
        Ok(FetchOutcome::Ok { bytes, etag, .. }) => {
            anyReachable = true;
            if let Ok(parsed) = serde_json::from_slice::<CloudEditionResponse>(&bytes) {
                edition = parsed.edition;
                metaPatch.editionEtag = etag;
            } else if let Ok(ed) = serde_json::from_slice::<NewsEdition>(&bytes) {
                edition = Some(ed);
                metaPatch.editionEtag = etag;
            }
        }
        Ok(FetchOutcome::NotModified) => {
            anyReachable = true;
        }
        Err(err) if err.status == 499 => return Err(err),
        Err(err) => {
            report.warnings.push(NewsRefreshError {
                sourceId: "cloud:edition".to_owned(),
                message: err.message,
            });
        }
    }

    let feedEtag = db.getSyncMeta("feedEtag".to_owned()).await?;
    match outbound
        .fetchCloud(
            cloudBaseUrl,
            "/v1/feed?limit=100",
            FetchHeaders {
                accept: Some("application/json"),
                ifNoneMatch: feedEtag.as_deref(),
                ifModifiedSince: None,
            },
            cancel,
        )
        .await
    {
        Ok(FetchOutcome::Ok { bytes, etag, .. }) => {
            anyReachable = true;
            if let Ok(parsed) = serde_json::from_slice::<CloudFeedResponse>(&bytes) {
                let mut collected = parsed.items;
                let mut nextCursor = parsed.nextCursor;
                let mut page = 1usize;
                let mut paginationComplete = true;
                while let Some(cursor) = nextCursor.take().filter(|c| !c.trim().is_empty()) {
                    if page >= maxFeedSyncPages {
                        break;
                    }
                    page += 1;
                    let encodedCursor: String = url::form_urlencoded::Serializer::new(String::new())
                        .append_pair("limit", "100")
                        .append_pair("cursor", cursor.trim())
                        .finish();
                    let nextPath = format!("/v1/feed?{encodedCursor}");
                    match outbound
                        .fetchCloud(
                            cloudBaseUrl,
                            &nextPath,
                            FetchHeaders {
                                accept: Some("application/json"),
                                ifNoneMatch: None,
                                ifModifiedSince: None,
                            },
                            cancel,
                        )
                        .await
                    {
                        Ok(FetchOutcome::Ok { bytes: nextBytes, .. }) => {
                            if let Ok(nextParsed) = serde_json::from_slice::<CloudFeedResponse>(&nextBytes) {
                                collected.extend(nextParsed.items);
                                nextCursor = nextParsed.nextCursor;
                            } else {
                                paginationComplete = false;
                                report.warnings.push(NewsRefreshError {
                                    sourceId: "cloud:feed".to_owned(),
                                    message: format!("分页 {page} 响应解析失败"),
                                });
                                break;
                            }
                        }
                        Ok(FetchOutcome::NotModified) => {}
                        Err(err) if err.status == 499 => return Err(err),
                        Err(err) => {
                            paginationComplete = false;
                            report.warnings.push(NewsRefreshError {
                                sourceId: "cloud:feed".to_owned(),
                                message: err.message,
                            });
                            break;
                        }
                    }
                }
                feedItems = Some(collected);
                if paginationComplete {
                    metaPatch.feedEtag = etag;
                }
            } else if let Ok(list) = serde_json::from_slice::<Vec<NewsItem>>(&bytes) {
                feedItems = Some(list);
                metaPatch.feedEtag = etag;
            }
        }
        Ok(FetchOutcome::NotModified) => {
            anyReachable = true;
        }
        Err(err) if err.status == 499 => return Err(err),
        Err(err) => {
            report.warnings.push(NewsRefreshError {
                sourceId: "cloud:feed".to_owned(),
                message: err.message,
            });
        }
    }

    if anyReachable {
        metaPatch.lastSyncedAt = Some(nowMs());
        let updated = db
            .applyCloudSync(channels, edition, feedItems, metaPatch)
            .await?;
        report.synced = true;
        report.itemsUpdated = updated;
        report.offlineFallback = false;
    } else {
        report.synced = false;
        report.offlineFallback = true;
    }

    Ok(report)
}

pub async fn refreshSource(
    db: &NewsDb,
    outbound: &NewsOutbound,
    source: &NewsSource,
    cancel: &CancellationToken,
) -> NewsResult<u32> {
    match outbound
        .fetchPublic(
            &source.url,
            FetchHeaders {
                accept: Some("application/rss+xml, application/atom+xml, application/feed+json, application/xml, text/xml;q=0.9, */*;q=0.5"),
                ifNoneMatch: source.etag.as_deref(),
                ifModifiedSince: source.lastModified.as_deref(),
            },
            cancel,
        )
        .await
    {
        Ok(FetchOutcome::NotModified) => {
            db.markSourceNotModified(source.id.clone()).await?;
            Ok(0)
        }
        Ok(FetchOutcome::Ok {
            bytes,
            contentType,
            etag,
            lastModified,
            ..
        }) => {
            let parsed = parseFeed(&bytes, contentType.as_deref(), &source.url, &source.id, &source.name)?;
            let added = db
                .upsertLocalItems(
                    source.id.clone(),
                    Some(parsed.kind),
                    etag,
                    lastModified,
                    parsed.items,
                )
                .await?;
            Ok(added)
        }
        Err(err) => {
            let _ = db
                .markSourceError(source.id.clone(), err.message.clone())
                .await;
            Err(err)
        }
    }
}

pub async fn refreshAll(
    db: &NewsDb,
    outbound: &NewsOutbound,
    settings: &NewsSettings,
    scope: &str,
    sourceId: Option<&str>,
    force: bool,
    cancel: &CancellationToken,
) -> NewsResult<NewsRefreshResponse> {
    let mut cloudSynced = false;
    let mut cloudItemsUpdated = 0u32;
    let mut localSourcesRefreshed = 0u32;
    let mut localItemsAdded = 0u32;
    let mut errors = Vec::new();

    if matches!(scope, "all" | "cloud") && settings.useOfficialFeed {
        let baseUrl = resolveCloudBaseUrl(settings.cloudBaseUrl.as_deref());
        let cloud = syncCloud(db, outbound, &baseUrl, force, cancel).await?;
        cloudSynced = cloud.synced;
        cloudItemsUpdated = cloud.itemsUpdated;
        errors.extend(cloud.warnings);
    }

    if matches!(scope, "all" | "local") {
        let (_, sources) = db.listSources(settings.disabledChannels.clone()).await?;
        for src in sources {
            if let Some(targetId) = sourceId {
                if src.id != targetId {
                    continue;
                }
            } else if !src.enabled {
                continue;
            }
            if cancel.is_cancelled() {
                break;
            }
            localSourcesRefreshed = localSourcesRefreshed.saturating_add(1);
            match refreshSource(db, outbound, &src, cancel).await {
                Ok(added) => {
                    localItemsAdded = localItemsAdded.saturating_add(added);
                }
                Err(err) if err.status == 499 => return Err(err),
                Err(err) => {
                    errors.push(NewsRefreshError {
                        sourceId: src.id,
                        message: err.message,
                    });
                }
            }
        }
    }

    Ok(NewsRefreshResponse {
        cloudSynced,
        cloudItemsUpdated,
        localSourcesRefreshed,
        localItemsAdded,
        errors,
        cooldownRemainingMs: None,
        refreshedAt: nowMs(),
    })
}
