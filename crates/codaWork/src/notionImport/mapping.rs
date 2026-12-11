use crate::types::{DocumentRecord, TodoRecord};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{Value, json};
use std::collections::HashMap;
use url::form_urlencoded;

/// 与 `apps/workspace/src/storage.ts` 对齐的附件体积上限（20 MiB），确保离线与在线 R2 行为一致。
pub const maxNotionAttachmentBytes: usize = 20 * 1024 * 1024;
pub const maxDocTitleChars: usize = 200;
pub const maxSpaceNameUtf16: usize = 80;
pub const maxDocContentBytes: usize = 1_450_000;
pub const maxTodoBodyChars: usize = 95_000;

/// 规整 Notion ID：去掉连字符并转小写（统一 32 位十六进制比较键）。
pub fn normalizeNotionId(raw: &str) -> String {
    raw.chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub fn isNotionHexId(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 剥离 Notion 导出文件名/目录名末尾的 32 位十六进制 ID（兼容 `_all` 后缀）。
pub fn stripNotionIdFromStem(rawStem: &str) -> (String, Option<String>) {
    let trimmed = rawStem.trim();
    let withoutAll = trimmed
        .strip_suffix("_all")
        .or_else(|| trimmed.strip_suffix("_ALL"))
        .unwrap_or(trimmed)
        .trim();

    if isNotionHexId(withoutAll) {
        return ("未命名页面".to_owned(), Some(withoutAll.to_ascii_lowercase()));
    }
    if withoutAll.len() > 33 {
        let splitAt = withoutAll.len() - 32;
        if withoutAll.is_char_boundary(splitAt) {
            let suffix = &withoutAll[splitAt..];
            let prefix = &withoutAll[..splitAt];
            if isNotionHexId(suffix)
                && prefix
                    .chars()
                    .last()
                    .is_some_and(|ch| ch.is_whitespace() || ch == '_' || ch == '-')
            {
                let title = prefix.trim_end_matches(|ch: char| ch.is_whitespace() || ch == '_' || ch == '-').trim();
                let finalTitle = if title.is_empty() {
                    "未命名页面".to_owned()
                } else {
                    sanitizeTitle(title)
                };
                return (finalTitle, Some(suffix.to_ascii_lowercase()));
            }
        }
    }
    let clean = sanitizeTitle(withoutAll);
    (
        if clean.is_empty() {
            "未命名页面".to_owned()
        } else {
            clean
        },
        None,
    )
}

pub fn sanitizeTitle(raw: &str) -> String {
    let collapsed: String = raw
        .replace(['\r', '\n', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = String::new();
    for ch in collapsed.chars().take(maxDocTitleChars) {
        out.push(ch);
    }
    out.trim().to_owned()
}

pub fn truncateContentMd(raw: &str, warnings: &mut Vec<String>, label: &str) -> String {
    if raw.len() <= maxDocContentBytes {
        return raw.to_owned();
    }
    let mut end = maxDocContentBytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    warnings.push(format!("「{label}」正文超过 1.45 MB 上限，已截断尾部内容"));
    format!("{}\n\n> [内容超出单文档长度上限，已截断]", &raw[..end])
}

pub fn sanitizeSpaceName(raw: &str) -> String {
    let collapsed: String = raw
        .replace(['\r', '\n', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = String::new();
    let mut utf16Count = 0usize;
    for ch in collapsed.chars() {
        let len16 = ch.len_utf16();
        if utf16Count + len16 > maxSpaceNameUtf16 {
            break;
        }
        out.push(ch);
        utf16Count += len16;
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "Notion 导入".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn truncateTodoBodyMd(raw: &str, warnings: &mut Vec<String>, label: &str) -> String {
    let charCount = raw.chars().count();
    if charCount <= maxTodoBodyChars {
        return raw.to_owned();
    }
    let truncated: String = raw.chars().take(maxTodoBodyChars).collect();
    warnings.push(format!("TODO「{label}」正文超过 95000 字符上限，已截断尾部"));
    format!("{truncated}\n\n> [内容超出单条 TODO 正文长度上限，已截断]")
}

/// 构造 Coda 协作空间内文档/知识库跳转深链（使用 Hash 路由 `#/workspace/...` 并对齐 `collab/index.vue` 的 `docs`/`opsKb` 分区名）。
pub fn buildDocDeepLink(workspaceId: &str, docId: &str, docType: &str) -> String {
    let section = if docType == "runbook" { "opsKb" } else { "docs" };
    let wsEnc: String = form_urlencoded::byte_serialize(workspaceId.as_bytes()).collect();
    let docEnc: String = form_urlencoded::byte_serialize(docId.as_bytes()).collect();
    format!("#/workspace/{wsEnc}?section={section}&docId={docEnc}")
}

/// 构造 Coda 协作空间内附件只读地址（对齐 `packages/workbench/src/collab/api.ts::attachmentReadUrl`）。
pub fn buildAttachmentReadUrl(workspaceId: &str, attachmentId: &str) -> String {
    let wsEnc: String = form_urlencoded::byte_serialize(workspaceId.as_bytes()).collect();
    let attEnc: String = form_urlencoded::byte_serialize(attachmentId.as_bytes()).collect();
    format!("/api/workspace/attachments/read?workspaceId={wsEnc}&attachmentId={attEnc}")
}

/// 检测附件 MIME 与安全扩展名，与 `apps/workspace/src/storage.ts` 白名单严格对齐。
/// 返回 `Some((safeFileName, safeMime))` 表示可安全落盘/上传，否则返回 `None`（由调用方降级提示）。
pub fn classifySafeAttachment(
    fileNameHint: &str,
    contentTypeHint: Option<&str>,
    bytes: &[u8],
) -> Option<(String, &'static str)> {
    if bytes.is_empty() || bytes.len() > maxNotionAttachmentBytes {
        return None;
    }

    // 优先基于魔数识别常见图片与 PDF，防止 Notion S3 返回泛化 octet-stream
    let sniffed: Option<(&'static str, &'static str)> = if bytes.starts_with(&[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a,
    ]) {
        Some(("image/png", ".png"))
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(("image/jpeg", ".jpg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("image/gif", ".gif"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("image/webp", ".webp"))
    } else if bytes.starts_with(b"%PDF-") {
        Some(("application/pdf", ".pdf"))
    } else {
        None
    };

    let cleanHint = fileNameHint
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    let extLower = cleanHint
        .rfind('.')
        .map(|idx| cleanHint[idx..].to_ascii_lowercase())
        .unwrap_or_default();

    // 显式拒绝 SVG / HTML / 脚本与可执行扩展名
    if matches!(
        extLower.as_str(),
        ".svg"
            | ".html"
            | ".htm"
            | ".xhtml"
            | ".xml"
            | ".js"
            | ".mjs"
            | ".cjs"
            | ".ts"
            | ".exe"
            | ".dll"
            | ".bat"
            | ".cmd"
            | ".sh"
            | ".msi"
            | ".app"
            | ".php"
            | ".jsp"
            | ".py"
            | ".rb"
            | ".pl"
            | ".jar"
            | ".ps1"
    ) {
        return None;
    }

    if let Some(ct) = contentTypeHint {
        let lower = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "image/svg+xml"
                | "text/html"
                | "application/xhtml+xml"
                | "application/javascript"
                | "text/javascript"
                | "text/xml"
                | "application/xml"
        ) {
            return None;
        }
    }

    let (mime, canonicalExt) = if let Some(pair) = sniffed {
        pair
    } else {
        match extLower.as_str() {
            ".png" => ("image/png", ".png"),
            ".jpg" | ".jpeg" => ("image/jpeg", ".jpg"),
            ".webp" => ("image/webp", ".webp"),
            ".gif" => ("image/gif", ".gif"),
            ".pdf" => ("application/pdf", ".pdf"),
            ".txt" => ("text/plain", ".txt"),
            ".md" => ("text/markdown", ".md"),
            ".csv" => ("text/csv", ".csv"),
            ".json" => ("application/json", ".json"),
            ".doc" => ("application/msword", ".doc"),
            ".docx" => (
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                ".docx",
            ),
            ".xls" => ("application/vnd.ms-excel", ".xls"),
            ".xlsx" => (
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                ".xlsx",
            ),
            ".ppt" => ("application/vnd.ms-powerpoint", ".ppt"),
            ".pptx" => (
                "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                ".pptx",
            ),
            ".odt" => ("application/vnd.oasis.opendocument.text", ".odt"),
            ".ods" => ("application/vnd.oasis.opendocument.spreadsheet", ".ods"),
            ".odp" => ("application/vnd.oasis.opendocument.presentation", ".odp"),
            ".zip" => ("application/zip", ".zip"),
            _ => return None,
        }
    };

    let baseStem = cleanHint
        .rfind('.')
        .map(|idx| &cleanHint[..idx])
        .unwrap_or(cleanHint);
    let safeStem: String = baseStem
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .take(120)
        .collect();
    let stemTrimmed = safeStem.trim();
    let finalName = if stemTrimmed.is_empty() {
        format!("notionAsset{canonicalExt}")
    } else {
        format!("{stemTrimmed}{canonicalExt}")
    };
    Some((finalName, mime))
}

pub fn isImageMime(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/webp" | "image/gif")
}

/// 判断数据库列结构是否像 TODO/任务看板（有状态或完成勾选或优先级列）。
pub fn looksLikeTodoColumns(columns: &[String], hasStatusType: bool) -> bool {
    if hasStatusType {
        return true;
    }
    columns.iter().any(|col| {
        let lower = col.trim().to_ascii_lowercase();
        lower.contains("status")
            || lower.contains("state")
            || lower.contains("done")
            || lower.contains("priority")
            || lower.contains("todo")
            || lower.contains("task")
            || lower.contains("状态")
            || lower.contains("进度")
            || lower.contains("优先级")
            || lower.contains("完成")
    })
}

pub fn mapTodoStatus(raw: &str) -> &'static str {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return "todo";
    }
    if s.contains("done")
        || s.contains("complete")
        || s.contains("finish")
        || s.contains("resolved")
        || s.contains("closed")
        || matches!(s.as_str(), "yes" | "true" | "✓" | "✔" | "x" | "1")
        || s.contains("完成")
        || s.contains("已解决")
        || s.contains("已关闭")
        || s.contains("已上线")
    {
        return "done";
    }
    if s.contains("progress")
        || s.contains("doing")
        || s.contains("working")
        || s.contains("active")
        || s.contains("review")
        || s.contains("testing")
        || s.contains("进行")
        || s.contains("处理中")
        || s.contains("开发中")
        || s.contains("评审")
        || s.contains("测试")
    {
        return "doing";
    }
    if s.contains("archive")
        || s.contains("cancel")
        || s.contains("wontfix")
        || s.contains("dropped")
        || s.contains("归档")
        || s.contains("取消")
        || s.contains("搁置")
    {
        return "archived";
    }
    "todo"
}

pub fn mapTodoPriority(raw: &str) -> &'static str {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return "medium";
    }
    if s.contains("urgent")
        || s.contains("critical")
        || s.contains("blocker")
        || s == "p0"
        || s.contains("紧急")
        || s.contains("最高")
    {
        return "urgent";
    }
    if s.contains("high") || s == "p1" || s.contains("高") {
        return "high";
    }
    if s.contains("low") || s == "p3" || s == "p4" || s.contains("低") {
        return "low";
    }
    "medium"
}

pub fn parseDueDateMs(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // 处理区间日期如 "2026-12-20 → 2026-12-25" 或 "December 20, 2026 -> ..."
    let firstPart = trimmed
        .split(['→', '–'])
        .next()
        .unwrap_or(trimmed)
        .split("->")
        .next()
        .unwrap_or(trimmed)
        .trim();

    if let Ok(dt) = DateTime::parse_from_rfc3339(firstPart) {
        let ms = dt.timestamp_millis();
        return (ms >= 0).then_some(ms);
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(firstPart, "%Y-%m-%d %H:%M:%S") {
        let ms = Utc.from_utc_datetime(&dt).timestamp_millis();
        return (ms >= 0).then_some(ms);
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(firstPart, "%Y-%m-%d %H:%M") {
        let ms = Utc.from_utc_datetime(&dt).timestamp_millis();
        return (ms >= 0).then_some(ms);
    }
    for fmt in ["%Y-%m-%d", "%Y/%m/%d", "%B %d, %Y", "%b %d, %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(firstPart, fmt)
            && let Some(dt) = d.and_hms_opt(0, 0, 0)
        {
            let ms = Utc.from_utc_datetime(&dt).timestamp_millis();
            return (ms >= 0).then_some(ms);
        }
    }
    None
}

pub fn splitTags(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', '，', ';', '；']) {
        let t = part.trim();
        if !t.is_empty() && !out.iter().any(|x| x == t) {
            out.push(t.chars().take(40).collect());
        }
        if out.len() >= 12 {
            break;
        }
    }
    out
}

pub fn escapeTableCell(raw: &str) -> String {
    raw.replace('\r', "")
        .replace('\n', "<br>")
        .replace('|', "\\|")
        .trim()
        .to_owned()
}

pub fn renderMarkdownTable(headers: &[String], rows: &[Vec<String>]) -> String {
    if headers.is_empty() {
        return String::new();
    }
    let mut lines = Vec::with_capacity(rows.len() + 2);
    lines.push(format!(
        "| {} |",
        headers
            .iter()
            .map(|h| escapeTableCell(h))
            .collect::<Vec<_>>()
            .join(" | ")
    ));
    lines.push(format!(
        "| {} |",
        headers.iter().map(|_| "---").collect::<Vec<_>>().join(" | ")
    ));
    for row in rows {
        let mut cells = Vec::with_capacity(headers.len());
        for idx in 0..headers.len() {
            cells.push(escapeTableCell(row.get(idx).map(String::as_str).unwrap_or("")));
        }
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    lines.join("\n")
}

/// 构造阶段 1 占位文档的临时元数据（不写入 `notionId`，避免正文写入失败后在 `skipExisting` 重试时被误判为已导入）。
pub fn buildPendingNotionDocMeta(source: &str, notionId: Option<&str>) -> Value {
    let mut notionObj = serde_json::Map::new();
    notionObj.insert("source".to_owned(), json!(source));
    notionObj.insert("pending".to_owned(), json!(true));
    if let Some(id) = notionId.filter(|s| !s.is_empty()) {
        notionObj.insert("pendingNotionId".to_owned(), json!(normalizeNotionId(id)));
    }
    json!({ "notion": Value::Object(notionObj) })
}

/// 构造写入 `documents.metaJson` 的正式 Notion 溯源元数据（仅在正文写入完成后落库）。
pub fn buildNotionDocMeta(
    source: &str,
    notionId: Option<&str>,
    notionUrl: Option<&str>,
    lastEditedAt: Option<&str>,
    extraTags: &[String],
) -> Value {
    let mut notionObj = serde_json::Map::new();
    notionObj.insert("source".to_owned(), json!(source));
    if let Some(id) = notionId.filter(|s| !s.is_empty()) {
        notionObj.insert("notionId".to_owned(), json!(normalizeNotionId(id)));
    }
    if let Some(url) = notionUrl.filter(|s| !s.is_empty()) {
        notionObj.insert("notionUrl".to_owned(), json!(url));
    }
    if let Some(edited) = lastEditedAt.filter(|s| !s.is_empty()) {
        notionObj.insert("lastEditedAt".to_owned(), json!(edited));
    }
    notionObj.insert("importedAt".to_owned(), json!(crate::localStore::nowEpochMs()));

    let mut meta = serde_json::Map::new();
    meta.insert("notion".to_owned(), Value::Object(notionObj));
    if !extraTags.is_empty() {
        meta.insert("tags".to_owned(), json!(extraTags));
    }
    Value::Object(meta)
}

/// 从现有文档列表建立 `normalizedNotionId -> DocumentRecord` 索引，用于幂等去重与增量同步。
pub fn buildExistingDocIndex(docs: &[DocumentRecord]) -> HashMap<String, DocumentRecord> {
    let mut index = HashMap::new();
    for doc in docs {
        if doc.deletedAt.is_some() {
            continue;
        }
        if let Some(nid) = doc
            .meta
            .get("notion")
            .and_then(|v| v.get("notionId"))
            .and_then(Value::as_str)
            .map(normalizeNotionId)
            .filter(|s| !s.is_empty())
        {
            index.insert(nid, doc.clone());
        }
    }
    index
}

/// 从目标分区的现有 TODO 建立去重键集合（按标准化标题，或 bodyMd 中的 notionId 标记）。
pub fn buildExistingTodoIndex(todos: &[TodoRecord], spaceId: &str) -> HashMap<String, TodoRecord> {
    let mut index = HashMap::new();
    for todo in todos {
        if todo.spaceId != spaceId {
            continue;
        }
        let key = todo.title.trim().to_ascii_lowercase();
        if !key.is_empty() {
            index.insert(key, todo.clone());
        }
    }
    index
}

/// 根据列名自动识别 TODO 映射列索引：`(titleCol, statusCol, priorityCol, tagsCol, dueCol)`。
pub struct TodoColumnMapping {
    pub titleIdx: usize,
    pub statusIdx: Option<usize>,
    pub priorityIdx: Option<usize>,
    pub tagsIdx: Option<usize>,
    pub dueIdx: Option<usize>,
}

pub fn detectTodoColumns(headers: &[String]) -> TodoColumnMapping {
    let mut titleIdx = 0usize;
    let mut statusIdx = None;
    let mut priorityIdx = None;
    let mut tagsIdx = None;
    let mut dueIdx = None;

    for (idx, h) in headers.iter().enumerate() {
        let lower = h.trim().to_ascii_lowercase();
        if idx > 0 && matches!(lower.as_str(), "name" | "title" | "task" | "名称" | "标题" | "任务") {
            titleIdx = idx;
        }
        if statusIdx.is_none()
            && (lower.contains("status")
                || lower.contains("state")
                || lower == "done"
                || lower.contains("状态")
                || lower.contains("进度")
                || lower.contains("完成"))
        {
            statusIdx = Some(idx);
        } else if priorityIdx.is_none()
            && (lower.contains("priority") || lower.contains("优先级") || lower.contains("紧急"))
        {
            priorityIdx = Some(idx);
        } else if tagsIdx.is_none()
            && (lower.contains("tag")
                || lower.contains("label")
                || lower.contains("category")
                || lower.contains("标签")
                || lower.contains("分类"))
        {
            tagsIdx = Some(idx);
        } else if dueIdx.is_none()
            && (lower.contains("due")
                || lower.contains("deadline")
                || lower.contains("date")
                || lower.contains("截止")
                || lower.contains("日期"))
        {
            dueIdx = Some(idx);
        }
    }

    TodoColumnMapping {
        titleIdx,
        statusIdx,
        priorityIdx,
        tagsIdx,
        dueIdx,
    }
}
