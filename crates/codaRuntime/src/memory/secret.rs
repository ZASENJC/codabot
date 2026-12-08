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
/// 含至少两个大写字母、且小写连续段平均长度达到此值的 token 视为驼峰标识符（随机 base62 约 1.7）。
const identifierMinLowerRun: f64 = 3.5;

const jwtMinHeaderLen: usize = 10;
const jwtMinPayloadLen: usize = 10;
const jwtMinSignatureLen: usize = 16;

const assignedMinLen: usize = 20;
const assignedHexMinLen: usize = 32;
const assignedMinDistinct: usize = 12;
const assignedMinBits: f64 = 3.6;
const assignedSlashMinBits: f64 = 4.0;
const assignedLowerCoreMinLen: usize = 16;
/// 赋值语境的键名按词切分（`_` `-` `.`、大小写与字母数字边界）后，任一词命中即视为凭据键。
const assignedKeyWords: &[&str] = &[
    "key",
    "keys",
    "apikey",
    "accesskey",
    "secretkey",
    "privatekey",
    "token",
    "tokens",
    "apitoken",
    "accesstoken",
    "authtoken",
    "refreshtoken",
    "secret",
    "secrets",
    "password",
    "passwd",
    "passphrase",
    "pass",
    "pwd",
    "auth",
    "authorization",
    "credential",
    "credentials",
    "cookie",
];
/// 键名含这些词时值是公开指纹或标识（如 `publicKeySha256`、`keyId`），不按凭据判定。
const assignedNonSecretKeyWords: &[&str] = &[
    "public",
    "pub",
    "id",
    "hash",
    "sha",
    "md5",
    "digest",
    "fingerprint",
    "checksum",
];
const assignedKeyWordsCjk: &[&str] = &["密钥", "秘钥", "密码", "口令", "令牌", "凭据", "凭证"];
const urlPasswordPlaceholders: &[&str] = &["password", "passwd", "pass", "pwd", "secret"];

/// 判定自由文本（记忆 `content` / `why` / 作废 `reason`）中是否包含疑似真实密钥或凭据。
/// 命中时由调用方只丢弃对应单条，同批其他条目照常处理。
pub fn isSecretLike(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    hasPemPrivateKeyHeader(text)
        || hasBearerToken(text)
        || hasKnownSecretPrefix(text)
        || hasJwtToken(text)
        || hasUrlCredential(text)
        || hasAssignedSecret(text)
        || hasHighEntropyToken(text)
}

fn isBase64UrlByte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// JWT：`eyJ` 起头（`{"` 的 base64url）的三段式 token，各段只含 base64url 字符。
fn hasJwtToken(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if !bytes[i..].starts_with(b"eyJ") || (i > 0 && isBase64UrlByte(bytes[i - 1])) {
            i += 1;
            continue;
        }
        let mut pos = i;
        let mut lens = [0usize; 3];
        let mut complete = true;
        for (seg, len) in lens.iter_mut().enumerate() {
            let segStart = pos;
            while pos < bytes.len() && isBase64UrlByte(bytes[pos]) {
                pos += 1;
            }
            *len = pos - segStart;
            if seg < 2 {
                if pos < bytes.len() && bytes[pos] == b'.' {
                    pos += 1;
                } else {
                    complete = false;
                    break;
                }
            }
        }
        if complete
            && lens[0] >= jwtMinHeaderLen
            && lens[1] >= jwtMinPayloadLen
            && lens[2] >= jwtMinSignatureLen
        {
            return true;
        }
        i += 3;
    }
    false
}

/// URL 用户信息里带口令：`scheme://user:password@host`（口令为空或明显占位符时不算）。
fn hasUrlCredential(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(off) = text[from..].find("://") {
        let sep = from + off;
        from = sep + 3;
        if sep == 0 || !bytes[sep - 1].is_ascii_alphanumeric() {
            continue;
        }
        let mut colon = None;
        let mut at = None;
        for (pos, &b) in bytes.iter().enumerate().skip(sep + 3) {
            match b {
                b'@' => {
                    at = Some(pos);
                    break;
                }
                b':' if colon.is_none() => colon = Some(pos),
                b'/' | b'?' | b'#' | b'"' | b'\'' | b'<' | b'>' => break,
                _ if b.is_ascii_whitespace() => break,
                _ => (),
            }
        }
        if let (Some(colon), Some(at)) = (colon, at)
            && isRealUrlPassword(&bytes[colon + 1..at])
        {
            return true;
        }
    }
    false
}

fn isRealUrlPassword(password: &[u8]) -> bool {
    if password.is_empty()
        || matches!(password[0], b'<' | b'$' | b'{' | b'[')
        || password
            .iter()
            .all(|b| matches!(b, b'*' | b'x' | b'X' | b'.'))
    {
        return false;
    }
    !urlPasswordPlaceholders
        .iter()
        .any(|word| password.eq_ignore_ascii_case(word.as_bytes()))
}

/// 赋值语境：凭据类键名（`API_KEY=`、`token:`、`密码：` 等）后紧跟的值按凭据形态判定，
/// 覆盖高熵通用判定放过的长十六进制、纯小写加数字与含 `/` 的 base64 值。
fn hasAssignedSecret(text: &str) -> bool {
    text.char_indices().any(|(idx, ch)| {
        matches!(ch, '=' | ':' | '：')
            && isSecretKeyBefore(&text[..idx])
            && isAssignedSecretValue(assignedValueAfter(&text[idx + ch.len_utf8()..]))
    })
}

fn isSecretKeyBefore(head: &str) -> bool {
    let head = head.trim_end_matches([' ', '\t', '"', '\'']);
    if assignedKeyWordsCjk.iter().any(|word| head.ends_with(word)) {
        return true;
    }
    let keyStart = head
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .last()
        .map_or(head.len(), |(idx, _)| idx);
    let matches = |words: &[&str], word: &str| words.iter().any(|kw| word.eq_ignore_ascii_case(kw));
    let words = keyWords(&head[keyStart..]);
    words.iter().any(|word| matches(assignedKeyWords, word))
        && !words
            .iter()
            .any(|word| matches(assignedNonSecretKeyWords, word))
}

/// 把 ASCII 键名按分隔符、小写到大写与字母数字边界切成词（`AWS_SECRET_ACCESS_KEY`、`apiKey`、`token2`）。
fn keyWords(key: &str) -> Vec<&str> {
    let bytes = key.as_bytes();
    let mut cuts = vec![0usize];
    for i in 1..bytes.len() {
        let (prev, cur) = (bytes[i - 1], bytes[i]);
        if !cur.is_ascii_alphanumeric()
            || !prev.is_ascii_alphanumeric()
            || (prev.is_ascii_lowercase() && cur.is_ascii_uppercase())
            || (prev.is_ascii_digit() != cur.is_ascii_digit())
        {
            cuts.push(i);
        }
    }
    cuts.push(bytes.len());
    cuts.windows(2)
        .map(|w| key[w[0]..w[1]].trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect()
}

fn assignedValueAfter(rest: &str) -> &str {
    let rest = rest.trim_start_matches([' ', '\t', '"', '\'', '`']);
    let end = rest
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | ';' | '，' | '；' | '。')
        })
        .unwrap_or(rest.len());
    rest[..end].trim_end_matches(['.', '!', '?', ')', ']', '}'])
}

fn isAssignedValueByte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-' | b'~')
}

fn isAssignedSecretValue(value: &str) -> bool {
    let bytes = value.as_bytes();
    if !bytes.iter().all(|&b| isAssignedValueByte(b))
        || containsStandardUuid(bytes)
        || hasDateOrTimestampPattern(bytes)
    {
        return false;
    }
    if isPureHexHash(bytes) {
        return bytes.len() >= assignedHexMinLen;
    }
    if bytes.len() < assignedMinLen {
        return false;
    }
    let stats = tokenStats(bytes);
    if stats.distinct < assignedMinDistinct || looksLikeIdentifier(bytes, &stats) {
        return false;
    }
    if bytes.contains(&b'/') {
        return bytes[0] != b'/'
            && !value.contains("//")
            && stats.upper >= 2
            && stats.lower >= 2
            && stats.digit >= 1
            && stats.bits >= assignedSlashMinBits;
    }
    if stats.upper + stats.lower < 4 || stats.bits < assignedMinBits {
        return false;
    }
    if stats.upper > 0 {
        return stats.digit >= 2;
    }
    // 纯小写加数字：取不含 `-` `_` 的最长一段，随机值的数字在其中散落成多段，
    // `prod-db-credentials-2024`、`oauth2-pkce-flow-v3` 这类命名拆开后每段都很短或数字成块。
    let core = bytes
        .split(|b| matches!(b, b'-' | b'_'))
        .max_by_key(|seg| seg.len())
        .unwrap_or(bytes);
    let coreDigits = core.iter().filter(|b| b.is_ascii_digit()).count();
    let coreDigitRuns = core
        .split(|b| !b.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .count();
    core.len() >= assignedLowerCoreMinLen && coreDigits >= 4 && coreDigitRuns >= 3
}

struct TokenStats {
    upper: usize,
    lower: usize,
    digit: usize,
    distinct: usize,
    bits: f64,
}

fn tokenStats(bytes: &[u8]) -> TokenStats {
    let mut counts = [0u32; 128];
    let mut stats = TokenStats {
        upper: 0,
        lower: 0,
        digit: 0,
        distinct: 0,
        bits: 0.0,
    };
    for &b in bytes {
        if b.is_ascii_uppercase() {
            stats.upper += 1;
        } else if b.is_ascii_lowercase() {
            stats.lower += 1;
        } else if b.is_ascii_digit() {
            stats.digit += 1;
        }
        if let Some(slot) = counts.get_mut(usize::from(b)) {
            *slot += 1;
        }
    }
    let len = bytes.len() as f64;
    for count in counts {
        if count > 0 {
            stats.distinct += 1;
            let p = f64::from(count) / len;
            stats.bits -= p * p.log2();
        }
    }
    stats
}

/// 驼峰标识符（如 `applyExtractionWithVectors2024Version3`）由成词的小写段组成，随机 token 的小写段很短。
fn looksLikeIdentifier(bytes: &[u8], stats: &TokenStats) -> bool {
    if stats.upper < 2 {
        return false;
    }
    let runs = bytes
        .split(|b| !b.is_ascii_lowercase())
        .filter(|run| !run.is_empty())
        .count();
    runs > 0 && stats.lower as f64 / runs as f64 >= identifierMinLowerRun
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

    let stats = tokenStats(bytes);
    stats.upper >= highEntropyMinUpper
        && stats.lower >= highEntropyMinLower
        && stats.digit >= highEntropyMinDigit
        && stats.distinct >= highEntropyMinDistinct
        && stats.bits >= highEntropyMinBits
        && !looksLikeIdentifier(bytes, &stats)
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
