use crate::{
    error::{ScienceError, ScienceResult},
    outbound::ScienceOutbound,
    sources::{
        PaperCandidate, SourceSearchQuery, collapseWhitespace, computeCanonicalKey,
        decodeXmlEntityRef, normalizeDoi, sanitizeHttpsUrl,
    },
};
use chrono::{Duration, Utc};
use quick_xml::{Reader, XmlVersion, events::Event};
use tokio_util::sync::CancellationToken;
use url::Url;

const arxivEndpoint: &str = "https://export.arxiv.org/api/query";

pub async fn search(
    outbound: &ScienceOutbound,
    query: &SourceSearchQuery,
    limit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<PaperCandidate>> {
    let mut clauses = Vec::new();
    if let Some(cat) = query
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clauses.push(format!("cat:{cat}"));
    }
    if let Some(author) = query
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clauses.push(format!("au:\"{}\"", author.replace('"', "")));
    }
    if let Some(q) = query
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let cleaned = q.replace('"', " ");
        clauses.push(format!("all:{cleaned}"));
    }
    if clauses.is_empty() {
        return Err(ScienceError::bad("arXiv 检索至少需要提供 query、category 或 author"));
    }

    let searchQuery = clauses.join(" AND ");
    let sortBy = match query.sortBy.as_deref() {
        Some("date") => "submittedDate",
        _ if query.sinceDays.is_some() => "submittedDate",
        _ => "relevance",
    };

    let mut url = Url::parse(arxivEndpoint)?;
    url.query_pairs_mut()
        .append_pair("search_query", &searchQuery)
        .append_pair("start", "0")
        .append_pair("max_results", &limit.clamp(1, 50).to_string())
        .append_pair("sortBy", sortBy)
        .append_pair("sortOrder", "descending");

    let xml = match outbound
        .getApiText(url.as_str(), Some("application/atom+xml, application/xml"), cancel)
        .await
    {
        Ok(text) => text,
        Err(err) if matches!(err.status, 403 | 429 | 500..=599) => {
            return crate::sources::openalex::searchArxivViaOpenalex(outbound, query, limit, cancel)
                .await;
        }
        Err(err) => return Err(err),
    };
    let mut items = parseArxivAtom(&xml)?;

    if let Some(days) = query.sinceDays {
        let cutoff = (Utc::now() - Duration::days(i64::from(days)))
            .format("%Y-%m-%d")
            .to_string();
        items.retain(|item| {
            item.publishedAt
                .as_deref()
                .and_then(|d| d.get(..10))
                .is_none_or(|day| day >= cutoff.as_str())
        });
    }
    if let Some(yf) = query.yearFrom {
        items.retain(|item| item.year.is_none_or(|y| y >= yf));
    }
    if let Some(yt) = query.yearTo {
        items.retain(|item| item.year.is_none_or(|y| y <= yt));
    }
    Ok(items)
}

#[derive(Default)]
struct ArxivEntryAcc {
    idUrl: String,
    title: String,
    summary: String,
    authors: Vec<String>,
    published: String,
    updated: String,
    primaryCategory: Option<String>,
    categories: Vec<String>,
    doi: Option<String>,
    pdfUrl: Option<String>,
    landingUrl: Option<String>,
}

fn parseArxivAtom(xml: &str) -> ScienceResult<Vec<PaperCandidate>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut results = Vec::new();
    let mut inEntry = false;
    let mut inAuthor = false;
    let mut activeField: Option<&'static str> = None;
    let mut currentText = String::new();
    let mut acc = ArxivEntryAcc::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.local_name();
                let tag = name.as_ref();
                match tag {
                    "entry" => {
                        inEntry = true;
                        inAuthor = false;
                        activeField = None;
                        currentText.clear();
                        acc = ArxivEntryAcc::default();
                    }
                    "author" if inEntry => {
                        inAuthor = true;
                    }
                    "id" if inEntry => {
                        activeField = Some("id");
                        currentText.clear();
                    }
                    "title" if inEntry => {
                        activeField = Some("title");
                        currentText.clear();
                    }
                    "summary" if inEntry => {
                        activeField = Some("summary");
                        currentText.clear();
                    }
                    "name" if inEntry && inAuthor => {
                        activeField = Some("authorName");
                        currentText.clear();
                    }
                    "published" if inEntry => {
                        activeField = Some("published");
                        currentText.clear();
                    }
                    "updated" if inEntry => {
                        activeField = Some("updated");
                        currentText.clear();
                    }
                    "doi" if inEntry => {
                        activeField = Some("doi");
                        currentText.clear();
                    }
                    "primary_category" | "category" if inEntry => {
                        applyArxivCategory(&e, tag == "primary_category", &mut acc);
                    }
                    "link" if inEntry => {
                        applyArxivLink(&e, &mut acc);
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if inEntry {
                    let name = e.local_name();
                    let tag = name.as_ref();
                    match tag {
                        "primary_category" | "category" => {
                            applyArxivCategory(&e, tag == "primary_category", &mut acc);
                        }
                        "link" => applyArxivLink(&e, &mut acc),
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(e)) if inEntry && activeField.is_some() => {
                currentText.push_str(&e.xml10_content());
            }
            Ok(Event::CData(e)) if inEntry && activeField.is_some() => {
                currentText.push_str(&e.xml10_content());
            }
            Ok(Event::GeneralRef(e)) if inEntry && activeField.is_some() => {
                currentText.push_str(&decodeXmlEntityRef(&e));
            }
            Ok(Event::End(e)) => {
                let name = e.local_name();
                let tag = name.as_ref();
                if tag == "entry" && inEntry {
                    if let Some(candidate) = finalizeArxivEntry(acc) {
                        results.push(candidate);
                    }
                    acc = ArxivEntryAcc::default();
                    inEntry = false;
                    inAuthor = false;
                    activeField = None;
                } else if tag == "author" && inEntry {
                    inAuthor = false;
                } else if inEntry && let Some(field) = activeField.take() {
                    let text = collapseWhitespace(&currentText);
                    match field {
                        "id" => acc.idUrl = text,
                        "title" => acc.title = text,
                        "summary" => acc.summary = text,
                        "authorName" if !text.is_empty() => acc.authors.push(text),
                        "published" => acc.published = text,
                        "updated" => acc.updated = text,
                        "doi" => acc.doi = normalizeDoi(&text),
                        _ => {}
                    }
                    currentText.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ScienceError::badGateway(format!(
                    "解析 arXiv Atom XML 失败：{err}"
                )));
            }
            _ => {}
        }
    }
    Ok(results)
}

fn applyArxivCategory(
    e: &quick_xml::events::BytesStart<'_>,
    isPrimary: bool,
    acc: &mut ArxivEntryAcc,
) {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == "term"
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            let term = val.trim().to_owned();
            if !term.is_empty() {
                if isPrimary && acc.primaryCategory.is_none() {
                    acc.primaryCategory = Some(term.clone());
                }
                if !acc.categories.contains(&term) {
                    acc.categories.push(term);
                }
            }
        }
    }
}

fn applyArxivLink(e: &quick_xml::events::BytesStart<'_>, acc: &mut ArxivEntryAcc) {
    let mut href = None;
    let mut title = None;
    let mut rel = None;
    for attr in e.attributes().flatten() {
        let key = attr.key.local_name();
        if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
            match key.as_ref() {
                "href" => href = Some(val.into_owned()),
                "title" => title = Some(val.into_owned()),
                "rel" => rel = Some(val.into_owned()),
                _ => {}
            }
        }
    }
    if title.as_deref() == Some("pdf")
        && let Some(safe) = sanitizeHttpsUrl(href.as_deref())
    {
        acc.pdfUrl = Some(safe);
    } else if rel.as_deref() == Some("alternate")
        && let Some(safe) = sanitizeHttpsUrl(href.as_deref())
    {
        acc.landingUrl = Some(safe);
    }
}

fn finalizeArxivEntry(acc: ArxivEntryAcc) -> Option<PaperCandidate> {
    if acc.title.is_empty() {
        return None;
    }
    let arxivId = acc
        .idUrl
        .trim()
        .rsplit('/')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)?;
    let pdfUrl = acc
        .pdfUrl
        .or_else(|| sanitizeHttpsUrl(Some(&format!("https://arxiv.org/pdf/{arxivId}"))));
    let landingUrl = acc
        .landingUrl
        .or_else(|| sanitizeHttpsUrl(Some(&format!("https://arxiv.org/abs/{arxivId}"))));
    let year = acc
        .published
        .get(..4)
        .and_then(|s| s.parse::<i32>().ok());
    let venue = match acc.primaryCategory.as_deref() {
        Some(cat) => Some(format!("arXiv ({cat})")),
        None => Some("arXiv".to_owned()),
    };
    let canonicalKey = computeCanonicalKey(
        acc.doi.as_deref(),
        Some(&arxivId),
        None,
        None,
        "arxiv",
        &arxivId,
    );

    Some(PaperCandidate {
        source: "arxiv".to_owned(),
        sourceId: arxivId.clone(),
        canonicalKey,
        arxivId: Some(arxivId),
        doi: acc.doi,
        pmid: None,
        pmcid: None,
        openalexId: None,
        title: acc.title,
        abstractText: (!acc.summary.is_empty()).then_some(acc.summary),
        authors: acc.authors,
        year,
        publishedAt: (!acc.published.is_empty()).then_some(acc.published),
        updatedAt: (!acc.updated.is_empty()).then_some(acc.updated),
        venue,
        categories: acc.categories,
        citationCount: None,
        referencedWorks: Vec::new(),
        isOpenAccess: true,
        oaUrl: pdfUrl.clone(),
        pdfUrl,
        fulltextXmlUrl: None,
        landingUrl,
    })
}
