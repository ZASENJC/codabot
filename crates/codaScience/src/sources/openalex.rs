use crate::{
    error::{ScienceError, ScienceResult},
    outbound::ScienceOutbound,
    sources::{
        PaperCandidate, SnowballMode, SourceSearchQuery, collapseWhitespace, computeCanonicalKey,
        decodeXmlEntityRef, normalizeDoi, sanitizeHttpsUrl,
    },
};
use chrono::{Duration, Utc};
use quick_xml::{Reader, events::Event};
use regex::Regex;
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};
use tokio_util::sync::CancellationToken;
use url::Url;

const openalexWorksEndpoint: &str = "https://api.openalex.org/works";
const crossrefWorksEndpoint: &str = "https://api.crossref.org/works";

static doiRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(10\.\d{4,9}/[-._;()/:A-Za-z0-9]+)\b").expect("static DOI regex")
});

#[derive(Debug, Deserialize)]
struct OpenalexListResponse {
    #[serde(default)]
    results: Vec<OpenalexWork>,
}

#[derive(Debug, Deserialize)]
struct OpenalexWork {
    #[serde(default)]
    id: String,
    #[serde(default)]
    doi: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    publication_year: Option<i32>,
    #[serde(default)]
    publication_date: Option<String>,
    #[serde(default)]
    cited_by_count: Option<u64>,
    #[serde(default)]
    authorships: Vec<OpenalexAuthorship>,
    #[serde(default)]
    primary_location: Option<OpenalexLocation>,
    #[serde(default)]
    best_oa_location: Option<OpenalexLocation>,
    #[serde(default)]
    open_access: Option<OpenalexOa>,
    #[serde(default)]
    abstract_inverted_index: Option<HashMap<String, Vec<usize>>>,
    #[serde(default)]
    referenced_works: Vec<String>,
    #[serde(default)]
    concepts: Vec<OpenalexConcept>,
    #[serde(default)]
    ids: Option<OpenalexIds>,
}

#[derive(Debug, Deserialize)]
struct OpenalexAuthorship {
    #[serde(default)]
    author: Option<OpenalexAuthor>,
}

#[derive(Debug, Deserialize)]
struct OpenalexAuthor {
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenalexLocation {
    #[serde(default)]
    pdf_url: Option<String>,
    #[serde(default)]
    landing_page_url: Option<String>,
    #[serde(default)]
    source: Option<OpenalexVenue>,
}

#[derive(Debug, Deserialize)]
struct OpenalexVenue {
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenalexOa {
    #[serde(default)]
    is_oa: bool,
    #[serde(default)]
    oa_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenalexConcept {
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenalexIds {
    #[serde(default)]
    pmid: Option<String>,
    #[serde(default)]
    pmcid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CrossrefEnvelope {
    message: CrossrefWork,
}

#[derive(Debug, Deserialize)]
struct CrossrefWork {
    #[serde(default)]
    #[serde(rename = "DOI")]
    doi: Option<String>,
    #[serde(default)]
    title: Vec<String>,
    #[serde(default)]
    author: Vec<CrossrefAuthor>,
    #[serde(default)]
    #[serde(rename = "container-title")]
    containerTitle: Vec<String>,
    #[serde(default)]
    #[serde(rename = "abstract")]
    abstractXml: Option<String>,
    #[serde(default)]
    #[serde(rename = "is-referenced-by-count")]
    citedByCount: Option<u64>,
    #[serde(default)]
    #[serde(rename = "URL")]
    url: Option<String>,
    #[serde(default)]
    published: Option<CrossrefDate>,
    #[serde(default)]
    #[serde(rename = "published-print")]
    publishedPrint: Option<CrossrefDate>,
    #[serde(default)]
    #[serde(rename = "published-online")]
    publishedOnline: Option<CrossrefDate>,
}

#[derive(Debug, Deserialize)]
struct CrossrefAuthor {
    #[serde(default)]
    given: Option<String>,
    #[serde(default)]
    family: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CrossrefDate {
    #[serde(default)]
    #[serde(rename = "date-parts")]
    dateParts: Vec<Vec<i32>>,
}

/// 精确还原 OpenAlex `abstract_inverted_index` 倒排索引为连续摘要文本。
pub fn reconstructInvertedAbstract(index: &HashMap<String, Vec<usize>>) -> Option<String> {
    if index.is_empty() {
        return None;
    }
    let mut maxPos = 0usize;
    let mut hasEntry = false;
    for positions in index.values() {
        for &pos in positions {
            if pos < 100_000 {
                maxPos = maxPos.max(pos);
                hasEntry = true;
            }
        }
    }
    if !hasEntry {
        return None;
    }
    let mut slots: Vec<&str> = vec![""; maxPos + 1];
    for (word, positions) in index {
        for &pos in positions {
            if pos <= maxPos {
                slots[pos] = word.as_str();
            }
        }
    }
    let joined = slots
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let clean = collapseWhitespace(&joined);
    (!clean.is_empty()).then_some(clean)
}

pub async fn search(
    outbound: &ScienceOutbound,
    query: &SourceSearchQuery,
    limit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<PaperCandidate>> {
    let mut filters = Vec::new();
    if let Some(issn) = query
        .issn
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        filters.push(format!("primary_location.source.issn:{issn}"));
    }
    if let Some(author) = query
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        filters.push(format!("raw_author_name.search:{}", author.replace(',', " ")));
    }
    if let Some(cat) = query
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        filters.push(format!("concepts.display_name.search:{}", cat.replace(',', " ")));
    }
    match (query.yearFrom, query.yearTo) {
        (Some(yf), Some(yt)) => filters.push(format!("publication_year:{yf}-{yt}")),
        (Some(yf), None) => filters.push(format!("publication_year:>{}", yf - 1)),
        (None, Some(yt)) => filters.push(format!("publication_year:<{}", yt + 1)),
        (None, None) => {}
    }
    if let Some(days) = query.sinceDays {
        let start = (Utc::now() - Duration::days(i64::from(days.clamp(1, 3650))))
            .format("%Y-%m-%d")
            .to_string();
        filters.push(format!("from_publication_date:{start}"));
    } else {
        if let Some(sd) = query.startDate.as_deref().map(str::trim).filter(|s| s.len() == 10) {
            filters.push(format!("from_publication_date:{sd}"));
        }
        if let Some(ed) = query.endDate.as_deref().map(str::trim).filter(|s| s.len() == 10) {
            filters.push(format!("to_publication_date:{ed}"));
        }
    }

    let searchText = query
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let journalFilter = query
        .journal
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let combinedSearch = match (searchText, journalFilter) {
        (Some(q), Some(j)) => Some(format!("{q} {j}")),
        (Some(q), None) => Some(q.to_owned()),
        (None, Some(j)) => Some(j.to_owned()),
        (None, None) => None,
    };

    if combinedSearch.is_none() && filters.is_empty() {
        return Err(ScienceError::bad("OpenAlex 检索需要至少一个关键词或筛选条件"));
    }

    let sort = match query.sortBy.as_deref() {
        Some("date") => "publication_date:desc",
        Some("citations") => "cited_by_count:desc",
        _ if combinedSearch.is_some() => "relevance_score:desc",
        _ => "publication_date:desc",
    };

    let mut url = Url::parse(openalexWorksEndpoint)?;
    {
        let mut qp = url.query_pairs_mut();
        if let Some(s) = combinedSearch.as_deref() {
            qp.append_pair("search", s);
        }
        if !filters.is_empty() {
            qp.append_pair("filter", &filters.join(","));
        }
        qp.append_pair("sort", sort)
            .append_pair("per-page", &limit.clamp(1, 50).to_string());
    }

    let resp: OpenalexListResponse = outbound.getApiJson(url.as_str(), cancel).await?;
    Ok(resp
        .results
        .into_iter()
        .filter_map(workToCandidate)
        .collect())
}

pub async fn snowballWorks(
    outbound: &ScienceOutbound,
    targetWorkIdOrDoi: &str,
    mode: SnowballMode,
    limit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<PaperCandidate>> {
    let seed = fetchOpenalexWork(outbound, targetWorkIdOrDoi, cancel).await?;
    let shortId = shortOpenalexId(&seed.id);

    match mode {
        SnowballMode::CitedBy => {
            let mut url = Url::parse(openalexWorksEndpoint)?;
            url.query_pairs_mut()
                .append_pair("filter", &format!("cites:{shortId}"))
                .append_pair("sort", "cited_by_count:desc")
                .append_pair("per-page", &limit.clamp(1, 50).to_string());
            let resp: OpenalexListResponse = outbound.getApiJson(url.as_str(), cancel).await?;
            Ok(resp
                .results
                .into_iter()
                .filter_map(workToCandidate)
                .collect())
        }
        SnowballMode::References => {
            let refIds: Vec<String> = seed
                .referenced_works
                .iter()
                .take(limit.clamp(1, 50))
                .map(|r| shortOpenalexId(r))
                .filter(|r| !r.is_empty())
                .collect();
            if refIds.is_empty() {
                return Ok(Vec::new());
            }
            let mut url = Url::parse(openalexWorksEndpoint)?;
            url.query_pairs_mut()
                .append_pair("filter", &format!("openalex:{}", refIds.join("|")))
                .append_pair("per-page", &refIds.len().to_string());
            let resp: OpenalexListResponse = outbound.getApiJson(url.as_str(), cancel).await?;
            Ok(resp
                .results
                .into_iter()
                .filter_map(workToCandidate)
                .collect())
        }
    }
}

async fn fetchOpenalexWork(
    outbound: &ScienceOutbound,
    idOrDoi: &str,
    cancel: &CancellationToken,
) -> ScienceResult<OpenalexWork> {
    let trimmed = idOrDoi.trim();
    let apiUrl = if let Some(doi) = normalizeDoi(trimmed) {
        format!("{openalexWorksEndpoint}/https://doi.org/{doi}")
    } else {
        let short = trimmed
            .strip_prefix("https://openalex.org/")
            .unwrap_or(trimmed);
        if short.is_empty()
            || !short
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ScienceError::bad("OpenAlex 文献标识格式无效"));
        }
        format!("{openalexWorksEndpoint}/{short}")
    };
    outbound.getApiJson(&apiUrl, cancel).await
}

pub async fn lookupByDoi(
    outbound: &ScienceOutbound,
    rawDoi: &str,
    cancel: &CancellationToken,
) -> ScienceResult<PaperCandidate> {
    let doi = normalizeDoi(rawDoi)
        .ok_or_else(|| ScienceError::bad("DOI 格式无效"))?;

    let oaAttempt = fetchOpenalexWork(outbound, &doi, cancel).await;
    let mut candidate = oaAttempt.ok().and_then(workToCandidate);

    // 若 OpenAlex 缺失记录或摘要/作者不全，则向 Crossref 补充权威题录
    let needsCrossref = candidate.as_ref().is_none_or(|c| {
        c.abstractText.is_none() || c.authors.is_empty() || c.venue.is_none()
    });
    if needsCrossref
        && let Ok(crCandidate) = fetchCrossrefByDoi(outbound, &doi, cancel).await
    {
        if let Some(existing) = &mut candidate {
            if existing.abstractText.is_none() {
                existing.abstractText = crCandidate.abstractText;
            }
            if existing.authors.is_empty() {
                existing.authors = crCandidate.authors;
            }
            if existing.venue.is_none() {
                existing.venue = crCandidate.venue;
            }
            if existing.year.is_none() {
                existing.year = crCandidate.year;
            }
        } else {
            candidate = Some(crCandidate);
        }
    }

    candidate.ok_or_else(|| ScienceError::notFound(format!("未在 OpenAlex / Crossref 找到 DOI：{doi}")))
}

async fn fetchCrossrefByDoi(
    outbound: &ScienceOutbound,
    doi: &str,
    cancel: &CancellationToken,
) -> ScienceResult<PaperCandidate> {
    let url = Url::parse(&format!("{crossrefWorksEndpoint}/{doi}"))?;
    let env: CrossrefEnvelope = outbound.getApiJson(url.as_str(), cancel).await?;
    let work = env.message;
    let title = work
        .title
        .first()
        .map(|s| collapseWhitespace(s))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ScienceError::notFound("Crossref 记录缺少标题"))?;
    let cleanDoi = work
        .doi
        .as_deref()
        .and_then(normalizeDoi)
        .unwrap_or_else(|| doi.to_owned());
    let authors: Vec<String> = work
        .author
        .into_iter()
        .filter_map(|a| {
            if let Some(name) = a.name.map(|s| collapseWhitespace(&s)).filter(|s| !s.is_empty()) {
                return Some(name);
            }
            match (a.given, a.family) {
                (Some(g), Some(f)) => Some(collapseWhitespace(&format!("{g} {f}"))),
                (None, Some(f)) => Some(collapseWhitespace(&f)),
                (Some(g), None) => Some(collapseWhitespace(&g)),
                (None, None) => None,
            }
        })
        .collect();
    let dateParts = work
        .published
        .or(work.publishedPrint)
        .or(work.publishedOnline)
        .and_then(|d| d.dateParts.into_iter().next());
    let year = dateParts
        .as_ref()
        .and_then(|p| p.first().copied());
    let publishedAt = dateParts.as_ref().and_then(|p| match p.as_slice() {
        [y, m, d, ..] => Some(format!("{y:04}-{m:02}-{d:02}")),
        [y, m] => Some(format!("{y:04}-{m:02}-01")),
        [y] => Some(format!("{y:04}-01-01")),
        _ => None,
    });
    let abstractText = work
        .abstractXml
        .as_deref()
        .map(stripJatsTags)
        .filter(|s| !s.is_empty());
    let venue = work
        .containerTitle
        .first()
        .map(|s| collapseWhitespace(s))
        .filter(|s| !s.is_empty());
    let canonicalKey = computeCanonicalKey(
        Some(&cleanDoi),
        None,
        None,
        None,
        "crossref",
        &cleanDoi,
    );

    Ok(PaperCandidate {
        source: "openalex".to_owned(),
        sourceId: cleanDoi.clone(),
        canonicalKey,
        arxivId: None,
        doi: Some(cleanDoi.clone()),
        pmid: None,
        pmcid: None,
        openalexId: None,
        title,
        abstractText,
        authors,
        year,
        publishedAt,
        updatedAt: None,
        venue,
        categories: Vec::new(),
        citationCount: work.citedByCount,
        referencedWorks: Vec::new(),
        isOpenAccess: false,
        oaUrl: None,
        pdfUrl: None,
        fulltextXmlUrl: None,
        landingUrl: sanitizeHttpsUrl(work.url.as_deref())
            .or_else(|| sanitizeHttpsUrl(Some(&format!("https://doi.org/{cleanDoi}")))),
    })
}

fn stripJatsTags(raw: &str) -> String {
    let mut reader = Reader::from_str(raw);
    let mut out = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Text(e)) => out.push_str(&e.xml10_content()),
            Ok(Event::CData(e)) => out.push_str(&e.xml10_content()),
            Ok(Event::GeneralRef(e)) => out.push_str(&decodeXmlEntityRef(&e)),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    collapseWhitespace(&out)
}

fn shortOpenalexId(raw: &str) -> String {
    raw.trim()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned()
}

fn workToCandidate(work: OpenalexWork) -> Option<PaperCandidate> {
    let title = work
        .title
        .as_deref()
        .map(collapseWhitespace)
        .filter(|s| !s.is_empty())?;
    let oaShort = shortOpenalexId(&work.id);
    if oaShort.is_empty() {
        return None;
    }
    let doi = work.doi.as_deref().and_then(normalizeDoi);
    let pmid = work
        .ids
        .as_ref()
        .and_then(|i| i.pmid.as_deref())
        .and_then(|s| s.trim_end_matches('/').rsplit('/').next())
        .map(str::to_owned);
    let pmcid = work
        .ids
        .as_ref()
        .and_then(|i| i.pmcid.as_deref())
        .and_then(|s| s.trim_end_matches('/').rsplit('/').next())
        .map(str::to_owned);
    let authors: Vec<String> = work
        .authorships
        .into_iter()
        .filter_map(|a| a.author.and_then(|au| au.display_name))
        .map(|s| collapseWhitespace(&s))
        .filter(|s| !s.is_empty())
        .collect();
    let abstractText = work
        .abstract_inverted_index
        .as_ref()
        .and_then(reconstructInvertedAbstract);
    let venue = work
        .primary_location
        .as_ref()
        .and_then(|loc| loc.source.as_ref())
        .and_then(|src| src.display_name.as_deref())
        .map(collapseWhitespace)
        .filter(|s| !s.is_empty());
    let pdfUrl = work
        .best_oa_location
        .as_ref()
        .and_then(|l| sanitizeHttpsUrl(l.pdf_url.as_deref()))
        .or_else(|| {
            work.primary_location
                .as_ref()
                .and_then(|l| sanitizeHttpsUrl(l.pdf_url.as_deref()))
        });
    let oaUrl = work
        .open_access
        .as_ref()
        .and_then(|oa| sanitizeHttpsUrl(oa.oa_url.as_deref()))
        .or_else(|| pdfUrl.clone());
    let landingUrl = work
        .primary_location
        .as_ref()
        .and_then(|l| sanitizeHttpsUrl(l.landing_page_url.as_deref()))
        .or_else(|| doi.as_deref().and_then(|d| sanitizeHttpsUrl(Some(&format!("https://doi.org/{d}")))))
        .or_else(|| sanitizeHttpsUrl(Some(&work.id)));
    let categories: Vec<String> = work
        .concepts
        .into_iter()
        .filter_map(|c| c.display_name)
        .map(|s| collapseWhitespace(&s))
        .filter(|s| !s.is_empty())
        .take(6)
        .collect();
    let isOa = work.open_access.as_ref().is_some_and(|oa| oa.is_oa) || pdfUrl.is_some();
    let canonicalKey = computeCanonicalKey(
        doi.as_deref(),
        None,
        pmid.as_deref(),
        Some(&oaShort),
        "openalex",
        &oaShort,
    );

    Some(PaperCandidate {
        source: "openalex".to_owned(),
        sourceId: oaShort.clone(),
        canonicalKey,
        arxivId: None,
        doi,
        pmid,
        pmcid,
        openalexId: Some(oaShort),
        title,
        abstractText,
        authors,
        year: work.publication_year,
        publishedAt: work.publication_date,
        updatedAt: None,
        venue,
        categories,
        citationCount: work.cited_by_count,
        referencedWorks: work.referenced_works,
        isOpenAccess: isOa,
        oaUrl,
        pdfUrl,
        fulltextXmlUrl: None,
        landingUrl,
    })
}

/// 从本地 PDF 前 3 页内嵌文本中提取 DOI（用于拖入 PDF 自动补全 OpenAlex / Crossref 题录）。
pub fn extractDoiFromPdfBytes(pdfBytes: &[u8]) -> Option<String> {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Ok(pages) = pdf_inspector::extract_pages_markdown_mem(pdfBytes, Some(&[0, 1, 2])) {
                let combined: String = pages
                    .pages
                    .into_iter()
                    .map(|p| p.markdown)
                    .collect::<Vec<_>>()
                    .join("\n");
                if let Some(doi) = findDoiInText(&combined) {
                    return Some(doi);
                }
            }
            if let Ok(doc) = lopdf::Document::load_mem(pdfBytes) {
                let pageNums: Vec<u32> = doc.get_pages().keys().copied().take(3).collect();
                if let Ok(text) = doc.extract_text(&pageNums) {
                    return findDoiInText(&text);
                }
            }
            None
        }));
        attempt.ok().flatten()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = pdfBytes;
        None
    }
}

pub fn findDoiInText(text: &str) -> Option<String> {
    doiRegex
        .find(text)
        .and_then(|m| normalizeDoi(m.as_str()))
}

fn extractArxivIdFromText(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    if let Some(pos) = lower.find("10.48550/arxiv.") {
        let rest = raw.get(pos + "10.48550/arxiv.".len()..)?.trim_end_matches('/');
        if !rest.is_empty() {
            return Some(rest.to_owned());
        }
    }
    for prefix in ["arxiv.org/abs/", "arxiv.org/pdf/"] {
        if let Some(pos) = lower.find(prefix) {
            let rest = raw
                .get(pos + prefix.len()..)?
                .trim_end_matches('/')
                .trim_end_matches(".pdf");
            if !rest.is_empty() {
                return Some(rest.to_owned());
            }
        }
    }
    None
}

/// 当上游 `export.arxiv.org` 对当前出口 IP 返回 403 / 429 / 5xx 时，
/// 透明回退至 OpenAlex 的官方 arXiv 源（`S4306400194`）检索并还原 `arxiv` 候选结构。
pub async fn searchArxivViaOpenalex(
    outbound: &ScienceOutbound,
    query: &SourceSearchQuery,
    limit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<PaperCandidate>> {
    let mut filters = vec!["locations.source.id:S4306400194".to_owned()];
    if let Some(author) = query
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        filters.push(format!("raw_author_name.search:{}", author.replace(',', " ")));
    }
    match (query.yearFrom, query.yearTo) {
        (Some(yf), Some(yt)) => filters.push(format!("publication_year:{yf}-{yt}")),
        (Some(yf), None) => filters.push(format!("publication_year:>{}", yf - 1)),
        (None, Some(yt)) => filters.push(format!("publication_year:<{}", yt + 1)),
        (None, None) => {}
    }
    if let Some(days) = query.sinceDays {
        let start = (Utc::now() - Duration::days(i64::from(days.clamp(1, 3650))))
            .format("%Y-%m-%d")
            .to_string();
        filters.push(format!("from_publication_date:{start}"));
    }

    let qText = query
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let catText = query
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let searchParam = match (qText, catText) {
        (Some(q), Some(c)) => Some(format!("{q} {c}")),
        (Some(q), None) => Some(q.to_owned()),
        (None, Some(c)) => Some(c.to_owned()),
        (None, None) => None,
    };

    let sort = match query.sortBy.as_deref() {
        Some("date") => "publication_date:desc",
        _ if query.sinceDays.is_some() => "publication_date:desc",
        _ if searchParam.is_some() => "relevance_score:desc",
        _ => "publication_date:desc",
    };

    let mut url = Url::parse(openalexWorksEndpoint)?;
    {
        let mut qp = url.query_pairs_mut();
        if let Some(ref s) = searchParam {
            qp.append_pair("search", s);
        }
        qp.append_pair("filter", &filters.join(","))
            .append_pair("sort", sort)
            .append_pair("per-page", &limit.clamp(1, 50).to_string());
    }

    let resp: OpenalexListResponse = outbound.getApiJson(url.as_str(), cancel).await?;
    let mut out = Vec::with_capacity(resp.results.len());
    for work in resp.results {
        let Some(mut cand) = workToCandidate(work) else {
            continue;
        };
        let detectedArxivId = cand
            .doi
            .as_deref()
            .and_then(extractArxivIdFromText)
            .or_else(|| cand.landingUrl.as_deref().and_then(extractArxivIdFromText))
            .or_else(|| cand.pdfUrl.as_deref().and_then(extractArxivIdFromText));
        cand.source = "arxiv".to_owned();
        if let Some(aid) = detectedArxivId {
            let directPdf = sanitizeHttpsUrl(Some(&format!("https://arxiv.org/pdf/{aid}")));
            let directAbs = sanitizeHttpsUrl(Some(&format!("https://arxiv.org/abs/{aid}")));
            cand.sourceId = aid.clone();
            cand.canonicalKey = computeCanonicalKey(
                cand.doi.as_deref(),
                Some(&aid),
                cand.pmid.as_deref(),
                cand.openalexId.as_deref(),
                "arxiv",
                &aid,
            );
            cand.arxivId = Some(aid);
            cand.pdfUrl = directPdf.clone().or(cand.pdfUrl);
            cand.oaUrl = cand.pdfUrl.clone().or(cand.oaUrl);
            cand.landingUrl = directAbs.or(cand.landingUrl);
            cand.isOpenAccess = true;
        }
        if cand.venue.is_none() {
            cand.venue = Some("arXiv".to_owned());
        }
        out.push(cand);
    }
    Ok(out)
}
