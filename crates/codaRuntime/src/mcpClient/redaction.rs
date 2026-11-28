//! 连接与调用错误脱敏，对应 `getMcpError`：配置里的密钥值整体替换，网址去掉查询与锚点。
use super::config::Server;
use regex::Regex;
use std::sync::LazyLock;
use url::Url;

const messageLimit: usize = 2000;

static addresses: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s"'<>]+"#).ok());
/// rmcp 的传输错误带着泛型类型名，对主人没有意义，只保留后面的原因。
static noise: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:Transport send error: )?Transport \[[^\]]*\] error: ").ok());

fn token(secret: &str) -> Option<&str> {
    let (scheme, rest) = secret.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    (["bearer", "basic"]
        .iter()
        .any(|known| scheme.eq_ignore_ascii_case(known))
        && !rest.is_empty())
    .then_some(rest)
}

pub(super) fn mcpError(message: &str, server: &Server) -> String {
    let mut message = noise.as_ref().map_or_else(
        || message.to_owned(),
        |pattern| pattern.replace_all(message, "").into_owned(),
    );
    for secret in server.secrets() {
        if !secret.is_empty() {
            message = message.replace(secret, "[REDACTED]");
        }
        if let Some(token) = token(secret) {
            message = message.replace(token, "[REDACTED]");
        }
    }
    let message = match addresses.as_ref() {
        Some(pattern) => pattern
            .replace_all(&message, |found: &regex::Captures<'_>| {
                let raw = &found[0];
                match Url::parse(raw) {
                    Ok(mut url) => {
                        url.set_query(None);
                        url.set_fragment(None);
                        url.into()
                    }
                    Err(_) => raw.to_owned(),
                }
            })
            .into_owned(),
        // 正则无法编译时宁可丢弃全文，也不返回可能带密钥的网址。
        None => "MCP 连接失败".to_owned(),
    };
    let mut units = 0;
    message
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= messageLimit
        })
        .collect()
}
