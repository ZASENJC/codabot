//! Secret redaction for upstream error bodies and cross-chunk streaming responses.
#![allow(non_snake_case, non_upper_case_globals)]

use super::ModelError;
use memchr::memmem;
use reqwest::header::HeaderMap;
use serde_json::{Map, Value};
use zeroize::Zeroize;

pub const maxUpstreamErrorBytes: usize = 8192;
const maxSanitizedMessageChars: usize = 200;
const redactedMarker: &str = "[REDACTED]";
const redactedBytes: &[u8] = b"[REDACTED]";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanitizedUpstreamError {
    pub status: u16,
    pub code: Option<String>,
    pub message: Option<String>,
    pub noCharge: bool,
    pub bodyJson: Vec<u8>,
}

impl SanitizedUpstreamError {
    pub fn toModelError(&self) -> ModelError {
        ModelError::Upstream {
            status: self.status,
            code: self.code.clone(),
            message: self.message.clone(),
            noCharge: self.noCharge,
        }
    }
}

fn percentEncode(input: &str, uppercase: bool) -> String {
    const hexUpper: &[u8; 16] = b"0123456789ABCDEF";
    const hexLower: &[u8; 16] = b"0123456789abcdef";
    let table = if uppercase { hexUpper } else { hexLower };
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(table[(b >> 4) as usize] as char);
            out.push(table[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn jsonEscape(input: &str) -> String {
    match serde_json::to_string(input) {
        Ok(quoted) if quoted.len() >= 2 => quoted[1..quoted.len() - 1].to_owned(),
        _ => input.to_owned(),
    }
}

pub(crate) fn buildSecretPatterns(secrets: &[&str]) -> Vec<Vec<u8>> {
    let mut patterns: Vec<Vec<u8>> = Vec::new();
    let mut pushUnique = |candidate: Vec<u8>| {
        if !candidate.is_empty() && !patterns.iter().any(|existing| existing == &candidate) {
            patterns.push(candidate);
        }
    };
    for &raw in secrets {
        if raw.is_empty() {
            continue;
        }
        pushUnique(raw.as_bytes().to_vec());
        let upper = percentEncode(raw, true);
        if upper != raw {
            pushUnique(upper.into_bytes());
        }
        let lower = percentEncode(raw, false);
        if lower != raw {
            pushUnique(lower.into_bytes());
        }
        let escaped = jsonEscape(raw);
        if escaped != raw {
            pushUnique(escaped.into_bytes());
        }
    }
    // Match longer patterns first so a shorter prefix cannot shadow a full encoded secret.
    patterns.sort_by_key(|a| std::cmp::Reverse(a.len()));
    patterns
}

fn isTokenByte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'+' | b'/' | b'=')
}

fn isJwtChar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

fn redactBearerTokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 7 <= bytes.len() && bytes[i..i + 7].eq_ignore_ascii_case(b"bearer ") {
            let start = i + 7;
            let mut end = start;
            while end < bytes.len() && isTokenByte(bytes[end]) {
                end += 1;
            }
            if end - start >= 8 {
                out.push_str(&input[i..start]);
                out.push_str(redactedMarker);
                i = end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redactSkTokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 3 <= bytes.len()
            && &bytes[i..i + 3] == b"sk-"
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            let mut end = i + 3;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_' | b'.'))
            {
                end += 1;
            }
            if end - (i + 3) >= 12 {
                out.push_str(redactedMarker);
                i = end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redactJwtTokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 3 <= bytes.len() && &bytes[i..i + 3] == b"eyJ" {
            let mut p = i;
            while p < bytes.len() && isJwtChar(bytes[p]) {
                p += 1;
            }
            let seg1Len = p - i;
            if seg1Len >= 8 && p < bytes.len() && bytes[p] == b'.' {
                let s2 = p + 1;
                let mut p2 = s2;
                while p2 < bytes.len() && isJwtChar(bytes[p2]) {
                    p2 += 1;
                }
                let seg2Len = p2 - s2;
                if seg2Len >= 8 && p2 < bytes.len() && bytes[p2] == b'.' {
                    let s3 = p2 + 1;
                    let mut p3 = s3;
                    while p3 < bytes.len() && isJwtChar(bytes[p3]) {
                        p3 += 1;
                    }
                    if p3 - s3 >= 8 {
                        out.push_str(redactedMarker);
                        i = p3;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn redactSensitiveText(input: &str, secrets: &[&str]) -> String {
    let mut text = input.to_owned();
    for pattern in buildSecretPatterns(secrets) {
        if let Ok(patStr) = std::str::from_utf8(&pattern)
            && !patStr.is_empty()
            && text.contains(patStr)
        {
            text = text.replace(patStr, redactedMarker);
        }
    }
    let text = redactBearerTokens(&text);
    let text = redactSkTokens(&text);
    redactJwtTokens(&text)
}

fn normalizeMessage(raw: &str, secrets: &[&str]) -> Option<String> {
    let redacted = redactSensitiveText(raw, secrets);
    let mut collapsed = String::with_capacity(redacted.len().min(maxSanitizedMessageChars * 4));
    let mut lastWasSpace = true;
    let mut count = 0usize;
    for ch in redacted.chars() {
        if count >= maxSanitizedMessageChars {
            break;
        }
        if ch.is_control() || ch.is_whitespace() {
            if !lastWasSpace {
                collapsed.push(' ');
                lastWasSpace = true;
                count += 1;
            }
        } else {
            collapsed.push(ch);
            lastWasSpace = false;
            count += 1;
        }
    }
    let trimmed = collapsed.trim().to_owned();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn normalizeErrorCode(raw: &str, secrets: &[&str]) -> Option<String> {
    let redacted = redactSensitiveText(raw, secrets);
    let trimmed = redacted.trim();
    if (2..=64).contains(&trimmed.len())
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

fn headerIndicatesNoCharge(headers: &HeaderMap) -> bool {
    for name in ["x-coda-no-charge", "x-partner-no-charge"] {
        if let Some(val) = headers.get(name).and_then(|v| v.to_str().ok()) {
            let trimmed = val.trim();
            if trimmed == "1" || trimmed.eq_ignore_ascii_case("true") {
                return true;
            }
        }
    }
    false
}

/// Read at most 8192 bytes of an upstream error body, redact secrets/tokens,
/// parse `{ error: { message, code }, no_charge }` + no-charge headers, and return
/// a safe sanitized JSON payload compatible with `parseUpstreamErrorDetail`.
pub fn redactAndParseUpstreamError(
    status: u16,
    headers: &HeaderMap,
    rawBody: &[u8],
    secrets: &[&str],
) -> SanitizedUpstreamError {
    let bounded = &rawBody[..rawBody.len().min(maxUpstreamErrorBytes)];
    let text = String::from_utf8_lossy(bounded);
    let mut noCharge = headerIndicatesNoCharge(headers);
    let mut code: Option<String> = None;
    let mut message: Option<String> = None;

    if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
        let errObj = parsed.get("error").and_then(Value::as_object);
        if let Some(rawCode) = errObj
            .and_then(|o| o.get("code"))
            .or_else(|| parsed.get("code"))
            .and_then(Value::as_str)
        {
            code = normalizeErrorCode(rawCode, secrets);
        }
        if errObj
            .and_then(|o| o.get("no_charge"))
            .and_then(Value::as_bool)
            == Some(true)
            || parsed.get("no_charge").and_then(Value::as_bool) == Some(true)
        {
            noCharge = true;
        }
        if let Some(details) = errObj.and_then(|o| o.get("details")).and_then(Value::as_array) {
            for detail in details {
                let Some(obj) = detail.as_object() else {
                    continue;
                };
                if code.is_none()
                    && let Some(reason) = obj.get("reason").and_then(Value::as_str)
                {
                    code = normalizeErrorCode(reason, secrets);
                }
                if obj
                    .get("metadata")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("no_charge"))
                    .and_then(Value::as_str)
                    .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                {
                    noCharge = true;
                }
            }
        }
        if let Some(rawMsg) = errObj
            .and_then(|o| o.get("message"))
            .and_then(Value::as_str)
            .or_else(|| parsed.get("message").and_then(Value::as_str))
        {
            message = normalizeMessage(rawMsg, secrets);
        }
    } else {
        let trimmed = text.trim_start();
        if !trimmed.starts_with('<') && !trimmed.starts_with('{') {
            message = normalizeMessage(trimmed, secrets);
        }
    }

    let mut errMap = Map::new();
    errMap.insert(
        "message".to_owned(),
        Value::String(message.clone().unwrap_or_default()),
    );
    if let Some(ref c) = code {
        errMap.insert("code".to_owned(), Value::String(c.clone()));
    }
    let mut root = Map::new();
    root.insert("error".to_owned(), Value::Object(errMap));
    if noCharge {
        root.insert("no_charge".to_owned(), Value::Bool(true));
    }
    let bodyJson = serde_json::to_vec(&Value::Object(root))
        .unwrap_or_else(|_| br#"{"error":{"message":""}}"#.to_vec());

    SanitizedUpstreamError {
        status,
        code,
        message,
        noCharge,
        bodyJson,
    }
}

/// Extract top-level `"model"` string from a JSON request body without mutating bytes.
pub fn extractJsonTopLevelModel(body: &[u8]) -> Option<String> {
    let val: Value = serde_json::from_slice(body).ok()?;
    val.as_object()?
        .get("model")?
        .as_str()
        .map(|s| s.to_owned())
}

/// Exact byte-level cross-chunk sliding tail-window secret redaction filter.
/// Unmatched bytes are emitted 100% verbatim so multi-byte UTF-8 and SSE frames
/// split across chunk boundaries remain completely lossless.
pub struct SecretRedactingFilter {
    patterns: Vec<Vec<u8>>,
    tail: Vec<u8>,
}

impl SecretRedactingFilter {
    pub fn new(secrets: &[&str]) -> Self {
        Self {
            patterns: buildSecretPatterns(secrets),
            tail: Vec::new(),
        }
    }

    pub fn containsSecretBytes(&self, bytes: &[u8]) -> bool {
        self.patterns
            .iter()
            .any(|pat| !pat.is_empty() && memmem::find(bytes, pat).is_some())
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        if chunk.is_empty() {
            return Vec::new();
        }
        if self.patterns.is_empty() {
            return chunk.to_vec();
        }

        let mut buf = Vec::with_capacity(self.tail.len() + chunk.len());
        buf.extend_from_slice(&self.tail);
        buf.extend_from_slice(chunk);
        self.tail.clear();

        let cleaned = self.replaceMatches(&buf);
        let holdback = self.longestPrefixOverlap(&cleaned);
        if holdback == 0 {
            return cleaned;
        }
        let emitEnd = cleaned.len() - holdback;
        self.tail.extend_from_slice(&cleaned[emitEnd..]);
        cleaned[..emitEnd].to_vec()
    }

    pub fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.tail)
    }

    fn replaceMatches(&self, buf: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(buf.len());
        let mut pos = 0usize;
        while pos < buf.len() {
            let mut best: Option<(usize, usize)> = None;
            for pat in &self.patterns {
                if let Some(rel) = memmem::find(&buf[pos..], pat) {
                    let abs = pos + rel;
                    match best {
                        None => best = Some((abs, pat.len())),
                        Some((bestPos, bestLen))
                            if abs < bestPos || (abs == bestPos && pat.len() > bestLen) =>
                        {
                            best = Some((abs, pat.len()));
                        }
                        _ => {}
                    }
                }
            }
            match best {
                Some((matchPos, matchLen)) => {
                    out.extend_from_slice(&buf[pos..matchPos]);
                    out.extend_from_slice(redactedBytes);
                    pos = matchPos + matchLen;
                }
                None => {
                    out.extend_from_slice(&buf[pos..]);
                    break;
                }
            }
        }
        out
    }

    fn longestPrefixOverlap(&self, data: &[u8]) -> usize {
        let mut maxOverlap = 0usize;
        for pat in &self.patterns {
            let maxCheck = data.len().min(pat.len().saturating_sub(1));
            for len in (maxOverlap + 1..=maxCheck).rev() {
                if data[data.len() - len..] == pat[..len] {
                    maxOverlap = len;
                    break;
                }
            }
        }
        maxOverlap
    }
}

impl Drop for SecretRedactingFilter {
    fn drop(&mut self) {
        for pat in &mut self.patterns {
            pat.zeroize();
        }
        self.tail.zeroize();
    }
}
