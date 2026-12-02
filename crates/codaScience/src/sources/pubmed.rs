use crate::{
    error::{ScienceError, ScienceResult},
    outbound::ScienceOutbound,
    sources::{
        PaperCandidate, SourceSearchQuery, collapseWhitespace, computeCanonicalKey,
        decodeXmlEntityRef, normalizeDoi, sanitizeHttpsUrl,
    },
};
use quick_xml::{Reader, XmlVersion, events::Event};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;
use url::Url;

const pubmedEsearchEndpoint: &str = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi";
const pubmedEfetchEndpoint: &str = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi";
const europePmcSearchEndpoint: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest/search";

#[derive(Debug, Deserialize)]
struct EsearchResponse {
    #[serde(default)]
    esearchresult: EsearchResult,
}

#[derive(Debug, Default, Deserialize)]
struct EsearchResult {
    #[serde(default)]
    idlist: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct EpmcMedResponse {
    #[serde(default)]
    resultList: EpmcMedResultList,
}

#[derive(Debug, Default, Deserialize)]
struct EpmcMedResultList {
    #[serde(default)]
    result: Vec<EpmcMedEntry>,
}

#[derive(Debug, Deserialize)]
struct EpmcMedEntry {
    #[serde(default)]
    pmid: Option<String>,
    #[serde(default)]
    pmcid: Option<String>,
    #[serde(default)]
    doi: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    abstractText: Option<String>,
    #[serde(default)]
    authorString: Option<String>,
    #[serde(default)]
    pubYear: Option<String>,
    #[serde(default)]
    firstPublicationDate: Option<String>,
    #[serde(default)]
    journalTitle: Option<String>,
    #[serde(default)]
    isOpenAccess: Option<String>,
}

pub async fn search(
    outbound: &ScienceOutbound,
    query: &SourceSearchQuery,
    limit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<PaperCandidate>> {
    let mut termParts = Vec::new();
    if let Some(q) = query
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        termParts.push(format!("({q})"));
    }
    if let Some(journal) = query
        .journal
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        termParts.push(format!("\"{}\"[Journal]", journal.replace('"', "")));
    }
    if let Some(cat) = query
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        termParts.push(format!("\"{}\"[MeSH Terms]", cat.replace('"', "")));
    }
    if let Some(author) = query
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        termParts.push(format!("{}[Author]", author.replace('"', "")));
    }
    if let (Some(yf), Some(yt)) = (query.yearFrom, query.yearTo) {
        termParts.push(format!("{yf}:{yt}[PDAT]"));
    } else if let Some(yf) = query.yearFrom {
        termParts.push(format!("{yf}:3000[PDAT]"));
    } else if let Some(yt) = query.yearTo {
        termParts.push(format!("1900:{yt}[PDAT]"));
    }
    if termParts.is_empty() {
        return Err(ScienceError::bad("PubMed 检索至少需要提供 query、journal、category 或 author"));
    }
    let term = termParts.join(" AND ");
    let sort = match query.sortBy.as_deref() {
        Some("date") => "pub+date",
        _ if query.sinceDays.is_some() => "pub+date",
        _ => "relevance",
    };

    let mut searchUrl = Url::parse(pubmedEsearchEndpoint)?;
    {
        let mut qp = searchUrl.query_pairs_mut();
        qp.append_pair("db", "pubmed")
            .append_pair("retmode", "json")
            .append_pair("retmax", &limit.clamp(1, 50).to_string())
            .append_pair("sort", sort)
            .append_pair("term", &term);
        if let Some(days) = query.sinceDays {
            qp.append_pair("reldate", &days.clamp(1, 3650).to_string())
                .append_pair("datetype", "pdat");
        }
    }

    let esearch: EsearchResponse = match outbound.getApiJson(searchUrl.as_str(), cancel).await {
        Ok(res) => res,
        Err(err) if matches!(err.status, 403 | 429 | 500..=599) => {
            return searchPubmedViaEuropePmc(outbound, query, limit, cancel).await;
        }
        Err(err) => return Err(err),
    };
    let pmids: Vec<String> = esearch
        .esearchresult
        .idlist
        .into_iter()
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .collect();
    if pmids.is_empty() {
        return Ok(Vec::new());
    }

    let mut fetchUrl = Url::parse(pubmedEfetchEndpoint)?;
    fetchUrl
        .query_pairs_mut()
        .append_pair("db", "pubmed")
        .append_pair("retmode", "xml")
        .append_pair("id", &pmids.join(","));

    match outbound
        .getApiText(fetchUrl.as_str(), Some("application/xml, text/xml"), cancel)
        .await
    {
        Ok(xml) => parsePubmedXml(&xml),
        Err(err) if matches!(err.status, 403 | 429 | 500..=599) => {
            searchPubmedViaEuropePmc(outbound, query, limit, cancel).await
        }
        Err(err) => Err(err),
    }
}

async fn searchPubmedViaEuropePmc(
    outbound: &ScienceOutbound,
    query: &SourceSearchQuery,
    limit: usize,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<PaperCandidate>> {
    let mut clauses = vec!["SRC:MED".to_owned()];
    if let Some(q) = query
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clauses.push(format!("({q})"));
    }
    if let Some(journal) = query
        .journal
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clauses.push(format!("JOURNAL:\"{}\"", journal.replace('"', "")));
    }
    if let Some(cat) = query
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clauses.push(format!("KW:\"{}\"", cat.replace('"', "")));
    }
    if let Some(author) = query
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clauses.push(format!("AUTH:\"{}\"", author.replace('"', "")));
    }
    match (query.yearFrom, query.yearTo) {
        (Some(yf), Some(yt)) => clauses.push(format!("PUB_YEAR:[{yf} TO {yt}]")),
        (Some(yf), None) => clauses.push(format!("PUB_YEAR:[{yf} TO 3000]")),
        (None, Some(yt)) => clauses.push(format!("PUB_YEAR:[1900 TO {yt}]")),
        (None, None) => {}
    }

    let mut url = Url::parse(europePmcSearchEndpoint)?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("query", &clauses.join(" AND "))
            .append_pair("resultType", "core")
            .append_pair("pageSize", &limit.clamp(1, 50).to_string())
            .append_pair("format", "json");
        if matches!(query.sortBy.as_deref(), Some("date")) || query.sinceDays.is_some() {
            qp.append_pair("sort", "P_PDATE_D desc");
        }
    }

    let resp: EpmcMedResponse = outbound.getApiJson(url.as_str(), cancel).await?;
    let mut out = Vec::with_capacity(resp.resultList.result.len());
    for entry in resp.resultList.result {
        let Some(pmid) = entry.pmid.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(title) = entry
            .title
            .as_deref()
            .map(collapseWhitespace)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let doi = entry.doi.as_deref().and_then(normalizeDoi);
        let pmcid = entry.pmcid.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let authors: Vec<String> = entry
            .authorString
            .as_deref()
            .map(|s| {
                s.trim_end_matches('.')
                    .split(',')
                    .map(collapseWhitespace)
                    .filter(|a| !a.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let year = entry
            .pubYear
            .as_deref()
            .and_then(|y| y.trim().parse::<i32>().ok());
        let fulltextXmlUrl = pmcid.as_deref().and_then(|id| {
            sanitizeHttpsUrl(Some(&format!(
                "https://www.ebi.ac.uk/europepmc/webservices/rest/{id}/fullTextXML"
            )))
        });
        let landingUrl = sanitizeHttpsUrl(Some(&format!("https://pubmed.ncbi.nlm.nih.gov/{pmid}/")));
        let canonicalKey = computeCanonicalKey(
            doi.as_deref(),
            None,
            Some(&pmid),
            None,
            "pubmed",
            &pmid,
        );
        let isOpenAccess = entry.isOpenAccess.as_deref() == Some("Y") || pmcid.is_some();
        out.push(PaperCandidate {
            source: "pubmed".to_owned(),
            sourceId: pmid.clone(),
            canonicalKey,
            arxivId: None,
            doi,
            pmid: Some(pmid),
            pmcid,
            openalexId: None,
            title,
            abstractText: entry
                .abstractText
                .as_deref()
                .map(collapseWhitespace)
                .filter(|s| !s.is_empty()),
            authors,
            year,
            publishedAt: entry.firstPublicationDate,
            updatedAt: None,
            venue: entry
                .journalTitle
                .as_deref()
                .map(collapseWhitespace)
                .filter(|s| !s.is_empty()),
            categories: Vec::new(),
            citationCount: None,
            referencedWorks: Vec::new(),
            isOpenAccess,
            oaUrl: fulltextXmlUrl.clone(),
            pdfUrl: None,
            fulltextXmlUrl,
            landingUrl,
        });
    }
    Ok(out)
}

#[derive(Default)]
struct PubmedArticleAcc {
    pmid: String,
    title: String,
    abstractSections: Vec<(Option<String>, String)>,
    authors: Vec<String>,
    journalTitle: Option<String>,
    journalIso: Option<String>,
    year: Option<i32>,
    publishedDate: Option<String>,
    doi: Option<String>,
    pmcid: Option<String>,
    meshTerms: Vec<String>,
}

fn parsePubmedXml(xml: &str) -> ScienceResult<Vec<PaperCandidate>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut results = Vec::new();
    let mut inArticle = false;
    let mut inAuthor = false;
    let mut inJournalPubDate = false;
    let mut inMedlineCitation = false;
    let mut inPubmedData = false;
    let mut activeField: Option<&'static str> = None;
    let mut activeLabel: Option<String> = None;
    let mut activeIdType: Option<String> = None;
    let mut buf = String::new();
    let mut acc = PubmedArticleAcc::default();
    let mut curLastName = String::new();
    let mut curForeName = String::new();
    let mut curCollective = String::new();
    let mut pubYear = String::new();
    let mut pubMonth = String::new();
    let mut pubDay = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.local_name();
                let tag = name.as_ref();
                match tag {
                    "PubmedArticle" => {
                        inArticle = true;
                        inAuthor = false;
                        inJournalPubDate = false;
                        inMedlineCitation = false;
                        inPubmedData = false;
                        activeField = None;
                        acc = PubmedArticleAcc::default();
                    }
                    "MedlineCitation" if inArticle => inMedlineCitation = true,
                    "PubmedData" if inArticle => inPubmedData = true,
                    "PMID" if inArticle && inMedlineCitation && acc.pmid.is_empty() => {
                        activeField = Some("pmid");
                        buf.clear();
                    }
                    "ArticleTitle" if inArticle => {
                        activeField = Some("articleTitle");
                        buf.clear();
                    }
                    "AbstractText" if inArticle => {
                        activeField = Some("abstractText");
                        activeLabel = attrValue(&e, "Label");
                        buf.clear();
                    }
                    "Author" if inArticle => {
                        inAuthor = true;
                        curLastName.clear();
                        curForeName.clear();
                        curCollective.clear();
                    }
                    "LastName" if inAuthor => {
                        activeField = Some("lastName");
                        buf.clear();
                    }
                    "ForeName" if inAuthor => {
                        activeField = Some("foreName");
                        buf.clear();
                    }
                    "CollectiveName" if inAuthor => {
                        activeField = Some("collectiveName");
                        buf.clear();
                    }
                    "Title" if inArticle && inMedlineCitation && acc.journalTitle.is_none() => {
                        activeField = Some("journalTitle");
                        buf.clear();
                    }
                    "ISOAbbreviation" if inArticle && acc.journalIso.is_none() => {
                        activeField = Some("journalIso");
                        buf.clear();
                    }
                    "PubDate" if inArticle && inMedlineCitation && acc.year.is_none() => {
                        inJournalPubDate = true;
                        pubYear.clear();
                        pubMonth.clear();
                        pubDay.clear();
                    }
                    "Year" if inJournalPubDate => {
                        activeField = Some("pubYear");
                        buf.clear();
                    }
                    "Month" if inJournalPubDate => {
                        activeField = Some("pubMonth");
                        buf.clear();
                    }
                    "Day" if inJournalPubDate => {
                        activeField = Some("pubDay");
                        buf.clear();
                    }
                    "MedlineDate" if inJournalPubDate => {
                        activeField = Some("medlineDate");
                        buf.clear();
                    }
                    "DescriptorName" if inArticle && inMedlineCitation => {
                        activeField = Some("mesh");
                        buf.clear();
                    }
                    "ArticleId" if inArticle && inPubmedData => {
                        activeField = Some("articleId");
                        activeIdType = attrValue(&e, "IdType");
                        buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) if inArticle && activeField.is_some() => {
                buf.push_str(&e.xml10_content());
            }
            Ok(Event::CData(e)) if inArticle && activeField.is_some() => {
                buf.push_str(&e.xml10_content());
            }
            Ok(Event::GeneralRef(e)) if inArticle && activeField.is_some() => {
                buf.push_str(&decodeXmlEntityRef(&e));
            }
            Ok(Event::End(e)) => {
                let name = e.local_name();
                let tag = name.as_ref();
                match tag {
                    "PubmedArticle" if inArticle => {
                        if let Some(item) = finalizePubmedArticle(acc) {
                            results.push(item);
                        }
                        acc = PubmedArticleAcc::default();
                        inArticle = false;
                        activeField = None;
                    }
                    "MedlineCitation" if inArticle => inMedlineCitation = false,
                    "PubmedData" if inArticle => inPubmedData = false,
                    "Author" if inAuthor => {
                        let authorName = if !curCollective.is_empty() {
                            curCollective.clone()
                        } else if !curLastName.is_empty() && !curForeName.is_empty() {
                            format!("{curForeName} {curLastName}")
                        } else {
                            curLastName.clone()
                        };
                        if !authorName.trim().is_empty() {
                            acc.authors.push(authorName);
                        }
                        inAuthor = false;
                    }
                    "PubDate" if inJournalPubDate => {
                        if let Ok(y) = pubYear.parse::<i32>() {
                            acc.year = Some(y);
                            let m = normalizeMonth(&pubMonth);
                            let d = pubDay
                                .parse::<u32>()
                                .map(|n| format!("{n:02}"))
                                .unwrap_or_else(|_| "01".to_owned());
                            acc.publishedDate = Some(format!("{y:04}-{m}-{d}"));
                        }
                        inJournalPubDate = false;
                    }
                    "PMID" if activeField == Some("pmid") => {
                        acc.pmid = collapseWhitespace(&buf);
                        activeField = None;
                    }
                    "ArticleTitle" if activeField == Some("articleTitle") => {
                        acc.title = collapseWhitespace(&buf);
                        activeField = None;
                    }
                    "AbstractText" if activeField == Some("abstractText") => {
                        let text = collapseWhitespace(&buf);
                        if !text.is_empty() {
                            acc.abstractSections.push((activeLabel.take(), text));
                        }
                        activeField = None;
                    }
                    "LastName" if activeField == Some("lastName") => {
                        curLastName = collapseWhitespace(&buf);
                        activeField = None;
                    }
                    "ForeName" if activeField == Some("foreName") => {
                        curForeName = collapseWhitespace(&buf);
                        activeField = None;
                    }
                    "CollectiveName" if activeField == Some("collectiveName") => {
                        curCollective = collapseWhitespace(&buf);
                        activeField = None;
                    }
                    "Title" if activeField == Some("journalTitle") => {
                        let t = collapseWhitespace(&buf);
                        if !t.is_empty() {
                            acc.journalTitle = Some(t);
                        }
                        activeField = None;
                    }
                    "ISOAbbreviation" if activeField == Some("journalIso") => {
                        let t = collapseWhitespace(&buf);
                        if !t.is_empty() {
                            acc.journalIso = Some(t);
                        }
                        activeField = None;
                    }
                    "Year" if activeField == Some("pubYear") => {
                        pubYear = collapseWhitespace(&buf);
                        activeField = None;
                    }
                    "Month" if activeField == Some("pubMonth") => {
                        pubMonth = collapseWhitespace(&buf);
                        activeField = None;
                    }
                    "Day" if activeField == Some("pubDay") => {
                        pubDay = collapseWhitespace(&buf);
                        activeField = None;
                    }
                    "MedlineDate" if activeField == Some("medlineDate") => {
                        let md = collapseWhitespace(&buf);
                        if acc.year.is_none()
                            && let Some(y) = md.get(..4).and_then(|s| s.parse::<i32>().ok())
                        {
                            acc.year = Some(y);
                        }
                        activeField = None;
                    }
                    "DescriptorName" if activeField == Some("mesh") => {
                        let term = collapseWhitespace(&buf);
                        if !term.is_empty() && !acc.meshTerms.contains(&term) {
                            acc.meshTerms.push(term);
                        }
                        activeField = None;
                    }
                    "ArticleId" if activeField == Some("articleId") => {
                        let val = collapseWhitespace(&buf);
                        match activeIdType.as_deref() {
                            Some("doi") if acc.doi.is_none() => {
                                acc.doi = normalizeDoi(&val);
                            }
                            Some("pmc") if acc.pmcid.is_none() && !val.is_empty() => {
                                acc.pmcid = Some(val);
                            }
                            _ => {}
                        }
                        activeIdType = None;
                        activeField = None;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ScienceError::badGateway(format!(
                    "解析 PubMed XML 失败：{err}"
                )));
            }
            _ => {}
        }
    }
    Ok(results)
}

fn attrValue(e: &quick_xml::events::BytesStart<'_>, target: &str) -> Option<String> {
    e.attributes().flatten().find_map(|attr| {
        (attr.key.local_name().as_ref() == target)
            .then(|| {
                attr.normalized_value(XmlVersion::Implicit1_0)
                    .ok()
                    .map(|v| v.into_owned())
            })
            .flatten()
    })
}

fn normalizeMonth(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "01" | "jan" | "january" => "01",
        "2" | "02" | "feb" | "february" => "02",
        "3" | "03" | "mar" | "march" => "03",
        "4" | "04" | "apr" | "april" => "04",
        "5" | "05" | "may" => "05",
        "6" | "06" | "jun" | "june" => "06",
        "7" | "07" | "jul" | "july" => "07",
        "8" | "08" | "aug" | "august" => "08",
        "9" | "09" | "sep" | "september" => "09",
        "10" | "oct" | "october" => "10",
        "11" | "nov" | "november" => "11",
        "12" | "dec" | "december" => "12",
        _ => "01",
    }
}

fn finalizePubmedArticle(acc: PubmedArticleAcc) -> Option<PaperCandidate> {
    if acc.pmid.is_empty() || acc.title.is_empty() {
        return None;
    }
    let abstractText = if acc.abstractSections.is_empty() {
        None
    } else {
        let joined = acc
            .abstractSections
            .into_iter()
            .map(|(label, text)| match label {
                Some(l) if !l.trim().is_empty() => format!("{}: {}", l.trim(), text),
                _ => text,
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        Some(joined)
    };
    let fulltextXmlUrl = acc.pmcid.as_deref().and_then(|pmcid| {
        sanitizeHttpsUrl(Some(&format!(
            "https://www.ebi.ac.uk/europepmc/webservices/rest/{pmcid}/fullTextXML"
        )))
    });
    let landingUrl = sanitizeHttpsUrl(Some(&format!("https://pubmed.ncbi.nlm.nih.gov/{}/", acc.pmid)));
    let canonicalKey = computeCanonicalKey(
        acc.doi.as_deref(),
        None,
        Some(&acc.pmid),
        None,
        "pubmed",
        &acc.pmid,
    );

    Some(PaperCandidate {
        source: "pubmed".to_owned(),
        sourceId: acc.pmid.clone(),
        canonicalKey,
        arxivId: None,
        doi: acc.doi,
        pmid: Some(acc.pmid),
        pmcid: acc.pmcid.clone(),
        openalexId: None,
        title: acc.title,
        abstractText,
        authors: acc.authors,
        year: acc.year,
        publishedAt: acc.publishedDate,
        updatedAt: None,
        venue: acc.journalTitle.or(acc.journalIso),
        categories: acc.meshTerms,
        citationCount: None,
        referencedWorks: Vec::new(),
        isOpenAccess: acc.pmcid.is_some(),
        oaUrl: fulltextXmlUrl.clone(),
        pdfUrl: None,
        fulltextXmlUrl,
        landingUrl,
    })
}

/// 将 Europe PMC JATS fullTextXML 转为带章节标题与段落的结构化 Markdown。
pub async fn fetchEuropePmcFullTextMarkdown(
    outbound: &ScienceOutbound,
    pmcid: &str,
    cancel: &CancellationToken,
) -> ScienceResult<String> {
    let clean = pmcid.trim();
    if clean.is_empty()
        || !clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(ScienceError::bad("PMCID 格式无效"));
    }
    let url = format!("https://www.ebi.ac.uk/europepmc/webservices/rest/{clean}/fullTextXML");
    let xml = outbound
        .getApiText(&url, Some("application/xml, text/xml"), cancel)
        .await?;
    Ok(parseJatsFulltextToMarkdown(&xml))
}

fn parseJatsFulltextToMarkdown(xml: &str) -> String {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut out = String::new();
    let mut inBody = false;
    let mut inArticleTitle = false;
    let mut secDepth: usize = 0;
    let mut inSecTitle = false;
    let mut inPara = false;
    let mut curText = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.local_name();
                let tag = name.as_ref();
                match tag {
                    "article-title" if !inBody => {
                        inArticleTitle = true;
                        curText.clear();
                    }
                    "body" => inBody = true,
                    "sec" if inBody => secDepth += 1,
                    "title" if inBody && secDepth > 0 && !inPara => {
                        inSecTitle = true;
                        curText.clear();
                    }
                    "p" if inBody && !inSecTitle => {
                        inPara = true;
                        curText.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) if inArticleTitle || inSecTitle || inPara => {
                curText.push_str(&e.xml10_content());
            }
            Ok(Event::CData(e)) if inArticleTitle || inSecTitle || inPara => {
                curText.push_str(&e.xml10_content());
            }
            Ok(Event::GeneralRef(e)) if inArticleTitle || inSecTitle || inPara => {
                curText.push_str(&decodeXmlEntityRef(&e));
            }
            Ok(Event::End(e)) => {
                let name = e.local_name();
                let tag = name.as_ref();
                match tag {
                    "article-title" if inArticleTitle => {
                        let t = collapseWhitespace(&curText);
                        if !t.is_empty() {
                            out.push_str("# ");
                            out.push_str(&t);
                            out.push_str("\n\n");
                        }
                        inArticleTitle = false;
                        curText.clear();
                    }
                    "body" => inBody = false,
                    "sec" if inBody => secDepth = secDepth.saturating_sub(1),
                    "title" if inSecTitle => {
                        let t = collapseWhitespace(&curText);
                        if !t.is_empty() {
                            let hashes = "#".repeat((secDepth + 1).clamp(2, 4));
                            out.push_str(&format!("{hashes} {t}\n\n"));
                        }
                        inSecTitle = false;
                        curText.clear();
                    }
                    "p" if inPara => {
                        let t = collapseWhitespace(&curText);
                        if !t.is_empty() {
                            out.push_str(&t);
                            out.push_str("\n\n");
                        }
                        inPara = false;
                        curText.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}
