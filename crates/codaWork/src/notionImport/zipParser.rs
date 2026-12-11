use crate::{
    error::{WorkError, WorkResult},
    notionImport::mapping::{
        classifySafeAttachment, looksLikeTodoColumns, sanitizeTitle, stripNotionIdFromStem,
    },
};
use crc32fast::Hasher as Crc32Hasher;
use flate2::read::DeflateDecoder;
use icu_normalizer::ComposingNormalizer;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
};

pub const maxNotionZipBytes: usize = 64 * 1024 * 1024;
pub const maxNotionZipEntries: usize = 10_000;
const maxNotionZipUncompressed: usize = 192 * 1024 * 1024;
const maxNestedZipDepth: usize = 2;

#[derive(Debug, Clone)]
pub struct ParsedZipRowPage {
    pub title: String,
    pub notionId: Option<String>,
    pub zipPath: String,
    pub bodyMd: String,
}

#[derive(Debug, Clone)]
pub struct ParsedZipItem {
    pub id: String,
    pub notionId: Option<String>,
    pub parentId: Option<String>,
    pub isDatabase: bool,
    pub title: String,
    pub displayPath: String,
    pub zipPath: String,
    pub folderPrefix: Option<String>,
    pub suggestedTodo: bool,
    pub rowCount: usize,
    pub columns: Vec<String>,
    pub csvRows: Vec<Vec<String>>,
    pub rawMarkdown: Option<String>,
    pub rowPages: Vec<ParsedZipRowPage>,
}

pub struct ParsedNotionZip {
    pub entries: HashMap<String, Vec<u8>>,
    pub nfcPathMap: HashMap<String, String>,
    pub items: Vec<ParsedZipItem>,
    pub attachmentCount: usize,
    pub warnings: Vec<String>,
}

fn crc32(data: &[u8]) -> u32 {
    let mut hasher = Crc32Hasher::new();
    hasher.update(data);
    hasher.finalize()
}

fn readU16(buf: &[u8], pos: usize) -> WorkResult<u16> {
    let slice = buf
        .get(pos..pos + 2)
        .ok_or_else(|| WorkError::bad("Notion ZIP 数据截断"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn readU32(buf: &[u8], pos: usize) -> WorkResult<u32> {
    let slice = buf
        .get(pos..pos + 4)
        .ok_or_else(|| WorkError::bad("Notion ZIP 数据截断"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn readU64(buf: &[u8], pos: usize) -> WorkResult<u64> {
    let slice = buf
        .get(pos..pos + 8)
        .ok_or_else(|| WorkError::bad("Notion ZIP64 数据截断"))?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

/// 校验 Notion ZIP 条目路径：拒绝越界/绝对路径/Windows 盘符，允许页面标题中出现冒号 `:`，跳过系统元数据文件。
fn sanitizeNotionZipPath(raw: &str) -> WorkResult<Option<String>> {
    if raw.is_empty() || raw.starts_with('/') || raw.contains('\\') || raw.contains('\0') {
        return Err(WorkError::forbidden(format!("ZIP 条目路径不合法：{raw}")));
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(WorkError::forbidden(format!("ZIP 条目禁止包含盘符路径：{raw}")));
    }
    let mut cleaned = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(WorkError::forbidden(format!("ZIP 条目禁止包含 .. 越界路径：{raw}")));
        }
        cleaned.push(seg);
    }
    if cleaned.is_empty() {
        return Ok(None);
    }
    let first = cleaned[0];
    let last = *cleaned.last().unwrap_or(&"");
    if first == "__MACOSX"
        || last == ".DS_Store"
        || last == "Thumbs.db"
        || last.starts_with("._")
    {
        return Ok(None);
    }
    Ok(Some(cleaned.join("/")))
}

/// 解析单个 ZIP（支持标准 ZIP、Data Descriptor 与 ZIP64 扩展字段），并按上限防 Zip Bomb。
fn parseSingleZip(
    bytes: &[u8],
    totalUncompressed: &mut usize,
    totalCount: &mut usize,
) -> WorkResult<HashMap<String, Vec<u8>>> {
    if bytes.len() < 22 {
        return Err(WorkError::bad("无效的 ZIP 文件"));
    }
    let minSearch = bytes.len().saturating_sub(22 + 65_535);
    let mut eocdPos = None;
    for pos in (minSearch..=bytes.len() - 22).rev() {
        if bytes[pos..pos + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let commentLen = readU16(bytes, pos + 20)? as usize;
            if pos + 22 + commentLen == bytes.len() {
                eocdPos = Some(pos);
                break;
            }
        }
    }
    let eocd = eocdPos.ok_or_else(|| WorkError::bad("找不到 ZIP 中央目录结束标记"))?;

    let mut totalEntries = readU16(bytes, eocd + 10)? as usize;
    let mut cdSize = readU32(bytes, eocd + 12)? as usize;
    let mut cdOffset = readU32(bytes, eocd + 16)? as usize;

    // 兼容 ZIP64 End of Central Directory Locator（Notion 后台流式导出常见）
    if (totalEntries == 0xffff || cdSize == 0xffff_ffff || cdOffset == 0xffff_ffff)
        && eocd >= 20
        && bytes[eocd - 20..eocd - 16] == [0x50, 0x4b, 0x06, 0x07]
    {
        let zip64EocdOffset = usize::try_from(readU64(bytes, eocd - 12)?)
            .map_err(|_| WorkError::tooLarge("ZIP64 中央目录结束标记偏移超出平台上限"))?;
        if zip64EocdOffset
            .checked_add(56)
            .is_some_and(|end| end <= eocd)
            && bytes[zip64EocdOffset..zip64EocdOffset + 4] == [0x50, 0x4b, 0x06, 0x06]
        {
            totalEntries = usize::try_from(readU64(bytes, zip64EocdOffset + 32)?)
                .map_err(|_| WorkError::tooLarge("ZIP64 条目数超出上限"))?;
            cdSize = usize::try_from(readU64(bytes, zip64EocdOffset + 40)?)
                .map_err(|_| WorkError::tooLarge("ZIP64 中央目录大小超出上限"))?;
            cdOffset = usize::try_from(readU64(bytes, zip64EocdOffset + 48)?)
                .map_err(|_| WorkError::tooLarge("ZIP64 中央目录偏移超出上限"))?;
        }
    }

    if totalEntries > maxNotionZipEntries {
        return Err(WorkError::tooLarge("Notion ZIP 条目数超过 10000 上限"));
    }
    let cdEnd = cdOffset
        .checked_add(cdSize)
        .filter(|&end| end <= eocd)
        .ok_or_else(|| WorkError::bad("ZIP 中央目录偏移非法"))?;

    let mut out = HashMap::new();
    let mut pos = cdOffset;

    for _ in 0..totalEntries {
        let Some(nameStart) = pos.checked_add(46).filter(|&end| end <= cdEnd) else {
            return Err(WorkError::bad("ZIP 中央目录条目头损坏"));
        };
        if bytes[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(WorkError::bad("ZIP 中央目录条目头损坏"));
        }
        let versionMadeBy = readU16(bytes, pos + 4)?;
        let flags = readU16(bytes, pos + 8)?;
        if flags & 0x0001 != 0 {
            return Err(WorkError::bad("不支持加密的 ZIP 文件"));
        }
        let method = readU16(bytes, pos + 10)?;
        let expectedCrc = readU32(bytes, pos + 16)?;
        let mut compSize = readU32(bytes, pos + 20)? as usize;
        let mut uncompSize = readU32(bytes, pos + 24)? as usize;
        let nameLen = readU16(bytes, pos + 28)? as usize;
        let extraLen = readU16(bytes, pos + 30)? as usize;
        let commentLen = readU16(bytes, pos + 32)? as usize;
        let extAttr = readU32(bytes, pos + 38)?;
        let mut localOffset = readU32(bytes, pos + 42)? as usize;

        let nameEnd = nameStart
            .checked_add(nameLen)
            .ok_or_else(|| WorkError::bad("ZIP 中央目录条目长度越界"))?;
        let extraEnd = nameEnd
            .checked_add(extraLen)
            .ok_or_else(|| WorkError::bad("ZIP 中央目录条目长度越界"))?;
        let nextPos = extraEnd
            .checked_add(commentLen)
            .filter(|&end| end <= cdEnd)
            .ok_or_else(|| WorkError::bad("ZIP 中央目录条目长度越界"))?;

        // 解析条目级 ZIP64 Extra Field (Header ID = 0x0001)
        if uncompSize == 0xffff_ffff || compSize == 0xffff_ffff || localOffset == 0xffff_ffff {
            let mut ep = nameEnd;
            while let Some(dataStart) = ep.checked_add(4).filter(|&s| s <= extraEnd) {
                let headerId = readU16(bytes, ep)?;
                let fieldLen = readU16(bytes, ep + 2)? as usize;
                let Some(dataEnd) = dataStart.checked_add(fieldLen).filter(|&e| e <= extraEnd)
                else {
                    break;
                };
                if headerId == 0x0001 {
                    let mut cursor = dataStart;
                    if uncompSize == 0xffff_ffff
                        && cursor.checked_add(8).is_some_and(|e| e <= dataEnd)
                    {
                        uncompSize = usize::try_from(readU64(bytes, cursor)?)
                            .map_err(|_| WorkError::tooLarge("ZIP64 条目大小超限"))?;
                        cursor += 8;
                    }
                    if compSize == 0xffff_ffff
                        && cursor.checked_add(8).is_some_and(|e| e <= dataEnd)
                    {
                        compSize = usize::try_from(readU64(bytes, cursor)?)
                            .map_err(|_| WorkError::tooLarge("ZIP64 条目压缩大小超限"))?;
                        cursor += 8;
                    }
                    if localOffset == 0xffff_ffff
                        && cursor.checked_add(8).is_some_and(|e| e <= dataEnd)
                    {
                        localOffset = usize::try_from(readU64(bytes, cursor)?)
                            .map_err(|_| WorkError::tooLarge("ZIP64 本地头偏移超限"))?;
                    }
                    break;
                }
                ep = dataEnd;
            }
        }

        let rawName = String::from_utf8_lossy(&bytes[nameStart..nameEnd]).into_owned();
        pos = nextPos;

        let creatorOs = versionMadeBy >> 8;
        if creatorOs == 3 && ((extAttr >> 16) & 0o170000) == 0o120000 {
            return Err(WorkError::forbidden("ZIP 归档包禁止包含符号链接"));
        }
        if rawName.ends_with('/') {
            let _ = sanitizeNotionZipPath(&rawName)?;
            continue;
        }
        let Some(safePath) = sanitizeNotionZipPath(&rawName)? else {
            continue;
        };

        *totalCount = totalCount.saturating_add(1);
        if *totalCount > maxNotionZipEntries {
            return Err(WorkError::tooLarge("ZIP 展开后条目数超过 10000 上限"));
        }
        if uncompSize > maxNotionZipBytes {
            return Err(WorkError::tooLarge("ZIP 单条目体积超过 64 MiB 安全上限"));
        }
        let remainingBudget = maxNotionZipUncompressed
            .checked_sub(*totalUncompressed)
            .ok_or_else(|| WorkError::tooLarge("ZIP 解压总体积超过 192 MiB 安全上限"))?;
        if uncompSize > remainingBudget {
            return Err(WorkError::tooLarge("ZIP 解压总体积超过 192 MiB 安全上限"));
        }

        let localHeaderEnd = localOffset
            .checked_add(30)
            .filter(|&end| end <= cdOffset)
            .ok_or_else(|| WorkError::bad("ZIP 本地文件头损坏"))?;
        if bytes[localOffset..localOffset + 4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(WorkError::bad("ZIP 本地文件头损坏"));
        }
        let lNameLen = readU16(bytes, localOffset + 26)? as usize;
        let lExtraLen = readU16(bytes, localOffset + 28)? as usize;
        let dataStart = localHeaderEnd
            .checked_add(lNameLen)
            .and_then(|v| v.checked_add(lExtraLen))
            .filter(|&start| start <= cdOffset)
            .ok_or_else(|| WorkError::bad("ZIP 条目数据起始偏移越界"))?;
        let dataEnd = dataStart
            .checked_add(compSize)
            .filter(|&end| end <= cdOffset)
            .ok_or_else(|| WorkError::bad("ZIP 条目数据范围越界"))?;
        let compressed = &bytes[dataStart..dataEnd];

        let maxEntryOut = uncompSize.min(remainingBudget);
        let decompressed = match method {
            0 => {
                if compressed.len() != uncompSize {
                    return Err(WorkError::bad("ZIP STORE 条目长度不匹配"));
                }
                compressed.to_vec()
            }
            8 => {
                let mut decoder = DeflateDecoder::new(compressed);
                let mut buf = Vec::with_capacity(maxEntryOut.min(1024 * 1024));
                let mut chunk = [0u8; 16384];
                loop {
                    let n = decoder.read(&mut chunk).map_err(|e| {
                        WorkError::bad(format!("ZIP DEFLATE 解压失败（{safePath}）：{e}"))
                    })?;
                    if n == 0 {
                        break;
                    }
                    if buf.len().checked_add(n).is_none_or(|len| len > maxEntryOut) {
                        return Err(WorkError::tooLarge("ZIP 解压条目超出声明或安全上限"));
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                if buf.len() != uncompSize {
                    return Err(WorkError::bad(format!("ZIP 条目解压长度不匹配：{safePath}")));
                }
                buf
            }
            other => {
                return Err(WorkError::bad(format!("不支持的 ZIP 压缩算法：{other}")));
            }
        };
        *totalUncompressed = totalUncompressed
            .checked_add(decompressed.len())
            .filter(|&t| t <= maxNotionZipUncompressed)
            .ok_or_else(|| WorkError::tooLarge("ZIP 解压总体积超过 192 MiB 安全上限"))?;

        if crc32(&decompressed) != expectedCrc {
            return Err(WorkError::bad(format!("ZIP 条目 CRC32 校验失败：{safePath}")));
        }
        out.insert(safePath, decompressed);
    }

    Ok(out)
}

/// 解包 Notion 导出 ZIP：自动识别并展开 Notion 外层嵌套的 `Export-*.zip` / `Part-*.zip`（最多 2 层）。
fn unpackNotionZipRecursive(
    bytes: &[u8],
    depth: usize,
    totalUncompressed: &mut usize,
    totalCount: &mut usize,
) -> WorkResult<HashMap<String, Vec<u8>>> {
    if depth > maxNestedZipDepth {
        return Err(WorkError::bad("Notion ZIP 嵌套层级超过上限"));
    }
    let entries = parseSingleZip(bytes, totalUncompressed, totalCount)?;
    if entries.is_empty() {
        return Ok(entries);
    }

    // 若外层只包含 Notion 导出分卷 .zip（无任何 .md / .csv），自动递归展开合并
    let hasContentFiles = entries.keys().any(|k| {
        let lower = k.to_ascii_lowercase();
        lower.ends_with(".md") || lower.ends_with(".csv") || lower.ends_with(".html")
    });
    let nestedZips: Vec<(String, Vec<u8>)> = entries
        .iter()
        .filter(|(k, _)| k.to_ascii_lowercase().ends_with(".zip"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    if !hasContentFiles && !nestedZips.is_empty() && depth < maxNestedZipDepth {
        let mut merged = HashMap::new();
        for (_, innerBytes) in nestedZips {
            let inner = unpackNotionZipRecursive(
                &innerBytes,
                depth + 1,
                totalUncompressed,
                totalCount,
            )?;
            for (k, v) in inner {
                merged.insert(k, v);
            }
        }
        return Ok(merged);
    }

    Ok(entries)
}

/// 标准 RFC 4180 CSV 解析器（去 UTF-8 BOM、支持引号内逗号/换行与双引号转义 `""`）。
pub fn parseCsvRows(text: &str) -> Vec<Vec<String>> {
    let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut inQuotes = false;
    let mut chars = cleaned.chars().peekable();

    while let Some(ch) = chars.next() {
        if inQuotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    let _ = chars.next();
                    field.push('"');
                } else {
                    inQuotes = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && field.is_empty() {
            inQuotes = true;
        } else if ch == ',' {
            row.push(std::mem::take(&mut field));
        } else if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            row.push(std::mem::take(&mut field));
            if row.iter().any(|c| !c.trim().is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else if ch == '\n' {
            row.push(std::mem::take(&mut field));
            if row.iter().any(|c| !c.trim().is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            field.push(ch);
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if row.iter().any(|c| !c.trim().is_empty()) {
            rows.push(row);
        }
    }
    rows
}

fn nfcNormalize(input: &str) -> String {
    ComposingNormalizer::new_nfc().normalize(input).into_owned()
}

fn parentDirOf(path: &str) -> &str {
    match path.rfind('/') {
        Some(idx) => &path[..idx],
        None => "",
    }
}

fn fileNameOf(path: &str) -> &str {
    match path.rfind('/') {
        Some(idx) => &path[idx + 1..],
        None => path,
    }
}

/// 剥离 Notion 导出 Markdown 顶部与标题重复的一级 `# Title` 行（避免与 Coda 文档标题重复显示）。
pub fn stripDuplicateLeadingTitle(md: &str, title: &str) -> String {
    let normalized = md.replace("\r\n", "\n");
    let mut lines = normalized.lines();
    let Some(firstLine) = lines.next() else {
        return String::new();
    };
    let trimmedFirst = firstLine.trim();
    if let Some(heading) = trimmedFirst.strip_prefix("# ") {
        let headingClean = sanitizeTitle(heading);
        if !headingClean.is_empty() && headingClean.eq_ignore_ascii_case(title.trim()) {
            let rest: Vec<&str> = lines.collect();
            return rest.join("\n").trim_start_matches('\n').to_owned();
        }
    }
    normalized
}

/// 清理 Notion 导出的数据库行 `.md` 顶部重复属性行（`Key: Value`），保留实际正文。
pub fn stripNotionRowPropertyHeader(md: &str, title: &str, columnNames: &[String]) -> String {
    let withoutTitle = stripDuplicateLeadingTitle(md, title);
    if columnNames.is_empty() {
        return withoutTitle;
    }
    let colSet: HashSet<String> = columnNames
        .iter()
        .map(|c| c.trim().to_ascii_lowercase())
        .filter(|c| !c.is_empty())
        .collect();
    let lines: Vec<&str> = withoutTitle.lines().collect();
    let mut idx = 0usize;
    while idx < lines.len() && lines[idx].trim().is_empty() {
        idx += 1;
    }
    let propStart = idx;
    let mut matchedProps = 0usize;
    while idx < lines.len() {
        let line = lines[idx].trim();
        if line.is_empty() {
            break;
        }
        if let Some((key, _)) = line.split_once(':')
            && colSet.contains(&key.trim().to_ascii_lowercase())
        {
            matchedProps += 1;
            idx += 1;
            continue;
        }
        break;
    }
    if matchedProps > 0 && idx > propStart {
        while idx < lines.len() && lines[idx].trim().is_empty() {
            idx += 1;
        }
        lines[idx..].join("\n")
    } else {
        withoutTitle
    }
}

/// 去掉共同单层顶层目录包装（如用户手动把导出的文件夹压缩了一层）。
fn stripCommonRootFolder(entries: HashMap<String, Vec<u8>>) -> HashMap<String, Vec<u8>> {
    if entries.is_empty() {
        return entries;
    }
    let mut firstSegs = HashSet::new();
    let mut allNested = true;
    for key in entries.keys() {
        match key.split_once('/') {
            Some((head, _)) => {
                firstSegs.insert(head.to_owned());
            }
            None => {
                allNested = false;
                break;
            }
        }
    }
    if allNested && firstSegs.len() == 1 {
        let onlyRoot = firstSegs.into_iter().next().unwrap_or_default();
        // 只有在顶层没有同名 .md / .csv 关联时才剥离外层纯包装文件夹
        let (_, maybeNotionId) = stripNotionIdFromStem(&onlyRoot);
        if maybeNotionId.is_none() {
            let prefix = format!("{onlyRoot}/");
            return entries
                .into_iter()
                .map(|(k, v)| (k.strip_prefix(&prefix).unwrap_or(&k).to_owned(), v))
                .collect();
        }
    }
    entries
}

/// 寻找与页面/CSV 文件配对的子目录（优先同名 stem，其次同目录下匹配同一 32 位 Notion ID 的目录，兼容 Notion 长标题截断）。
fn findMatchingChildFolder(
    parentDir: &str,
    stem: &str,
    notionId: Option<&str>,
    allDirs: &HashSet<String>,
) -> Option<String> {
    let cleanStem = stem
        .strip_suffix("_all")
        .or_else(|| stem.strip_suffix("_ALL"))
        .unwrap_or(stem);
    let exact = if parentDir.is_empty() {
        cleanStem.to_owned()
    } else {
        format!("{parentDir}/{cleanStem}")
    };
    if allDirs.contains(&exact) {
        return Some(exact);
    }
    if let Some(nid) = notionId {
        for dir in allDirs {
            if parentDirOf(dir) != parentDir {
                continue;
            }
            let dirName = fileNameOf(dir);
            let (_, dirId) = stripNotionIdFromStem(dirName);
            if dirId.as_deref() == Some(nid) {
                return Some(dir.clone());
            }
        }
    }
    None
}

/// 解析并分析 Notion `Markdown & CSV (.zip)` 导出包，输出预览树与完整解析上下文。
pub fn inspectNotionZip(zipBytes: &[u8]) -> WorkResult<ParsedNotionZip> {
    if zipBytes.len() > maxNotionZipBytes {
        return Err(WorkError::tooLarge("Notion ZIP 体积超过 64 MiB 上限"));
    }

    let mut totalUncompressed = 0usize;
    let mut totalCount = 0usize;
    let rawEntries = unpackNotionZipRecursive(zipBytes, 0, &mut totalUncompressed, &mut totalCount)?;
    let entries = stripCommonRootFolder(rawEntries);

    if entries.is_empty() {
        return Err(WorkError::bad("ZIP 中未找到可导入的文件"));
    }

    let mut warnings = Vec::new();
    let hasHtmlOnly = !entries.keys().any(|k| {
        let lower = k.to_ascii_lowercase();
        lower.ends_with(".md") || lower.ends_with(".csv")
    }) && entries.keys().any(|k| k.to_ascii_lowercase().ends_with(".html"));
    if hasHtmlOnly {
        return Err(WorkError::bad(
            "检测到 HTML 导出包；请在 Notion 导出时选择「Markdown & CSV」格式",
        ));
    }

    let mut nfcPathMap = HashMap::with_capacity(entries.len());
    let mut allDirs = HashSet::new();
    let mut mdPaths = Vec::new();
    let mut csvPaths = Vec::new();
    let mut attachmentCount = 0usize;

    for (path, payload) in &entries {
        nfcPathMap.insert(nfcNormalize(path), path.clone());
        // 记录全部祖先目录
        let mut cur = parentDirOf(path);
        while !cur.is_empty() {
            allDirs.insert(cur.to_owned());
            cur = parentDirOf(cur);
        }
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".md") {
            mdPaths.push(path.clone());
        } else if lower.ends_with(".csv") {
            csvPaths.push(path.clone());
        } else if classifySafeAttachment(path, None, payload).is_some() {
            attachmentCount += 1;
        }
    }

    mdPaths.sort();
    csvPaths.sort();

    // CSV 去重：同时存在 `Foo <id>.csv` 与 `Foo <id>_all.csv` 时优先保留 `_all.csv`
    let allCsvBases: HashSet<String> = csvPaths
        .iter()
        .filter_map(|p| {
            let lower = p.to_ascii_lowercase();
            lower
                .strip_suffix("_all.csv")
                .map(|prefix| format!("{prefix}.csv"))
        })
        .collect();
    let selectedCsvs: Vec<String> = csvPaths
        .into_iter()
        .filter(|p| !allCsvBases.contains(&p.to_ascii_lowercase()))
        .collect();

    // 第一阶段：收集所有数据库 CSV 及其归属子目录（用于识别哪些 .md 是数据库行页面）
    struct RawDbEntry {
        id: String,
        notionId: Option<String>,
        title: String,
        csvPath: String,
        parentDir: String,
        childFolder: Option<String>,
        columns: Vec<String>,
        csvRows: Vec<Vec<String>>,
    }

    let mut dbEntries: Vec<RawDbEntry> = Vec::new();
    let mut dbChildFolders: HashMap<String, usize> = HashMap::new();

    for (idx, csvPath) in selectedCsvs.iter().enumerate() {
        let Some(rawBytes) = entries.get(csvPath) else {
            continue;
        };
        let text = String::from_utf8_lossy(rawBytes);
        let parsed = parseCsvRows(&text);
        if parsed.is_empty() {
            warnings.push(format!("空 CSV 文件已跳过：{csvPath}"));
            continue;
        }
        let headers = parsed[0]
            .iter()
            .map(|h| h.trim().to_owned())
            .collect::<Vec<_>>();
        let rows = parsed[1..].to_vec();
        let fileName = fileNameOf(csvPath);
        let stem = fileName
            .strip_suffix(".csv")
            .or_else(|| fileName.strip_suffix(".CSV"))
            .unwrap_or(fileName);
        let (title, notionId) = stripNotionIdFromStem(stem);
        let parentDir = parentDirOf(csvPath).to_owned();
        let childFolder = findMatchingChildFolder(&parentDir, stem, notionId.as_deref(), &allDirs);
        let dbIdx = dbEntries.len();
        if let Some(ref folder) = childFolder {
            dbChildFolders.insert(folder.clone(), dbIdx);
        }
        dbEntries.push(RawDbEntry {
            id: format!("zip-db-{}", idx + 1),
            notionId,
            title,
            csvPath: csvPath.clone(),
            parentDir,
            childFolder,
            columns: headers,
            csvRows: rows,
        });
    }

    // 第二阶段：区分普通 Markdown 页面与数据库行页面
    struct RawMdItem {
        itemId: String,
        title: String,
        notionId: Option<String>,
        mdPath: String,
        childFolder: Option<String>,
        rawText: String,
    }
    let mut rowPagesByDb: HashMap<usize, Vec<ParsedZipRowPage>> = HashMap::new();
    let mut regularMdItems: Vec<RawMdItem> = Vec::new();
    let mut folderOwnerByDir: HashMap<String, String> = HashMap::new();

    for (idx, mdPath) in mdPaths.iter().enumerate() {
        let parentDir = parentDirOf(mdPath);
        let fileName = fileNameOf(mdPath);
        let stem = fileName
            .strip_suffix(".md")
            .or_else(|| fileName.strip_suffix(".MD"))
            .unwrap_or(fileName);
        let (title, notionId) = stripNotionIdFromStem(stem);
        let rawText = entries
            .get(mdPath)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();

        // 若该 .md 直接位于某个数据库子目录下，归入该数据库的行页面，不重复列为独立页面
        if let Some(&dbIdx) = dbChildFolders.get(parentDir) {
            let bodyMd = stripNotionRowPropertyHeader(&rawText, &title, &dbEntries[dbIdx].columns);
            rowPagesByDb.entry(dbIdx).or_default().push(ParsedZipRowPage {
                title,
                notionId,
                zipPath: mdPath.clone(),
                bodyMd,
            });
            continue;
        }

        let itemId = format!("zip-page-{}", idx + 1);
        let childFolder = findMatchingChildFolder(parentDir, stem, notionId.as_deref(), &allDirs);
        if let Some(ref folder) = childFolder {
            folderOwnerByDir.insert(folder.clone(), itemId.clone());
        }
        regularMdItems.push(RawMdItem {
            itemId,
            title,
            notionId,
            mdPath: mdPath.clone(),
            childFolder,
            rawText,
        });
    }

    // 辅助函数：向上查找归属父页面 ID
    let resolveParentId = |startDir: &str, folderOwners: &HashMap<String, String>| -> Option<String> {
        let mut cur = startDir;
        while !cur.is_empty() {
            if let Some(owner) = folderOwners.get(cur) {
                return Some(owner.clone());
            }
            cur = parentDirOf(cur);
        }
        None
    };

    let mut items: Vec<ParsedZipItem> = Vec::new();
    for raw in regularMdItems {
        let parentDir = parentDirOf(&raw.mdPath);
        let parentId = resolveParentId(parentDir, &folderOwnerByDir);
        let displayPath = cleanDisplayPath(&raw.mdPath, &raw.title);
        items.push(ParsedZipItem {
            id: raw.itemId,
            notionId: raw.notionId,
            parentId,
            isDatabase: false,
            title: raw.title,
            displayPath,
            zipPath: raw.mdPath,
            folderPrefix: raw.childFolder,
            suggestedTodo: false,
            rowCount: 0,
            columns: Vec::new(),
            csvRows: Vec::new(),
            rawMarkdown: Some(raw.rawText),
            rowPages: Vec::new(),
        });
    }

    for (dbIdx, db) in dbEntries.into_iter().enumerate() {
        let parentId = resolveParentId(&db.parentDir, &folderOwnerByDir);
        let suggestedTodo = looksLikeTodoColumns(&db.columns, false);
        let rowCount = db.csvRows.len();
        let displayPath = cleanDisplayPath(&db.csvPath, &db.title);
        let rowPages = rowPagesByDb.remove(&dbIdx).unwrap_or_default();
        items.push(ParsedZipItem {
            id: db.id,
            notionId: db.notionId,
            parentId,
            isDatabase: true,
            title: db.title,
            displayPath,
            zipPath: db.csvPath,
            folderPrefix: db.childFolder,
            suggestedTodo,
            rowCount,
            columns: db.columns,
            csvRows: db.csvRows,
            rawMarkdown: None,
            rowPages,
        });
    }

    if items.is_empty() {
        return Err(WorkError::bad(
            "ZIP 中未发现可导入的 Notion Markdown 页面或数据库 CSV",
        ));
    }

    // 拓扑排序：保证父节点排在子节点前，且同级按标题排序
    let sorted = topoSortZipItems(items);

    Ok(ParsedNotionZip {
        entries,
        nfcPathMap,
        items: sorted,
        attachmentCount,
        warnings,
    })
}

fn cleanDisplayPath(zipPath: &str, leafTitle: &str) -> String {
    let dir = parentDirOf(zipPath);
    if dir.is_empty() {
        return leafTitle.to_owned();
    }
    let mut parts: Vec<String> = dir
        .split('/')
        .map(|seg| stripNotionIdFromStem(seg).0)
        .collect();
    parts.push(leafTitle.to_owned());
    parts.join(" / ")
}

fn topoSortZipItems(items: Vec<ParsedZipItem>) -> Vec<ParsedZipItem> {
    let mut childrenByParent: HashMap<Option<String>, Vec<ParsedZipItem>> = HashMap::new();
    let knownIds: HashSet<String> = items.iter().map(|i| i.id.clone()).collect();
    for mut item in items {
        if item
            .parentId
            .as_ref()
            .is_some_and(|pid| !knownIds.contains(pid))
        {
            item.parentId = None;
        }
        childrenByParent
            .entry(item.parentId.clone())
            .or_default()
            .push(item);
    }
    for group in childrenByParent.values_mut() {
        group.sort_by(|a, b| a.isDatabase.cmp(&b.isDatabase).then_with(|| a.title.cmp(&b.title)));
    }

    let mut out = Vec::new();
    let mut visited = HashSet::new();
    fn dfs(
        parent: Option<String>,
        map: &mut HashMap<Option<String>, Vec<ParsedZipItem>>,
        visited: &mut HashSet<String>,
        out: &mut Vec<ParsedZipItem>,
    ) {
        if let Some(children) = map.remove(&parent) {
            for item in children {
                let id = item.id.clone();
                if visited.insert(id.clone()) {
                    out.push(item);
                    dfs(Some(id), map, visited, out);
                }
            }
        }
    }
    dfs(None, &mut childrenByParent, &mut visited, &mut out);
    // 兜底任何环引用残留
    for (_, rest) in childrenByParent {
        for item in rest {
            if visited.insert(item.id.clone()) {
                out.push(item);
            }
        }
    }
    out
}

/// 百分比解码 + 规范化相对路径（解析 `.` / `..`），并在 `nfcPathMap` 中匹配 ZIP 内原始条目路径。
pub fn resolveZipRelativeTarget(
    fromZipPath: &str,
    rawHref: &str,
    nfcPathMap: &HashMap<String, String>,
) -> Option<String> {
    let trimmed = rawHref.trim().trim_matches(|c| c == '<' || c == '>');
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with("data:")
    {
        return None;
    }
    let withoutQuery = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let decoded = percentDecodeUtf8(withoutQuery);
    let baseDir = parentDirOf(fromZipPath);
    let mut segments: Vec<&str> = if baseDir.is_empty() {
        Vec::new()
    } else {
        baseDir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in decoded.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            segments.pop();
        } else {
            segments.push(seg);
        }
    }
    if segments.is_empty() {
        return None;
    }
    let candidate = nfcNormalize(&segments.join("/"));
    if let Some(found) = nfcPathMap.get(&candidate) {
        return Some(found.clone());
    }
    // 某些 Notion 导出链接使用相对于根的路径
    let rootCandidate = nfcNormalize(decoded.trim_start_matches("./"));
    nfcPathMap.get(&rootCandidate).cloned()
}

fn percentDecodeUtf8(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hexVal(bytes[i + 1]), hexVal(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hexVal(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
