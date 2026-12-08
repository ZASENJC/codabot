use crate::{NewsArticle, NewsExtractStatus, nowMs};
use encoding_rs::Encoding;
use regex::Regex;
use std::sync::LazyLock;
use url::Url;

const minCleanMarkdownChars: usize = 120;

fn decodeHtmlBytes(bytes: &[u8], contentType: Option<&str>) -> String {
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
    if let Some(ct) = contentType {
        for part in ct.split(';').skip(1) {
            let trimmed = part.trim();
            if let Some(label) = trimmed
                .strip_prefix("charset=")
                .or_else(|| trimmed.strip_prefix("CHARSET="))
            {
                let clean = label.trim().trim_matches('"').trim_matches('\'');
                if let Some(enc) = Encoding::for_label(clean.as_bytes()) {
                    let (cow, _, _) = enc.decode(bytes);
                    return cow.into_owned();
                }
            }
        }
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]);
    static metaCharsetRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<meta[^>]+charset\s*=\s*["']?\s*([a-zA-Z0-9_-]+)"#).expect("valid regex")
    });
    if let Some(caps) = metaCharsetRe.captures(&head)
        && let Some(enc) = Encoding::for_label(caps[1].as_bytes())
    {
        let (cow, _, _) = enc.decode(bytes);
        return cow.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(valid) => valid.to_owned(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::GB18030.decode(bytes);
            cow.into_owned()
        }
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
                "laquo" => "«".to_owned(),
                "raquo" => "»".to_owned(),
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

fn selectMainRegion(html: &str) -> &str {
    static articleRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<article\b[^>]*>(.*?)</article>").expect("valid regex"));
    static mainRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<main\b[^>]*>(.*?)</main>").expect("valid regex"));
    static bodyRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<body\b[^>]*>(.*?)</body>").expect("valid regex"));

    if let Some(caps) = articleRe.captures(html)
        && let Some(m) = caps.get(1)
        && m.as_str().len() >= minCleanMarkdownChars
    {
        return m.as_str();
    }
    if let Some(caps) = mainRe.captures(html)
        && let Some(m) = caps.get(1)
        && m.as_str().len() >= minCleanMarkdownChars
    {
        return m.as_str();
    }
    if let Some(caps) = bodyRe.captures(html)
        && let Some(m) = caps.get(1)
    {
        return m.as_str();
    }
    html
}

fn stripTagBlocks(input: &str, tagRe: &Regex) -> String {
    let mut openStarts: Vec<usize> = Vec::new();
    let mut dropRanges: Vec<(usize, usize)> = Vec::new();
    for caps in tagRe.captures_iter(input) {
        let Some(m) = caps.get(0) else {
            continue;
        };
        let isClose = !caps[1].is_empty();
        if !isClose {
            if m.as_str().trim_end().ends_with("/>") {
                if openStarts.is_empty() {
                    dropRanges.push((m.start(), m.end()));
                }
            } else {
                openStarts.push(m.start());
            }
        } else if let Some(start) = openStarts.pop() {
            while dropRanges.last().is_some_and(|r| r.0 >= start) {
                dropRanges.pop();
            }
            dropRanges.push((start, m.end()));
        }
    }
    if dropRanges.is_empty() {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for (start, end) in dropRanges {
        if start >= cursor {
            out.push_str(&input[cursor..start]);
            cursor = end;
        }
    }
    out.push_str(&input[cursor..]);
    out
}

fn htmlToCleanMarkdown(html: &str, pageUrl: &str) -> String {
    static commentRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("valid regex"));
    static scriptRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<script\b[^>]*>.*?</script>").expect("valid regex"));
    static styleRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<style\b[^>]*>.*?</style>").expect("valid regex"));
    static headRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<head\b[^>]*>.*?</head>").expect("valid regex"));
    static iframeRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<iframe\b[^>]*/>|<iframe\b[^>]*>.*?</iframe>").expect("valid regex")
    });
    static noscriptTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?)noscript\b[^>]*>").expect("valid regex"));
    static svgTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?)svg\b[^>]*>").expect("valid regex"));
    static navTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?)nav\b[^>]*>").expect("valid regex"));
    static asideTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?)aside\b[^>]*>").expect("valid regex"));
    static footerTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?)footer\b[^>]*>").expect("valid regex"));
    static formTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?)form\b[^>]*>").expect("valid regex"));
    static buttonTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?)button\b[^>]*>").expect("valid regex"));
    static xmlTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(/?)xml\b[^>]*>").expect("valid regex"));
    static imgRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<img\b[^>]*>").expect("valid regex"));
    static linkRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<a\b[^>]*href\s*=\s*["']([^"']+)["'][^>]*>(.*?)</a>"#)
            .expect("valid regex")
    });
    static headingRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<h([1-6])\b[^>]*>(.*?)</h[1-6]>").expect("valid regex"));
    static blockquoteRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<blockquote\b[^>]*>(.*?)</blockquote>").expect("valid regex"));
    static preRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<pre\b[^>]*>(.*?)</pre>").expect("valid regex"));
    static boldRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<(?:strong|b)\b[^>]*>(.*?)</(?:strong|b)>").expect("valid regex")
    });
    static italicRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<(?:em|i)\b[^>]*>(.*?)</(?:em|i)>").expect("valid regex")
    });
    static codeRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<code\b[^>]*>(.*?)</code>").expect("valid regex"));
    static brRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").expect("valid regex"));
    static liRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<li\b[^>]*>(.*?)</li>").expect("valid regex"));
    static blockTagRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)</?(?:p|div|section|article|header|ul|ol|hr|tr)\b[^>]*>")
            .expect("valid regex")
    });
    static anyTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").expect("valid regex"));

    let baseUrl = Url::parse(pageUrl).ok();
    let region = selectMainRegion(html);
    let mut s = commentRe.replace_all(region, "").into_owned();
    s = scriptRe.replace_all(&s, "").into_owned();
    s = styleRe.replace_all(&s, "").into_owned();
    s = headRe.replace_all(&s, "").into_owned();
    s = iframeRe.replace_all(&s, "").into_owned();
    s = stripTagBlocks(&s, &noscriptTagRe);
    s = stripTagBlocks(&s, &svgTagRe);
    s = stripTagBlocks(&s, &navTagRe);
    s = stripTagBlocks(&s, &asideTagRe);
    s = stripTagBlocks(&s, &footerTagRe);
    s = stripTagBlocks(&s, &formTagRe);
    s = stripTagBlocks(&s, &buttonTagRe);
    s = stripTagBlocks(&s, &xmlTagRe);
    // 剥离图片外链像素追踪，正文渲染层亦强制 `:remoteImages="false"`。
    s = imgRe.replace_all(&s, "").into_owned();
    s = brRe.replace_all(&s, "\n").into_owned();

    let placeholderPrefix = format!("\u{E000}CODAPRE_{}_", uuid::Uuid::new_v4().simple());
    let mut codeBlocks: Vec<String> = Vec::new();
    s = preRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let inner = anyTagRe.replace_all(&caps[1], "");
            let normalizedNewlines = inner.replace("\r\n", "\n").replace('\r', "\n");
            let decoded = decodeHtmlEntities(&normalizedNewlines);
            let trimmed = decoded.trim_start_matches('\n').trim_end();
            if trimmed.trim().is_empty() {
                String::new()
            } else {
                let fence = if trimmed.contains("```") { "````" } else { "```" };
                let block = format!("{fence}\n{trimmed}\n{fence}");
                let token = format!("{placeholderPrefix}{}\u{E001}", codeBlocks.len());
                codeBlocks.push(block);
                format!("\n\n{token}\n\n")
            }
        })
        .into_owned();

    s = headingRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let level = caps[1].parse::<usize>().unwrap_or(1).clamp(1, 6);
            let inner = anyTagRe.replace_all(&caps[2], "");
            let trimmed = inner.trim();
            if trimmed.is_empty() {
                String::new()
            } else {
                format!("\n\n{} {}\n\n", "#".repeat(level), trimmed)
            }
        })
        .into_owned();
    s = blockquoteRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let inner = anyTagRe.replace_all(&caps[1], "");
            let quoted = inner
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(|l| format!("> {l}"))
                .collect::<Vec<_>>()
                .join("\n");
            if quoted.is_empty() {
                String::new()
            } else {
                format!("\n\n{quoted}\n\n")
            }
        })
        .into_owned();
    s = liRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let inner = anyTagRe.replace_all(&caps[1], "");
            let trimmed = inner.trim();
            if trimmed.is_empty() {
                String::new()
            } else {
                format!("\n- {trimmed}")
            }
        })
        .into_owned();
    s = linkRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let rawHref = caps[1].trim();
            let text = anyTagRe.replace_all(&caps[2], "").trim().to_owned();
            if text.is_empty() {
                return String::new();
            }
            let resolved = baseUrl
                .as_ref()
                .and_then(|b| b.join(rawHref).ok())
                .or_else(|| Url::parse(rawHref).ok());
            match resolved {
                Some(u) if matches!(u.scheme(), "http" | "https") => {
                    format!("[{text}]({u})")
                }
                _ => text,
            }
        })
        .into_owned();
    s = boldRe.replace_all(&s, "**$1**").into_owned();
    s = italicRe.replace_all(&s, "*$1*").into_owned();
    s = codeRe.replace_all(&s, "`$1`").into_owned();
    s = blockTagRe.replace_all(&s, "\n").into_owned();
    s = anyTagRe.replace_all(&s, "").into_owned();
    s = decodeHtmlEntities(&s);

    let out = normalizeMarkdownWhitespace(&s);
    if codeBlocks.is_empty() {
        return out;
    }
    let pattern = format!(r"{}(\d+)\u{{E001}}", regex::escape(&placeholderPrefix));
    let Ok(restoreRe) = Regex::new(&pattern) else {
        return out;
    };
    restoreRe
        .replace_all(&out, |caps: &regex::Captures<'_>| {
            caps.get(1)
                .and_then(|m| m.as_str().parse::<usize>().ok())
                .and_then(|idx| codeBlocks.get(idx))
                .cloned()
                .unwrap_or_else(|| caps[0].to_owned())
        })
        .into_owned()
}

fn normalizeMarkdownWhitespace(input: &str) -> String {
    let mut lines = Vec::new();
    let mut blankCount = 0usize;
    for raw in input.lines() {
        let line = raw.trim();
        if line.is_empty() {
            blankCount += 1;
            if blankCount <= 1 && !lines.is_empty() {
                lines.push(String::new());
            }
        } else {
            blankCount = 0;
            lines.push(line.to_owned());
        }
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

fn detectGateReason(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    let markers: &[(&str, &str)] = &[
        ("enable javascript", "目标站点依赖客户端 JavaScript 渲染，已切换为摘要降级视图"),
        ("please turn js on", "目标站点依赖客户端 JavaScript 渲染，已切换为摘要降级视图"),
        ("javascript is disabled", "目标站点依赖客户端 JavaScript 渲染，已切换为摘要降级视图"),
        ("checking your browser", "目标站点开启了访问校验，已尊重站点限制并切换为摘要视图"),
        ("attention required! | cloudflare", "目标站点开启了访问校验，已尊重站点限制并切换为摘要视图"),
        ("verify you are human", "目标站点需要人机校验，已尊重站点限制并切换为摘要视图"),
        ("subscribe to continue reading", "目标内容存在订阅/付费墙限制，请前往原站点阅读"),
    ];
    for (needle, reason) in markers {
        if lower.contains(needle) {
            return Some(reason);
        }
    }
    None
}

fn buildFallbackArticle(
    itemId: &str,
    pageUrl: &str,
    reason: &str,
    fallbackTitle: Option<&str>,
    fallbackSummary: Option<&str>,
    now: i64,
) -> NewsArticle {
    let mut md = String::new();
    if let Some(title) = fallbackTitle.map(str::trim).filter(|s| !s.is_empty()) {
        md.push_str(&format!("## {title}\n\n"));
    }
    if let Some(summary) = fallbackSummary.map(str::trim).filter(|s| !s.is_empty()) {
        md.push_str(summary);
        md.push_str("\n\n");
    }
    md.push_str(&format!("> {reason}\n\n[阅读原文]({pageUrl})"));
    let plainExcerpt = fallbackSummary
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    NewsArticle {
        itemId: itemId.to_owned(),
        url: pageUrl.to_owned(),
        extractStatus: NewsExtractStatus::Fallback,
        cleanMarkdown: Some(md),
        bilingualMarkdown: None,
        plainExcerpt,
        fallbackReason: Some(reason.to_owned()),
        fetchedAt: now,
        cached: false,
    }
}

pub fn isDirectFetchDisallowedHost(host: Option<&str>) -> bool {
    let Some(raw) = host else {
        return false;
    };
    let normalized = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    normalized == "x.com"
        || normalized.ends_with(".x.com")
        || normalized == "twitter.com"
        || normalized.ends_with(".twitter.com")
}

pub fn buildCuratedFallbackArticle(
    itemId: &str,
    pageUrl: &str,
    reason: &str,
    fallbackTitle: Option<&str>,
    fallbackSummary: Option<&str>,
) -> NewsArticle {
    buildFallbackArticle(itemId, pageUrl, reason, fallbackTitle, fallbackSummary, nowMs())
}

pub fn extractCleanArticle(
    itemId: &str,
    bytes: &[u8],
    contentType: Option<&str>,
    pageUrl: &str,
    fallbackTitle: Option<&str>,
    fallbackSummary: Option<&str>,
) -> NewsArticle {
    let now = nowMs();
    if bytes.starts_with(b"%PDF-") {
        return buildFallbackArticle(
            itemId,
            pageUrl,
            "目标链接为 PDF 文档，请使用浏览器打开阅读",
            fallbackTitle,
            fallbackSummary,
            now,
        );
    }
    if let Some(ct) = contentType {
        let lower = ct.to_ascii_lowercase();
        let supported = lower.contains("text/html")
            || lower.contains("application/xhtml")
            || lower.contains("text/plain")
            || lower.is_empty();
        if !supported {
            return buildFallbackArticle(
                itemId,
                pageUrl,
                "目标链接不是标准网页正文，已切换为摘要降级视图",
                fallbackTitle,
                fallbackSummary,
                now,
            );
        }
    }

    let decoded = decodeHtmlBytes(bytes, contentType);
    let cleanMd = if contentType
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/plain"))
    {
        normalizeMarkdownWhitespace(&decoded)
    } else {
        htmlToCleanMarkdown(&decoded, pageUrl)
    };

    if let Some(gateReason) = detectGateReason(&cleanMd) {
        return buildFallbackArticle(
            itemId,
            pageUrl,
            gateReason,
            fallbackTitle,
            fallbackSummary,
            now,
        );
    }

    if cleanMd.chars().count() < minCleanMarkdownChars {
        return buildFallbackArticle(
            itemId,
            pageUrl,
            "未能抽取到足够的正文内容（可能为动态 SPA 页面），已切换为摘要降级视图",
            fallbackTitle,
            fallbackSummary,
            now,
        );
    }

    let plainExcerpt = {
        let excerpt: String = cleanMd.chars().take(280).collect();
        (!excerpt.trim().is_empty()).then_some(excerpt)
    };

    NewsArticle {
        itemId: itemId.to_owned(),
        url: pageUrl.to_owned(),
        extractStatus: NewsExtractStatus::Ok,
        cleanMarkdown: Some(cleanMd),
        bilingualMarkdown: None,
        plainExcerpt,
        fallbackReason: None,
        fetchedAt: now,
        cached: false,
    }
}
