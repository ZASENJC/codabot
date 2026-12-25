//! `search.query`：对齐旧 `serviceRouter.ts` 的 `searchQuerySchema` 与 v1 `webSearch` 插件的三个来源
//! （DuckDuckGo、DeepSeek 官方联网搜索、Tavily），另有按次扣积分的 Coda 搜索。密钥来自插件配置经参数传入，
//! 只发往对应地址，不进事件与日志；Coda 搜索由宿主账号代发，令牌不进参数。
use super::{
    common::{badRequest, byStatus, failure},
    outbound,
    schema::{Shape, defaulted, int, list, optional, parse, required, trimmed},
};
use crate::tools::trimJs;
use coda_contracts::HostFailure;
use coda_core::desktopAccount::{
    DesktopAccountAuthority, DesktopAccountError, DesktopAccountSnapshot, GatewayMediaResponse,
    mapGatewayErrorMessage,
};
use coda_core::oidc::Tenant;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, sync::LazyLock, time::Duration};
use url::Url;

const maxBody: usize = 4 * 1024 * 1024;
const maxIncludeDomains: usize = 20;
const maxExcludeDomains: usize = 40;
const maxDdgIncludeSites: usize = 5;
const maxDdgExcludeSites: usize = 8;
const maxDdgQueryChars: usize = 900;
const reservedDomainSuffixes: &[&str] = &[
    "localhost",
    "local",
    "internal",
    "localdomain",
    "lan",
    "intranet",
    "corp",
    "arpa",
    "home.arpa",
    "onion",
    "invalid",
    "test",
    "metadata.goog",
    "metadata.tencentyun.com",
];
const duckHeaders: &[(&str, &str)] = &[
    (
        "sec-ch-ua",
        "\"Not=A?Brand\";v=\"8\", \"Chromium\";v=\"129\"",
    ),
    ("sec-ch-ua-mobile", "?0"),
    ("sec-ch-ua-platform", "\"Windows\""),
    ("sec-fetch-dest", "document"),
    ("sec-fetch-mode", "navigate"),
    ("sec-fetch-site", "none"),
    ("sec-fetch-user", "?1"),
    ("sec-gpc", "1"),
    ("upgrade-insecure-requests", "1"),
    (
        "user-agent",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/129.0.0.0 Safari/537.36",
    ),
];
const deepseekEndpoint: &str = "https://api.deepseek.com/anthropic/v1/messages";

static vqdRegex: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"vqd=['"](\d+-\d+(?:-\d+)?)['"]"#).expect("static regex"));
static resultRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"DDG\.pageLayout\.load\('d',(\[.+\])\);DDG\.duckbar\.load(?:Module)?\('")
        .expect("static regex")
});

struct Request {
    query: String,
    provider: String,
    maxResults: usize,
    timeout: Duration,
    apiKey: Option<String>,
    tavilyBaseUrl: Option<String>,
    tavilyApiKey: Option<String>,
    includeDomains: Vec<String>,
    excludeDomains: Vec<String>,
    timeRange: Option<String>,
    depth: String,
}

fn isValidDomainLabel(label: &str) -> bool {
    let bytes = label.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 63
        && bytes[0].is_ascii_alphanumeric()
        && bytes[bytes.len() - 1].is_ascii_alphanumeric()
        && bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}

pub(crate) fn normalizePublicDomain(raw: &str, fieldName: &str) -> Result<String, HostFailure> {
    let trimmed = trimJs(raw);
    if trimmed.is_empty() {
        return Err(badRequest(format!("{fieldName} 不能包含空域名")));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(badRequest(format!("{fieldName} 中的域名不能包含空白字符")));
    }
    if trimmed.contains('*') {
        return Err(badRequest(format!("{fieldName} 中的域名不支持通配符")));
    }
    if trimmed.contains('@') {
        return Err(badRequest(format!("{fieldName} 中的域名不能包含凭据信息")));
    }
    let withoutScheme = if trimmed
        .as_bytes()
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"https://"))
    {
        &trimmed[8..]
    } else if trimmed.contains("://") {
        return Err(badRequest(format!(
            "{fieldName} 中的域名仅支持纯域名或无凭据 https:// 前缀"
        )));
    } else {
        trimmed
    };
    let stripped = withoutScheme.strip_suffix('/').unwrap_or(withoutScheme);
    if stripped.contains('/') {
        return Err(badRequest(format!("{fieldName} 中的域名不能包含路径")));
    }
    if stripped.contains('?') || stripped.contains('#') {
        return Err(badRequest(format!(
            "{fieldName} 中的域名不能包含查询参数或锚点"
        )));
    }
    if stripped.contains(':') || stripped.contains('[') || stripped.contains(']') {
        return Err(badRequest(format!(
            "{fieldName} 中的域名不能包含端口或 IPv6 字面量"
        )));
    }
    let lower = stripped.to_ascii_lowercase();
    if lower.is_empty()
        || lower.len() > 253
        || lower.starts_with('.')
        || lower.ends_with('.')
        || lower.contains("..")
        || !lower.contains('.')
    {
        return Err(badRequest(format!(
            "{fieldName} 中的域名格式无效，请提供合法的多标签公开域名"
        )));
    }
    let labels: Vec<&str> = lower.split('.').collect();
    if !labels.iter().all(|label| isValidDomainLabel(label)) {
        return Err(badRequest(format!("{fieldName} 中的域名标签格式无效")));
    }
    let lastLabel = labels[labels.len() - 1];
    let hasAsciiLetter = lastLabel.bytes().any(|b| b.is_ascii_lowercase());
    let isHexTld =
        lastLabel.starts_with("0x") && lastLabel[2..].bytes().all(|b| b.is_ascii_hexdigit());
    if lastLabel.len() < 2 || !hasAsciiLetter || isHexTld {
        return Err(badRequest(format!(
            "{fieldName} 不能包含 IP 字面量或无效顶级域"
        )));
    }
    if reservedDomainSuffixes.iter().any(|suffix| {
        lower == *suffix
            || lower
                .strip_suffix(suffix)
                .is_some_and(|prefix| prefix.ends_with('.'))
    }) || !coda_core::origin::publicName(&lower)
    {
        return Err(badRequest(format!(
            "{fieldName} 不能包含本机、内网或保留域名"
        )));
    }
    Ok(lower)
}

fn parseDomainList(
    value: Option<&Value>,
    fieldName: &str,
    maxItems: usize,
) -> Result<Vec<String>, HostFailure> {
    let Some(Value::Array(items)) = value else {
        return Ok(Vec::new());
    };
    if items.len() > maxItems {
        return Err(badRequest(format!(
            "{fieldName} 最多只能指定 {maxItems} 个域名"
        )));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let raw = item
            .as_str()
            .ok_or_else(|| badRequest(format!("{fieldName} 中的每一项都必须是字符串")))?;
        let domain = normalizePublicDomain(raw, fieldName)?;
        if seen.insert(domain.clone()) {
            out.push(domain);
        }
    }
    if out.len() > maxItems {
        return Err(badRequest(format!(
            "{fieldName} 最多只能指定 {maxItems} 个域名"
        )));
    }
    Ok(out)
}

pub(crate) fn isPublicHttpsBaseUrl(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let Some(host) = url.host_str().map(str::to_lowercase) else {
        return false;
    };
    let host = host.trim_end_matches('.');
    !host.is_empty()
        && host.contains('.')
        && host != "localhost"
        && !host.ends_with(".localhost")
        && !host.ends_with(".local")
        && !host.ends_with(".internal")
        && !host.starts_with('[')
        && !host.chars().all(|c| c.is_ascii_digit() || c == '.')
        && !(host.starts_with("0x") && host[2..].chars().all(|c| c.is_ascii_hexdigit()))
}

fn parseRequest(args: Map<String, Value>) -> Result<Request, HostFailure> {
    let parsed = parse(
        vec![
            required("query", trimmed(1, 500)),
            defaulted(
                "provider",
                Shape::Choice(&["duckduckgo", "antigravity", "tavily", "coda"]),
                json!("duckduckgo"),
            ),
            defaulted("maxResults", int(1, 20), json!(8)),
            defaulted("timeoutMs", int(1000, 60000), json!(30000)),
            optional("apiKey", trimmed(0, 4096)),
            optional("tavilyBaseUrl", trimmed(0, 2048)),
            optional("tavilyApiKey", trimmed(0, 4096)),
            optional("includeDomains", list(trimmed(1, 300), 0, maxIncludeDomains)),
            optional("excludeDomains", list(trimmed(1, 300), 0, maxExcludeDomains)),
            optional("timeRange", Shape::Choice(&["day", "week", "month", "year"])),
            defaulted(
                "depth",
                Shape::Choice(&["basic", "advanced"]),
                json!("basic"),
            ),
        ],
        args,
    )
    .map_err(badRequest)?;
    let text = |key: &str| parsed.get(key).and_then(Value::as_str).map(str::to_owned);
    let provider = text("provider").unwrap_or_default();
    let (apiKey, baseUrl, tavilyKey) =
        (text("apiKey"), text("tavilyBaseUrl"), text("tavilyApiKey"));
    let issue = match provider.as_str() {
        "duckduckgo" | "coda" => (apiKey.is_some() || baseUrl.is_some() || tavilyKey.is_some())
            .then_some("该搜索服务不接受密钥或自定义地址"),
        "antigravity" => {
            if apiKey.as_deref().is_none_or(str::is_empty) {
                Some("DeepSeek 搜索缺少 apiKey")
            } else if baseUrl.is_some() || tavilyKey.is_some() {
                Some("DeepSeek 搜索不接受 Tavily 参数")
            } else {
                None
            }
        }
        _ => {
            if apiKey.is_some() {
                Some("Tavily 搜索不接受 apiKey")
            } else if tavilyKey.as_deref().is_none_or(str::is_empty) {
                Some("Tavily 搜索缺少 tavilyApiKey")
            } else if !isPublicHttpsBaseUrl(baseUrl.as_deref().unwrap_or("https://api.tavily.com"))
            {
                Some("Tavily Base URL 须为不含凭据、查询参数或内网地址的公开 HTTPS 域名")
            } else {
                None
            }
        }
    };
    if let Some(message) = issue {
        return Err(badRequest(message));
    }
    let includeDomains = parseDomainList(
        parsed.get("includeDomains"),
        "includeDomains",
        maxIncludeDomains,
    )?;
    let excludeDomains = parseDomainList(
        parsed.get("excludeDomains"),
        "excludeDomains",
        maxExcludeDomains,
    )?;
    let timeRange = text("timeRange");
    let depth = text("depth").unwrap_or_else(|| "basic".to_owned());
    Ok(Request {
        query: text("query").unwrap_or_default(),
        provider,
        maxResults: parsed["maxResults"].as_u64().unwrap_or(8) as usize,
        timeout: Duration::from_millis(parsed["timeoutMs"].as_u64().unwrap_or(30000)),
        apiKey,
        tavilyBaseUrl: baseUrl,
        tavilyApiKey: tavilyKey,
        includeDomains,
        excludeDomains,
        timeRange,
        depth,
    })
}

fn source(
    url: &str,
    title: Option<&str>,
    snippet: Option<&str>,
    publishedAt: Option<&str>,
) -> Value {
    let mut out = json!({"url": url});
    for (key, value) in [
        ("title", title),
        ("snippet", snippet),
        ("publishedAt", publishedAt),
    ] {
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            out[key] = json!(value);
        }
    }
    out
}

fn decodeEntities(text: &str) -> String {
    static entity: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);").expect("static regex")
    });
    entity
        .replace_all(text, |caps: &regex::Captures| {
            let name = &caps[1];
            let decoded = if let Some(hex) = name.strip_prefix("#x") {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = name.strip_prefix('#') {
                dec.parse().ok().and_then(char::from_u32)
            } else {
                match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{a0}'),
                    _ => None,
                }
            };
            decoded.map_or_else(|| caps[0].to_owned(), |c| c.to_string())
        })
        .into_owned()
}

fn duckFailure(message: &str, timedOut: bool) -> HostFailure {
    let limited = Regex::new(r"(?i)anomaly|too quickly|rate.?limit|429")
        .expect("static regex")
        .is_match(message);
    let kind = if limited {
        "被限流"
    } else if timedOut {
        "超时"
    } else {
        "失败"
    };
    let hint = if limited {
        "本轮不要重复搜索。"
    } else {
        "可稍后重试。"
    };
    // 手机的配置入口不同，且先让模型直接读取已知网站。
    let advice = if cfg!(target_os = "ios") {
        "可改用 web_fetch 读取相关的公开网页，如新闻网站首页或 RSS，并告诉用户搜索暂不可用，可在「设置 → 联网搜索」改用自己的 DeepSeek 或 Tavily 密钥。"
    } else {
        "也可前往「设置 → 插件与 MCP → 插件市场 → 联网搜索 → 配置」，手动选择已配置密钥的 DeepSeek 或 Tavily。"
    };
    byStatus(
        if limited { 429 } else { 503 },
        format!("DuckDuckGo 搜索{kind}。{hint}{advice}\n原因：{message}"),
    )
}

fn buildDuckQuery(request: &Request) -> String {
    let mut out = request.query.clone();
    let mut outChars = out.chars().count();

    let mut includes = Vec::new();
    for domain in request.includeDomains.iter().take(maxDdgIncludeSites) {
        includes.push(format!("site:{domain}"));
        let clause = if includes.len() == 1 {
            includes[0].clone()
        } else {
            format!("({})", includes.join(" OR "))
        };
        if outChars + 1 + clause.chars().count() > maxDdgQueryChars {
            includes.pop();
            break;
        }
    }
    if !includes.is_empty() {
        let clause = if includes.len() == 1 {
            includes[0].clone()
        } else {
            format!("({})", includes.join(" OR "))
        };
        outChars += 1 + clause.chars().count();
        out.push(' ');
        out.push_str(&clause);
    }

    for domain in request.excludeDomains.iter().take(maxDdgExcludeSites) {
        let term = format!("-site:{domain}");
        let termChars = term.chars().count();
        if outChars + 1 + termChars > maxDdgQueryChars {
            break;
        }
        outChars += 1 + termChars;
        out.push(' ');
        out.push_str(&term);
    }
    out
}

async fn duckduckgo(request: &Request) -> Result<Vec<Value>, String> {
    let query = buildDuckQuery(request);
    let df = match request.timeRange.as_deref() {
        Some("day") => "d",
        Some("week") => "w",
        Some("month") => "m",
        Some("year") => "y",
        _ => "a",
    };
    let client = outbound::trusted().map_err(|e| e.message)?;
    let get = |url: String| {
        let mut request = client.get(url);
        for (name, value) in duckHeaders {
            request = request.header(*name, *value);
        }
        request
    };
    let send = |request: reqwest::RequestBuilder| async move {
        let response = request.send().await.map_err(|e| e.to_string())?;
        let bytes = outbound::body(response, maxBody)
            .await
            .map_err(|e| e.message)?;
        Ok::<_, String>(String::from_utf8_lossy(&bytes).into_owned())
    };
    let encoded = Url::parse_with_params("https://duckduckgo.com/", [("q", query.as_str()), ("ia", "web")])
        .map_err(|e| e.to_string())?;
    let page = send(get(encoded.into())).await?;
    let vqd = vqdRegex
        .captures(&page)
        .map(|c| c[1].to_owned())
        .ok_or_else(|| format!("Failed to get the VQD for query \"{query}\"."))?;
    let params = [
        ("q", query.as_str()),
        ("t", "D"),
        ("l", "en-us"),
        ("kl", "wt-wt"),
        ("s", "0"),
        ("dl", "en"),
        ("ct", "US"),
        ("bing_market", "en-US"),
        ("df", df),
        ("vqd", vqd.as_str()),
        ("ex", "-2"),
        ("sp", "1"),
        ("bpa", "1"),
        ("biaexp", "b"),
        ("msvrtexp", "b"),
        ("nadse", "b"),
        ("eclsexp", "b"),
        ("tjsexp", "b"),
    ];
    let url = Url::parse_with_params("https://links.duckduckgo.com/d.js", params)
        .map_err(|e| e.to_string())?;
    let body = send(get(url.into())).await?;
    if body.contains("DDG.deep.is506") {
        return Err("A server error occurred!".into());
    }
    if body.contains("DDG.deep.anomalyDetectionBlock") {
        return Err(
            "DDG detected an anomaly in the request, you are likely making requests too quickly."
                .into(),
        );
    }
    let raw = resultRegex
        .captures(&body)
        .map(|c| c[1].replace('\t', "    "))
        .ok_or("DuckDuckGo 返回了无法解析的结果")?;
    let items: Vec<Value> = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if let [only] = items.as_slice()
        && only.get("n").is_none()
        && ((only.get("da").is_none_or(|v| v.is_null() || v == false) && only["t"] == "EOF")
            || only
                .get("a")
                .is_none_or(|v| v.as_str().is_none_or(str::is_empty))
            || only["d"] == "google.com search")
    {
        return Ok(vec![]);
    }
    Ok(items
        .iter()
        .filter(|item| item.get("n").is_none())
        .filter_map(|item| {
            let url = item["u"].as_str()?;
            let description = decodeEntities(item["a"].as_str().unwrap_or_default())
                .replace("<b>", "")
                .replace("</b>", "");
            Some(source(url, item["t"].as_str(), Some(&description), None))
        })
        .collect())
}

fn endpointFailure(message: String) -> HostFailure {
    byStatus(
        503,
        format!(
            "{message}\n\nThe web search request used endpoint \"{deepseekEndpoint}\". Search endpoint configuration is separate from chat. If that endpoint is not intended, guide the user to Settings > Plugins > Web Search to change it."
        ),
    )
}

fn buildDeepseekPrompt(request: &Request) -> String {
    let mut parts = vec![format!("Perform a web search for the query: {}", request.query)];
    if !request.includeDomains.is_empty() {
        parts.push(format!(
            "Restrict search results to these domains (or their subdomains): {}.",
            request.includeDomains.join(", ")
        ));
    }
    if !request.excludeDomains.is_empty() {
        parts.push(format!(
            "Exclude results from these domains (and their subdomains): {}.",
            request.excludeDomains.join(", ")
        ));
    }
    if let Some(timeRange) = request.timeRange.as_deref() {
        let label = match timeRange {
            "day" => "past 24 hours (day)",
            "week" => "past week",
            "month" => "past month",
            "year" => "past year",
            other => other,
        };
        parts.push(format!("Prefer results published within the {label}."));
    }
    parts.join("\n")
}

async fn deepseek(request: &Request) -> Result<Vec<Value>, HostFailure> {
    let apiKey = request.apiKey.as_deref().unwrap_or_default();
    let client = outbound::trusted()?;
    let promptText = buildDeepseekPrompt(request);
    let payload = json!({
        "model": "deepseek-v4-flash",
        "max_tokens": 4096,
        "messages": [{"role": "user", "content": [{"type": "text", "text": promptText}]}],
        "tools": [{"type": "web_search_20250305", "name": "web_search", "max_uses": 5}],
    });
    let response = client
        .post(deepseekEndpoint)
        .header("x-api-key", apiKey)
        .header("authorization", format!("Bearer {apiKey}"))
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .header("user-agent", "deepseek-harness/0.0.1")
        .body(payload.to_string())
        .send()
        .await
        .map_err(|e| endpointFailure(format!("DeepSeek search request failed: {e}")))?;
    let status = response.status();
    let bytes = outbound::body(response, maxBody).await?;
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if !status.is_success() {
        let detail = parsed["error"]
            .as_str()
            .or_else(|| parsed["error"]["message"].as_str())
            .or_else(|| parsed["message"].as_str())
            .filter(|d| !d.is_empty())
            .map(|d| format!(": {}", d.replace(apiKey, "[REDACTED]")))
            .unwrap_or_default();
        return Err(endpointFailure(format!(
            "DeepSeek API error (HTTP {}){detail}",
            status.as_u16()
        )));
    }
    let blocks = parsed["content"].as_array().cloned().unwrap_or_default();
    let results: Vec<&Value> = blocks
        .iter()
        .filter(|b| b["type"] == "web_search_tool_result")
        .collect();
    if results.is_empty() {
        return Err(endpointFailure(
            "DeepSeek returned no web_search_tool_result blocks; the request may not have triggered native web search".into(),
        ));
    }
    let mut snippets = std::collections::HashMap::new();
    for block in blocks.iter().filter(|b| b["type"] == "text") {
        for cite in block["citations"].as_array().into_iter().flatten() {
            if let (Some(url), Some(text)) = (cite["url"].as_str(), cite["cited_text"].as_str())
                && !url.is_empty()
                && !text.is_empty()
            {
                snippets.entry(url.to_owned()).or_insert(text.to_owned());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for block in results {
        for item in block["content"].as_array().into_iter().flatten() {
            let Some(url) = item["url"].as_str().filter(|u| !u.is_empty()) else {
                continue;
            };
            if item["type"] != "web_search_result" || !seen.insert(url.to_owned()) {
                continue;
            }
            out.push(source(
                url,
                item["title"].as_str(),
                snippets.get(url).map(String::as_str),
                item["page_age"].as_str(),
            ));
        }
    }
    Ok(out)
}

fn tavilyBody(body: &Value) -> &Value {
    let mut current = body;
    for _ in 0..4 {
        match current {
            Value::Object(map) if !map.contains_key("results") => match map.get("data") {
                Some(next) => current = next,
                None => break,
            },
            _ => break,
        }
    }
    current
}

fn tavilyNote(body: &Value, key: &str) -> String {
    let detail = &body["detail"];
    [
        &body["message"],
        &body["error"],
        if detail.is_object() {
            &detail["error"]
        } else {
            detail
        },
    ]
    .into_iter()
    .find_map(|v| v.as_str().filter(|s| !s.trim().is_empty()))
    .map(|m| {
        let safe: String = m.replace(key, "[REDACTED]").chars().take(200).collect();
        format!("\n服务返回：{safe}")
    })
    .unwrap_or_default()
}

async fn tavily(request: &Request) -> Result<Vec<Value>, HostFailure> {
    let key = request.tavilyApiKey.as_deref().unwrap_or_default();
    let base = request
        .tavilyBaseUrl
        .as_deref()
        .unwrap_or("https://api.tavily.com");
    let url = Url::parse(base).map_err(|_| badRequest("Tavily Base URL 无效"))?;
    let host = url
        .host_str()
        .ok_or_else(|| badRequest("Tavily Base URL 无效"))?;
    let client = outbound::checked(host, url.port_or_known_default().unwrap_or(443)).await?;
    let endpoint = format!("{}/search", url.as_str().trim_end_matches('/'));
    let mut payload = json!({
        "query": request.query,
        "max_results": request.maxResults,
        "search_depth": request.depth,
        "include_answer": false,
        "include_raw_content": false,
    });
    if !request.includeDomains.is_empty() {
        payload["include_domains"] = json!(request.includeDomains);
    }
    if !request.excludeDomains.is_empty() {
        payload["exclude_domains"] = json!(request.excludeDomains);
    }
    if let Some(timeRange) = &request.timeRange {
        payload["time_range"] = json!(timeRange);
    }
    let failed = |reason: String| {
        byStatus(
            503,
            format!("Tavily 搜索失败，请检查 Base URL 与网络后重试。\n原因：{reason}"),
        )
    };
    let response = client
        .post(endpoint)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(payload.to_string())
        .send()
        .await
        .map_err(|e| failed(e.to_string().replace(key, "[REDACTED]")))?;
    let status = response.status();
    let bytes = outbound::body(response, maxBody).await?;
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if !status.is_success() {
        let hint = if matches!(status.as_u16(), 404 | 405) {
            "，Base URL 可能不是接口根地址（插件会在其后拼接 /search）"
        } else {
            ""
        };
        return Err(byStatus(
            503,
            format!(
                "Tavily 搜索失败（HTTP {}）{hint}，请检查 Base URL、密钥、额度或稍后重试{}",
                status.as_u16(),
                tavilyNote(&body, key)
            ),
        ));
    }
    let results = tavilyBody(&body)["results"].as_array();
    let Some(results) = results.filter(|r| {
        r.iter()
            .all(|i| i["url"].as_str().is_some_and(|u| Url::parse(u).is_ok()))
    }) else {
        return Err(byStatus(
            502,
            format!(
                "Tavily 返回的搜索结果格式无效，请确认 Base URL 指向 Tavily 兼容接口{}",
                tavilyNote(&body, key)
            ),
        ));
    };
    Ok(results
        .iter()
        .map(|item| {
            let mut out = source(
                item["url"].as_str().unwrap_or_default(),
                None,
                None,
                item["published_date"].as_str(),
            );
            out["title"] = json!(item["title"].as_str().unwrap_or_default());
            out["snippet"] = json!(item["content"].as_str().unwrap_or_default());
            out
        })
        .collect())
}

fn urlHost(rawUrl: &str) -> Option<String> {
    let parsed = Url::parse(rawUrl).ok()?;
    let host = parsed.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

fn hostMatchesDomain(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn filterSourcesByDomains(
    sources: Vec<Value>,
    includeDomains: &[String],
    excludeDomains: &[String],
) -> Vec<Value> {
    if includeDomains.is_empty() && excludeDomains.is_empty() {
        return sources;
    }
    sources
        .into_iter()
        .filter(|item| {
            let Some(host) = item["url"].as_str().and_then(urlHost) else {
                return false;
            };
            if excludeDomains
                .iter()
                .any(|domain| hostMatchesDomain(&host, domain))
            {
                return false;
            }
            if !includeDomains.is_empty()
                && !includeDomains
                    .iter()
                    .any(|domain| hostMatchesDomain(&host, domain))
            {
                return false;
            }
            true
        })
        .collect()
}

/// 网关整次搜索（含换渠道）最长 60 秒，这里多留网络往返的时间，避免扣费后收不到结果。
const codaTimeout: Duration = Duration::from_secs(75);

fn codaAccountFailure(error: &DesktopAccountError) -> HostFailure {
    match error.status() {
        401 => byStatus(403, "Coda 登录已失效，请重新登录后再使用 Coda 搜索。"),
        409 => byStatus(409, "登录账号已变化，请重新搜索。"),
        _ => byStatus(503, "暂时无法连接 Coda 搜索，请稍后再试。"),
    }
}

async fn codaSnapshot(
    account: &DesktopAccountAuthority,
) -> Result<Option<DesktopAccountSnapshot>, HostFailure> {
    Ok(account
        .currentAccount()
        .await
        .map_err(|e| codaAccountFailure(&e))?
        .snapshot)
}

fn codaReplyFailure(reply: &GatewayMediaResponse) -> HostFailure {
    let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let code = body["error"]["code"].as_str();
    let (status, message) = match (code, reply.status) {
        (Some("insufficient_points"), _) | (None, 402) => (
            403,
            "Coda 积分不足，搜索未执行。请告诉用户充值，或在联网搜索设置里换用其他服务，本轮不要重复搜索。".to_owned(),
        ),
        (Some("endpoint_not_supported"), _) => (403, codaSiteAccount.to_owned()),
        (Some("search_not_configured"), _) | (None, 404) => (503, "Coda 搜索暂未开放。".to_owned()),
        (Some("upstream_unavailable"), _) => {
            (503, "Coda 搜索暂时不可用，本次未扣积分，请稍后再试。".to_owned())
        }
        (Some("rate_limited"), _) | (None, 429) => (429, "Coda 搜索过于频繁，请稍后再试。".to_owned()),
        (_, 401) => (403, "Coda 登录已失效，请重新登录后再使用 Coda 搜索。".to_owned()),
        (code, status) => (
            if status == 400 { 400 } else { 503 },
            mapGatewayErrorMessage(status, code, None, None)
                .unwrap_or_else(|| "Coda 搜索暂时不可用，请稍后再试。".to_owned()),
        ),
    };
    byStatus(status, message)
}

const codaSiteAccount: &str = "合作站点账号暂不支持 Coda 搜索，请改用其他搜索服务。";

async fn codaSearch(
    request: &Request,
    account: Option<&DesktopAccountAuthority>,
) -> Result<Vec<Value>, HostFailure> {
    let account = account.ok_or_else(|| byStatus(403, "Coda 搜索只供内置的联网搜索使用。"))?;
    let snapshot = codaSnapshot(account)
        .await?
        .ok_or_else(|| byStatus(403, "尚未登录 Coda，无法使用 Coda 搜索。请先登录，或在联网搜索设置里换用其他服务。"))?;
    if snapshot.tenant != Tenant::Coda {
        return Err(byStatus(403, codaSiteAccount));
    }
    let mut payload = json!({"query": request.query, "maxResults": request.maxResults});
    if let Some(range) = &request.timeRange {
        payload["timeRange"] = json!(range);
    }
    if !request.includeDomains.is_empty() {
        payload["includeDomains"] = json!(request.includeDomains);
    }
    if !request.excludeDomains.is_empty() {
        payload["excludeDomains"] = json!(request.excludeDomains);
    }
    let requestId = uuid::Uuid::new_v4().to_string();
    let reply = account
        .gatewayMediaRequest(
            &snapshot,
            "POST",
            "/v1/search",
            Some("application/json"),
            Some(payload.to_string().into_bytes()),
            Some(&requestId),
            false,
            maxBody,
        )
        .await
        .map_err(|e| codaAccountFailure(&e))?;
    if reply.status != 200 {
        return Err(codaReplyFailure(&reply));
    }
    let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let results = body["results"]
        .as_array()
        .ok_or_else(|| byStatus(502, "Coda 搜索返回了无法识别的结果。"))?;
    Ok(results
        .iter()
        .filter_map(|item| {
            Some(source(
                item["url"].as_str()?,
                item["title"].as_str(),
                item["snippet"].as_str(),
                item["publishedAt"].as_str(),
            ))
        })
        .collect())
}

/// 当前账号能否使用 Coda 搜索与每次所需积分，供两端的设置页和会话内提示使用，不计费。
pub(crate) async fn codaStatus(account: Option<&DesktopAccountAuthority>) -> Value {
    let check = async {
        let Some(account) = account else {
            return Ok(json!({"state": "unknown"}));
        };
        let Some(snapshot) = codaSnapshot(account).await? else {
            return Ok(json!({"state": "signedOut"}));
        };
        if snapshot.tenant != Tenant::Coda {
            return Ok(json!({"state": "siteAccount"}));
        }
        let reply = account
            .gatewayMediaRequest(&snapshot, "GET", "/v1/search", None, None, None, true, 64 * 1024)
            .await
            .map_err(|e| codaAccountFailure(&e))?;
        let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        Ok::<_, HostFailure>(match (reply.status, body["available"].as_bool()) {
            (200, Some(true)) => json!({"state": "available", "price": body["price"]}),
            (200, Some(false)) if body["reason"] == "siteAccount" => json!({"state": "siteAccount"}),
            (200, Some(false)) | (404, _) => json!({"state": "notConfigured"}),
            (401, _) => json!({"state": "signedOut"}),
            _ => json!({"state": "unknown"}),
        })
    };
    match tokio::time::timeout(Duration::from_secs(12), check).await {
        Ok(Ok(value)) => value,
        _ => json!({"state": "unknown"}),
    }
}

/// `account` 只由内置的联网搜索传入；第三方插件经宿主服务调用时没有账号，不能花用户的积分。
pub(crate) async fn query(
    args: Map<String, Value>,
    account: Option<&DesktopAccountAuthority>,
) -> Result<Value, HostFailure> {
    let mut request = parseRequest(args)?;
    if request.provider == "coda" {
        request.timeout = codaTimeout;
    }
    let request = request;
    let work = async {
        match request.provider.as_str() {
            "duckduckgo" => duckduckgo(&request)
                .await
                .map_err(|m| duckFailure(&m, false)),
            "antigravity" => deepseek(&request).await,
            "coda" => codaSearch(&request, account).await,
            _ => tavily(&request).await,
        }
    };
    let sources = match tokio::time::timeout(request.timeout, work).await {
        Ok(result) => result?,
        Err(_) if request.provider == "duckduckgo" => return Err(duckFailure("请求超时", true)),
        Err(_) if request.provider == "coda" => return Err(byStatus(503, "Coda 搜索超时，请稍后再试。")),
        Err(_) => return Err(failure(504, "TIMEOUT", "搜索请求超时")),
    };
    let filtered = filterSourcesByDomains(sources, &request.includeDomains, &request.excludeDomains);
    let truncated = filtered.len() > request.maxResults;
    Ok(json!({
        "sources": filtered.into_iter().take(request.maxResults).collect::<Vec<_>>(),
        "truncated": truncated,
    }))
}
