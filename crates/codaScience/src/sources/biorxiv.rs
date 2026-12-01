use crate::{
    error::{ScienceError, ScienceResult},
    outbound::ScienceOutbound,
    sources::{
        PaperCandidate, SourceSearchQuery, collapseWhitespace, computeCanonicalKey, normalizeDoi,
        sanitizeHttpsUrl,
    },
};
use chrono::{Duration, Utc};
use serde::Deserialize;
use std::collections::HashMap;
use tokio_util::sync::CancellationToken;
use url::Url;

const europePmcSearchEndpoint: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest/search";

#[derive(Debug, Deserialize)]
struct BiorxivResponse {
    #[serde(default)]
    collection: Vec<BiorxivItem>,
}

#[derive(Debug, Deserialize)]
struct BiorxivItem {
    #[serde(default)]
    doi: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    authors: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    #[serde(rename = "abstract")]
    abstractText: String,
    #[serde(default)]
    server: String,
}

#[derive(Debug, Deserialize)]
struct EuropePmcResponse {
    #[serde(default)]
    resultList: EuropePmcResultList,
}

#[derive(Debug, Default, Deserialize)]
struct EuropePmcResultList {
    #[serde(default)]
    result: Vec<EuropePmcEntry>,
}

#[derive(Debug, Deserialize)]
struct EuropePmcEntry {
    #[serde(default)]
    doi: Option<String>,
    #[serde(default)]
    pmcid: Option<String>,
    #[serde(default)]
    isOpenAccess: Option<String>,
    #[serde(default)]
    inEPMC: Option<String>,
    #[serde(default)]
    fullTextUrlList: Option<EuropePmcUrlList>,
}

#[derive(Debug, Deserialize)]
struct EuropePmcUrlList {
    #[serde(default)]
    fullTextUrl: Vec<EuropePmcUrlItem>,
}

#[derive(Debug, Deserialize)]
struct EuropePmcUrlItem {
    #[serde(default)]
    availabilityCode: Option<String>,
    #[serde(default)]
    documentStyle: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EuropePmcOaInfo {
    pub doi: String,
    pub pmcid: Option<String>,
    pub isOpenAccess: bool,
    pub pdfUrl: Option<String>,
    pub fulltextXmlUrl: Option<String>,
}

pub async fn search(
    outbound: &ScienceOutbound,
    server: &str,
    query: &SourceSearchQuery,
    limit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<PaperCandidate>> {
    let serverName = if server.eq_ignore_ascii_case("medrxiv") {
        "medrxiv"
    } else {
        "biorxiv"
    };

    let endDate = query
        .endDate
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() == 10)
        .map(str::to_owned)
        .unwrap_or_else(|| Utc::now().format("%Y-%m-%d").to_string());
    let sinceDays = i64::from(query.sinceDays.unwrap_or(14).clamp(1, 365));
    let startDate = query
        .startDate
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() == 10)
        .map(str::to_owned)
        .unwrap_or_else(|| (Utc::now() - Duration::days(sinceDays)).format("%Y-%m-%d").to_string());

    let keywords: Vec<String> = query
        .query
        .as_deref()
        .map(|q| {
            q.split_whitespace()
                .map(|w| w.trim_matches('"').to_ascii_lowercase())
                .filter(|w| !w.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let catFilter = query
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let authorFilter = query
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    // bioRxiv 官方 JSON API 每页返回最多 100 条；必要时翻最多 3 页做本地关键词/分类过滤，绝不抓取网页 HTML
    let maxPages = if keywords.is_empty() && authorFilter.is_none() {
        1usize
    } else {
        3usize
    };
    let mut matched = Vec::new();
    for page in 0..maxPages {
        if cancel.is_cancelled() {
            return Err(ScienceError::cancelled());
        }
        let cursor = page * 100;
        let mut urlStr = format!(
            "https://api.biorxiv.org/details/{serverName}/{startDate}/{endDate}/{cursor}"
        );
        if let Some(cat) = catFilter.as_deref() {
            let mut url = Url::parse(&urlStr)?;
            url.query_pairs_mut().append_pair("category", &cat.replace(' ', "_"));
            urlStr = url.to_string();
        }
        let payload: BiorxivResponse = outbound.getApiJson(&urlStr, cancel).await?;
        let batchLen = payload.collection.len();
        for item in payload.collection {
            let title = collapseWhitespace(&item.title);
            if title.is_empty() {
                continue;
            }
            let abstractClean = collapseWhitespace(&item.abstractText);
            let categoryClean = item.category.trim().to_owned();
            if let Some(cf) = catFilter.as_deref()
                && !categoryClean.to_ascii_lowercase().contains(cf)
            {
                continue;
            }
            if let Some(af) = authorFilter.as_deref()
                && !item.authors.to_ascii_lowercase().contains(af)
            {
                continue;
            }
            if !keywords.is_empty() {
                let haystack = format!(
                    "{} {} {}",
                    title.to_ascii_lowercase(),
                    abstractClean.to_ascii_lowercase(),
                    categoryClean.to_ascii_lowercase()
                );
                if !keywords.iter().all(|kw| haystack.contains(kw)) {
                    continue;
                }
            }

            let doi = normalizeDoi(&item.doi);
            let authors: Vec<String> = item
                .authors
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            let year = item.date.get(..4).and_then(|y| y.parse::<i32>().ok());
            let srv = if item.server.trim().is_empty() {
                serverName.to_owned()
            } else {
                item.server.trim().to_ascii_lowercase()
            };
            let sourceId = doi.clone().unwrap_or_else(|| format!("{srv}:{}", title));
            let canonicalKey = computeCanonicalKey(
                doi.as_deref(),
                None,
                None,
                None,
                &srv,
                &sourceId,
            );
            let landingUrl = doi
                .as_deref()
                .and_then(|d| sanitizeHttpsUrl(Some(&format!("https://doi.org/{d}"))));

            matched.push(PaperCandidate {
                source: srv.clone(),
                sourceId,
                canonicalKey,
                arxivId: None,
                doi,
                pmid: None,
                pmcid: None,
                openalexId: None,
                title,
                abstractText: (!abstractClean.is_empty()).then_some(abstractClean),
                authors,
                year,
                publishedAt: (!item.date.trim().is_empty()).then(|| item.date.trim().to_owned()),
                updatedAt: None,
                venue: Some(if categoryClean.is_empty() {
                    srv
                } else {
                    format!("{srv} ({categoryClean})")
                }),
                categories: if categoryClean.is_empty() {
                    Vec::new()
                } else {
                    vec![categoryClean]
                },
                citationCount: None,
                referencedWorks: Vec::new(),
                isOpenAccess: false,
                oaUrl: None,
                pdfUrl: None,
                fulltextXmlUrl: None,
                landingUrl,
            });
            if matched.len() >= limit {
                break;
            }
        }
        if matched.len() >= limit || batchLen < 100 {
            break;
        }
    }

    // 通过 Europe PMC 开放 REST API 批量判定是否已有公开 OA 全文（绝不抓 biorxiv.org 网页）
    let dois: Vec<String> = matched
        .iter()
        .filter_map(|m| m.doi.clone())
        .take(20)
        .collect();
    if !dois.is_empty()
        && let Ok(oaMap) = lookupEuropePmcBatch(outbound, &dois, cancel).await
    {
        for item in &mut matched {
            if let Some(doi) = item.doi.as_deref()
                && let Some(info) = oaMap.get(&doi.to_ascii_lowercase())
            {
                item.isOpenAccess = info.isOpenAccess;
                item.pmcid = info.pmcid.clone();
                item.pdfUrl = info.pdfUrl.clone();
                item.oaUrl = info.pdfUrl.clone();
                item.fulltextXmlUrl = info.fulltextXmlUrl.clone();
            }
        }
    }

    Ok(matched)
}

pub async fn lookupEuropePmcByDoi(
    outbound: &ScienceOutbound,
    doi: &str,
    cancel: &CancellationToken,
) -> ScienceResult<Option<EuropePmcOaInfo>> {
    let Some(clean) = normalizeDoi(doi) else {
        return Ok(None);
    };
    let mut map = lookupEuropePmcBatch(outbound, std::slice::from_ref(&clean), cancel).await?;
    Ok(map.remove(&clean.to_ascii_lowercase()))
}

pub async fn lookupEuropePmcBatch(
    outbound: &ScienceOutbound,
    dois: &[String],
    cancel: &CancellationToken,
) -> ScienceResult<HashMap<String, EuropePmcOaInfo>> {
    if dois.is_empty() {
        return Ok(HashMap::new());
    }
    let expr = dois
        .iter()
        .take(25)
        .filter_map(|d| normalizeDoi(d))
        .map(|d| format!("DOI:\"{}\"", d.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" OR ");
    if expr.is_empty() {
        return Ok(HashMap::new());
    }

    let mut url = Url::parse(europePmcSearchEndpoint)?;
    url.query_pairs_mut()
        .append_pair("query", &expr)
        .append_pair("resultType", "core")
        .append_pair("format", "json")
        .append_pair("pageSize", "25");

    let resp: EuropePmcResponse = outbound.getApiJson(url.as_str(), cancel).await?;
    let mut map = HashMap::new();
    for entry in resp.resultList.result {
        let Some(doi) = entry.doi.as_deref().and_then(normalizeDoi) else {
            continue;
        };
        let isOa = entry
            .isOpenAccess
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case("Y"));
        let pmcid = entry
            .pmcid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let inEpmc = entry
            .inEPMC
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case("Y"));
        let pdfUrl = entry.fullTextUrlList.as_ref().and_then(|list| {
            list.fullTextUrl
                .iter()
                .filter(|u| {
                    u.documentStyle
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
                        && u.availabilityCode
                            .as_deref()
                            .is_none_or(|c| c.eq_ignore_ascii_case("OA"))
                })
                .find_map(|u| sanitizeHttpsUrl(u.url.as_deref()))
        });
        let fulltextXmlUrl = match (pmcid.as_deref(), isOa || inEpmc) {
            (Some(id), true) => sanitizeHttpsUrl(Some(&format!(
                "https://www.ebi.ac.uk/europepmc/webservices/rest/{id}/fullTextXML"
            ))),
            _ => None,
        };
        map.insert(
            doi.to_ascii_lowercase(),
            EuropePmcOaInfo {
                doi,
                pmcid,
                isOpenAccess: isOa || pdfUrl.is_some() || fulltextXmlUrl.is_some(),
                pdfUrl,
                fulltextXmlUrl,
            },
        );
    }
    Ok(map)
}
