//! 回合级安全护栏的数据面（设计 harnessRemoteDesign §8.2、§9 第 6、10 项）：
//! 回合污点来源名单、本机内容来源名单，以及用于外传闸门的本机内容指纹。
//! 指纹只存哈希与来源标签，不存原文；比对命中也只返回来源标签，不返回命中的内容。
use coda_contracts::{KernelContent, KernelToolResult};
use serde_json::Value;
use std::collections::{HashMap, hash_map::Entry};
use std::hash::{DefaultHasher, Hash, Hasher};

/// 读到即让本回合带污点的工具：它们返回远端终端或远端命令的输出，内容可能夹带提示注入。
/// 工作区镜像目录里「待审阅」文件的读取，在 H2a 实现后也并入这里。
const taintSources: &[&str] = &[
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
];

/// 结果来自本机文件或用户数据的工具：其输出记入本机内容指纹。
/// 远端（vps*）与网页（web_fetch、web_search、browser）的结果不在此列。
const localSources: &[&str] = &[
    "bash",
    "bashOutput",
    "read",
    "ls",
    "glob",
    "grep",
    "memory",
    "otherAgentMemory",
    "workspaceFiles",
    "getDocument",
    "mailbox",
    "ffprobe",
    "skillOperator",
    "teamResources",
    "assetOperator",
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
    conditionalTaintSources.contains(&name) && result.details.0.get("untrusted") == Some(&Value::Bool(true))
}

pub(super) fn isLocalSource(name: &str) -> bool {
    localSources.contains(&name)
}

/// 每回合最多保留的指纹数，超出后保留最早的。
const maxPrints: usize = 50_000;
/// 来源标签最多这么多个，超出后不再登记新来源。
const maxLabels: usize = 256;
/// 单次记录或比对最多处理的字节数，防止超大输出拖慢审批层。
const maxScanBytes: usize = 1 << 20;
const minLineChars: usize = 24;
const longLineChars: usize = 64;
const chunkMinChars: usize = 32;
const chunkMaxChars: usize = 128;
const minTokenChars: usize = 20;
const labelChars: usize = 60;
const maxHitLabels: usize = 5;

/// 本机内容指纹表：哈希到来源标签序号。
#[derive(Clone, Default)]
pub struct Fingerprints {
    prints: HashMap<u64, u16>,
    labels: Vec<String>,
}

impl Fingerprints {
    pub fn isEmpty(&self) -> bool {
        self.prints.is_empty()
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
}

fn hashOf(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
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
