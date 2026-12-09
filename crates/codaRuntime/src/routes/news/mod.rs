#![allow(non_snake_case, non_upper_case_globals)]

mod modelBridge;
mod pulse;
mod sources;

use super::{Caller, Control, Fail, Out, guard, queryMap, unavailable};
use crate::turn::TurnError;
use axum::{
    body::{Body, to_bytes},
    http::{Method, StatusCode, header, request::Parts},
};
use bytes::Bytes;
use coda_news::{
    NewsCommentaryEvent, NewsCommentaryKind, NewsCommentaryRequest, NewsEditionSlot,
    NewsEditionsLatestResponse, NewsFeedQuery, NewsItemOrigin, NewsOutbound, NewsReadStateRequest,
    NewsRefreshRequest, NewsRefreshResponse, NewsRememberRequest, NewsRememberResponse,
    NewsSettings, NewsTone,
    cloudSync::{refreshAll, resolveCloudBaseUrl, syncCloud},
    companion::{NewsChatRequest, NewsModelClient, NewsStreamDelta, buildCompanionPrompts, buildOfflineFallback},
    error::NewsError,
    isNewsRoutePath, nowMs,
    outbound::{FetchHeaders, FetchOutcome},
    reader::{buildCuratedFallbackArticle, extractCleanArticle, isDirectFetchDisallowedHost},
};
use serde::de::DeserializeOwned;
use serde_json::json;
use std::{sync::Arc, time::{Duration, Instant}};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::Url;

const maxBodyBytes: usize = 256 * 1024;
const refreshCooldown: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Bootstrap,
    EditionsLatest,
    EditionGet,
    Feed,
    Refresh,
    ItemArticle,
    ItemReadState,
    ItemCommentary,
    ItemRemember,
    SourcesList,
    SourceCreate,
    SourceUpdate,
    SourceDelete,
    SourcesOpmlImport,
    SourcesOpmlExport,
    Pulse,
    PulseStream,
}

fn validLookupSegment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    !seg.is_empty()
        && !seg.contains('/')
        && !seg.contains('\\')
        && !lower.contains("%2f")
        && !lower.contains("%2e")
        && !lower.contains("%5c")
        && seg != "."
        && seg != ".."
}

impl Op {
    /// `path` 已由 `Route::lookup` 去掉末尾斜杠并转为小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        if !isNewsRoutePath(path) {
            return None;
        }
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let patch = *method == Method::PATCH;
        let delete = *method == Method::DELETE;

        match path {
            "/api/news/bootstrap" if get => return Some(Self::Bootstrap),
            "/api/news/editions/latest" if get => return Some(Self::EditionsLatest),
            "/api/news/feed" if get => return Some(Self::Feed),
            "/api/news/refresh" if post => return Some(Self::Refresh),
            "/api/news/sources" if get => return Some(Self::SourcesList),
            "/api/news/sources" if post => return Some(Self::SourceCreate),
            "/api/news/sources/opml/import" if post => return Some(Self::SourcesOpmlImport),
            "/api/news/sources/opml/export" if get => return Some(Self::SourcesOpmlExport),
            "/api/news/pulse" if get => return Some(Self::Pulse),
            "/api/news/pulse/stream" if get => return Some(Self::PulseStream),
            _ => {}
        }

        if let Some(rest) = path.strip_prefix("/api/news/editions/")
            && validLookupSegment(rest)
            && get
        {
            return Some(Self::EditionGet);
        }
        if let Some(rest) = path.strip_prefix("/api/news/items/") {
            if let Some(id) = rest.strip_suffix("/article")
                && validLookupSegment(id)
                && get
            {
                return Some(Self::ItemArticle);
            }
            if let Some(id) = rest.strip_suffix("/readstate")
                && validLookupSegment(id)
                && post
            {
                return Some(Self::ItemReadState);
            }
            if let Some(id) = rest.strip_suffix("/commentary")
                && validLookupSegment(id)
                && post
            {
                return Some(Self::ItemCommentary);
            }
            if let Some(id) = rest.strip_suffix("/remember")
                && validLookupSegment(id)
                && post
            {
                return Some(Self::ItemRemember);
            }
        }
        if let Some(rest) = path.strip_prefix("/api/news/sources/")
            && validLookupSegment(rest)
            && rest != "opml"
        {
            if patch {
                return Some(Self::SourceUpdate);
            }
            if delete {
                return Some(Self::SourceDelete);
            }
        }
        None
    }

    pub(super) fn noStore(self) -> bool {
        !matches!(self, Self::ItemCommentary | Self::PulseStream)
    }
}

pub(super) fn mapNewsErr(err: NewsError) -> Fail {
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: err.message,
        code: Some(err.code.to_owned()),
    }
    .into()
}

pub(super) async fn readNewsSettings(control: &Control) -> NewsSettings {
    let store = control.settings.clone();
    tokio::task::spawn_blocking(move || {
        let Ok(root) = store.read() else {
            return NewsSettings::default();
        };
        let Some(newsVal) = root.get("settings").and_then(|s| s.get("news")) else {
            return NewsSettings::default();
        };
        let Some(obj) = newsVal.as_object() else {
            return NewsSettings::default();
        };
        NewsSettings {
            enabled: obj.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
            useOfficialFeed: obj
                .get("useOfficialFeed")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            disabledChannels: obj
                .get("disabledChannels")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|e| e.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            defaultTone: obj
                .get("defaultTone")
                .and_then(|v| v.as_str())
                .and_then(NewsTone::parse)
                .unwrap_or(NewsTone::Gossip),
            cloudBaseUrl: obj
                .get("cloudBaseUrl")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        }
    })
    .await
    .unwrap_or_default()
}

pub(super) async fn parseBoundedJson<T: DeserializeOwned>(
    parts: &Parts,
    body: Body,
    limit: usize,
) -> Result<T, Fail> {
    let contentType = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        });
    let length = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if length.is_some_and(|n| n > limit as u64) {
        return Err(TurnError {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            message: "请求正文过大".into(),
            code: Some("PAYLOAD_TOO_LARGE".into()),
        }
        .into());
    }
    let bytes = to_bytes(body, limit).await.map_err(|err| -> Fail {
        if std::error::Error::source(&err)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            TurnError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: "请求正文过大".into(),
                code: Some("PAYLOAD_TOO_LARGE".into()),
            }
            .into()
        } else {
            TurnError::bad("读取请求正文失败").into()
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return serde_json::from_slice(b"{}").map_err(|_| TurnError::bad("参数错误").into());
    }
    if !contentType {
        return Err(TurnError::bad("请求 Content-Type 必须为 application/json").into());
    }
    serde_json::from_slice::<T>(&bytes).map_err(|_| TurnError::bad("参数错误").into())
}

async fn parseOptionalJson<T: DeserializeOwned + Default>(
    parts: &Parts,
    body: Body,
    limit: usize,
) -> Result<T, Fail> {
    let length = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if length.is_some_and(|n| n > limit as u64) {
        return Err(TurnError {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            message: "请求正文过大".into(),
            code: Some("PAYLOAD_TOO_LARGE".into()),
        }
        .into());
    }
    let bytes = to_bytes(body, limit).await.map_err(|err| -> Fail {
        if std::error::Error::source(&err)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            TurnError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: "请求正文过大".into(),
                code: Some("PAYLOAD_TOO_LARGE".into()),
            }
            .into()
        } else {
            TurnError::bad("读取请求正文失败").into()
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    serde_json::from_slice::<T>(&bytes).map_err(|_| TurnError::bad("参数错误").into())
}

fn extractSegmentId(rawPath: &str, prefix: &str, suffix: Option<&str>) -> Result<String, Fail> {
    let trimmed = rawPath.strip_suffix('/').unwrap_or(rawPath);
    let rest = trimmed
        .get(prefix.len()..)
        .filter(|_| trimmed.len() > prefix.len() && trimmed[..prefix.len()].eq_ignore_ascii_case(prefix))
        .ok_or_else(|| TurnError::bad("路由参数缺失"))?;
    let idRaw = match suffix {
        Some(suf) => {
            let Some(splitAt) = rest.len().checked_sub(suf.len()).filter(|&n| n > 0) else {
                return Err(TurnError::bad("路由参数缺失").into());
            };
            let Some(tail) = rest.get(splitAt..) else {
                return Err(TurnError::bad("路由参数缺失").into());
            };
            if !tail.eq_ignore_ascii_case(suf) {
                return Err(TurnError::bad("路由参数缺失").into());
            }
            rest.get(..splitAt)
                .ok_or_else(|| TurnError::bad("路由参数缺失"))?
        }
        None => rest,
    };
    let lower = idRaw.to_ascii_lowercase();
    if idRaw.is_empty()
        || idRaw.contains('/')
        || idRaw.contains('\\')
        || idRaw.contains("..")
        || lower.contains("%2f")
        || lower.contains("%2e")
        || lower.contains("%5c")
        || idRaw.len() > 256
    {
        return Err(TurnError::bad("无效的资源 ID").into());
    }
    Ok(idRaw.to_owned())
}

fn parseBoolQuery(val: Option<&serde_json::Value>) -> Option<bool> {
    val.and_then(|v| v.as_str()).and_then(|s| match s.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    })
}

pub(super) async fn handle(
    op: Op,
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    if control.desktopHost.isMobile() {
        return Err(TurnError::forbidden("移动端暂未开放本机资讯模块").into());
    }

    match op {
        Op::Bootstrap => handleBootstrap(control, caller).await,
        Op::EditionsLatest => handleEditionsLatest(control, parts).await,
        Op::EditionGet => {
            let id = extractSegmentId(parts.uri.path(), "/api/news/editions/", None)?;
            let db = control.newsDb().await?;
            let edition = db.getEdition(id).await.map_err(mapNewsErr)?;
            Ok(Out::Data(
                serde_json::to_value(edition).unwrap_or_else(|_| json!({})),
            ))
        }
        Op::Feed => handleFeed(control, parts).await,
        Op::Refresh => handleRefresh(control, parts, body).await,
        Op::ItemArticle => {
            let id = extractSegmentId(parts.uri.path(), "/api/news/items/", Some("/article"))?;
            handleItemArticle(control, id, parts).await
        }
        Op::ItemReadState => {
            let id = extractSegmentId(parts.uri.path(), "/api/news/items/", Some("/readState"))?;
            let input: NewsReadStateRequest = parseBoundedJson(parts, body, maxBodyBytes).await?;
            let db = control.newsDb().await?;
            let res = db.updateReadState(id, input).await.map_err(mapNewsErr)?;
            Ok(Out::Data(serde_json::to_value(res).unwrap_or_else(|_| json!({}))))
        }
        Op::ItemCommentary => {
            let id = extractSegmentId(parts.uri.path(), "/api/news/items/", Some("/commentary"))?;
            handleItemCommentary(control, caller, id, parts, body).await
        }
        Op::ItemRemember => {
            let id = extractSegmentId(parts.uri.path(), "/api/news/items/", Some("/remember"))?;
            handleItemRemember(control, caller, id, parts, body).await
        }
        Op::SourcesList => sources::listSources(control).await,
        Op::SourceCreate => sources::createSource(control, caller, parts, body).await,
        Op::SourceUpdate => {
            let id = extractSegmentId(parts.uri.path(), "/api/news/sources/", None)?;
            sources::patchSource(control, caller, id, parts, body).await
        }
        Op::SourceDelete => {
            let id = extractSegmentId(parts.uri.path(), "/api/news/sources/", None)?;
            sources::deleteSource(control, caller, id).await
        }
        Op::SourcesOpmlImport => sources::importOpml(control, caller, parts, body).await,
        Op::SourcesOpmlExport => sources::exportOpmlSources(control, caller).await,
        Op::Pulse => pulse::getPulse(control, caller).await,
        Op::PulseStream => pulse::streamPulse(control, caller).await,
    }
}

async fn handleBootstrap(control: &Control, caller: &Caller) -> Result<Out, Fail> {
    let settings = readNewsSettings(control).await;
    let db = control.newsDb().await?;
    let hasContent = db.hasCloudContent().await.unwrap_or(false);
    if !hasContent
        && settings.useOfficialFeed
        && let Ok(outbound) = control.newsOutbound()
    {
        let baseUrl = resolveCloudBaseUrl(settings.cloudBaseUrl.as_deref());
        let cancel = CancellationToken::new();
        let _ = syncCloud(&db, &outbound, &baseUrl, false, &cancel).await;
    }
    let mut boot = db.bootstrap(settings).await.map_err(mapNewsErr)?;
    // 订阅源地址可能带私有令牌，`/api/news/sources` 对接力与配对设备一律拒绝，这里同样只给本机返回。
    if !matches!(caller.source, crate::dispatch::RequestSource::Local) {
        boot.sources.clear();
    }
    Ok(Out::Data(
        serde_json::to_value(boot).unwrap_or_else(|_| json!({})),
    ))
}

async fn handleEditionsLatest(control: &Control, parts: &Parts) -> Result<Out, Fail> {
    let query = queryMap(parts);
    let slot = match query.get("slot").and_then(|v| v.as_str()) {
        Some(raw) => Some(NewsEditionSlot::parse(raw).ok_or_else(|| {
            mapNewsErr(NewsError::invalidQuery("slot 参数仅支持 am 或 pm"))
        })?),
        None => None,
    };
    let settings = readNewsSettings(control).await;
    let db = control.newsDb().await?;
    let (edition, history, offlineFallback) =
        db.latestEdition(slot, &settings).await.map_err(mapNewsErr)?;
    Ok(Out::Data(
        serde_json::to_value(NewsEditionsLatestResponse {
            edition,
            history,
            offlineFallback,
        })
        .unwrap_or_else(|_| json!({})),
    ))
}

async fn handleFeed(control: &Control, parts: &Parts) -> Result<Out, Fail> {
    let map = queryMap(parts);
    let limit = match map.get("limit").and_then(|v| v.as_str()) {
        Some(raw) => {
            let parsed = raw
                .trim()
                .parse::<usize>()
                .map_err(|_| mapNewsErr(NewsError::invalidQuery("limit 参数无效")))?;
            Some(parsed.clamp(1, 100))
        }
        None => None,
    };
    let sort = match map.get("sort").and_then(|v| v.as_str()) {
        Some(raw) => {
            let trimmed = raw.trim();
            if !matches!(trimmed, "hot" | "latest") {
                return Err(mapNewsErr(NewsError::invalidQuery("sort 参数仅支持 hot 或 latest")));
            }
            Some(trimmed.to_owned())
        }
        None => None,
    };

    let query = NewsFeedQuery {
        channel: map
            .get("channel")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        sourceId: map
            .get("sourceId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        q: map
            .get("q")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        sort,
        unreadOnly: parseBoolQuery(map.get("unreadOnly")),
        bookmarkedOnly: parseBoolQuery(map.get("bookmarkedOnly")),
        readLaterOnly: parseBoolQuery(map.get("readLaterOnly")),
        cursor: map
            .get("cursor")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        limit,
    };
    let settings = readNewsSettings(control).await;
    let db = control.newsDb().await?;
    let res = db.queryFeed(query, settings).await.map_err(mapNewsErr)?;
    Ok(Out::Data(serde_json::to_value(res).unwrap_or_else(|_| json!({}))))
}

async fn handleRefresh(control: &Control, parts: &Parts, body: Body) -> Result<Out, Fail> {
    let input: NewsRefreshRequest = parseOptionalJson(parts, body, maxBodyBytes).await?;
    let force = input.force.unwrap_or(false);
    let scope = input.scope.as_deref().unwrap_or("all");
    if !matches!(scope, "all" | "cloud" | "local") {
        return Err(mapNewsErr(NewsError::bad("scope 参数无效")));
    }

    {
        let mut gate = control.newsRefreshGate.lock().await;
        if !force
            && let Some(last) = *gate
            && last.elapsed() < refreshCooldown
        {
            let remaining = refreshCooldown.saturating_sub(last.elapsed());
            let cooldownRemainingMs = i64::try_from(remaining.as_millis()).unwrap_or(0);
            return Ok(Out::Data(
                serde_json::to_value(NewsRefreshResponse {
                    cloudSynced: false,
                    cloudItemsUpdated: 0,
                    localSourcesRefreshed: 0,
                    localItemsAdded: 0,
                    errors: Vec::new(),
                    cooldownRemainingMs: Some(cooldownRemainingMs),
                    refreshedAt: nowMs(),
                })
                .unwrap_or_else(|_| json!({})),
            ));
        }
        *gate = Some(Instant::now());
    }

    let settings = readNewsSettings(control).await;
    let db = control.newsDb().await?;
    let outbound = control.newsOutbound()?;
    let cancel = CancellationToken::new();
    let res = refreshAll(
        &db,
        &outbound,
        &settings,
        scope,
        input.sourceId.as_deref(),
        force,
        &cancel,
    )
    .await
    .map_err(mapNewsErr)?;
    Ok(Out::Data(serde_json::to_value(res).unwrap_or_else(|_| json!({}))))
}

async fn handleItemArticle(control: &Control, itemId: String, parts: &Parts) -> Result<Out, Fail> {
    let query = queryMap(parts);
    let forceRefresh = parseBoolQuery(query.get("refresh")).unwrap_or(false);
    let db = control.newsDb().await?;
    let item = db.getItem(itemId.clone()).await.map_err(mapNewsErr)?;

    if !forceRefresh
        && let Some(cached) = db.getArticleCache(itemId.clone()).await.map_err(mapNewsErr)?
    {
        return Ok(Out::Data(
            serde_json::to_value(cached).unwrap_or_else(|_| json!({})),
        ));
    }

    let targetUrl = Url::parse(&item.url).map_err(|_| mapNewsErr(NewsError::invalidUrl("条目链接无效")))?;
    let outbound: Arc<NewsOutbound> = control.newsOutbound()?;
    let cancel = CancellationToken::new();
    let fallbackSummary = match (
        item.oneLiner.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        item.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(one), Some(sum)) if !sum.contains(one) => Some(format!("{one}\n\n{sum}")),
        (Some(one), _) => Some(one.to_owned()),
        (None, Some(sum)) => Some(sum.to_owned()),
        (None, None) => None,
    };
    let article = if item.origin == NewsItemOrigin::CuratedX
        || isDirectFetchDisallowedHost(targetUrl.host_str())
    {
        buildCuratedFallbackArticle(
            &item.id,
            &item.url,
            "X 平台原帖需登录后查看，遵循 N-D5 合规边界客户端不直连抓取；已展示云端精选导语，可点击下方在浏览器中打开原帖",
            Some(item.zhTitle.as_deref().unwrap_or(&item.originalTitle)),
            fallbackSummary.as_deref(),
        )
    } else if targetUrl.scheme() != "https" {
        extractCleanArticle(
            &item.id,
            b"",
            None,
            &item.url,
            Some(item.zhTitle.as_deref().unwrap_or(&item.originalTitle)),
            fallbackSummary.as_deref(),
        )
    } else {
        match outbound
            .fetchPublic(
                &item.url,
                FetchHeaders {
                    accept: Some("text/html, application/xhtml+xml, text/plain;q=0.8"),
                    ifNoneMatch: None,
                    ifModifiedSince: None,
                },
                &cancel,
            )
            .await
        {
            Ok(FetchOutcome::Ok {
                bytes,
                contentType,
                finalUrl,
                ..
            }) => extractCleanArticle(
                &item.id,
                &bytes,
                contentType.as_deref(),
                &finalUrl,
                Some(item.zhTitle.as_deref().unwrap_or(&item.originalTitle)),
                item.summary.as_deref().or(item.oneLiner.as_deref()),
            ),
            Ok(FetchOutcome::NotModified) => extractCleanArticle(
                &item.id,
                b"",
                None,
                &item.url,
                Some(item.zhTitle.as_deref().unwrap_or(&item.originalTitle)),
                item.summary.as_deref().or(item.oneLiner.as_deref()),
            ),
            Err(err) if matches!(err.code, "SSRF_BLOCKED" | "INVALID_URL" | "UPSTREAM_REDIRECT_REJECTED" | "UPSTREAM_RESPONSE_TOO_LARGE" | "CANCELLED") => {
                return Err(mapNewsErr(err));
            }
            Err(_) => extractCleanArticle(
                &item.id,
                b"",
                None,
                &item.url,
                Some(item.zhTitle.as_deref().unwrap_or(&item.originalTitle)),
                item.summary.as_deref().or(item.oneLiner.as_deref()),
            ),
        }
    };

    let _ = db.putArticleCache(article.clone()).await;
    Ok(Out::Data(
        serde_json::to_value(article).unwrap_or_else(|_| json!({})),
    ))
}

async fn handleItemCommentary(
    control: &Arc<Control>,
    caller: &Caller,
    itemId: String,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    let input: NewsCommentaryRequest = parseBoundedJson(parts, body, maxBodyBytes).await?;
    let settings = readNewsSettings(control).await;
    let tone = match input.kind {
        NewsCommentaryKind::Commentary => Some(input.tone.unwrap_or(settings.defaultTone)),
        NewsCommentaryKind::Bilingual | NewsCommentaryKind::Translate => None,
    };

    let db = control.newsDb().await?;
    let item = db.getItem(itemId.clone()).await.map_err(mapNewsErr)?;
    let cachedArticle = db.getArticleCache(itemId.clone()).await.map_err(mapNewsErr)?;
    let articleMarkdown = cachedArticle
        .as_ref()
        .and_then(|a| a.cleanMarkdown.clone());

    let forceRefresh = input.forceRefresh.unwrap_or(false);
    if !forceRefresh
        && let Some((cachedModelId, cachedContent)) = db
            .getAiCache(itemId.clone(), input.kind, tone)
            .await
            .map_err(mapNewsErr)?
    {
        let (tx, rx) = mpsc::unbounded_channel::<Bytes>();
        let cancel = CancellationToken::new();
        modelBridge::sendNdjsonEvent(
            &tx,
            &NewsCommentaryEvent::Start {
                itemId: itemId.clone(),
                kind: input.kind,
                tone,
                cached: true,
                modelId: Some(cachedModelId.clone()),
            },
        );
        modelBridge::sendNdjsonEvent(
            &tx,
            &NewsCommentaryEvent::Delta {
                delta: cachedContent.clone(),
            },
        );
        modelBridge::sendNdjsonEvent(
            &tx,
            &NewsCommentaryEvent::Done {
                itemId,
                kind: input.kind,
                tone,
                content: cachedContent,
                cached: true,
                modelId: Some(cachedModelId),
            },
        );
        return Ok(Out::Raw(modelBridge::ndjsonResponse(rx, cancel)));
    }

    let modelIdOpt = input
        .modelId
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let (tx, rx) = mpsc::unbounded_channel::<Bytes>();
    let cancel = CancellationToken::new();

    if modelIdOpt.is_none() || control.model.is_none() {
        let fallbackText = buildOfflineFallback(
            &item,
            articleMarkdown.as_deref(),
            input.kind,
            tone,
        );
        modelBridge::sendNdjsonEvent(
            &tx,
            &NewsCommentaryEvent::Start {
                itemId: itemId.clone(),
                kind: input.kind,
                tone,
                cached: false,
                modelId: None,
            },
        );
        modelBridge::sendNdjsonEvent(
            &tx,
            &NewsCommentaryEvent::Delta {
                delta: fallbackText.clone(),
            },
        );
        modelBridge::sendNdjsonEvent(
            &tx,
            &NewsCommentaryEvent::Done {
                itemId,
                kind: input.kind,
                tone,
                content: fallbackText,
                cached: false,
                modelId: None,
            },
        );
        return Ok(Out::Raw(modelBridge::ndjsonResponse(rx, cancel)));
    }

    let modelId = modelIdOpt.expect("checked Some");
    let customProviderId = input
        .customProviderId
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let authority = control.model.clone().ok_or_else(unavailable)?;
    let client = modelBridge::AuthorityNewsModelClient::new(
        authority,
        caller.allowLocalCustom(),
        modelBridge::relayIdentityFromSource(&caller.source),
    );
    let (systemPrompt, userPrompt) = buildCompanionPrompts(
        &item,
        articleMarkdown.as_deref(),
        input.kind,
        tone,
    );

    let txClone = tx.clone();
    let cancelClone = cancel.clone();
    let dbClone = db.clone();
    let kind = input.kind;
    tokio::spawn(async move {
        modelBridge::sendNdjsonEvent(
            &txClone,
            &NewsCommentaryEvent::Start {
                itemId: itemId.clone(),
                kind,
                tone,
                cached: false,
                modelId: Some(modelId.clone()),
            },
        );
        let deltaTx = txClone.clone();
        let onDelta = Arc::new(move |delta: NewsStreamDelta| match delta {
            NewsStreamDelta::Text(chunk) => {
                modelBridge::sendNdjsonEvent(&deltaTx, &NewsCommentaryEvent::Delta { delta: chunk });
            }
        });
        let req = NewsChatRequest {
            modelId: &modelId,
            customProviderId: customProviderId.as_deref(),
            systemPrompt: &systemPrompt,
            userPrompt: &userPrompt,
            onDelta,
            cancel: &cancelClone,
        };
        match client.complete(req).await {
            Ok(resp) => {
                if !cancelClone.is_cancelled() && !resp.text.trim().is_empty() {
                    let _ = dbClone
                        .putAiCache(
                            itemId.clone(),
                            kind,
                            tone,
                            resp.modelId.clone(),
                            resp.text.clone(),
                        )
                        .await;
                }
                modelBridge::sendNdjsonEvent(
                    &txClone,
                    &NewsCommentaryEvent::Done {
                        itemId,
                        kind,
                        tone,
                        content: resp.text,
                        cached: false,
                        modelId: Some(resp.modelId),
                    },
                );
            }
            Err(err) => {
                modelBridge::sendNdjsonEvent(
                    &txClone,
                    &NewsCommentaryEvent::Error {
                        message: err.message,
                        code: Some(err.code.to_owned()),
                    },
                );
            }
        }
    });

    Ok(Out::Raw(modelBridge::ndjsonResponse(rx, cancel)))
}

async fn handleItemRemember(
    control: &Control,
    caller: &Caller,
    itemId: String,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端访问该接口。")?;
    let input: NewsRememberRequest = parseOptionalJson(parts, body, maxBodyBytes).await?;
    let db = control.newsDb().await?;
    let item = db.getItem(itemId).await.map_err(mapNewsErr)?;

    let title = item.zhTitle.as_deref().unwrap_or(&item.originalTitle);
    let excerpt = input
        .excerpt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let note = input
        .note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let rawContent = match (excerpt, note) {
        (Some(ex), Some(n)) => format!("【{title}】{n} —— 摘录：{ex}"),
        (Some(ex), None) => format!("【{title}】{ex}"),
        (None, Some(n)) => format!("【{title}】{n}"),
        (None, None) => {
            let summary = item
                .oneLiner
                .as_deref()
                .or(item.summary.as_deref())
                .unwrap_or("");
            if summary.is_empty() {
                format!("关注资讯：{title}（来源：{}）", item.sourceName)
            } else {
                format!("【{title}】{summary}")
            }
        }
    };

    // 超过 500 UTF-16 码元时安全截断，或若用户显式输入超长摘录则返回 413 MEMORY_TOO_LONG。
    let content = if rawContent.encode_utf16().count() > 500 {
        if excerpt.is_some_and(|e| e.encode_utf16().count() > 480)
            || note.is_some_and(|n| n.encode_utf16().count() > 480)
        {
            return Err(Fail {
                error: TurnError {
                    status: StatusCode::PAYLOAD_TOO_LARGE,
                    message: "摘录或笔记过长，每条记忆最多 500 字".into(),
                    code: Some("MEMORY_TOO_LONG".into()),
                },
                data: None,
            });
        }
        let mut clipped = String::new();
        let mut units = 0usize;
        for ch in rawContent.chars() {
            let len = ch.len_utf16();
            if units + len > 499 {
                clipped.push('…');
                break;
            }
            clipped.push(ch);
            units += len;
        }
        clipped
    } else {
        rawContent
    };

    let memory = control.memory.clone();
    let sourceUrl = item.url.clone();
    let why = Some(format!("Coda News（{}）", item.sourceName));
    let entry = tokio::task::spawn_blocking(move || {
        memory.addNewsMemory(&content, Some(&sourceUrl), why.as_deref(), false)
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(|err| -> Fail {
        let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
        let code = match err.status {
            403 => "MEMORY_DISABLED",
            413 => "MEMORY_TOO_LONG",
            _ => "DB_UNAVAILABLE",
        };
        TurnError {
            status,
            message: err.message,
            code: Some(code.to_owned()),
        }
        .into()
    })?;

    if let Some(ref model) = control.model {
        model.spawnIndexMemories(control.memory.clone(), caller.allowLocalCustom());
    }

    Ok(Out::Data(
        serde_json::to_value(NewsRememberResponse {
            memoryId: entry.id,
            content: entry.content,
            created: entry.hitCount == 0,
        })
        .unwrap_or_else(|_| json!({})),
    ))
}
