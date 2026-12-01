pub mod arxiv;
pub mod biorxiv;
pub mod openalex;
pub mod pubmed;

use crate::{
    error::{ScienceError, ScienceResult},
    outbound::ScienceOutbound,
};
use quick_xml::events::BytesRef;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AcademicSource {
    Arxiv,
    Biorxiv,
    Medrxiv,
    Pubmed,
    Openalex,
}

impl AcademicSource {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Arxiv => "arxiv",
            Self::Biorxiv => "biorxiv",
            Self::Medrxiv => "medrxiv",
            Self::Pubmed => "pubmed",
            Self::Openalex => "openalex",
        }
    }

    pub fn fromStr(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "arxiv" => Some(Self::Arxiv),
            "biorxiv" => Some(Self::Biorxiv),
            "medrxiv" => Some(Self::Medrxiv),
            "pubmed" | "pmc" => Some(Self::Pubmed),
            "openalex" | "crossref" => Some(Self::Openalex),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnowballMode {
    CitedBy,
    References,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSearchQuery {
    #[serde(default)]
    pub sources: Vec<AcademicSource>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub journal: Option<String>,
    #[serde(default)]
    pub issn: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
    #[serde(default)]
    pub yearFrom: Option<i32>,
    #[serde(default)]
    pub yearTo: Option<i32>,
    #[serde(default)]
    pub sinceDays: Option<u32>,
    #[serde(default)]
    pub startDate: Option<String>,
    #[serde(default)]
    pub endDate: Option<String>,
    #[serde(default)]
    pub sortBy: Option<String>,
    #[serde(default)]
    pub snowballMode: Option<SnowballMode>,
    #[serde(default)]
    pub targetWorkId: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperCandidate {
    pub source: String,
    pub sourceId: String,
    pub canonicalKey: String,
    #[serde(default)]
    pub arxivId: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
    #[serde(default)]
    pub pmid: Option<String>,
    #[serde(default)]
    pub pmcid: Option<String>,
    #[serde(default)]
    pub openalexId: Option<String>,
    pub title: String,
    #[serde(default)]
    pub abstractText: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub publishedAt: Option<String>,
    #[serde(default)]
    pub updatedAt: Option<String>,
    #[serde(default)]
    pub venue: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub citationCount: Option<u64>,
    #[serde(default)]
    pub referencedWorks: Vec<String>,
    pub isOpenAccess: bool,
    #[serde(default)]
    pub oaUrl: Option<String>,
    #[serde(default)]
    pub pdfUrl: Option<String>,
    #[serde(default)]
    pub fulltextXmlUrl: Option<String>,
    #[serde(default)]
    pub landingUrl: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSearchWarning {
    pub source: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSearchResult {
    pub totalReturned: usize,
    pub items: Vec<PaperCandidate>,
    #[serde(default)]
    pub warnings: Vec<SourceSearchWarning>,
}

pub fn normalizeDoi(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_end_matches(['.', ',', ';', ')'])
        .trim();
    let stripped = trimmed
        .strip_prefix("https://doi.org/")
        .or_else(|| trimmed.strip_prefix("http://doi.org/"))
        .or_else(|| trimmed.strip_prefix("https://dx.doi.org/"))
        .or_else(|| trimmed.strip_prefix("http://dx.doi.org/"))
        .or_else(|| trimmed.strip_prefix("doi:"))
        .or_else(|| trimmed.strip_prefix("DOI:"))
        .unwrap_or(trimmed)
        .trim();
    if stripped.starts_with("10.")
        && stripped.contains('/')
        && stripped.len() >= 7
        && !stripped.contains("..")
        && !stripped
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '?' | '#' | '\\'))
    {
        Some(stripped.to_owned())
    } else {
        None
    }
}

pub fn stripArxivVersion(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((base, ver)) = trimmed.rsplit_once('v')
        && !base.is_empty()
        && !ver.is_empty()
        && ver.bytes().all(|b| b.is_ascii_digit())
    {
        return base.to_owned();
    }
    trimmed.to_owned()
}

pub fn computeCanonicalKey(
    doi: Option<&str>,
    arxivId: Option<&str>,
    pmid: Option<&str>,
    openalexId: Option<&str>,
    source: &str,
    sourceId: &str,
) -> String {
    if let Some(d) = doi.and_then(normalizeDoi) {
        return format!("doi:{}", d.to_ascii_lowercase());
    }
    if let Some(ax) = arxivId.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("arxiv:{}", stripArxivVersion(ax).to_ascii_lowercase());
    }
    if let Some(pm) = pmid.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("pmid:{pm}");
    }
    if let Some(oa) = openalexId.map(str::trim).filter(|s| !s.is_empty()) {
        let short = oa.rsplit('/').next().unwrap_or(oa);
        return format!("openalex:{short}");
    }
    format!("{source}:{sourceId}")
}

pub fn candidateIdentityKeys(item: &PaperCandidate) -> Vec<String> {
    let mut keys = vec![item.canonicalKey.clone()];
    if let Some(d) = item.doi.as_deref().and_then(normalizeDoi) {
        keys.push(format!("doi:{}", d.to_ascii_lowercase()));
    }
    if let Some(ax) = item.arxivId.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        keys.push(format!("arxiv:{}", stripArxivVersion(ax).to_ascii_lowercase()));
    }
    if let Some(pm) = item.pmid.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        keys.push(format!("pmid:{pm}"));
    }
    if let Some(oa) = item.openalexId.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let short = oa.rsplit('/').next().unwrap_or(oa);
        keys.push(format!("openalex:{short}"));
    }
    keys
}

pub fn sanitizeHttpsUrl(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let upgraded = if let Some(rest) = raw.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        raw.to_owned()
    };
    let parsed = url::Url::parse(&upgraded).ok()?;
    if parsed.scheme() == "https" && parsed.username().is_empty() && parsed.password().is_none() {
        Some(parsed.to_string())
    } else {
        None
    }
}

pub fn collapseWhitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn decodeXmlEntityRef(refEvt: &BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = refEvt.resolve_char_ref() {
        return ch.to_string();
    }
    match refEvt.as_ref() {
        "lt" => "<".to_owned(),
        "gt" => ">".to_owned(),
        "amp" => "&".to_owned(),
        "apos" => "'".to_owned(),
        "quot" => "\"".to_owned(),
        other => format!("&{other};"),
    }
}

fn mergeCandidate(existing: &mut PaperCandidate, incoming: PaperCandidate) {
    if existing.doi.is_none() {
        existing.doi = incoming.doi;
    }
    if existing.arxivId.is_none() {
        existing.arxivId = incoming.arxivId;
    }
    if existing.pmid.is_none() {
        existing.pmid = incoming.pmid;
    }
    if existing.pmcid.is_none() {
        existing.pmcid = incoming.pmcid;
    }
    if existing.openalexId.is_none() {
        existing.openalexId = incoming.openalexId;
    }
    if existing
        .abstractText
        .as_deref()
        .is_none_or(|a| a.trim().is_empty())
    {
        existing.abstractText = incoming.abstractText;
    }
    if existing.authors.is_empty() {
        existing.authors = incoming.authors;
    }
    if existing.year.is_none() {
        existing.year = incoming.year;
    }
    if existing.publishedAt.is_none() {
        existing.publishedAt = incoming.publishedAt;
    }
    if existing.updatedAt.is_none() {
        existing.updatedAt = incoming.updatedAt;
    }
    if existing.venue.is_none() {
        existing.venue = incoming.venue;
    }
    if existing.citationCount.is_none() {
        existing.citationCount = incoming.citationCount;
    }
    if existing.referencedWorks.is_empty() {
        existing.referencedWorks = incoming.referencedWorks;
    }
    for cat in incoming.categories {
        if !existing.categories.contains(&cat) {
            existing.categories.push(cat);
        }
    }
    existing.isOpenAccess |= incoming.isOpenAccess;
    if existing.pdfUrl.is_none() {
        existing.pdfUrl = incoming.pdfUrl;
    }
    if existing.oaUrl.is_none() {
        existing.oaUrl = incoming.oaUrl;
    }
    if existing.fulltextXmlUrl.is_none() {
        existing.fulltextXmlUrl = incoming.fulltextXmlUrl;
    }
    if existing.landingUrl.is_none() {
        existing.landingUrl = incoming.landingUrl;
    }
}

pub fn deduplicateCandidates(items: Vec<PaperCandidate>) -> Vec<PaperCandidate> {
    let mut out: Vec<PaperCandidate> = Vec::with_capacity(items.len());
    let mut keyIndex: HashMap<String, usize> = HashMap::new();

    for item in items {
        let keys = candidateIdentityKeys(&item);
        if let Some(&idx) = keys.iter().find_map(|k| keyIndex.get(k)) {
            mergeCandidate(&mut out[idx], item);
            for k in candidateIdentityKeys(&out[idx]) {
                keyIndex.entry(k).or_insert(idx);
            }
        } else {
            let idx = out.len();
            for k in keys {
                keyIndex.entry(k).or_insert(idx);
            }
            out.push(item);
        }
    }
    out
}

pub async fn searchAcademicSources(
    outbound: &ScienceOutbound,
    query: &SourceSearchQuery,
    cancel: &CancellationToken,
) -> ScienceResult<SourceSearchResult> {
    let limit = query.limit.unwrap_or(10).clamp(1, 50);

    // 1. 显式 DOI 精确查询优先走 OpenAlex + Crossref 互补，并尝试 Europe PMC OA 查找
    if let Some(rawDoi) = query.doi.as_deref()
        && let Some(doi) = normalizeDoi(rawDoi)
        && query.snowballMode.is_none()
        && query.query.as_deref().is_none_or(|q| q.trim().is_empty())
    {
        let mut candidate = openalex::lookupByDoi(outbound, &doi, cancel).await?;
        if candidate.pdfUrl.is_none()
            && let Ok(Some(epmc)) = biorxiv::lookupEuropePmcByDoi(outbound, &doi, cancel).await
        {
            if let Some(pdf) = epmc.pdfUrl {
                candidate.pdfUrl = Some(pdf);
                candidate.isOpenAccess = true;
            }
            if candidate.pmcid.is_none() {
                candidate.pmcid = epmc.pmcid;
            }
            if candidate.fulltextXmlUrl.is_none() {
                candidate.fulltextXmlUrl = epmc.fulltextXmlUrl;
            }
        }
        return Ok(SourceSearchResult {
            totalReturned: 1,
            items: vec![candidate],
            warnings: Vec::new(),
        });
    }

    // 2. 引文滚雪球（正向施引 / 反向参考文献）由 OpenAlex 原生承担
    if let Some(mode) = query.snowballMode {
        let target = query
            .targetWorkId
            .as_deref()
            .or(query.doi.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ScienceError::bad("引文滚雪球查询必须提供 targetWorkId 或 doi"))?;
        let items = openalex::snowballWorks(outbound, target, mode, limit, cancel).await?;
        return Ok(SourceSearchResult {
            totalReturned: items.len(),
            items,
            warnings: Vec::new(),
        });
    }

    let sources = if query.sources.is_empty() {
        vec![
            AcademicSource::Openalex,
            AcademicSource::Arxiv,
            AcademicSource::Pubmed,
        ]
    } else {
        query.sources.clone()
    };

    let futs = sources.iter().map(|&src| {
        let q = query.clone();
        async move {
            let res = match src {
                AcademicSource::Arxiv => arxiv::search(outbound, &q, limit, cancel).await,
                AcademicSource::Biorxiv => {
                    biorxiv::search(outbound, "biorxiv", &q, limit, cancel).await
                }
                AcademicSource::Medrxiv => {
                    biorxiv::search(outbound, "medrxiv", &q, limit, cancel).await
                }
                AcademicSource::Pubmed => pubmed::search(outbound, &q, limit, cancel).await,
                AcademicSource::Openalex => openalex::search(outbound, &q, limit, cancel).await,
            };
            (src, res)
        }
    });

    let outcomes = futures_util::future::join_all(futs).await;
    let mut collected = Vec::new();
    let mut warnings = Vec::new();
    let mut firstErr: Option<ScienceError> = None;
    let mut anySuccess = false;

    for (src, res) in outcomes {
        match res {
            Ok(list) => {
                anySuccess = true;
                collected.extend(list);
            }
            Err(err) => {
                if err.code == "CANCELLED" {
                    return Err(err);
                }
                warnings.push(SourceSearchWarning {
                    source: src.asStr().to_owned(),
                    message: err.message.clone(),
                });
                if firstErr.is_none() {
                    firstErr = Some(err);
                }
            }
        }
    }

    if !anySuccess
        && let Some(err) = firstErr
    {
        return Err(err);
    }

    let deduped = deduplicateCandidates(collected);
    Ok(SourceSearchResult {
        totalReturned: deduped.len(),
        items: deduped,
        warnings,
    })
}
