//! 记忆旁路提取专用的真实密钥与凭据形态判定（仅依赖 `std`，独立于外传闸门指纹）。

const pemBeginPrefix: &[u8] = b"-----BEGIN";
const pemDashSuffix: &[u8] = b"-----";
const pemPrivateKeyPhrase: &[u8] = b"PRIVATE KEY";
const pemMaxLabelBytes: usize = 64;

const bearerKeyword: &[u8] = b"bearer";
const bearerMinLen: usize = 16;
const bearerMixedMinLen: usize = 12;
const bearerMinAlnumCount: usize = 4;

const skMinTailLen: usize = 16;
const ghpMinTailLen: usize = 20;
const githubPatMinTailLen: usize = 20;
const aizaMinTailLen: usize = 20;
const slackMinTailLen: usize = 16;
const akiaTailLen: usize = 16;

const uuidLen: usize = 36;
const highEntropyMinLen: usize = 28;
const highEntropyMinUpper: usize = 3;
const highEntropyMinLower: usize = 3;
const highEntropyMinDigit: usize = 3;
const highEntropyMinDistinct: usize = 16;
const highEntropyMinBits: f64 = 4.2;

/// 判定自由文本（记忆 `content` / `why`）中是否包含疑似真实密钥或凭据。
/// 命中时由调用方只丢弃对应单条，同批其他条目照常处理。
pub fn isSecretLike(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    hasPemPrivateKeyHeader(text)
        || hasBearerToken(text)
        || hasKnownSecretPrefix(text)
        || hasHighEntropyToken(text)
}

fn hasPemPrivateKeyHeader(text: &str) -> bool {
    let bytes = text.as_bytes();
    let minHeaderLen =
        pemBeginPrefix.len() + 1 + pemPrivateKeyPhrase.len() + pemDashSuffix.len();
    if bytes.len() < minHeaderLen {
        return false;
    }
    let lastStart = bytes.len() - pemBeginPrefix.len();
    let mut i = 0;
    while i <= lastStart {
        if bytes[i..i + pemBeginPrefix.len()].eq_ignore_ascii_case(pemBeginPrefix) {
            let afterBegin = i + pemBeginPrefix.len();
            if afterBegin < bytes.len()
                && matches!(bytes[afterBegin], b' ' | b'\t')
                && matchPemPrivateKeyLabel(&bytes[afterBegin..])
            {
                return true;
            }
            i = afterBegin;
            continue;
        }
        i += 1;
    }
    false
}

fn matchPemPrivateKeyLabel(rest: &[u8]) -> bool {
    let mut start = 0;
    while start < rest.len() && matches!(rest[start], b' ' | b'\t') {
        start += 1;
    }
    let mut normalized = [0u8; pemMaxLabelBytes];
    let mut normLen = 0usize;
    let mut prevSpace = true;

    for j in start..rest.len() {
        if rest[j..].starts_with(pemDashSuffix) {
            if normLen > 0 && normalized[normLen - 1] == b' ' {
                normLen -= 1;
            }
            return containsWordPhrase(&normalized[..normLen], pemPrivateKeyPhrase);
        }
        if j - start >= pemMaxLabelBytes {
            return false;
        }
        match rest[j] {
            b' ' | b'\t' => {
                if !prevSpace {
                    if normLen >= pemMaxLabelBytes {
                        return false;
                    }
                    normalized[normLen] = b' ';
                    normLen += 1;
                    prevSpace = true;
                }
            }
            b if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') => {
                if normLen >= pemMaxLabelBytes {
                    return false;
                }
                normalized[normLen] = b.to_ascii_uppercase();
                normLen += 1;
                prevSpace = false;
            }
            _ => return false,
        }
    }
    false
}

fn containsWordPhrase(haystack: &[u8], needle: &[u8]) -> bool {
    if haystack.len() < needle.len() {
        return false;
    }
    let last = haystack.len() - needle.len();
    for i in 0..=last {
        if &haystack[i..i + needle.len()] == needle {
            let beforeOk = i == 0 || haystack[i - 1] == b' ';
            let afterIdx = i + needle.len();
            let afterOk = afterIdx == haystack.len() || haystack[afterIdx] == b' ';
            if beforeOk && afterOk {
                return true;
            }
        }
    }
    false
}

fn hasBearerToken(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < bearerKeyword.len() + 1 + bearerMixedMinLen {
        return false;
    }
    let lastStart = bytes.len() - bearerKeyword.len();
    let mut i = 0;
    while i <= lastStart {
        let boundaryBefore = i == 0 || !isAsciiWordByte(bytes[i - 1]);
        if boundaryBefore
            && bytes[i..i + bearerKeyword.len()].eq_ignore_ascii_case(bearerKeyword)
        {
            let mut pos = i + bearerKeyword.len();
            let wsStart = pos;
            while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
                pos += 1;
            }
            if pos > wsStart {
                let tokStart = pos;
                while pos < bytes.len() && isBearerTokenByte(bytes[pos]) {
                    pos += 1;
                }
                let mut tokEnd = pos;
                while tokEnd > tokStart && bytes[tokEnd - 1] == b'.' {
                    tokEnd -= 1;
                }
                if isBearerSecretToken(&bytes[tokStart..tokEnd]) {
                    return true;
                }
            }
            i += bearerKeyword.len();
            continue;
        }
        i += 1;
    }
    false
}

fn isAsciiWordByte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn isBearerTokenByte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'+' | b'/' | b'=' | b'-')
}

fn isBearerSecretToken(token: &[u8]) -> bool {
    if token.len() < bearerMixedMinLen {
        return false;
    }
    let mut alnumCount = 0usize;
    let mut upperCount = 0usize;
    let mut hasLower = false;
    let mut hasUpperAfterFirst = false;
    let mut hasDigit = false;
    let mut hasSymbol = false;

    for (idx, &b) in token.iter().enumerate() {
        if b.is_ascii_uppercase() {
            alnumCount += 1;
            upperCount += 1;
            if idx > 0 {
                hasUpperAfterFirst = true;
            }
        } else if b.is_ascii_lowercase() {
            alnumCount += 1;
            hasLower = true;
        } else if b.is_ascii_digit() {
            alnumCount += 1;
            hasDigit = true;
        } else {
            hasSymbol = true;
        }
    }

    if alnumCount < bearerMinAlnumCount {
        return false;
    }
    if token.len() >= bearerMinLen {
        return true;
    }
    let hasMixedCase = hasLower && (upperCount >= 2 || hasUpperAfterFirst);
    hasDigit || hasSymbol || hasMixedCase
}

fn hasKnownSecretPrefix(text: &str) -> bool {
    let bytes = text.as_bytes();
    for i in 0..bytes.len() {
        if i > 0 && isPrefixDisallowedBefore(bytes[i - 1]) {
            continue;
        }
        if matchesKnownPrefix(&bytes[i..]) {
            return true;
        }
    }
    false
}

fn isPrefixDisallowedBefore(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn matchesKnownPrefix(rest: &[u8]) -> bool {
    match rest[0] {
        b's' => rest
            .strip_prefix(b"sk-")
            .is_some_and(|tail| hasPrefixTail(tail, skMinTailLen, |b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')),
        b'g' => {
            rest.strip_prefix(b"ghp_")
                .is_some_and(|tail| hasPrefixTail(tail, ghpMinTailLen, |b| b.is_ascii_alphanumeric()))
                || rest
                    .strip_prefix(b"github_pat_")
                    .is_some_and(|tail| hasPrefixTail(tail, githubPatMinTailLen, |b| b.is_ascii_alphanumeric() || b == b'_'))
        }
        b'A' => {
            rest.strip_prefix(b"AIza")
                .is_some_and(|tail| hasPrefixTail(tail, aizaMinTailLen, |b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
                || rest.strip_prefix(b"AKIA").is_some_and(matchesAkiaTail)
        }
        b'x' => rest
            .strip_prefix(b"xoxb-")
            .or_else(|| rest.strip_prefix(b"xoxp-"))
            .is_some_and(|tail| hasPrefixTail(tail, slackMinTailLen, |b| b.is_ascii_alphanumeric() || b == b'-')),
        _ => false,
    }
}

fn hasPrefixTail(tail: &[u8], minLen: usize, allowed: impl Fn(u8) -> bool) -> bool {
    let mut count = 0usize;
    let mut hasAlnum = false;
    for &b in tail {
        if !allowed(b) {
            break;
        }
        count += 1;
        if b.is_ascii_alphanumeric() {
            hasAlnum = true;
        }
        if count >= minLen && hasAlnum {
            return true;
        }
    }
    false
}

fn matchesAkiaTail(tail: &[u8]) -> bool {
    if tail.len() < akiaTailLen {
        return false;
    }
    let bodyOk = tail[..akiaTailLen]
        .iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let nextOk = tail
        .get(akiaTailLen)
        .is_none_or(|b| !b.is_ascii_alphanumeric());
    bodyOk && nextOk
}

fn hasHighEntropyToken(text: &str) -> bool {
    for rawChunk in text.split(isChunkDelimiter) {
        let chunk = rawChunk.trim_end_matches(['.', '!', '?']);
        if chunk.len() < highEntropyMinLen {
            continue;
        }
        if chunk.bytes().any(|b| matches!(b, b'/' | b'.' | b'\\')) {
            continue;
        }
        for run in chunk.split(|c: char| !c.is_ascii()) {
            if run.len() < highEntropyMinLen {
                continue;
            }
            let candidate = extractAssignmentValue(run);
            if isHighEntropyCandidate(candidate.as_bytes()) {
                return true;
            }
        }
    }
    false
}

fn isChunkDelimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\''
                | '`'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | ','
                | ';'
                | '，'
                | '；'
                | '：'
                | '、'
                | '。'
                | '！'
                | '？'
                | '（'
                | '）'
                | '【'
                | '】'
                | '「'
                | '」'
                | '『'
                | '』'
                | '《'
                | '》'
                | '〈'
                | '〉'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '—'
                | '…'
                | '·'
        )
}

fn extractAssignmentValue(run: &str) -> &str {
    if let Some(eq) = run.find('=') {
        let afterEq = &run[eq + 1..];
        if afterEq.bytes().any(|b| b != b'=') {
            return afterEq;
        }
    }
    if let Some(colon) = run.find(':') {
        return &run[colon + 1..];
    }
    run
}

fn isHighEntropyCandidate(bytes: &[u8]) -> bool {
    if bytes.len() < highEntropyMinLen {
        return false;
    }
    if !bytes.iter().all(|&b| isHighEntropyTokenByte(b)) {
        return false;
    }
    if containsStandardUuid(bytes) || isPureHexHash(bytes) || hasDateOrTimestampPattern(bytes) {
        return false;
    }

    let mut upperCount = 0usize;
    let mut lowerCount = 0usize;
    let mut digitCount = 0usize;
    let mut counts = [0u32; 128];

    for &b in bytes {
        if b.is_ascii_uppercase() {
            upperCount += 1;
        } else if b.is_ascii_lowercase() {
            lowerCount += 1;
        } else if b.is_ascii_digit() {
            digitCount += 1;
        }
        if let Some(slot) = counts.get_mut(usize::from(b)) {
            *slot += 1;
        }
    }

    if upperCount < highEntropyMinUpper
        || lowerCount < highEntropyMinLower
        || digitCount < highEntropyMinDigit
    {
        return false;
    }

    let len = bytes.len() as f64;
    let mut distinct = 0usize;
    let mut entropy = 0.0f64;
    for count in counts {
        if count > 0 {
            distinct += 1;
            let p = f64::from(count) / len;
            entropy -= p * p.log2();
        }
    }

    distinct >= highEntropyMinDistinct && entropy >= highEntropyMinBits
}

fn isHighEntropyTokenByte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'=' | b'~' | b'-')
}

fn isPureHexHash(bytes: &[u8]) -> bool {
    let body = bytes
        .strip_prefix(b"0x")
        .or_else(|| bytes.strip_prefix(b"0X"))
        .unwrap_or(bytes);
    !body.is_empty() && body.iter().all(u8::is_ascii_hexdigit)
}

fn isStandardUuid(bytes: &[u8]) -> bool {
    if bytes.len() != uuidLen {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn containsStandardUuid(bytes: &[u8]) -> bool {
    if bytes.len() < uuidLen {
        return false;
    }
    let last = bytes.len() - uuidLen;
    for i in 0..=last {
        let beforeOk = i == 0 || matches!(bytes[i - 1], b'-' | b'_');
        let afterIdx = i + uuidLen;
        let afterOk = afterIdx == bytes.len() || matches!(bytes[afterIdx], b'-' | b'_');
        if beforeOk && afterOk && isStandardUuid(&bytes[i..afterIdx]) {
            return true;
        }
    }
    false
}

fn hasDateOrTimestampPattern(bytes: &[u8]) -> bool {
    for i in 0..bytes.len() {
        if !isDateStartBoundary(bytes, i) {
            continue;
        }
        if matchesSeparatedDate(&bytes[i..]) || matchesCompactDate(&bytes[i..]) {
            return true;
        }
    }
    false
}

fn isDateStartBoundary(bytes: &[u8], idx: usize) -> bool {
    if idx == 0 || matches!(bytes[idx - 1], b'-' | b'_') {
        return true;
    }
    matches!(bytes[idx - 1], b'v' | b'V' | b'r' | b'R')
        && (idx == 1 || matches!(bytes[idx - 2], b'-' | b'_'))
}

fn matchesSeparatedDate(slice: &[u8]) -> bool {
    if slice.len() < 10 {
        return false;
    }
    let sep = slice[4];
    if !matches!(sep, b'-' | b'_') || slice[7] != sep {
        return false;
    }
    if !isValidDateSlices(&slice[0..4], &slice[5..7], &slice[8..10]) {
        return false;
    }
    slice
        .get(10)
        .is_none_or(|&b| matches!(b, b'-' | b'_' | b'T' | b't' | b'Z' | b'z'))
}

fn matchesCompactDate(slice: &[u8]) -> bool {
    if slice.len() < 8 {
        return false;
    }
    if !isValidDateSlices(&slice[0..4], &slice[4..6], &slice[6..8]) {
        return false;
    }
    let rest = &slice[8..];
    if rest.is_empty() || matches!(rest[0], b'-' | b'_') {
        return true;
    }
    if rest.len() >= 6 && isValidCompactTime(&rest[0..6]) && isTimestampTailBoundary(&rest[6..]) {
        return true;
    }
    if matches!(rest[0], b'T' | b't') {
        let afterT = &rest[1..];
        if afterT.len() >= 6
            && isValidCompactTime(&afterT[0..6])
            && isTimestampTailBoundary(&afterT[6..])
        {
            return true;
        }
        if afterT.len() >= 8
            && isValidSeparatedTime(&afterT[0..8])
            && isTimestampTailBoundary(&afterT[8..])
        {
            return true;
        }
    }
    false
}

fn isTimestampTailBoundary(tail: &[u8]) -> bool {
    match tail.first() {
        None | Some(b'-' | b'_' | b'+') => true,
        Some(b'Z' | b'z') => tail.get(1).is_none_or(|&b| matches!(b, b'-' | b'_')),
        _ => false,
    }
}

fn isValidDateSlices(yearBytes: &[u8], monthBytes: &[u8], dayBytes: &[u8]) -> bool {
    let Some(year) = parseAsciiDigits(yearBytes) else {
        return false;
    };
    let Some(month) = parseAsciiDigits(monthBytes) else {
        return false;
    };
    let Some(day) = parseAsciiDigits(dayBytes) else {
        return false;
    };
    if !(1900..=2099).contains(&year) || !(1..=12).contains(&month) {
        return false;
    }
    let maxDay = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    (1..=maxDay).contains(&day)
}

fn isValidCompactTime(bytes: &[u8]) -> bool {
    if bytes.len() != 6 {
        return false;
    }
    isValidTimeSlices(&bytes[0..2], &bytes[2..4], &bytes[4..6])
}

fn isValidSeparatedTime(bytes: &[u8]) -> bool {
    if bytes.len() != 8 {
        return false;
    }
    let sep = bytes[2];
    if !matches!(sep, b'-' | b'_') || bytes[5] != sep {
        return false;
    }
    isValidTimeSlices(&bytes[0..2], &bytes[3..5], &bytes[6..8])
}

fn isValidTimeSlices(hourBytes: &[u8], minBytes: &[u8], secBytes: &[u8]) -> bool {
    let Some(hour) = parseAsciiDigits(hourBytes) else {
        return false;
    };
    let Some(minute) = parseAsciiDigits(minBytes) else {
        return false;
    };
    let Some(second) = parseAsciiDigits(secBytes) else {
        return false;
    };
    hour <= 23 && minute <= 59 && second <= 60
}

fn parseAsciiDigits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0u32;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
    }
    Some(value)
}
