//! PDF 文本层重建：字形位置流 → 归一化字符/词/行包围盒、多栏阅读顺序还原与全文/正则检索。

use crate::{
    error::DocError,
    pdf::annot::PdfLinkRegion,
};
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};

/// 归一化到 `0.0..=1.0` 的页面矩形（左上角为原点，与缩放倍率无关）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormalizedRect {
    pub fn union(self, other: Self) -> Self {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = (self.x + self.w).max(other.x + other.w);
        let y1 = (self.y + self.h).max(other.y + other.h);
        Self {
            x: x0.clamp(0.0, 1.0),
            y: y0.clamp(0.0, 1.0),
            w: (x1 - x0).clamp(0.0, 1.0),
            h: (y1 - y0).clamp(0.0, 1.0),
        }
    }
}

/// 单个字符或字形映射片段的归一化包围盒。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfTextChar {
    pub text: String,
    pub unknown: bool,
    pub rect: NormalizedRect,
}

/// 聚合后的词（Latin 按词、CJK 按连续词/字元聚合）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfTextWord {
    pub text: String,
    pub rect: NormalizedRect,
    pub charStart: usize,
    pub charEnd: usize,
}

/// 按阅读顺序排列的单行文本（用于透明选中层与搜索高亮）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfTextLine {
    pub text: String,
    pub rect: NormalizedRect,
    pub column: u8,
    pub words: Vec<PdfTextWord>,
}

/// 单页完整文本层与链接区域。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfTextLayer {
    pub page: u32,
    pub widthPt: f32,
    pub heightPt: f32,
    pub suspectedScan: bool,
    pub plainText: String,
    pub lines: Vec<PdfTextLine>,
    pub links: Vec<PdfLinkRegion>,
}

/// PDF 解释设备产出的原始定位字形样本（已变换到页面左上角坐标空间）。
#[derive(Debug, Clone)]
pub struct RawGlyphSample {
    pub text: String,
    pub unknown: bool,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub baselineY: f32,
}

/// 搜索选项。
#[derive(Debug, Clone)]
pub struct PdfSearchOptions {
    pub query: String,
    pub regex: bool,
    pub caseSensitive: bool,
    pub maxHits: usize,
}

/// 单条搜索命中结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfSearchHit {
    pub page: u32,
    pub lineIndex: usize,
    pub snippet: String,
    pub rects: Vec<NormalizedRect>,
}

/// 全文检索响应。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfSearchResult {
    pub query: String,
    pub totalHits: usize,
    pub truncated: bool,
    pub hits: Vec<PdfSearchHit>,
}

/// 将页面原始定位字形样本聚类成词、行与多栏阅读顺序的归一化 `PdfTextLayer`。
pub fn buildTextLayer(
    page: u32,
    widthPt: f32,
    heightPt: f32,
    samples: Vec<RawGlyphSample>,
    links: Vec<PdfLinkRegion>,
    suspectedScan: bool,
) -> PdfTextLayer {
    if samples.is_empty() || widthPt <= 0.0 || heightPt <= 0.0 {
        return PdfTextLayer {
            page,
            widthPt,
            heightPt,
            suspectedScan,
            plainText: String::new(),
            lines: Vec::new(),
            links,
        };
    }

    // 1. 按基线 Y 聚类为原始行段
    let mut sorted = samples;
    sorted.sort_by(|a, b| {
        a.baselineY
            .total_cmp(&b.baselineY)
            .then_with(|| a.x.total_cmp(&b.x))
    });

    let mut rawRows: Vec<Vec<RawGlyphSample>> = Vec::new();
    for sample in sorted {
        let tol = (sample.h * 0.45).clamp(2.0, 14.0);
        if let Some(lastRow) = rawRows.last_mut()
            && let Some(anchor) = lastRow.first()
            && (sample.baselineY - anchor.baselineY).abs() <= tol
        {
            lastRow.push(sample);
            continue;
        }
        rawRows.push(vec![sample]);
    }

    // 2. 拆分同行内被大列间距隔开的左右多栏段
    let mut segments: Vec<Vec<RawGlyphSample>> = Vec::new();
    let columnGapThreshold = (widthPt * 0.065).max(28.0);
    for mut row in rawRows {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut cur: Vec<RawGlyphSample> = Vec::new();
        for g in row {
            if let Some(prev) = cur.last() {
                let prevRight = prev.x + prev.w;
                let gap = g.x - prevRight;
                if gap > columnGapThreshold && cur.len() >= 2 {
                    segments.push(cur);
                    cur = Vec::new();
                }
            }
            cur.push(g);
        }
        if !cur.is_empty() {
            segments.push(cur);
        }
    }

    // 3. 识别是否具备明显双栏结构：若足够多行落在左右两半且互不跨越中线，则按栏排序
    let mut builtLines: Vec<(PdfTextLine, f32, f32)> = Vec::with_capacity(segments.len());
    for seg in segments {
        let Some((line, minX, maxX)) = buildSingleLine(seg, widthPt, heightPt) else {
            continue;
        };
        builtLines.push((line, minX, maxX));
    }

    let midX = 0.5f32;
    let leftCount = builtLines.iter().filter(|(_, _, x1)| *x1 < midX + 0.02).count();
    let rightCount = builtLines.iter().filter(|(_, x0, _)| *x0 > midX - 0.02).count();
    let isTwoColumn = leftCount >= 5 && rightCount >= 5;

    if isTwoColumn {
        for (line, x0, x1) in &mut builtLines {
            if *x1 < midX + 0.02 {
                line.column = 1;
            } else if *x0 > midX - 0.02 {
                line.column = 2;
            } else {
                // 通栏标题或页眉页脚
                line.column = if line.rect.y < 0.2 { 0 } else { 3 };
            }
        }
        builtLines.sort_by(|a, b| {
            a.0.column
                .cmp(&b.0.column)
                .then_with(|| a.0.rect.y.total_cmp(&b.0.rect.y))
                .then_with(|| a.0.rect.x.total_cmp(&b.0.rect.x))
        });
    } else {
        builtLines.sort_by(|a, b| {
            a.0.rect
                .y
                .total_cmp(&b.0.rect.y)
                .then_with(|| a.0.rect.x.total_cmp(&b.0.rect.x))
        });
    }

    let lines: Vec<PdfTextLine> = builtLines.into_iter().map(|(l, _, _)| l).collect();
    let plainText = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    PdfTextLayer {
        page,
        widthPt,
        heightPt,
        suspectedScan,
        plainText,
        lines,
        links,
    }
}

fn buildSingleLine(
    glyphs: Vec<RawGlyphSample>,
    widthPt: f32,
    heightPt: f32,
) -> Option<(PdfTextLine, f32, f32)> {
    if glyphs.is_empty() {
        return None;
    }
    let mut lineText = String::new();
    let mut words: Vec<PdfTextWord> = Vec::new();
    let mut curWordText = String::new();
    let mut curWordRect: Option<NormalizedRect> = None;
    let mut curWordStart = 0usize;
    let mut lineRect: Option<NormalizedRect> = None;
    let mut prevRightPt: Option<f32> = None;
    let mut prevCharWasCjk = false;

    for g in glyphs {
        let gRect = NormalizedRect {
            x: (g.x / widthPt).clamp(0.0, 1.0),
            y: (g.y / heightPt).clamp(0.0, 1.0),
            w: (g.w / widthPt).clamp(0.0, 1.0),
            h: (g.h / heightPt).clamp(0.0, 1.0),
        };
        lineRect = Some(match lineRect {
            Some(acc) => acc.union(gRect),
            None => gRect,
        });

        let spaceGapThreshold = (g.h * 0.22).max(1.5);
        let isGapSpace = prevRightPt.is_some_and(|pr| (g.x - pr) > spaceGapThreshold);
        let isWhitespaceText = !g.text.is_empty() && g.text.chars().all(char::is_whitespace);
        let isCjk = g.text.chars().any(isCjkChar);

        if isWhitespaceText || (isGapSpace && !(prevCharWasCjk && isCjk && (g.x - prevRightPt.unwrap_or(0.0)) < g.h * 0.6)) {
            if !curWordText.is_empty()
                && let Some(wRect) = curWordRect.take()
            {
                let charEnd = lineText.len();
                words.push(PdfTextWord {
                    text: std::mem::take(&mut curWordText),
                    rect: wRect,
                    charStart: curWordStart,
                    charEnd,
                });
            }
            if !lineText.is_empty() && !lineText.ends_with(' ') {
                lineText.push(' ');
            }
        }

        if !isWhitespaceText {
            if curWordText.is_empty() {
                curWordStart = lineText.len();
            }
            let emitted = if g.unknown { "\u{FFFD}" } else { g.text.as_str() };
            lineText.push_str(emitted);
            curWordText.push_str(emitted);
            curWordRect = Some(match curWordRect {
                Some(acc) => acc.union(gRect),
                None => gRect,
            });
        }

        prevRightPt = Some(g.x + g.w);
        prevCharWasCjk = isCjk;
    }

    if !curWordText.is_empty()
        && let Some(wRect) = curWordRect.take()
    {
        let charEnd = lineText.len();
        words.push(PdfTextWord {
            text: curWordText,
            rect: wRect,
            charStart: curWordStart,
            charEnd,
        });
    }

    let trimmed = lineText.trim().to_owned();
    if trimmed.is_empty() {
        return None;
    }
    let rect = lineRect?;
    let minX = rect.x;
    let maxX = rect.x + rect.w;
    Some((
        PdfTextLine {
            text: trimmed,
            rect,
            column: 0,
            words,
        },
        minX,
        maxX,
    ))
}

fn isCjkChar(ch: char) -> bool {
    let cp = ch as u32;
    (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3000..=0x30FF).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
}

/// 编译 PDF 搜索正则并校验查询长度上限。
pub fn compilePdfSearchRegex(opts: &PdfSearchOptions) -> Result<Option<(String, regex::Regex, usize)>, DocError> {
    let query = opts.query.trim();
    if query.is_empty() {
        return Ok(None);
    }
    if query.len() > 512 {
        return Err(DocError::bad("搜索关键词过长"));
    }
    let pattern = if opts.regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!opts.caseSensitive)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|_| DocError::bad("搜索正则表达式无效"))?;
    let maxHits = opts.maxHits.clamp(1, 500);
    Ok(Some((query.to_owned(), re, maxHits)))
}

/// 逐页流式检索单个 `PdfTextLayer`，命中追加至 `hits`；达到 `maxHits` 上限时返回 `true` 通知调用方提前终止。
pub fn searchSingleTextLayer(
    layer: &PdfTextLayer,
    re: &regex::Regex,
    maxHits: usize,
    hits: &mut Vec<PdfSearchHit>,
) -> bool {
    for (lineIdx, line) in layer.lines.iter().enumerate() {
        for m in re.find_iter(&line.text) {
            if hits.len() >= maxHits {
                return true;
            }
            let rects = highlightRectsForMatch(line, m.start(), m.end());
            let snippet = buildSnippet(&line.text, m.start(), m.end());
            hits.push(PdfSearchHit {
                page: layer.page,
                lineIndex: lineIdx,
                snippet,
                rects,
            });
        }
    }
    false
}

/// 在多页文本层中执行全文或正则搜索，返回命中页码、上下文片段与归一化高亮矩形。
pub fn searchTextLayers(
    layers: &[PdfTextLayer],
    opts: &PdfSearchOptions,
) -> Result<PdfSearchResult, DocError> {
    let Some((query, re, maxHits)) = compilePdfSearchRegex(opts)? else {
        return Ok(PdfSearchResult::default());
    };
    let mut hits = Vec::new();
    let mut truncated = false;
    for layer in layers {
        if searchSingleTextLayer(layer, &re, maxHits, &mut hits) {
            truncated = true;
            break;
        }
    }

    Ok(PdfSearchResult {
        query,
        totalHits: hits.len(),
        truncated,
        hits,
    })
}

fn highlightRectsForMatch(line: &PdfTextLine, start: usize, end: usize) -> Vec<NormalizedRect> {
    let matchedWords: Vec<NormalizedRect> = line
        .words
        .iter()
        .filter(|w| w.charEnd > start && w.charStart < end)
        .map(|w| w.rect)
        .collect();
    if !matchedWords.is_empty() {
        let merged = matchedWords
            .into_iter()
            .reduce(NormalizedRect::union)
            .unwrap_or(line.rect);
        return vec![merged];
    }
    // 按字符比例估算行内高亮区间
    let totalChars = line.text.chars().count().max(1) as f32;
    let startChars = line.text[..start.min(line.text.len())].chars().count() as f32;
    let endChars = line.text[..end.min(line.text.len())].chars().count() as f32;
    let frac0 = (startChars / totalChars).clamp(0.0, 1.0);
    let frac1 = (endChars / totalChars).clamp(frac0, 1.0);
    vec![NormalizedRect {
        x: (line.rect.x + line.rect.w * frac0).clamp(0.0, 1.0),
        y: line.rect.y,
        w: (line.rect.w * (frac1 - frac0)).clamp(0.004, 1.0),
        h: line.rect.h,
    }]
}

fn buildSnippet(line: &str, start: usize, end: usize) -> String {
    let mut s = start.saturating_sub(24);
    while s > 0 && !line.is_char_boundary(s) {
        s -= 1;
    }
    let mut e = (end + 36).min(line.len());
    while e < line.len() && !line.is_char_boundary(e) {
        e += 1;
    }
    let prefix = if s > 0 { "…" } else { "" };
    let suffix = if e < line.len() { "…" } else { "" };
    format!("{prefix}{}{suffix}", &line[s..e])
}
