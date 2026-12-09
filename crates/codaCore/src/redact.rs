//! 与模型无关的凭据形态脱敏：Bearer 令牌、`sk-` 类密钥与 JWT。模型上游错误与诊断日志共用。
#![allow(non_snake_case, non_upper_case_globals)]

pub const redactedMarker: &str = "[REDACTED]";

/// 依次替换 Bearer 令牌、`sk-` 类密钥与 JWT。
pub fn redactTokens(input: &str) -> String {
    redactJwtTokens(&redactSkTokens(&redactBearerTokens(input)))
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
