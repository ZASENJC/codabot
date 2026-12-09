use super::{Control, Fail, Out, mapNewsErr, parseBoundedJson, readNewsSettings};
use crate::routes::{Caller, guard};
use axum::body::Body;
use coda_news::{
    NewsOpmlExportResponse, NewsOpmlImportFailure, NewsOpmlImportRequest, NewsOpmlImportResponse,
    NewsSourceCreateRequest, NewsSourcePatchRequest, NewsSourcesResponse,
    db::NewLocalSource,
    outbound::{FetchHeaders, FetchOutcome},
    rss::{exportOpml, parseFeed, parseOpml},
};
use futures_util::stream::{self, StreamExt};
use serde_json::json;
use std::collections::HashSet;
use tokio_util::sync::CancellationToken;
use url::Url;

const maxSourceBodyBytes: usize = 64 * 1024;
const maxOpmlBodyBytes: usize = 2 * 1024 * 1024 + 64 * 1024;

pub(super) async fn listSources(control: &Control) -> Result<Out, Fail> {
    let settings = readNewsSettings(control).await;
    let db = control.newsDb().await?;
    let (channels, sources) = db
        .listSources(settings.disabledChannels)
        .await
        .map_err(mapNewsErr)?;
    Ok(Out::Data(
        serde_json::to_value(NewsSourcesResponse { channels, sources })
            .unwrap_or_else(|_| json!({ "channels": [], "sources": [] })),
    ))
}

pub(super) async fn createSource(
    control: &Control,
    caller: &Caller,
    parts: &axum::http::request::Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端访问该接口。")?;
    let input: NewsSourceCreateRequest = parseBoundedJson(parts, body, maxSourceBodyBytes).await?;
    let rawUrl = input.url.trim();
    let parsed = Url::parse(rawUrl).map_err(|_| Fail {
        error: crate::turn::TurnError {
            status: axum::http::StatusCode::BAD_REQUEST,
            message: "订阅源地址格式无效".into(),
            code: Some("INVALID_URL".into()),
        },
        data: None,
    })?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(Fail {
            error: crate::turn::TurnError {
                status: axum::http::StatusCode::BAD_REQUEST,
                message: "自定义订阅源仅支持不含凭据的 https:// 地址".into(),
                code: Some("INVALID_URL".into()),
            },
            data: None,
        });
    }
    let normalizedUrl = parsed.to_string();
    let db = control.newsDb().await?;
    if db
        .findSourceByUrl(normalizedUrl.clone())
        .await
        .map_err(mapNewsErr)?
        .is_some()
    {
        return Err(Fail {
            error: crate::turn::TurnError {
                status: axum::http::StatusCode::CONFLICT,
                message: "该订阅源地址已存在".into(),
                code: Some("SOURCE_EXISTS".into()),
            },
            data: None,
        });
    }

    let outbound = control.newsOutbound()?;
    let cancel = CancellationToken::new();
    let outcome = outbound
        .fetchPublic(
            &normalizedUrl,
            FetchHeaders {
                accept: Some("application/rss+xml, application/atom+xml, application/feed+json, application/xml, text/xml;q=0.9, */*;q=0.5"),
                ifNoneMatch: None,
                ifModifiedSince: None,
            },
            &cancel,
        )
        .await
        .map_err(mapNewsErr)?;

    let (bytes, contentType, etag, lastModified) = match outcome {
        FetchOutcome::Ok {
            bytes,
            contentType,
            etag,
            lastModified,
            ..
        } => (bytes, contentType, etag, lastModified),
        FetchOutcome::NotModified => {
            return Err(Fail {
                error: crate::turn::TurnError {
                    status: axum::http::StatusCode::BAD_REQUEST,
                    message: "订阅源未返回有效内容".into(),
                    code: Some("FEED_INVALID".into()),
                },
                data: None,
            });
        }
    };

    let fallbackTitle = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| parsed.host_str())
        .unwrap_or("RSS 订阅源");
    let preview = parseFeed(
        &bytes,
        contentType.as_deref(),
        &normalizedUrl,
        "preview",
        fallbackTitle,
    )
    .map_err(mapNewsErr)?;

    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| preview.title.clone());
    let groupName = input
        .groupName
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let kind = input.kind.unwrap_or(preview.kind);
    let created = db
        .createSource(NewLocalSource {
            name,
            url: normalizedUrl.clone(),
            kind,
            groupName,
            enabled: input.enabled.unwrap_or(true),
            etag: etag.clone(),
            lastModified: lastModified.clone(),
        })
        .await
        .map_err(mapNewsErr)?;

    let parsedFinal = parseFeed(
        &bytes,
        contentType.as_deref(),
        &normalizedUrl,
        &created.id,
        &created.name,
    )
    .map_err(mapNewsErr)?;
    let _ = db
        .upsertLocalItems(
            created.id.clone(),
            Some(parsedFinal.kind),
            etag,
            lastModified,
            parsedFinal.items,
        )
        .await
        .map_err(mapNewsErr)?;
    let updated = db.getSource(created.id).await.map_err(mapNewsErr)?;
    Ok(Out::Data(
        serde_json::to_value(updated).unwrap_or_else(|_| json!({})),
    ))
}

pub(super) async fn patchSource(
    control: &Control,
    caller: &Caller,
    sourceId: String,
    parts: &axum::http::request::Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端访问该接口。")?;
    let input: NewsSourcePatchRequest = parseBoundedJson(parts, body, maxSourceBodyBytes).await?;
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let groupName = input.groupName.as_deref().map(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    });
    let db = control.newsDb().await?;
    let updated = db
        .patchSource(sourceId, name, groupName, input.enabled)
        .await
        .map_err(mapNewsErr)?;
    Ok(Out::Data(
        serde_json::to_value(updated).unwrap_or_else(|_| json!({})),
    ))
}

pub(super) async fn deleteSource(
    control: &Control,
    caller: &Caller,
    sourceId: String,
) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端访问该接口。")?;
    let db = control.newsDb().await?;
    db.deleteSource(sourceId).await.map_err(mapNewsErr)?;
    Ok(Out::Data(json!({ "deleted": true })))
}

pub(super) async fn importOpml(
    control: &Control,
    caller: &Caller,
    parts: &axum::http::request::Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端访问该接口。")?;
    let input: NewsOpmlImportRequest = parseBoundedJson(parts, body, maxOpmlBodyBytes).await?;
    let outlines = parseOpml(&input.opmlXml).map_err(mapNewsErr)?;
    let db = control.newsDb().await?;
    let outbound = control.newsOutbound()?;
    let cancel = CancellationToken::new();

    let (_, existingSources) = db.listSources(Vec::new()).await.map_err(mapNewsErr)?;
    let existingUrls: HashSet<String> = existingSources.into_iter().map(|s| s.url).collect();

    let mut imported = 0u32;
    let mut skipped = 0u32;
    let mut failed = Vec::new();
    let defaultGroup = input
        .groupName
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut pending = Vec::new();
    for outline in outlines {
        if existingUrls.contains(&outline.feedUrl) {
            skipped = skipped.saturating_add(1);
        } else {
            pending.push(outline);
        }
    }

    let validated = stream::iter(pending)
        .map(|outline| {
            let outbound = outbound.clone();
            let cancel = cancel.clone();
            async move {
                let outcome = outbound
                    .fetchPublic(
                        &outline.feedUrl,
                        FetchHeaders {
                            accept: Some("application/rss+xml, application/atom+xml, application/feed+json, application/xml, text/xml;q=0.9, */*;q=0.5"),
                            ifNoneMatch: None,
                            ifModifiedSince: None,
                        },
                        &cancel,
                    )
                    .await;
                match outcome {
                    Ok(FetchOutcome::Ok {
                        bytes,
                        contentType,
                        etag,
                        lastModified,
                        ..
                    }) => match parseFeed(
                        &bytes,
                        contentType.as_deref(),
                        &outline.feedUrl,
                        "preview",
                        &outline.title,
                    ) {
                        Ok(preview) => {
                            Ok((outline, bytes, contentType, etag, lastModified, preview))
                        }
                        Err(err) => Err((outline.feedUrl, err.message)),
                    },
                    Ok(FetchOutcome::NotModified) => {
                        Err((outline.feedUrl, "订阅源未返回有效内容".to_owned()))
                    }
                    Err(err) => Err((outline.feedUrl, err.message)),
                }
            }
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;

    for entry in validated {
        match entry {
            Err((url, reason)) => {
                failed.push(NewsOpmlImportFailure { url, reason });
            }
            Ok((outline, bytes, contentType, etag, lastModified, preview)) => {
                let group = defaultGroup
                    .map(str::to_owned)
                    .or_else(|| Some(outline.groupName.clone()));
                match db
                    .createSource(NewLocalSource {
                        name: outline.title.clone(),
                        url: outline.feedUrl.clone(),
                        kind: preview.kind,
                        groupName: group,
                        enabled: true,
                        etag: etag.clone(),
                        lastModified: lastModified.clone(),
                    })
                    .await
                {
                    Ok(created) => {
                        imported = imported.saturating_add(1);
                        if let Ok(parsedFinal) = parseFeed(
                            &bytes,
                            contentType.as_deref(),
                            &outline.feedUrl,
                            &created.id,
                            &created.name,
                        ) {
                            let _ = db
                                .upsertLocalItems(
                                    created.id,
                                    Some(parsedFinal.kind),
                                    etag,
                                    lastModified,
                                    parsedFinal.items,
                                )
                                .await;
                        }
                    }
                    Err(err) if err.code == "SOURCE_EXISTS" => {
                        skipped = skipped.saturating_add(1);
                    }
                    Err(err) => {
                        failed.push(NewsOpmlImportFailure {
                            url: outline.feedUrl,
                            reason: err.message,
                        });
                    }
                }
            }
        }
    }

    let settings = readNewsSettings(control).await;
    let (_, sources) = db
        .listSources(settings.disabledChannels)
        .await
        .map_err(mapNewsErr)?;

    Ok(Out::Data(
        serde_json::to_value(NewsOpmlImportResponse {
            imported,
            skipped,
            failed,
            sources,
        })
        .unwrap_or_else(|_| json!({})),
    ))
}

pub(super) async fn exportOpmlSources(control: &Control, caller: &Caller) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端访问该接口。")?;
    let settings = readNewsSettings(control).await;
    let db = control.newsDb().await?;
    let (_, sources) = db
        .listSources(settings.disabledChannels)
        .await
        .map_err(mapNewsErr)?;
    let count = u32::try_from(sources.len()).unwrap_or(0);
    let opmlXml = exportOpml(&sources);
    Ok(Out::Data(
        serde_json::to_value(NewsOpmlExportResponse { opmlXml, count })
            .unwrap_or_else(|_| json!({})),
    ))
}
