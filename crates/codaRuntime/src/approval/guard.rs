//! 回合级安全护栏的数据面（设计 harnessRemoteDesign §8.2、§9 第 6、10 项，browserUseDesign §3.1 B-D1、B-D3）：
//! 回合污点来源名单、本机内容来源名单，以及用于外传闸门的本机内容指纹（含网址外传专用高精度凭据子集）。
//! 指纹只存哈希与来源标签，不存原文；比对命中也只返回来源标签，不返回命中的内容。
use coda_contracts::{KernelContent, KernelToolResult};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, hash_map::Entry};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

/// 读到即让本回合带污点的工具：它们返回远端终端、远端命令、公网协作空间或受控浏览器的不可信内容，可能夹带提示注入。
/// 工作区镜像目录里「待审阅」文件的读取，在 H2a 实现后也并入这里。
const taintSources: &[&str] = &[
    "news",
    "harnessProject",
    "vpsTerminalSnapshot",
    "vpsTerminalWait",
    "vpsAgentTranscript",
    "vpsExec",
    // 远端文件名与内容、进程名与目录、Git 差异、同步面板明细（harnessRemoteToolkitDesign §2.2）。
    "vpsFilesList",
    "vpsFileRead",
    "vpsPortsList",
    "vpsGitReview",
    "vpsSyncDetail",
    // 协作空间里公网或他人可写入的内容：调研样本（公网受访者）、附件、待审提案（workWorkspaceToolkitDesign §7）。
    "workspaceSurveyResponses",
    "workspaceSurveySummary",
    "workspaceSurveyExportCsv",
    "workspaceAttachmentRead",
    "workspaceKbProposals",
    // 受控浏览器每个动作的结果都带网页可控的标题与地址，读取后整回合带污点（browserUseDesign §3.1 B-D1）。
    "browser",
];

/// 结果来自本机文件或用户数据的工具：其输出记入本机内容指纹。
/// 远端（vps*）与网页（web_fetch、web_search、browser）的结果不在此列。
const localSources: &[&str] = &[
    "harnessProject",
    "bash",
    "bashOutput",
    "read",
    "ls",
    "glob",
    "grep",
    "docInspect",
    "docRead",
    "docRender",
    "memory",
    "otherAgentMemory",
    "workspaceFiles",
    "getDocument",
    "mailbox",
    "ffprobe",
    "skillOperator",
    "teamResources",
];

/// 结果里只有含远端可控名字时才带污点的工具（结果详情 `untrusted` 为 true 时）：
/// 待审 / 冲突里的远端文件名、打开已有远端工作树时取自远端的分支名、下载下来的远端文件名，
/// 以及提交历史与冲突处理结果里的远端分支名与路径。
const conditionalTaintSources: &[&str] = &[
    "vpsSyncStatus",
    "vpsSyncHandoff",
    "vpsWorktreeOpen",
    "vpsFilesTransfer",
    "vpsSyncControl",
    "vpsSyncResolve",
];

pub(super) fn isTaintSource(name: &str) -> bool {
    taintSources.contains(&name)
}

/// 同步工具的结果带远端可控的文件名（待审或冲突列表非空）时视为污点来源。
pub(super) fn taintedByResult(name: &str, result: &KernelToolResult) -> bool {
    taintedByDetails(name, &result.details.0)
}

/// 同上，直接看结果详情（会话历史里的工具结果行）。
pub(super) fn taintedByDetails(name: &str, details: &Value) -> bool {
    conditionalTaintSources.contains(&name) && details.get("untrusted") == Some(&Value::Bool(true))
}

pub(super) fn isLocalSource(name: &str) -> bool {
    localSources.contains(&name)
}

/// 每回合最多保留的指纹数，超出后保留最早的。
const maxPrints: usize = 50_000;
/// 每回合最多保留的高精度凭据指纹数，超出后保留最早的。
const maxHighPrecisionPrints: usize = 10_000;
/// 网址比对时按已登记凭据的长度截取子串；最多记这么多种长度，超出后保留最早的。
// ACT: 长度种类上限保证单次网址比对的预筛次数有界（起点数 × 64）；凭据长度更分散时再改为按长度分桶。
const maxHighPrecisionLengths: usize = 64;
/// 子串预筛用的多项式滚动哈希底数（奇数，按 2^64 取模）；预筛命中后仍以 `hashOf` 精确比对。
const rollBase: u64 = 0x0000_0100_0000_01b3;
/// 子串预筛位图的 64 位字数（共 2^20 位、128 KiB，按滚动哈希高 20 位置位；登记满 1 万条时置位率约 1%）。
const rollFilterWords: usize = 1 << 14;
/// 来源标签最多这么多个，超出后不再登记新来源。
const maxLabels: usize = 256;
/// 单次记录或比对最多处理的字节数，防止超大输出拖慢审批层。
const maxScanBytes: usize = 1 << 20;
const minLineChars: usize = 24;
const longLineChars: usize = 64;
const chunkMinChars: usize = 32;
const chunkMaxChars: usize = 128;
const minTokenChars: usize = 20;
const minKvValueChars: usize = 12;
const minPemBase64Chars: usize = 16;
const labelChars: usize = 60;
const maxHitLabels: usize = 5;

const sensitiveLabelFragments: &[&str] = &[
    ".env",
    "credentials",
    "secrets",
    "secret.",
    ".npmrc",
    ".netrc",
    ".pypirc",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    "auth.json",
    "keychain",
    ".ssh/",
    ".ssh\\",
    ".aws/",
    ".aws\\",
];

const sensitiveLabelExtensions: &[&str] = &[".pem", ".key", ".p12", ".pfx"];

const placeholderSubstrings: &[&str] = &[
    "placeholder",
    "changeme",
    "change_me",
    "change-me",
    "replace_me",
    "replace-me",
    "replace_with",
    "replace-with",
    "your_api_key",
    "your-api-key",
    "your_secret",
    "your-secret",
    "your_token",
    "your-token",
    "your_password",
    "your-password",
    "your_key",
    "your-key",
    "example_token",
    "example-token",
    "example_secret",
    "example-secret",
    "example_key",
    "example-key",
    "example_password",
    "example-password",
    "redacted",
];

static pemBeginRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----").expect("static regex")
});

static pemEndRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----").expect("static regex")
});

static knownSecretRegexes: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----",
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        r"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})\b",
        r"\bglpat-[A-Za-z0-9_\-]{20,}",
        r"\bxox[abposr]-[A-Za-z0-9\-]{10,}",
        r"\bAIza[0-9A-Za-z_\-]{20,}",
        r"\b(?:sk|rk)_live_[0-9A-Za-z]{20,}\b",
        r"\bsk-(?:ant-|proj-)?[A-Za-z0-9_\-]{20,}",
        r"\bhf_[A-Za-z0-9]{20,}\b",
        r"\bnpm_[A-Za-z0-9]{20,}\b",
        r"\bpypi-[A-Za-z0-9_\-]{20,}",
        r"\bcoda_(?:hrt|wst|ws_agent)_[A-Za-z0-9_\-]{16,}",
        r"\beyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}",
    ]
    .into_iter()
    .map(|src| Regex::new(src).expect("static regex"))
    .collect()
});

static bearerBasicRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:Bearer|Basic)\s+([A-Za-z0-9_\-+/=.]{20,})").expect("static regex")
});

static kvSecretRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?im)(?:^|[^A-Za-z0-9_])([A-Za-z0-9_]*?(?:password|passwd|pwd|secret|api[_\-]?key|access[_\-]?token|auth[_\-]?token|client[_\-]?secret|private[_\-]?key|token))["']?\s*[:=]\s*(?:"([^"\r\n\s]{12,})"|'([^'\r\n\s]{12,})'|([^\s"'<>`,;)}\]&]{12,}))"#,
    )
    .expect("static regex")
});

/// 本机内容指纹表：哈希到来源标签序号（全量内容指纹与网址外传专用高精度凭据子集共用来源标签表）。
#[derive(Clone, Default)]
pub struct Fingerprints {
    prints: HashMap<u64, u16>,
    highPrecision: HashMap<u64, u16>,
    /// 已登记高精度凭据的字节长度（去重）及对应的滚动哈希底数幂，供网址比对截取子串。
    highPrecisionLengths: Vec<(usize, u64)>,
    /// 已登记高精度凭据滚动哈希的预筛位图；尚无登记时为空。
    highPrecisionRolls: Vec<u64>,
    labels: Vec<String>,
}

/// 一条高精度凭据指纹：精确哈希、字节长度与子串预筛用的滚动哈希。
pub(super) struct HighPrecisionPrint {
    hash: u64,
    length: usize,
    roll: u64,
}

impl Fingerprints {
    pub fn isEmpty(&self) -> bool {
        self.prints.is_empty() && self.highPrecision.is_empty()
    }

    /// 登记一次本机内容来源的输出。`prints` 由 `printsOf` 在锁外算好。
    pub(super) fn record(&mut self, label: &str, prints: Vec<u64>) {
        if prints.is_empty() {
            return;
        }
        let Some(index) = self.labelIndex(label) else {
            return;
        };
        for print in prints {
            if self.prints.len() >= maxPrints {
                break;
            }
            if let Entry::Vacant(slot) = self.prints.entry(print) {
                slot.insert(index);
            }
        }
    }

    /// 登记一次本机内容来源中的高精度凭据指纹。`prints` 由 `highPrecisionPrintsOf` 在锁外算好。
    pub(super) fn recordHighPrecision(&mut self, label: &str, prints: Vec<HighPrecisionPrint>) {
        if prints.is_empty() {
            return;
        }
        let Some(index) = self.labelIndex(label) else {
            return;
        };
        for print in prints {
            if self.highPrecision.len() >= maxHighPrecisionPrints {
                break;
            }
            if let Entry::Vacant(slot) = self.highPrecision.entry(print.hash) {
                slot.insert(index);
            }
            if self.highPrecisionRolls.is_empty() {
                self.highPrecisionRolls = vec![0; rollFilterWords];
            }
            let bit = rollFilterBit(print.roll);
            self.highPrecisionRolls[bit / 64] |= 1 << (bit % 64);
            if !self
                .highPrecisionLengths
                .iter()
                .any(|&(length, _)| length == print.length)
                && self.highPrecisionLengths.len() < maxHighPrecisionLengths
            {
                self.highPrecisionLengths
                    .push((print.length, rollPower(print.length)));
            }
        }
    }

    fn labelIndex(&mut self, label: &str) -> Option<u16> {
        if let Some(at) = self.labels.iter().position(|known| known == label) {
            return u16::try_from(at).ok();
        }
        if self.labels.len() >= maxLabels {
            return None;
        }
        self.labels.push(label.to_owned());
        u16::try_from(self.labels.len() - 1).ok()
    }

    /// 返回命中的来源标签：去重、按首次命中顺序、最多 5 个。
    pub(super) fn hits(&self, text: &str) -> Vec<String> {
        if self.prints.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<u16> = Vec::new();
        for print in printsOf(text) {
            let Some(index) = self.prints.get(&print) else {
                continue;
            };
            if !found.contains(index) {
                found.push(*index);
                if found.len() >= maxHitLabels {
                    break;
                }
            }
        }
        found
            .into_iter()
            .filter_map(|index| self.labels.get(usize::from(index)).cloned())
            .collect()
    }

    fn tryHighPrecision(&self, text: &str, found: &mut Vec<u16>) -> bool {
        if text.is_empty() {
            return false;
        }
        if let Some(&index) = self.highPrecision.get(&hashOf(text))
            && !found.contains(&index)
        {
            found.push(index);
            return found.len() >= maxHitLabels;
        }
        false
    }

    /// 片段整段与去首尾标点后各比对一次。
    fn checkHighPrecisionCandidate(&self, candidate: &str, found: &mut Vec<u16>) -> bool {
        let trimmed = candidate.trim_matches(['.', '/', '-', '\'', '"']);
        self.tryHighPrecision(candidate, found)
            || (trimmed != candidate && self.tryHighPrecision(trimmed, found))
    }

    /// 从文本开头及任一非 ASCII 字母数字字符之后起，截取长度等于已登记凭据的子串比对：凭据被拼上前后缀、
    /// 放进子域名、路径或文件名（如 `x_<凭据>`、`~<凭据>`、`<凭据>.png`、`<凭据>.example.com`）时仍能命中，
    /// 凭据自身含 `-`、`_`、`/` 也不受影响。先用前缀滚动哈希查预筛位图、命中再精确比对，
    /// 单次开销与「起点数 × 长度种类数」成正比，与子串长度无关。
    fn scanHighPrecisionSubstrings(&self, text: &str, found: &mut Vec<u16>) -> bool {
        if self.highPrecisionRolls.is_empty() || text.is_empty() {
            return false;
        }
        let bytes = text.as_bytes();
        let mut prefix = Vec::with_capacity(bytes.len() + 1);
        prefix.push(0u64);
        for &byte in bytes {
            let last = prefix[prefix.len() - 1];
            prefix.push(rollStep(last, byte));
        }
        let starts = std::iter::once(0).chain(
            text.char_indices()
                .filter(|&(_, ch)| !ch.is_ascii_alphanumeric())
                .map(|(at, ch)| at + ch.len_utf8()),
        );
        for start in starts {
            for &(length, power) in &self.highPrecisionLengths {
                let end = start + length;
                if end > bytes.len() {
                    continue;
                }
                let roll = prefix[end].wrapping_sub(prefix[start].wrapping_mul(power));
                let bit = rollFilterBit(roll);
                if self.highPrecisionRolls[bit / 64] & (1 << (bit % 64)) != 0
                    && text.is_char_boundary(end)
                    && self.tryHighPrecision(&text[start..end], found)
                {
                    return true;
                }
            }
        }
        false
    }

    fn scanHighPrecisionText(&self, text: &str, found: &mut Vec<u16>) -> bool {
        for line in text.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty()
                && (self.checkHighPrecisionCandidate(trimmed, found)
                    || self.scanHighPrecisionSubstrings(trimmed, found))
            {
                return true;
            }
        }
        // 下列片段（分隔切片、以 `\b` 起头的已知格式与 Bearer 令牌）都从行首或非字母数字字符之后开始，
        // 其子串已由上面的整行子串扫描覆盖，只做整段比对。
        for piece in text.split(isUrlSeparator) {
            if self.checkHighPrecisionCandidate(piece, found) {
                return true;
            }
        }
        for piece in text.split(|c: char| !tokenChar(c)) {
            if self.checkHighPrecisionCandidate(piece, found) {
                return true;
            }
        }
        for regex in knownSecretRegexes.iter() {
            for matched in regex.find_iter(text) {
                if self.checkHighPrecisionCandidate(matched.as_str(), found) {
                    return true;
                }
            }
        }
        for cap in bearerBasicRegex.captures_iter(text) {
            if let Some(token) = cap.get(1)
                && self.checkHighPrecisionCandidate(token.as_str(), found)
            {
                return true;
            }
        }
        false
    }

    /// 解析后的路径已规范化（点段被消去、部分字符被转义），可能不是原文的子串：整段、各级后缀及其解码结果
    /// 只做整段比对；路径及其解码结果不在已扫描文本中原样出现（前面紧跟 `/`）时，再整体做子串扫描。
    fn scanHighPrecisionUrlPath(&self, raw: &str, scanned: &[&str], found: &mut Vec<u16>) -> bool {
        let Ok(parsed) = url::Url::parse(raw) else {
            return false;
        };
        let path = parsed.path().trim_start_matches('/');
        if path.is_empty() {
            return false;
        }
        let check = |value: &str, found: &mut Vec<u16>| -> bool {
            if self.checkHighPrecisionCandidate(value, found) {
                return true;
            }
            if value.contains('%') {
                let rfcDecoded = percentDecodeUrl(value, false);
                if self.checkHighPrecisionCandidate(&rfcDecoded, found) {
                    return true;
                }
            }
            if value.contains('%') || value.contains('+') {
                let formDecoded = percentDecodeUrl(value, true);
                if self.checkHighPrecisionCandidate(&formDecoded, found) {
                    return true;
                }
            }
            false
        };
        if check(path, found) {
            return true;
        }
        for (idx, _) in path.match_indices('/').take(16) {
            let suffix = &path[idx + 1..];
            if !suffix.is_empty() && check(suffix, found) {
                return true;
            }
        }
        let variants = [
            path.to_owned(),
            percentDecodeUrl(path, false),
            percentDecodeUrl(path, true),
        ];
        for (at, variant) in variants.iter().enumerate() {
            let anchored = format!("/{variant}");
            if variants[..at].contains(variant)
                || scanned.iter().any(|text| text.contains(anchored.as_str()))
            {
                continue;
            }
            for line in variant.lines() {
                if self.scanHighPrecisionSubstrings(line.trim(), found) {
                    return true;
                }
            }
        }
        false
    }

    /// 网址外传闸门：只查高精度凭据子集（避免 UUID / Git SHA 等常见网址片段误报），
    /// 同时扫描原文、RFC 3986 解码（保留字面 `+`）、表单解码（`+`→空格）、路径后缀与逐段解码结果，
    /// 各文本整行再按已登记凭据长度截取子串比对（见 `scanHighPrecisionSubstrings`），相同的解码结果只扫一次；
    /// 去重按首次命中顺序最多返回 5 个来源标签，绝不返回命中原文。
    pub(super) fn highPrecisionUrlHits(&self, url: &str) -> Vec<String> {
        if self.highPrecision.is_empty() {
            return Vec::new();
        }
        let raw = clipped(url);
        let formDecoded = percentDecodeUrl(raw, true);
        let rfcDecoded = percentDecodeUrl(raw, false);
        let mut found: Vec<u16> = Vec::new();
        let done = self.scanHighPrecisionText(raw, &mut found)
            || (formDecoded != raw && self.scanHighPrecisionText(&formDecoded, &mut found))
            || (rfcDecoded != formDecoded
                && rfcDecoded != raw
                && self.scanHighPrecisionText(&rfcDecoded, &mut found))
            || self.scanHighPrecisionUrlPath(raw, &[raw, &formDecoded, &rfcDecoded], &mut found);
        if !done {
            for segment in raw.split(isRawUrlDelimiter) {
                if !segment.contains('%') && !segment.contains('+') {
                    continue;
                }
                for plusAsSpace in [true, false] {
                    if !plusAsSpace && !segment.contains('%') {
                        continue;
                    }
                    let decodedSegment = percentDecodeUrl(segment, plusAsSpace);
                    if self.checkHighPrecisionCandidate(&decodedSegment, &mut found) {
                        return found
                            .into_iter()
                            .filter_map(|index| self.labels.get(usize::from(index)).cloned())
                            .collect();
                    }
                    if decodedSegment.contains('\n') || decodedSegment.contains('\r') {
                        for line in decodedSegment.lines() {
                            if self.checkHighPrecisionCandidate(line.trim(), &mut found) {
                                return found
                                    .into_iter()
                                    .filter_map(|index| self.labels.get(usize::from(index)).cloned())
                                    .collect();
                            }
                        }
                    }
                }
            }
        }
        found
            .into_iter()
            .filter_map(|index| self.labels.get(usize::from(index)).cloned())
            .collect()
    }
}

fn hashOf(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn rollStep(roll: u64, byte: u8) -> u64 {
    roll.wrapping_mul(rollBase)
        .wrapping_add(u64::from(byte) + 1)
}

fn rollPower(length: usize) -> u64 {
    rollBase.wrapping_pow(u32::try_from(length).unwrap_or(u32::MAX))
}

fn rollFilterBit(roll: u64) -> usize {
    (roll >> 44) as usize
}

fn clipped(text: &str) -> &str {
    if text.len() <= maxScanBytes {
        return text;
    }
    let mut end = maxScanBytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// 归一化：去首尾空白并把连续空白折成单个空格。
fn normalizedLine(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 排除分隔线、缩进框线等没有信息量的行：至少 8 个字母数字且不少于 4 种不同字符。
fn informative(line: &str) -> bool {
    let alnum = line.chars().filter(|c| c.is_alphanumeric()).count();
    let mut distinct: Vec<char> = Vec::new();
    for c in line.chars() {
        if !distinct.contains(&c) {
            distinct.push(c);
            if distinct.len() >= 4 {
                break;
            }
        }
    }
    alnum >= 8 && distinct.len() >= 4
}

/// 内容定界切片：词的哈希满足条件且片段已不短于 32 字符时断开，累计超过 128 字符强制断开。
/// 断点只取决于词本身，所以复制了行内一段、前面多出别的文字时，断点会很快重新对齐。
fn chunksOf(line: &str, out: &mut Vec<u64>) {
    let mut chunk = String::new();
    for word in line.split(' ') {
        if !chunk.is_empty() {
            chunk.push(' ');
        }
        chunk.push_str(word);
        let len = chunk.chars().count();
        if (len >= chunkMinChars && hashOf(word).is_multiple_of(5)) || len >= chunkMaxChars {
            out.push(hashOf(&chunk));
            chunk.clear();
        }
    }
    if chunk.chars().count() >= minLineChars {
        out.push(hashOf(&chunk));
    }
}

fn tokenChar(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '/' | '.')
}

/// 密钥类高熵词：长度不少于 20，含字母与数字，且不同字符不少于 10 种。
fn secretLike(token: &str) -> bool {
    if token.chars().count() < minTokenChars {
        return false;
    }
    let mut distinct: Vec<char> = Vec::new();
    for c in token.chars() {
        if !distinct.contains(&c) {
            distinct.push(c);
        }
    }
    token.chars().any(|c| c.is_ascii_digit())
        && token.chars().any(|c| c.is_ascii_alphabetic())
        && distinct.len() >= 10
}

fn tokenPrints(line: &str, out: &mut Vec<u64>) {
    for token in line.split(|c: char| !tokenChar(c)) {
        let token = token.trim_matches(['.', '/', '-']);
        if secretLike(token) {
            out.push(hashOf(token));
        }
    }
}

fn linePrints(text: &str) -> Vec<u64> {
    let mut out = Vec::new();
    for raw in clipped(text).lines() {
        let line = normalizedLine(raw);
        if line.is_empty() {
            continue;
        }
        tokenPrints(&line, &mut out);
        if line.chars().count() < minLineChars || !informative(&line) {
            continue;
        }
        out.push(hashOf(&line));
        if line.chars().count() > longLineChars {
            chunksOf(&line, &mut out);
        }
    }
    out
}

/// 一次文本的指纹：记录与比对用同一套归一化与切片。
pub(super) fn printsOf(text: &str) -> Vec<u64> {
    linePrints(text)
}

fn hasExtensionMarker(lower: &str, ext: &str) -> bool {
    let mut rest = lower;
    while let Some(pos) = rest.find(ext) {
        let after = pos + ext.len();
        let next = rest.as_bytes().get(after).copied();
        if next.is_none_or(|b| !b.is_ascii_alphabetic()) {
            return true;
        }
        rest = &rest[after..];
    }
    false
}

/// 来源标签是否指向已知的凭据或密钥敏感位置（如 `.env`、SSH 私钥、钥匙串或凭据文件）。
pub(super) fn isSensitiveSourceLabel(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    sensitiveLabelFragments
        .iter()
        .any(|marker| lower.contains(marker))
        || sensitiveLabelExtensions
            .iter()
            .any(|ext| hasExtensionMarker(&lower, ext))
}

/// 标准 UUID（8-4-4-4-12 十六进制），绝不收入高精度凭据子集。
fn isUuid(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(i, &b)| {
        if matches!(i, 8 | 13 | 18 | 23) {
            b == b'-'
        } else {
            b.is_ascii_hexdigit()
        }
    })
}

/// 纯十六进制串（如 32/40/64 位 MD5、Git SHA-1/SHA-256 或纯数字串），绝不收入高精度凭据子集。
fn isPureHex(token: &str) -> bool {
    let stripped = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
        .unwrap_or(token);
    !stripped.is_empty() && stripped.bytes().all(|b| b.is_ascii_hexdigit())
}

fn isExcludedIdentifier(token: &str) -> bool {
    isUuid(token) || isPureHex(token)
}

fn isPlaceholderValue(value: &str) -> bool {
    if value.starts_with('$')
        || (value.starts_with('<') && value.ends_with('>'))
        || (value.starts_with("{{") && value.ends_with("}}"))
        || (value.starts_with('[') && value.ends_with(']'))
    {
        return true;
    }
    let mut distinct: Vec<char> = Vec::new();
    for c in value.chars() {
        if !distinct.contains(&c) {
            distinct.push(c);
            if distinct.len() >= 4 {
                break;
            }
        }
    }
    if distinct.len() < 4 {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    placeholderSubstrings.iter().any(|word| lower.contains(word))
}

fn isPwdDirectoryValue(key: &str, value: &str) -> bool {
    let lowerKey = key.to_ascii_lowercase();
    if lowerKey != "pwd" && lowerKey != "oldpwd" {
        return false;
    }
    let bytes = value.as_bytes();
    value.starts_with('/')
        || value.starts_with("~/")
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/'))
}

fn pushHighPrecision(token: &str, out: &mut Vec<HighPrecisionPrint>) {
    if token.is_empty() || isExcludedIdentifier(token) {
        return;
    }
    out.push(HighPrecisionPrint {
        hash: hashOf(token),
        length: token.len(),
        roll: token.bytes().fold(0, rollStep),
    });
}

/// 高精度凭据子集指纹（对齐 PR-CB-15 与 browserUseDesign §8 第 3 项）：
/// 显式排除标准 UUID 与纯十六进制串，仅收录明确凭据前缀/格式、Bearer/Basic 高熵令牌、
/// 键值对凭据赋值，以及敏感来源文件中的高熵词。
pub(super) fn highPrecisionPrintsOf(text: &str, sensitiveSource: bool) -> Vec<HighPrecisionPrint> {
    let clippedText = clipped(text);
    let mut out = Vec::new();

    // 1. PEM 私钥头及块内非空 base64 行。
    let mut inPrivateKey = false;
    for raw in clippedText.lines() {
        let trimmed = raw.trim();
        if let Some(matched) = pemBeginRegex.find(trimmed) {
            pushHighPrecision(matched.as_str(), &mut out);
            inPrivateKey = !pemEndRegex.is_match(trimmed);
            continue;
        }
        if inPrivateKey {
            if pemEndRegex.is_match(trimmed) {
                inPrivateKey = false;
                continue;
            }
            if trimmed.len() >= minPemBase64Chars
                && trimmed
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
            {
                pushHighPrecision(trimmed, &mut out);
                let unpadded = trimmed.trim_end_matches('=');
                if unpadded != trimmed && unpadded.len() >= minPemBase64Chars {
                    pushHighPrecision(unpadded, &mut out);
                }
            }
        }
    }

    // 1. 其余明确凭据前缀/格式（含 AWS、GitHub、GitLab、Slack、Google、Stripe、模型 Key、HF、npm、PyPI、Coda、JWT）。
    for regex in knownSecretRegexes.iter() {
        for matched in regex.find_iter(clippedText) {
            let value = matched.as_str();
            pushHighPrecision(value, &mut out);
            if !value.starts_with("-----BEGIN ") {
                let trimmed = value.trim_matches(['.', '/', '-']);
                if trimmed != value {
                    pushHighPrecision(trimmed, &mut out);
                }
            }
        }
    }

    // 2. Bearer / Basic 认证令牌值本身。
    for cap in bearerBasicRegex.captures_iter(clippedText) {
        let Some(rawToken) = cap.get(1).map(|m| m.as_str()) else {
            continue;
        };
        let token = rawToken.trim_matches(['.', '/', '-']);
        if token.chars().count() >= minTokenChars
            && !isExcludedIdentifier(token)
            && secretLike(token)
        {
            pushHighPrecision(token, &mut out);
            let unpadded = token.trim_end_matches('=');
            if unpadded != token
                && unpadded.chars().count() >= minTokenChars
                && !isExcludedIdentifier(unpadded)
                && secretLike(unpadded)
            {
                pushHighPrecision(unpadded, &mut out);
            }
        }
    }

    // 3. 键值对凭据赋值的值本身（去掉包裹引号，排除 UUID、纯十六进制与占位词）。
    for cap in kvSecretRegex.captures_iter(clippedText) {
        let key = cap.get(1).map(|m| m.as_str()).unwrap_or_default();
        let Some(value) = cap
            .get(2)
            .or_else(|| cap.get(3))
            .or_else(|| cap.get(4))
            .map(|m| m.as_str())
        else {
            continue;
        };
        if value.chars().count() < minKvValueChars
            || isExcludedIdentifier(value)
            || isPlaceholderValue(value)
            || isPwdDirectoryValue(key, value)
        {
            continue;
        }
        pushHighPrecision(value, &mut out);
        let unpadded = value.trim_end_matches('=');
        if unpadded != value
            && unpadded.chars().count() >= minKvValueChars
            && !isExcludedIdentifier(unpadded)
            && !isPlaceholderValue(unpadded)
        {
            pushHighPrecision(unpadded, &mut out);
        }
    }

    // 4. 敏感来源文件额外收录非 UUID 且非纯十六进制的 secretLike token。
    if sensitiveSource {
        for raw in clippedText.lines() {
            let line = normalizedLine(raw);
            for token in line.split(|c: char| !tokenChar(c)) {
                let token = token.trim_matches(['.', '/', '-']);
                if secretLike(token) && !isExcludedIdentifier(token) {
                    pushHighPrecision(token, &mut out);
                }
            }
        }
    }

    out
}

fn hexDigitValue(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 未截断参数的敏感来源判定：避免 `sourceLabel` 截断到 60 字符后漏判长路径敏感文件（如 `.../.env`、`.../id_ed25519`）。
pub(super) fn isSensitiveSource(name: &str, params: &Value) -> bool {
    if isSensitiveSourceLabel(name) {
        return true;
    }
    let text = |key: &str| params.get(key).and_then(Value::as_str).filter(|s| !s.is_empty());
    let detail = if name == "bash" {
        text("command")
    } else if name == "bashOutput" {
        text("id")
    } else {
        text("path").or_else(|| text("file")).or_else(|| text("filePath"))
    };
    detail.is_some_and(isSensitiveSourceLabel)
}

/// 网址百分号解码：`plusAsSpace` 为真时先把 `+` 视为空格（查询表单语义），为假时按 RFC 3986 保留字面 `+`；
/// 再解码合法 `%XX` 字节序列（UTF-8 lossy），受 `maxScanBytes` 限制。
fn percentDecodeUrl(raw: &str, plusAsSpace: bool) -> String {
    let bytes = clipped(raw).as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plusAsSpace => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) =
                    (hexDigitValue(bytes[i + 1]), hexDigitValue(bytes[i + 2]))
                {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn isUrlSeparator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '?' | '&' | '=' | '#' | '/' | ',' | ';' | '\'' | '"' | '<' | '>' | '(' | ')'
        )
}

fn isRawUrlDelimiter(c: char) -> bool {
    matches!(c, '?' | '&' | '=' | '#' | '/')
}

/// 结果里的全部文字。
pub(super) fn resultText(result: &KernelToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|part| match part {
            KernelContent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 来源标签：工具名加路径，或命令的前约 60 个字符。入参须是已脱敏的。
pub(super) fn sourceLabel(name: &str, params: &Value) -> String {
    let text = |key: &str| params.get(key).and_then(Value::as_str).filter(|s| !s.is_empty());
    let detail = if name == "bash" {
        text("command")
    } else if name == "bashOutput" {
        text("id")
    } else {
        text("path").or_else(|| text("file")).or_else(|| text("filePath"))
    };
    match detail {
        Some(detail) => {
            let flat: String = detail.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            let short: String = normalizedLine(&flat).chars().take(labelChars).collect();
            format!("{name} {short}")
        }
        None => name.to_owned(),
    }
}
