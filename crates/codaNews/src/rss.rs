use crate::{
    NewsSource, NewsSourceKind,
    db::NewLocalItem,
    error::{NewsError, NewsResult},
    nowMs,
};
use chrono::DateTime;
use encoding_rs::Encoding;
use quick_xml::{
    Reader,
    events::{BytesRef, Event},
};
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::LazyLock};
use url::Url;

const maxFeedItemsPerFetch: usize = 100;
const maxOpmlBytes: usize = 2 * 1024 * 1024;
const maxOpmlOutlines: usize = 200;

#[derive(Debug, Clone)]
pub struct ParsedFeed {
    pub title: String,
    pub kind: NewsSourceKind,
    pub items: Vec<NewLocalItem>,
}

#[derive(Debug, Clone)]
pub struct OpmlOutline {
    pub title: String,
    pub feedUrl: String,
    pub siteUrl: Option<String>,
    pub groupName: String,
}

pub fn decodeFeedBytes(bytes: &[u8], contentType: Option<&str>) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    if let Some(ct) = contentType
        && let Some(label) = extractCharsetLabel(ct)
        && let Some(enc) = Encoding::for_label(label.as_bytes())
    {
        let (cow, _, _) = enc.decode(bytes);
        return cow.into_owned();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
    static xmlEncodingRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<\?xml[^>]*encoding\s*=\s*["']([^"']+)["']"#).expect("valid regex")
    });
    if let Some(caps) = xmlEncodingRe.captures(&head)
        && let Some(enc) = Encoding::for_label(caps[1].trim().as_bytes())
    {
        let (cow, _, _) = enc.decode(bytes);
        return cow.into_owned();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn extractCharsetLabel(header: &str) -> Option<&str> {
    for part in header.split(';').skip(1) {
        let trimmed = part.trim();
        if let Some(rest) = trimmed.strip_prefix("charset=").or_else(|| trimmed.strip_prefix("CHARSET=")) {
            return Some(rest.trim().trim_matches('"').trim_matches('\''));
        }
    }
    None
}

pub fn canonicalizeUrl(raw: &str) -> Option<String> {
    let mut parsed = Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    parsed.set_fragment(None);
    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| {
            let lower = k.to_ascii_lowercase();
            !(lower.starts_with("utm_")
                || matches!(
                    lower.as_str(),
                    "fbclid" | "gclid" | "mc_cid" | "mc_eid" | "ref" | "spm"
                ))
        })
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        parsed.set_query(None);
    } else {
        let mut pairs = parsed.query_pairs_mut();
        pairs.clear();
        for (k, v) in kept {
            pairs.append_pair(&k, &v);
        }
    }
    let mut out = parsed.to_string();
    if parsed.path().len() > 1 && parsed.query().is_none() && out.ends_with('/') {
        out.pop();
    }
    Some(out)
}

fn resolveItemUrl(base: &Url, raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let resolved = base.join(trimmed).ok()?;
    if !matches!(resolved.scheme(), "http" | "https") {
        return None;
    }
    if !resolved.username().is_empty() || resolved.password().is_some() {
        return None;
    }
    let rawUrl = resolved.to_string();
    let canonical = canonicalizeUrl(&rawUrl)?;
    Some((rawUrl, canonical))
}

fn computeLocalItemId(sourceId: &str, canonicalUrl: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(sourceId.as_bytes());
    hasher.update([0u8]);
    hasher.update(canonicalUrl.as_bytes());
    let digest = hasher.finalize();
    format!("local:{}", hex::encode(&digest[..16]))
}

fn stripHtmlToPlain(input: &str, maxChars: usize) -> String {
    static tagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").expect("valid regex"));
    let withoutTags = tagRe.replace_all(input, " ");
    let decoded = decodeHtmlEntities(&withoutTags);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    truncateChars(&collapsed, maxChars)
}

fn truncateChars(text: &str, maxChars: usize) -> String {
    let mut chars = text.chars();
    let out: String = chars.by_ref().take(maxChars).collect();
    if chars.next().is_some() && maxChars > 1 {
        let shortened: String = out.chars().take(maxChars - 1).collect();
        format!("{shortened}…")
    } else {
        out
    }
}

fn decodeHtmlEntities(input: &str) -> String {
    static entityRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"&(#x?[0-9a-fA-F]+|[a-zA-Z]+);").expect("valid regex"));
    entityRe
        .replace_all(input, |caps: &regex::Captures<'_>| {
            let token = &caps[1];
            match token {
                "amp" => "&".to_owned(),
                "lt" => "<".to_owned(),
                "gt" => ">".to_owned(),
                "quot" => "\"".to_owned(),
                "apos" | "#39" => "'".to_owned(),
                "nbsp" => " ".to_owned(),
                "mdash" => "—".to_owned(),
                "ndash" => "–".to_owned(),
                "hellip" => "…".to_owned(),
                _ if token.starts_with("#x") || token.starts_with("#X") => {
                    u32::from_str_radix(&token[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| caps[0].to_owned())
                }
                _ if token.starts_with('#') => token[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| caps[0].to_owned()),
                _ => caps[0].to_owned(),
            }
        })
        .into_owned()
}

fn decodeXmlEntityRef(refEvt: &BytesRef<'_>) -> String {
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

fn parseTimestampMs(raw: &str, fallback: i64) -> i64 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return dt.timestamp_millis();
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(trimmed) {
        return dt.timestamp_millis();
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return naive.and_utc().timestamp_millis();
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        && let Some(dt) = date.and_hms_opt(0, 0, 0)
    {
        return dt.and_utc().timestamp_millis();
    }
    fallback
}

#[derive(Deserialize)]
struct RawJsonFeed {
    title: Option<String>,
    items: Option<Vec<RawJsonFeedItem>>,
}

#[derive(Deserialize)]
struct RawJsonFeedAuthor {
    name: Option<String>,
}

#[derive(Deserialize)]
struct RawJsonFeedItem {
    url: Option<String>,
    external_url: Option<String>,
    title: Option<String>,
    summary: Option<String>,
    content_text: Option<String>,
    content_html: Option<String>,
    date_published: Option<String>,
    date_modified: Option<String>,
    authors: Option<Vec<RawJsonFeedAuthor>>,
    author: Option<RawJsonFeedAuthor>,
}

pub fn parseFeed(
    bytes: &[u8],
    contentType: Option<&str>,
    feedUrl: &str,
    sourceId: &str,
    sourceTitleFallback: &str,
) -> NewsResult<ParsedFeed> {
    let baseUrl = Url::parse(feedUrl)?;
    let decoded = decodeFeedBytes(bytes, contentType);
    let trimmed = decoded.trim_start();
    let now = nowMs();

    if trimmed.starts_with('{') {
        let raw: RawJsonFeed = serde_json::from_str(trimmed)
            .map_err(|err| NewsError::feedInvalid(format!("JSON Feed 格式无效：{err}")))?;
        let feedTitle = raw
            .title
            .as_deref()
            .map(|t| stripHtmlToPlain(t, 120))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| sourceTitleFallback.to_owned());
        let rawItems = raw.items.ok_or_else(|| NewsError::feedInvalid("JSON Feed 缺少 items 字段"))?;
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for item in rawItems {
            if items.len() >= maxFeedItemsPerFetch {
                break;
            }
            let Some(linkRaw) = item.url.as_deref().or(item.external_url.as_deref()) else {
                continue;
            };
            let Some((url, canonicalUrl)) = resolveItemUrl(&baseUrl, linkRaw) else {
                continue;
            };
            if !seen.insert(canonicalUrl.clone()) {
                continue;
            }
            let title = item
                .title
                .as_deref()
                .map(|t| stripHtmlToPlain(t, 300))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| url.clone());
            let summary = item
                .summary
                .as_deref()
                .or(item.content_text.as_deref())
                .or(item.content_html.as_deref())
                .map(|s| stripHtmlToPlain(s, 4000))
                .filter(|s| !s.is_empty());
            let author = item
                .authors
                .as_ref()
                .and_then(|list| list.first())
                .and_then(|a| a.name.as_deref())
                .or_else(|| item.author.as_ref().and_then(|a| a.name.as_deref()))
                .map(|a| stripHtmlToPlain(a, 120))
                .filter(|a| !a.is_empty());
            let publishedAt = item
                .date_published
                .as_deref()
                .or(item.date_modified.as_deref())
                .map(|d| parseTimestampMs(d, now))
                .unwrap_or(now);

            items.push(NewLocalItem {
                id: computeLocalItemId(sourceId, &canonicalUrl),
                sourceId: sourceId.to_owned(),
                sourceName: feedTitle.clone(),
                url,
                canonicalUrl,
                originalTitle: title,
                summary,
                author,
                publishedAt,
                fetchedAt: now,
            });
        }
        return Ok(ParsedFeed {
            title: feedTitle,
            kind: NewsSourceKind::JsonFeed,
            items,
        });
    }

    parseXmlFeed(trimmed, &baseUrl, sourceId, sourceTitleFallback, now)
}

#[derive(Default)]
struct XmlItemBuilder {
    title: String,
    link: String,
    linkDone: bool,
    summary: String,
    content: String,
    author: String,
    published: String,
    updated: String,
}

fn parseXmlFeed(
    xml: &str,
    baseUrl: &Url,
    sourceId: &str,
    sourceTitleFallback: &str,
    now: i64,
) -> NewsResult<ParsedFeed> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut kind: Option<NewsSourceKind> = None;
    let mut feedTitle = String::new();
    let mut tagStack: Vec<String> = Vec::new();
    let mut itemDepth: Option<usize> = None;
    let mut currentItem = XmlItemBuilder::default();
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if kind.is_none() && tagStack.is_empty() {
                    if name == "rss" || name == "rdf" {
                        kind = Some(NewsSourceKind::Rss);
                    } else if name == "feed" {
                        kind = Some(NewsSourceKind::Atom);
                    }
                }
                if itemDepth.is_none() {
                    let parent = tagStack.last().map(String::as_str);
                    let enterRssItem = kind == Some(NewsSourceKind::Rss)
                        && name == "item"
                        && matches!(parent, Some("channel" | "rdf" | "rss"));
                    let enterAtomEntry = kind == Some(NewsSourceKind::Atom)
                        && name == "entry"
                        && parent == Some("feed");
                    if enterRssItem || enterAtomEntry {
                        itemDepth = Some(tagStack.len());
                        currentItem = XmlItemBuilder::default();
                    }
                }
                tagStack.push(name.clone());
                if kind == Some(NewsSourceKind::Atom)
                    && itemDepth.is_some_and(|d| tagStack.len() == d + 2)
                    && name == "link"
                {
                    extractAtomLink(e, &mut currentItem.link);
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if kind == Some(NewsSourceKind::Atom)
                    && itemDepth.is_some_and(|d| tagStack.len() == d + 1)
                    && name == "link"
                {
                    extractAtomLink(e, &mut currentItem.link);
                }
            }
            Ok(Event::Text(ref e)) => {
                let text = e.as_ref();
                appendXmlText(
                    text,
                    kind,
                    &tagStack,
                    itemDepth,
                    &mut feedTitle,
                    &mut currentItem,
                );
            }
            Ok(Event::CData(ref e)) => {
                let text = e.as_ref();
                appendXmlText(
                    text,
                    kind,
                    &tagStack,
                    itemDepth,
                    &mut feedTitle,
                    &mut currentItem,
                );
            }
            Ok(Event::GeneralRef(ref e)) => {
                let text = decodeXmlEntityRef(e);
                appendXmlText(
                    &text,
                    kind,
                    &tagStack,
                    itemDepth,
                    &mut feedTitle,
                    &mut currentItem,
                );
            }
            Ok(Event::End(ref e)) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if let Some(depth) = itemDepth {
                    if tagStack.len() == depth + 2
                        && tagStack[depth + 1] == "link"
                        && name == "link"
                        && !currentItem.link.trim().is_empty()
                    {
                        currentItem.linkDone = true;
                    } else if tagStack.len() == depth + 1
                        && tagStack[depth] == name
                        && (name == "item" || name == "entry")
                    {
                        itemDepth = None;
                        if items.len() < maxFeedItemsPerFetch
                            && let Some((url, canonicalUrl)) =
                                resolveItemUrl(baseUrl, &currentItem.link)
                            && seen.insert(canonicalUrl.clone())
                        {
                            let resolvedFeedTitle = {
                                let clean = stripHtmlToPlain(&feedTitle, 120);
                                if clean.is_empty() {
                                    sourceTitleFallback.to_owned()
                                } else {
                                    clean
                                }
                            };
                            let title = {
                                let clean = stripHtmlToPlain(&currentItem.title, 300);
                                if clean.is_empty() {
                                    url.clone()
                                } else {
                                    clean
                                }
                            };
                            let summaryRaw = if !currentItem.summary.trim().is_empty() {
                                currentItem.summary.as_str()
                            } else {
                                currentItem.content.as_str()
                            };
                            let summary = {
                                let clean = stripHtmlToPlain(summaryRaw, 4000);
                                (!clean.is_empty()).then_some(clean)
                            };
                            let author = {
                                let clean = stripHtmlToPlain(&currentItem.author, 120);
                                (!clean.is_empty()).then_some(clean)
                            };
                            let dateStr = if !currentItem.published.trim().is_empty() {
                                currentItem.published.as_str()
                            } else {
                                currentItem.updated.as_str()
                            };
                            let publishedAt = parseTimestampMs(dateStr, now);

                            items.push(NewLocalItem {
                                id: computeLocalItemId(sourceId, &canonicalUrl),
                                sourceId: sourceId.to_owned(),
                                sourceName: resolvedFeedTitle,
                                url,
                                canonicalUrl,
                                originalTitle: title,
                                summary,
                                author,
                                publishedAt,
                                fetchedAt: now,
                            });
                        }
                    }
                }
                tagStack.pop();
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(NewsError::feedInvalid(format!("XML 订阅源解析失败：{err}")));
            }
            _ => {}
        }
    }

    let resolvedKind = kind.ok_or_else(|| NewsError::feedInvalid("无法识别的订阅源格式（仅支持 RSS / Atom / JSON Feed）"))?;
    let cleanTitle = stripHtmlToPlain(&feedTitle, 120);
    let finalTitle = if cleanTitle.is_empty() {
        sourceTitleFallback.to_owned()
    } else {
        cleanTitle
    };

    Ok(ParsedFeed {
        title: finalTitle,
        kind: resolvedKind,
        items,
    })
}

fn extractAtomLink(e: &quick_xml::events::BytesStart<'_>, dest: &mut String) {
    let mut href = None;
    let mut rel = None;
    for attr in e.attributes().flatten() {
        let key = attr.key.local_name().as_ref().to_ascii_lowercase();
        let val = attr
            .normalized_value(quick_xml::XmlVersion::Explicit1_0)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| attr.value.as_ref().to_owned());
        if key == "href" {
            href = Some(val);
        } else if key == "rel" {
            rel = Some(val);
        }
    }
    if let Some(h) = href
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        let relTrimmed = rel.as_deref().map(str::trim);
        let isExplicitAlt = relTrimmed.is_some_and(|r| r.eq_ignore_ascii_case("alternate"));
        let isAlternate = isExplicitAlt || relTrimmed.is_none_or(str::is_empty);
        if isAlternate && (dest.is_empty() || isExplicitAlt) {
            *dest = h;
        }
    }
}

fn appendXmlText(
    text: &str,
    kind: Option<NewsSourceKind>,
    tagStack: &[String],
    itemDepth: Option<usize>,
    feedTitle: &mut String,
    item: &mut XmlItemBuilder,
) {
    if let Some(depth) = itemDepth {
        let rel = tagStack.get(depth + 1..).unwrap_or(&[]);
        match rel {
            [t] if t == "title" => item.title.push_str(text),
            [t] if t == "link" && !item.linkDone => item.link.push_str(text),
            [t] if t == "description" || t == "summary" => item.summary.push_str(text),
            [t] if t == "encoded" || t == "content" => item.content.push_str(text),
            [t] if t == "creator" || t == "author" => item.author.push_str(text),
            [p, c] if p == "author" && c == "name" => item.author.push_str(text),
            [t] if t == "pubdate" || t == "published" || t == "date" => item.published.push_str(text),
            [t] if t == "updated" => item.updated.push_str(text),
            _ => {}
        }
    } else {
        let isChannelTitle = kind == Some(NewsSourceKind::Rss)
            && tagStack.len() >= 2
            && tagStack[tagStack.len() - 2] == "channel"
            && tagStack[tagStack.len() - 1] == "title";
        let isAtomFeedTitle = kind == Some(NewsSourceKind::Atom)
            && tagStack.len() == 2
            && tagStack[0] == "feed"
            && tagStack[1] == "title";
        if isChannelTitle || isAtomFeedTitle {
            feedTitle.push_str(text);
        }
    }
}

pub fn parseOpml(opmlXml: &str) -> NewsResult<Vec<OpmlOutline>> {
    if opmlXml.len() > maxOpmlBytes {
        return Err(NewsError::tooLarge(
            "PAYLOAD_TOO_LARGE",
            "OPML 文件体积超过 2 MiB 上限",
        ));
    }
    let mut reader = Reader::from_str(opmlXml);
    reader.config_mut().trim_text(true);
    let mut outlines = Vec::new();
    let mut groupStack: Vec<String> = Vec::new();
    let mut seenUrls = HashSet::new();
    let mut sawOpml = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if name == "opml" {
                    sawOpml = true;
                } else if name == "outline" {
                    let (xmlUrl, htmlUrl, title) = readOutlineAttrs(e);
                    if let Some(feedUrl) = xmlUrl {
                        pushOpmlOutline(
                            &mut outlines,
                            &mut seenUrls,
                            title,
                            feedUrl,
                            htmlUrl,
                            groupStack.last().cloned(),
                        );
                        groupStack.push(String::new());
                    } else {
                        let group = title
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| "默认分组".to_owned());
                        groupStack.push(group);
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if name == "outline" {
                    let (xmlUrl, htmlUrl, title) = readOutlineAttrs(e);
                    if let Some(feedUrl) = xmlUrl {
                        pushOpmlOutline(
                            &mut outlines,
                            &mut seenUrls,
                            title,
                            feedUrl,
                            htmlUrl,
                            groupStack.last().cloned(),
                        );
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if name == "outline" {
                    groupStack.pop();
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(NewsError::opmlInvalid(format!("OPML XML 解析失败：{err}")));
            }
            _ => {}
        }
        if outlines.len() >= maxOpmlOutlines {
            break;
        }
    }

    if !sawOpml && outlines.is_empty() {
        return Err(NewsError::opmlInvalid("未找到有效的 OPML 订阅条目"));
    }
    Ok(outlines)
}

fn readOutlineAttrs(
    e: &quick_xml::events::BytesStart<'_>,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut xmlUrl = None;
    let mut htmlUrl = None;
    let mut textAttr = None;
    let mut titleAttr = None;
    for attr in e.attributes().flatten() {
        let key = attr.key.local_name().as_ref().to_ascii_lowercase();
        let val = attr
            .normalized_value(quick_xml::XmlVersion::Explicit1_0)
            .map(|c| c.trim().to_owned())
            .unwrap_or_else(|_| attr.value.as_ref().trim().to_owned());
        match key.as_str() {
            "xmlurl" if !val.is_empty() => xmlUrl = Some(val),
            "htmlurl" if !val.is_empty() => htmlUrl = Some(val),
            "title" if !val.is_empty() => titleAttr = Some(val),
            "text" if !val.is_empty() => textAttr = Some(val),
            _ => {}
        }
    }
    (xmlUrl, htmlUrl, titleAttr.or(textAttr))
}

fn pushOpmlOutline(
    outlines: &mut Vec<OpmlOutline>,
    seenUrls: &mut HashSet<String>,
    title: Option<String>,
    feedUrl: String,
    siteUrl: Option<String>,
    groupName: Option<String>,
) {
    if outlines.len() >= maxOpmlOutlines {
        return;
    }
    let Ok(parsed) = Url::parse(feedUrl.trim()) else {
        return;
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return;
    }
    let normalized = parsed.to_string();
    if !seenUrls.insert(normalized.clone()) {
        return;
    }
    let fallbackHost = parsed.host_str().unwrap_or("RSS 订阅源").to_owned();
    let resolvedTitle = title
        .map(|t| truncateChars(t.trim(), 120))
        .filter(|t| !t.is_empty())
        .unwrap_or(fallbackHost);
    let resolvedGroup = groupName
        .map(|g| g.trim().to_owned())
        .filter(|g| !g.is_empty())
        .unwrap_or_else(|| "默认分组".to_owned());

    outlines.push(OpmlOutline {
        title: resolvedTitle,
        feedUrl: normalized,
        siteUrl,
        groupName: resolvedGroup,
    });
}

fn escapeXmlAttr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

pub fn exportOpml(sources: &[NewsSource]) -> String {
    let mut grouped: std::collections::BTreeMap<String, Vec<&NewsSource>> =
        std::collections::BTreeMap::new();
    for src in sources {
        let group = src
            .groupName
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("默认分组")
            .to_owned();
        grouped.entry(group).or_default().push(src);
    }

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"2.0\">\n  <head>\n    <title>Coda News Subscriptions</title>\n  </head>\n  <body>\n",
    );
    for (group, list) in grouped {
        let escapedGroup = escapeXmlAttr(&group);
        xml.push_str(&format!("    <outline text=\"{escapedGroup}\" title=\"{escapedGroup}\">\n"));
        for src in list {
            let title = escapeXmlAttr(&src.name);
            let url = escapeXmlAttr(&src.url);
            xml.push_str(&format!(
                "      <outline type=\"rss\" text=\"{title}\" title=\"{title}\" xmlUrl=\"{url}\" />\n"
            ));
        }
        xml.push_str("    </outline>\n");
    }
    xml.push_str("  </body>\n</opml>\n");
    xml
}
