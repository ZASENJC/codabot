//! 论文文稿与知识卡 AI 修改建议账本、只读切片读取、文稿新建与文献单页摘录。
//! 遵循“Markdown 原文即真相”原则：AI 改稿建议持久化于 `.coda/science/suggestions/`，
//! 绝不绕过用户审阅直接覆盖 `manuscript/` 或 `knowledge/` 原文。

use crate::{
    error::{ScienceError, ScienceResult},
    figures::computeUnifiedDiff,
    manuscriptFormat::{
        TrackChangeItem, decodeTextWithGbFallback, ensureOriginalBackup,
        extractNativeEditableBytesToMarkdown, extractOle2DocFallback, extractOle2DocFallbackAsync,
        inspectNativeRoundtripBlockers, maxManuscriptBinaryBytes, patchDocxWithMarkdown,
        parseDocxToMarkdown,
    },
    paperIndex::syncWorkspaceIndex,
    workspace::{
        decodeSha256Hex, ensureWorkspaceDirs, isDirectTextManuscriptExtension,
        isDirectlyEditableManuscriptExtension, listPaperMetas, nowIsoUtc, readWorkspaceBytes,
        readWorkspaceText, resolveExistingDirectory, sanitizeSlug, sha256Bytes, sha256Hex,
        splitFrontmatter, validateRelativeSegments, writeWorkspaceBytes, writeWorkspaceText,
    },
};
use coda_core::storage::WriteMode;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};
use uuid::Uuid;

const maxDocBytes: usize = 8 * 1024 * 1024;
const maxLedgerBytes: usize = 8 * 1024 * 1024;
const maxSuggestionsPerDoc: usize = 200;
const maxProposeHunks: usize = 20;
const contextSnippetChars: usize = 48;
const maxExcerptChars: usize = 1400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SuggestionStatus {
    Pending,
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManuscriptSuggestion {
    pub id: String,
    pub path: String,
    pub baseRevision: String,
    pub originalText: String,
    pub replacement: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contextBefore: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contextAfter: Option<String>,
    pub rationale: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessionId: Option<String>,
    pub status: SuggestionStatus,
    pub createdAt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolvedAt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManuscriptSuggestionView {
    #[serde(flatten)]
    pub suggestion: ManuscriptSuggestion,
    pub anchorStatus: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ManuscriptSuggestionLedger {
    path: String,
    updatedAt: String,
    #[serde(default)]
    suggestions: Vec<ManuscriptSuggestion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedHunkInput {
    pub originalText: String,
    pub replacement: String,
    pub rationale: String,
    #[serde(default)]
    pub contextBefore: Option<String>,
    #[serde(default)]
    pub contextAfter: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentHeading {
    pub level: u8,
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManuscriptReadResult {
    pub path: String,
    pub revision: String,
    pub totalLines: usize,
    pub startLine: usize,
    pub endLine: usize,
    pub content: String,
    pub pendingSuggestionCount: usize,
    pub headings: Vec<DocumentHeading>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManuscriptCreateResult {
    pub path: String,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposeEditResult {
    pub path: String,
    pub baseRevision: String,
    pub proposedCount: usize,
    pub pendingSuggestionCount: usize,
    pub suggestions: Vec<ManuscriptSuggestionView>,
    pub unifiedDiff: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionsListResult {
    pub path: String,
    pub revision: String,
    pub pendingCount: usize,
    pub suggestions: Vec<ManuscriptSuggestionView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionsResolveResult {
    pub path: String,
    pub updatedIds: Vec<String>,
    pub pendingCount: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyTrackChangesResult {
    pub path: String,
    pub appliedCount: usize,
    pub resolvedIds: Vec<String>,
    pub pendingCount: usize,
    pub revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backupPath: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperPageExcerpt {
    pub slug: String,
    pub citeKey: String,
    pub title: String,
    pub authors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    pub parseStatus: String,
    pub hasPdf: bool,
    pub hasFulltext: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pageEnd: Option<u32>,
    pub totalPages: u32,
    pub matchedPage: bool,
    pub excerpt: String,
}

pub fn validateEditableDocPath(relPath: &str) -> ScienceResult<&'static str> {
    let trimmed = relPath.trim();
    let parts = validateRelativeSegments(trimmed)?;
    if parts.iter().any(|p| p.starts_with('.')) {
        return Err(ScienceError::bad("文稿路径不允许包含隐藏目录或文件"));
    }
    let kind = match parts.first().map(String::as_str) {
        Some("manuscript") => "manuscript",
        Some("knowledge") => "knowledge",
        _ => return Err(ScienceError::bad("仅支持操作 manuscript/ 或 knowledge/ 目录下的文档")),
    };
    let file = parts.last().map(String::as_str).unwrap_or("");
    let ext = Path::new(file).extension().and_then(|e| e.to_str()).unwrap_or("");
    let allowed = if kind == "manuscript" {
        isDirectlyEditableManuscriptExtension(ext)
    } else {
        ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
    };
    if !allowed {
        return Err(ScienceError::bad(
            "该操作仅支持可直接编辑文稿（.md/.txt/.tex/.docx/.docm/.odt/.rtf/.html/.doc 等）",
        ));
    }
    Ok(kind)
}

pub(crate) fn readEditableManuscriptText(root: &Path, canonPath: &str) -> ScienceResult<(String, String)> {
    let ext = Path::new(canonPath)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if isDirectTextManuscriptExtension(&ext) || canonPath.starts_with("knowledge/") {
        let rawBytes = readWorkspaceBytes(root, canonPath, maxDocBytes)?;
        let rev = sha256Hex(&rawBytes);
        let decoded = decodeTextWithGbFallback(&rawBytes)?;
        return Ok((decoded, rev));
    }
    let rawBytes = readWorkspaceBytes(root, canonPath, maxManuscriptBinaryBytes)?;
    let rev = sha256Hex(&rawBytes);
    let md = match extractNativeEditableBytesToMarkdown(&rawBytes, &ext)? {
        Some(parsed) => parsed,
        None => extractOle2DocFallback(&rawBytes)?,
    };
    Ok((md, rev))
}

/// 异步读取可编辑文稿：对真 OLE2 `.doc` 走异步隔离抽取并响应取消，避免在 Tokio 工作线程阻塞等待子进程。
pub(crate) async fn readEditableManuscriptTextAsync(
    root: &Path,
    canonPath: &str,
    cancel: &tokio_util::sync::CancellationToken,
) -> ScienceResult<(String, String)> {
    if cancel.is_cancelled() {
        return Err(ScienceError::cancelled());
    }
    let rootOwned = root.to_path_buf();
    let canonOwned = canonPath.to_owned();
    enum Loaded {
        Done(String, String),
        NeedsOle2Doc(Vec<u8>, String),
    }
    let loaded: Loaded = tokio::task::spawn_blocking(move || -> ScienceResult<Loaded> {
        let ext = Path::new(&canonOwned)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if isDirectTextManuscriptExtension(&ext) || canonOwned.starts_with("knowledge/") {
            let rawBytes = readWorkspaceBytes(&rootOwned, &canonOwned, maxDocBytes)?;
            let rev = sha256Hex(&rawBytes);
            let decoded = decodeTextWithGbFallback(&rawBytes)?;
            return Ok(Loaded::Done(decoded, rev));
        }
        let rawBytes = readWorkspaceBytes(&rootOwned, &canonOwned, maxManuscriptBinaryBytes)?;
        let rev = sha256Hex(&rawBytes);
        match extractNativeEditableBytesToMarkdown(&rawBytes, &ext)? {
            Some(parsed) => Ok(Loaded::Done(parsed, rev)),
            None => Ok(Loaded::NeedsOle2Doc(rawBytes, rev)),
        }
    })
    .await
    .map_err(|_| ScienceError::bad("读取文稿后台任务中断"))??;
    match loaded {
        Loaded::Done(md, rev) => Ok((md, rev)),
        Loaded::NeedsOle2Doc(rawBytes, rev) => {
            let md = extractOle2DocFallbackAsync(&rawBytes, Some(cancel)).await?;
            Ok((md, rev))
        }
    }
}

pub(crate) fn canonicalRelativePath(relPath: &str) -> ScienceResult<String> {
    let _ = validateEditableDocPath(relPath)?;
    Ok(validateRelativeSegments(relPath.trim())?.join("/"))
}

fn ledgerRelPath(docRelPath: &str) -> String {
    let hash = sha256Hex(docRelPath.as_bytes());
    format!(".coda/science/suggestions/{}.json", &hash[..32])
}

fn loadLedger(root: &Path, docRelPath: &str) -> ScienceResult<ManuscriptSuggestionLedger> {
    let rel = ledgerRelPath(docRelPath);
    match readWorkspaceText(root, &rel, maxLedgerBytes) {
        Ok(raw) => {
            let mut ledger: ManuscriptSuggestionLedger = serde_json::from_str(&raw)?;
            if ledger.path.is_empty() {
                ledger.path = docRelPath.to_owned();
            }
            Ok(ledger)
        }
        Err(err) if err.code == "NOT_FOUND" => Ok(ManuscriptSuggestionLedger {
            path: docRelPath.to_owned(),
            updatedAt: nowIsoUtc(),
            suggestions: Vec::new(),
        }),
        Err(err) => Err(err),
    }
}

static ledgerLocks: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn ledgerLockFor(root: &Path, docRelPath: &str) -> Arc<Mutex<()>> {
    let key = root.join(ledgerRelPath(docRelPath));
    let mut map = ledgerLocks.lock();
    map.entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn readLedgerWithHash(
    root: &Path,
    docRelPath: &str,
) -> ScienceResult<(ManuscriptSuggestionLedger, Option<[u8; 32]>)> {
    let rel = ledgerRelPath(docRelPath);
    match readWorkspaceBytes(root, &rel, maxLedgerBytes) {
        Ok(raw) => {
            let hash = sha256Bytes(&raw);
            let mut parsed: ManuscriptSuggestionLedger = serde_json::from_slice(&raw)?;
            if parsed.path.is_empty() {
                parsed.path = docRelPath.to_owned();
            }
            Ok((parsed, Some(hash)))
        }
        Err(err) if err.code == "NOT_FOUND" => Ok((
            ManuscriptSuggestionLedger {
                path: docRelPath.to_owned(),
                updatedAt: nowIsoUtc(),
                suggestions: Vec::new(),
            },
            None,
        )),
        Err(err) => Err(err),
    }
}

fn trimAndWriteLedger(
    root: &Path,
    clientId: Option<&str>,
    ledger: &mut ManuscriptSuggestionLedger,
    expectedHash: Option<&[u8; 32]>,
) -> ScienceResult<()> {
    ensureWorkspaceDirs(root, clientId, &[".coda/science/suggestions"])?;
    if ledger.suggestions.len() > maxSuggestionsPerDoc {
        let mut excess = ledger.suggestions.len() - maxSuggestionsPerDoc;
        ledger.suggestions.retain(|item| {
            if excess > 0 && item.status != SuggestionStatus::Pending {
                excess -= 1;
                false
            } else {
                true
            }
        });
        if ledger.suggestions.len() > maxSuggestionsPerDoc {
            return Err(ScienceError::conflict(
                "LEDGER_FULL",
                format!("该文稿待审建议已达 {maxSuggestionsPerDoc} 条上限，请先接受或拒绝部分建议后再试"),
            ));
        }
    }
    ledger.updatedAt = nowIsoUtc();
    let rel = ledgerRelPath(&ledger.path);
    let mut jsonStr = serde_json::to_string_pretty(ledger)?;
    while jsonStr.len() > maxLedgerBytes {
        let Some(pos) = ledger
            .suggestions
            .iter()
            .position(|item| item.status != SuggestionStatus::Pending)
        else {
            return Err(ScienceError::tooLarge(
                "该文稿修改建议账本体积超出 8 MiB 上限，请先接受、拒绝或精简部分建议后再试",
            ));
        };
        ledger.suggestions.remove(pos);
        jsonStr = serde_json::to_string_pretty(ledger)?;
    }
    let mode = if expectedHash.is_some() {
        WriteMode::Atomic
    } else {
        WriteMode::Exclusive
    };
    writeWorkspaceText(root, clientId, &rel, &jsonStr, mode, expectedHash).map_err(|err| {
        if err.code == "ESTALE" || err.code == "EEXIST" {
            ScienceError::conflict("LEDGER_CONFLICT", "修改建议账本发生并发更新，请重试")
        } else {
            err
        }
    })
}

fn mutateLedger<T>(
    root: &Path,
    clientId: Option<&str>,
    docRelPath: &str,
    mutator: impl FnOnce(&mut ManuscriptSuggestionLedger) -> ScienceResult<(bool, T)>,
) -> ScienceResult<T> {
    let lock = ledgerLockFor(root, docRelPath);
    let _guard = lock.lock();
    let (mut ledger, expectedHash) = readLedgerWithHash(root, docRelPath)?;
    let (changed, result) = mutator(&mut ledger)?;
    if changed {
        trimAndWriteLedger(root, clientId, &mut ledger, expectedHash.as_ref())?;
    }
    Ok(result)
}

fn extractHeadings(markdown: &str) -> Vec<DocumentHeading> {
    let mut headings = Vec::new();
    let mut inFence = false;
    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            inFence = !inFence;
            continue;
        }
        if inFence {
            continue;
        }
        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=4).contains(&hashes) {
            let rest = trimmed[hashes..].trim();
            if !rest.is_empty() && trimmed.as_bytes().get(hashes).is_some_and(|b| b.is_ascii_whitespace()) {
                headings.push(DocumentHeading {
                    level: hashes as u8,
                    text: rest.to_owned(),
                    line: idx + 1,
                });
            }
        }
    }
    headings
}

fn tailChars(s: &str, maxChars: usize) -> String {
    let count = s.chars().count();
    if count <= maxChars {
        return s.to_owned();
    }
    s.chars().skip(count - maxChars).collect()
}

fn headChars(s: &str, maxChars: usize) -> String {
    s.chars().take(maxChars).collect()
}

fn normalizeCrLfWithMap(input: &str) -> (String, Vec<usize>) {
    let mut norm = String::with_capacity(input.len());
    let mut map = Vec::with_capacity(input.len() + 1);
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            norm.push('\n');
            map.push(i);
            i += 2;
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            let len = ch.len_utf8();
            for offset in 0..len {
                map.push(i + offset);
            }
            norm.push(ch);
            i += len;
        }
    }
    map.push(input.len());
    (norm, map)
}

fn findAllOccurrences(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let absStart = start + pos;
        let absEnd = absStart + needle.len();
        spans.push((absStart, absEnd));
        let step = haystack[absStart..].chars().next().map_or(1, char::len_utf8);
        start = absStart + step;
    }
    spans
}

fn scoreCandidate(
    body: &str,
    start: usize,
    end: usize,
    ctxBefore: Option<&str>,
    ctxAfter: Option<&str>,
) -> usize {
    let mut score = 0usize;
    if let Some(before) = ctxBefore.map(str::trim).filter(|s| !s.is_empty()) {
        let sliceBefore = tailChars(&body[..start], before.chars().count().saturating_add(16));
        if sliceBefore.ends_with(before) {
            score += 4;
        } else if sliceBefore.contains(before) {
            score += 2;
        }
    }
    if let Some(after) = ctxAfter.map(str::trim).filter(|s| !s.is_empty()) {
        let sliceAfter = headChars(&body[end..], after.chars().count().saturating_add(16));
        if sliceAfter.starts_with(after) {
            score += 4;
        } else if sliceAfter.contains(after) {
            score += 2;
        }
    }
    score
}

fn pickUniqueMatch(
    body: &str,
    spans: &[(usize, usize)],
    ctxBefore: Option<&str>,
    ctxAfter: Option<&str>,
) -> ScienceResult<(usize, usize)> {
    if spans.is_empty() {
        return Err(ScienceError::bad("未在文稿正文中找到匹配的 originalText"));
    }
    if spans.len() == 1 {
        return Ok(spans[0]);
    }
    let mut scored: Vec<(usize, (usize, usize))> = spans
        .iter()
        .map(|&(s, e)| (scoreCandidate(body, s, e, ctxBefore, ctxAfter), (s, e)))
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    if scored[0].0 > scored[1].0 && scored[0].0 > 0 {
        return Ok(scored[0].1);
    }
    Err(ScienceError::bad(format!(
        "originalText 在文稿中匹配到 {} 处，请提供更长的原文片段或 contextBefore/contextAfter 以消歧",
        spans.len()
    )))
}

fn locateHunkInBody(
    body: &str,
    originalText: &str,
    ctxBefore: Option<&str>,
    ctxAfter: Option<&str>,
) -> ScienceResult<(usize, usize)> {
    let direct = findAllOccurrences(body, originalText);
    if !direct.is_empty() {
        return pickUniqueMatch(body, &direct, ctxBefore, ctxAfter);
    }

    let (normBody, idxMap) = normalizeCrLfWithMap(body);
    let normNeedle = originalText.replace("\r\n", "\n");
    let normSpans = findAllOccurrences(&normBody, &normNeedle);
    if !normSpans.is_empty() {
        let mapped: Vec<(usize, usize)> = normSpans
            .into_iter()
            .filter_map(|(s, e)| {
                let rawS = *idxMap.get(s)?;
                let rawE = *idxMap.get(e)?;
                Some((rawS, rawE))
            })
            .collect();
        if !mapped.is_empty() {
            return pickUniqueMatch(body, &mapped, ctxBefore, ctxAfter);
        }
    }

    let preview: String = originalText.chars().take(48).collect();
    Err(ScienceError::bad(format!(
        "未在文稿正文中找到原文片段「{preview}」，请先调用 scienceManuscript(action: \"read\") 核对当前原文后再提议修改"
    )))
}

fn hasAnchorInBody(
    body: &str,
    originalText: &str,
    ctxBefore: Option<&str>,
    ctxAfter: Option<&str>,
) -> bool {
    locateHunkInBody(body, originalText, ctxBefore, ctxAfter).is_ok()
}

pub fn readManuscriptDoc(
    workspace: &Path,
    relPath: &str,
    startLine: Option<usize>,
    endLine: Option<usize>,
    heading: Option<&str>,
) -> ScienceResult<ManuscriptReadResult> {
    let root = resolveExistingDirectory(workspace)?;
    let canonPath = canonicalRelativePath(relPath)?;
    let (raw, revision) = readEditableManuscriptText(&root, &canonPath)?;
    let lines: Vec<&str> = raw.split('\n').collect();
    let totalLines = lines.len();
    let headings = extractHeadings(&raw);

    let (sliceStart, sliceEnd) = if let Some(targetHeading) = heading.map(str::trim).filter(|s| !s.is_empty()) {
        let lowerTarget = targetHeading.to_ascii_lowercase();
        let matched = headings
            .iter()
            .find(|h| h.text.eq_ignore_ascii_case(targetHeading))
            .or_else(|| {
                headings
                    .iter()
                    .find(|h| h.text.to_ascii_lowercase().contains(&lowerTarget))
            });
        let Some(h) = matched else {
            return Err(ScienceError::notFound(format!("未找到匹配标题：{targetHeading}")));
        };
        let nextHeadingLine = headings
            .iter()
            .find(|next| next.line > h.line && next.level <= h.level)
            .map(|next| next.line - 1)
            .unwrap_or(totalLines);
        (h.line, nextHeadingLine.max(h.line))
    } else {
        let s = startLine.unwrap_or(1).clamp(1, totalLines.max(1));
        let e = endLine.unwrap_or(totalLines.max(1)).clamp(s, totalLines.max(1));
        (s, e)
    };

    let content = if lines.is_empty() {
        String::new()
    } else {
        lines[sliceStart.saturating_sub(1)..sliceEnd.min(totalLines)].join("\n")
    };

    let ledger = loadLedger(&root, &canonPath)?;
    let pendingSuggestionCount = ledger
        .suggestions
        .iter()
        .filter(|s| s.status == SuggestionStatus::Pending)
        .count();

    Ok(ManuscriptReadResult {
        path: canonPath,
        revision,
        totalLines,
        startLine: sliceStart,
        endLine: sliceEnd,
        content,
        pendingSuggestionCount,
        headings,
    })
}

pub fn createManuscriptDoc(
    workspace: &Path,
    clientId: Option<&str>,
    title: &str,
    slug: Option<&str>,
    content: Option<&str>,
) -> ScienceResult<ManuscriptCreateResult> {
    let root = resolveExistingDirectory(workspace)?;
    let trimmedTitle = title.trim();
    if trimmedTitle.is_empty() {
        return Err(ScienceError::bad("文稿标题不能为空"));
    }
    let cleanSlug = sanitizeSlug(
        slug.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(trimmedTitle),
        "manuscript",
        72,
    );
    let relPath = format!("manuscript/{cleanSlug}.md");
    ensureWorkspaceDirs(&root, clientId, &["manuscript"])?;
    let initialText = match content {
        Some(c) if !c.trim().is_empty() => c.to_owned(),
        _ => format!("# {trimmedTitle}\n\n"),
    };
    writeWorkspaceText(&root, clientId, &relPath, &initialText, WriteMode::Exclusive, None)
        .map_err(|err| {
            if err.code == "EEXIST" {
                ScienceError::conflict(
                    "MANUSCRIPT_EXISTS",
                    format!("文稿 {relPath} 已存在，请更换名称或使用 proposeEdit 提交修改建议"),
                )
            } else {
                err
            }
        })?;
    let _ = syncWorkspaceIndex(&root);
    Ok(ManuscriptCreateResult {
        path: relPath,
        revision: sha256Hex(initialText.as_bytes()),
    })
}

pub fn proposeManuscriptEdit(
    workspace: &Path,
    clientId: Option<&str>,
    relPath: &str,
    edits: Vec<ProposedHunkInput>,
    source: Option<&str>,
    sessionId: Option<&str>,
) -> ScienceResult<ProposeEditResult> {
    if edits.is_empty() {
        return Err(ScienceError::bad("edits 至少需要包含 1 条修改建议"));
    }
    if edits.len() > maxProposeHunks {
        return Err(ScienceError::bad(format!(
            "单次最多提交 {maxProposeHunks} 条修改建议"
        )));
    }

    let root = resolveExistingDirectory(workspace)?;
    let canonPath = canonicalRelativePath(relPath)?;
    let (raw, baseRevision) = readEditableManuscriptText(&root, &canonPath)?;
    let (_, bodySlice) = splitFrontmatter(&raw);
    let body = bodySlice.to_owned();

    let mut matchedSpans: Vec<(usize, usize, String)> = Vec::with_capacity(edits.len());
    for hunk in &edits {
        if hunk.originalText.trim().is_empty() {
            return Err(ScienceError::bad("每条修改建议的 originalText 不能为空"));
        }
        if hunk.rationale.trim().is_empty() {
            return Err(ScienceError::bad("每条修改建议的 rationale 理由不能为空"));
        }
        let (start, end) = locateHunkInBody(
            &body,
            &hunk.originalText,
            hunk.contextBefore.as_deref(),
            hunk.contextAfter.as_deref(),
        )?;
        matchedSpans.push((start, end, hunk.replacement.clone()));
    }

    let now = nowIsoUtc();
    let cleanSource = source
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let cleanSession = sessionId
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut newEntries = Vec::with_capacity(edits.len());
    let mut createdViews = Vec::with_capacity(edits.len());
    for (idx, hunk) in edits.into_iter().enumerate() {
        let (start, end, _) = &matchedSpans[idx];
        let exactOriginal = body[*start..*end].to_owned();
        let beforeSnippet = tailChars(&body[..*start], contextSnippetChars);
        let afterSnippet = headChars(&body[*end..], contextSnippetChars);
        let entry = ManuscriptSuggestion {
            id: Uuid::new_v4().to_string(),
            path: canonPath.clone(),
            baseRevision: baseRevision.clone(),
            originalText: exactOriginal,
            replacement: hunk.replacement,
            contextBefore: (!beforeSnippet.is_empty()).then_some(beforeSnippet),
            contextAfter: (!afterSnippet.is_empty()).then_some(afterSnippet),
            rationale: hunk.rationale.trim().to_owned(),
            category: hunk
                .category
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            source: cleanSource.clone(),
            sessionId: cleanSession.clone(),
            status: SuggestionStatus::Pending,
            createdAt: now.clone(),
            resolvedAt: None,
        };
        createdViews.push(ManuscriptSuggestionView {
            suggestion: entry.clone(),
            anchorStatus: "matched".to_owned(),
        });
        newEntries.push(entry);
    }

    let pendingSuggestionCount = mutateLedger(&root, clientId, &canonPath, |ledger| {
        ledger.suggestions.extend(newEntries);
        let pending = ledger
            .suggestions
            .iter()
            .filter(|s| s.status == SuggestionStatus::Pending)
            .count();
        Ok((true, pending))
    })?;

    // 合成预览 diff（仅作展示，原文件本身保持未改动）。
    let mut previewBody = body.clone();
    let mut sortedSpans = matchedSpans;
    sortedSpans.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut prevStart = usize::MAX;
    for (start, end, replacement) in sortedSpans {
        if end <= prevStart {
            previewBody.replace_range(start..end, &replacement);
            prevStart = start;
        }
    }
    let unifiedDiff = computeUnifiedDiff(&canonPath, &body, &format!("{canonPath} (建议稿)"), &previewBody);

    Ok(ProposeEditResult {
        path: canonPath,
        baseRevision,
        proposedCount: createdViews.len(),
        pendingSuggestionCount,
        suggestions: createdViews,
        unifiedDiff,
    })
}

pub fn listManuscriptSuggestions(
    workspace: &Path,
    relPath: &str,
    includeResolved: bool,
) -> ScienceResult<SuggestionsListResult> {
    let root = resolveExistingDirectory(workspace)?;
    let canonPath = canonicalRelativePath(relPath)?;
    let (raw, revision) = readEditableManuscriptText(&root, &canonPath)?;
    let (_, body) = splitFrontmatter(&raw);
    let ledger = loadLedger(&root, &canonPath)?;

    let pendingCount = ledger
        .suggestions
        .iter()
        .filter(|s| s.status == SuggestionStatus::Pending)
        .count();

    let suggestions = ledger
        .suggestions
        .into_iter()
        .filter(|s| includeResolved || s.status == SuggestionStatus::Pending)
        .map(|s| {
            let anchorStatus = if s.status != SuggestionStatus::Pending
                || hasAnchorInBody(
                    body,
                    &s.originalText,
                    s.contextBefore.as_deref(),
                    s.contextAfter.as_deref(),
                ) {
                "matched"
            } else {
                "drifted"
            };
            ManuscriptSuggestionView {
                suggestion: s,
                anchorStatus: anchorStatus.to_owned(),
            }
        })
        .collect();

    Ok(SuggestionsListResult {
        path: canonPath,
        revision,
        pendingCount,
        suggestions,
    })
}

pub fn resolveManuscriptSuggestions(
    workspace: &Path,
    clientId: Option<&str>,
    relPath: &str,
    ids: &[String],
    status: SuggestionStatus,
) -> ScienceResult<SuggestionsResolveResult> {
    if status == SuggestionStatus::Pending {
        return Err(ScienceError::bad("resolve 状态仅支持 accepted 或 rejected"));
    }
    if ids.is_empty() {
        return Err(ScienceError::bad("请指定至少一条修改建议 id"));
    }

    let root = resolveExistingDirectory(workspace)?;
    let canonPath = canonicalRelativePath(relPath)?;
    let now = nowIsoUtc();
    let (updatedIds, pendingCount) = mutateLedger(&root, clientId, &canonPath, |ledger| {
        let mut updatedIds = Vec::new();
        for item in &mut ledger.suggestions {
            if ids.iter().any(|id| id == &item.id) && item.status != status {
                item.status = status;
                item.resolvedAt = Some(now.clone());
                updatedIds.push(item.id.clone());
            }
        }
        let pendingCount = ledger
            .suggestions
            .iter()
            .filter(|s| s.status == SuggestionStatus::Pending)
            .count();
        Ok((!updatedIds.is_empty(), (updatedIds, pendingCount)))
    })?;

    Ok(SuggestionsResolveResult {
        path: canonPath,
        updatedIds,
        pendingCount,
    })
}

pub fn applyPendingTrackChangesToDocx(
    workspace: &Path,
    clientId: Option<&str>,
    relPath: &str,
    currentContent: Option<&str>,
    expectedRevision: Option<&str>,
    suggestionIds: Option<&[String]>,
    markResolved: bool,
) -> ScienceResult<ApplyTrackChangesResult> {
    let root = resolveExistingDirectory(workspace)?;
    let canonPath = canonicalRelativePath(relPath)?;
    let ext = Path::new(&canonPath)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !canonPath.starts_with("manuscript/") || !matches!(ext.as_str(), "docx" | "docm") {
        return Err(ScienceError::bad("仅支持将 Word 原生修订追踪写回 manuscript/*.docx 或 .docm 文稿"));
    }

    let expectedHash = match expectedRevision.map(str::trim).filter(|s| !s.is_empty()) {
        Some(rev) => Some(decodeSha256Hex(rev).ok_or_else(|| ScienceError::bad("expectedRevision 格式无效"))?),
        None => None,
    };

    let origBytes = readWorkspaceBytes(&root, &canonPath, maxManuscriptBinaryBytes)?;
    let actualHash = sha256Bytes(&origBytes);
    if expectedHash.is_some_and(|exp| exp != actualHash) {
        return Err(ScienceError::conflict(
            "REVISION_CONFLICT",
            "Word 原稿已被外部或较新操作修改，请刷新后再写入修订",
        ));
    }

    let blockers = inspectNativeRoundtripBlockers(&origBytes, &ext)?;
    if !blockers.is_empty() {
        return Err(ScienceError::conflict(
            "LOSSY_ROUNDTRIP_BLOCKED",
            format!(
                "原稿包含{}，原位写入会丢失这些原生内容，请改用「导出 Word 修订」生成副本",
                blockers.join("、")
            ),
        ));
    }

    let baseMarkdown = match currentContent {
        Some(c) => c.to_owned(),
        None => parseDocxToMarkdown(&origBytes)?,
    };

    let ledgerLock = ledgerLockFor(&root, &canonPath);
    let ledgerGuard = ledgerLock.lock();
    let (mut ledger, ledgerExpectedHash) = readLedgerWithHash(&root, &canonPath)?;
    let selected: Vec<ManuscriptSuggestion> = ledger
        .suggestions
        .iter()
        .filter(|s| {
            s.status == SuggestionStatus::Pending
                && suggestionIds.is_none_or(|ids| ids.iter().any(|id| id == &s.id))
        })
        .cloned()
        .collect();
    if selected.is_empty() {
        return Err(ScienceError::bad("当前没有可写入 Word 修订追踪的待审修改建议"));
    }

    let tcItems: Vec<TrackChangeItem> = selected
        .iter()
        .map(|s| TrackChangeItem {
            originalText: s.originalText.clone(),
            replacement: s.replacement.clone(),
            rationale: s.rationale.clone(),
            author: s
                .source
                .as_deref()
                .map(|src| format!("Coda AI ({src})"))
                .unwrap_or_else(|| "Coda AI".to_owned()),
            dateIso: s.createdAt.clone(),
            contextBefore: s.contextBefore.clone(),
            contextAfter: s.contextAfter.clone(),
        })
        .collect();

    let report = patchDocxWithMarkdown(Some(&origBytes), &baseMarkdown, &tcItems, true, ext == "docx")?;
    if report.appliedCount == 0 {
        return Err(ScienceError::conflict(
            "ANCHOR_MISMATCH",
            "待审修改建议未能在当前单段正文中定位（可能原文已被修改或仅含跨段建议，跨段建议请在编辑器中接受），请核对后再试",
        ));
    }

    let backupPath = ensureOriginalBackup(&root, clientId, &canonPath, &origBytes)?;
    let casHash = expectedHash.unwrap_or(actualHash);
    writeWorkspaceBytes(
        &root,
        clientId,
        &canonPath,
        &report.bytes,
        WriteMode::Atomic,
        Some(&casHash),
    )
    .map_err(|err| {
        if err.code == "ESTALE" {
            ScienceError::conflict(
                "REVISION_CONFLICT",
                "Word 原稿在写入期间发生变化，已保留磁盘内容与待审建议",
            )
        } else {
            err
        }
    })?;

    let appliedIds: Vec<String> = report
        .appliedIndices
        .iter()
        .filter_map(|&idx| selected.get(idx).map(|s| s.id.clone()))
        .collect();

    let (resolvedIds, pendingCount) = if markResolved && !appliedIds.is_empty() {
        let now = nowIsoUtc();
        let mut updated = Vec::new();
        for item in &mut ledger.suggestions {
            if appliedIds.iter().any(|id| id == &item.id)
                && item.status == SuggestionStatus::Pending
            {
                item.status = SuggestionStatus::Accepted;
                item.resolvedAt = Some(now.clone());
                updated.push(item.id.clone());
            }
        }
        if !updated.is_empty() {
            trimAndWriteLedger(&root, clientId, &mut ledger, ledgerExpectedHash.as_ref())?;
        }
        let pending = ledger
            .suggestions
            .iter()
            .filter(|s| s.status == SuggestionStatus::Pending)
            .count();
        (updated, pending)
    } else {
        let pending = ledger
            .suggestions
            .iter()
            .filter(|s| s.status == SuggestionStatus::Pending)
            .count();
        (appliedIds, pending)
    };
    drop(ledgerGuard);

    let _ = syncWorkspaceIndex(&root);

    Ok(ApplyTrackChangesResult {
        path: canonPath,
        appliedCount: report.appliedCount,
        resolvedIds,
        pendingCount,
        revision: sha256Hex(&report.bytes),
        backupPath,
    })
}

fn parsePageSegments(fulltext: &str) -> Vec<(u32, String)> {
    let mut pages: Vec<(u32, String)> = Vec::new();
    let mut currentPage: Option<u32> = None;
    let mut buf = String::new();

    for line in fulltext.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("<!--")
            && let Some(inner) = rest.strip_suffix("-->")
            && let Some(numRaw) = inner.trim().strip_prefix("page:")
            && let Ok(p) = numRaw.trim().parse::<u32>()
            && p > 0
        {
            if let Some(prev) = currentPage.take() {
                pages.push((prev, buf.trim().to_owned()));
                buf.clear();
            } else if !buf.trim().is_empty() {
                pages.push((1, buf.trim().to_owned()));
                buf.clear();
            }
            currentPage = Some(p);
            continue;
        }
        buf.push_str(line);
        buf.push('\n');
    }

    if let Some(last) = currentPage {
        pages.push((last, buf.trim().to_owned()));
    } else if !buf.trim().is_empty() {
        pages.push((1, buf.trim().to_owned()));
    }
    pages
}

pub fn readPaperPageExcerpt(
    workspace: &Path,
    keyOrSlug: &str,
    page: Option<u32>,
    pageEnd: Option<u32>,
) -> ScienceResult<PaperPageExcerpt> {
    let root = resolveExistingDirectory(workspace)?;
    let query = keyOrSlug.trim();
    if query.is_empty() {
        return Err(ScienceError::bad("缺少 citeKey 或 slug 参数"));
    }

    let metas = listPaperMetas(&root)?;
    let meta = metas
        .iter()
        .find(|m| m.paperSlug == query)
        .or_else(|| metas.iter().find(|m| m.citeKey == query))
        .or_else(|| metas.iter().find(|m| m.citeKey.eq_ignore_ascii_case(query)))
        .or_else(|| metas.iter().find(|m| m.paperSlug.eq_ignore_ascii_case(query)))
        .ok_or_else(|| ScienceError::notFound(format!("工作区内未找到文献：{query}")))?;

    let fulltextOpt = readWorkspaceText(
        &root,
        &format!("literature/{}/fulltext.md", meta.paperSlug),
        16 * 1024 * 1024,
    )
    .ok();
    let hasFulltext = fulltextOpt.as_deref().is_some_and(|t| !t.trim().is_empty());
    let pages = fulltextOpt
        .as_deref()
        .map(parsePageSegments)
        .unwrap_or_default();
    let maxAnchorPage = pages.iter().map(|(p, _)| *p).max().unwrap_or(0);
    let totalPages = meta.pageCount.unwrap_or(0).max(maxAnchorPage);

    let (matchedPage, rawExcerpt) = if pages.is_empty() {
        (
            false,
            meta.abstractText
                .clone()
                .unwrap_or_else(|| "尚未提取原文，仅保存题录信息。".to_owned()),
        )
    } else if let Some(targetStart) = page.filter(|p| *p > 0) {
        let targetEnd = pageEnd.filter(|p| *p >= targetStart).unwrap_or(targetStart);
        let picked: Vec<String> = pages
            .iter()
            .filter(|(p, _)| *p >= targetStart && *p <= targetEnd)
            .map(|(p, txt)| format!("第 {p} 页\n{txt}"))
            .collect();
        if picked.is_empty() {
            (
                false,
                pages
                    .first()
                    .map(|(p, txt)| format!("第 {p} 页\n{txt}"))
                    .unwrap_or_default(),
            )
        } else {
            (true, picked.join("\n\n"))
        }
    } else {
        (
            true,
            pages
                .first()
                .map(|(p, txt)| format!("第 {p} 页\n{txt}"))
                .unwrap_or_default(),
        )
    };

    let excerpt = if rawExcerpt.chars().count() > maxExcerptChars {
        format!("{}…", headChars(&rawExcerpt, maxExcerptChars).trim_end())
    } else {
        rawExcerpt
    };
    let citeKey = if meta.citeKey.trim().is_empty() {
        meta.paperSlug.clone()
    } else {
        meta.citeKey.clone()
    };

    Ok(PaperPageExcerpt {
        slug: meta.paperSlug.clone(),
        citeKey,
        title: meta.title.clone(),
        authors: meta.authors.clone(),
        year: meta.year,
        venue: meta.venue.clone(),
        doi: meta.doi.clone(),
        parseStatus: if meta.status == "ready" {
            "ready".to_owned()
        } else {
            "metadataOnly".to_owned()
        },
        hasPdf: meta.pdfRelPath.is_some() || meta.externalPdfPath.is_some(),
        hasFulltext,
        page,
        pageEnd,
        totalPages,
        matchedPage,
        excerpt,
    })
}
