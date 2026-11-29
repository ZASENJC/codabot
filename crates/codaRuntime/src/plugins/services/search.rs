//! `search.query`：对齐旧 `serviceRouter.ts` 的 `searchQuerySchema` 与 v1 `webSearch` 插件的三个来源
//! （DuckDuckGo、DeepSeek 官方联网搜索、Tavily）。密钥来自插件配置经参数传入，只发往对应地址，
//! 不进事件与日志。
use super::{
    common::{badRequest, byStatus, failure},
    outbound,
    schema::{Shape, defaulted, int, optional, parse, required, trimmed},
};
use coda_contracts::HostFailure;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{sync::LazyLock, time::Duration};
use url::Url;

const maxBody: usize = 4 * 1024 * 1024;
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
}

fn isPublicHttpsBaseUrl(value: &str) -> bool {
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
                Shape::Choice(&["duckduckgo", "antigravity", "tavily"]),
                json!("duckduckgo"),
            ),
            defaulted("maxResults", int(1, 20), json!(8)),
            defaulted("timeoutMs", int(1000, 60000), json!(30000)),
            optional("apiKey", trimmed(0, 4096)),
            optional("tavilyBaseUrl", trimmed(0, 2048)),
            optional("tavilyApiKey", trimmed(0, 4096)),
        ],
        args,
    )
    .map_err(badRequest)?;
    let text = |key: &str| parsed.get(key).and_then(Value::as_str).map(str::to_owned);
    let provider = text("provider").unwrap_or_default();
    let (apiKey, baseUrl, tavilyKey) =
        (text("apiKey"), text("tavilyBaseUrl"), text("tavilyApiKey"));
    let issue = match provider.as_str() {
        "duckduckgo" => (apiKey.is_some() || baseUrl.is_some() || tavilyKey.is_some())
            .then_some("duckduckgo 搜索不接受密钥或自定义地址"),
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
    Ok(Request {
        query: text("query").unwrap_or_default(),
        provider,
        maxResults: parsed["maxResults"].as_u64().unwrap_or(8) as usize,
        timeout: Duration::from_millis(parsed["timeoutMs"].as_u64().unwrap_or(30000)),
        apiKey,
        tavilyBaseUrl: baseUrl,
        tavilyApiKey: tavilyKey,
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
    byStatus(
        if limited { 429 } else { 503 },
        format!(
            "DuckDuckGo 搜索{kind}。{hint}也可前往「设置 → 扩展 → 插件 → 联网搜索 → 配置」，手动选择已配置密钥的 DeepSeek 或 Tavily。\n原因：{message}"
        ),
    )
}

async fn duckduckgo(query: &str) -> Result<Vec<Value>, String> {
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
    let encoded = Url::parse_with_params("https://duckduckgo.com/", [("q", query), ("ia", "web")])
        .map_err(|e| e.to_string())?;
    let page = send(get(encoded.into())).await?;
    let vqd = vqdRegex
        .captures(&page)
        .map(|c| c[1].to_owned())
        .ok_or_else(|| format!("Failed to get the VQD for query \"{query}\"."))?;
    let params = [
        ("q", query),
        ("t", "D"),
        ("l", "en-us"),
        ("kl", "wt-wt"),
        ("s", "0"),
        ("dl", "en"),
        ("ct", "US"),
        ("bing_market", "en-US"),
        ("df", "a"),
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

async fn deepseek(query: &str, apiKey: &str) -> Result<Vec<Value>, HostFailure> {
    let client = outbound::trusted()?;
    let payload = json!({
        "model": "deepseek-v4-flash",
        "max_tokens": 4096,
        "messages": [{"role": "user", "content": [{"type": "text", "text": format!("Perform a web search for the query: {query}")}]}],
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
    let payload = json!({
        "query": request.query,
        "max_results": request.maxResults,
        "search_depth": "basic",
        "include_answer": false,
        "include_raw_content": false,
    });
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

pub(super) async fn query(args: Map<String, Value>) -> Result<Value, HostFailure> {
    let request = parseRequest(args)?;
    let work = async {
        match request.provider.as_str() {
            "duckduckgo" => duckduckgo(&request.query)
                .await
                .map_err(|m| duckFailure(&m, false)),
            "antigravity" => {
                deepseek(
                    &request.query,
                    request.apiKey.as_deref().unwrap_or_default(),
                )
                .await
            }
            _ => tavily(&request).await,
        }
    };
    let sources = match tokio::time::timeout(request.timeout, work).await {
        Ok(result) => result?,
        Err(_) if request.provider == "duckduckgo" => return Err(duckFailure("请求超时", true)),
        Err(_) => return Err(failure(504, "TIMEOUT", "搜索请求超时")),
    };
    let truncated = sources.len() > request.maxResults;
    Ok(json!({
        "sources": sources.into_iter().take(request.maxResults).collect::<Vec<_>>(),
        "truncated": truncated,
    }))
}
