//! 双向文本重排（UAX #9）、断行（UAX #14）以及中文避头尾与标点挤压排版。

use crate::text::{
    fontProvider::{FontDataRef, FontDescriptor, FontProvider},
    shaper::{ShapedRun, Shaper},
};
#[cfg(target_os = "linux")]
use crate::text::fontProvider::{fontSupportsAllChars, fontSupportsChar, shouldVerifySampleChar};
use unicode_bidi::{BidiInfo, Level};
use unicode_linebreak::{BreakOpportunity, linebreaks};

/// 段落或文本串的书写方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextDirection {
    #[default]
    Ltr,
    Rtl,
}

/// 段落断行选项。
#[derive(Debug, Clone)]
pub struct LineBreakOptions {
    pub maxWidth: f32,
    pub fontSize: f32,
    pub lineHeight: f32,
    pub baseDirection: Option<TextDirection>,
    pub enableKinsoku: bool,
    pub enablePunctuationCompression: bool,
}

impl Default for LineBreakOptions {
    fn default() -> Self {
        Self {
            maxWidth: 480.0,
            fontSize: 12.0,
            lineHeight: 16.8,
            baseDirection: None,
            enableKinsoku: true,
            enablePunctuationCompression: true,
        }
    }
}

/// 行内视觉顺序的一段整形字形串。
#[derive(Debug, Clone)]
pub struct LayoutRun {
    pub textRange: std::ops::Range<usize>,
    pub xOffset: f32,
    pub shaped: ShapedRun,
}

/// 排版后的单行结果。
#[derive(Debug, Clone)]
pub struct LayoutLine {
    pub byteRange: std::ops::Range<usize>,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub height: f32,
    pub runs: Vec<LayoutRun>,
}

/// 中文避头标点（不允许出现在行首）。
pub fn isKinsokuLineStartForbidden(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。'
            | '、'
            | '；'
            | '：'
            | '？'
            | '！'
            | '》'
            | '」'
            | '』'
            | '】'
            | '）'
            | '〕'
            | '〉'
            | '”'
            | '’'
            | '…'
            | '—'
            | '～'
            | '·'
            | ','
            | '.'
            | ';'
            | ':'
            | '?'
            | '!'
            | ')'
            | ']'
            | '}'
    )
}

/// 中文避尾标点（不允许出现在行尾）。
pub fn isKinsokuLineEndForbidden(ch: char) -> bool {
    matches!(
        ch,
        '《' | '「' | '『' | '【' | '（' | '〔' | '〈' | '“' | '‘' | '(' | '[' | '{'
    )
}

fn isCjkClosingPunct(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。' | '、' | '；' | '：' | '？' | '！' | '》' | '」' | '』' | '】' | '）' | '〕' | '〉' | '”' | '’'
    )
}

fn isCjkOpeningPunct(ch: char) -> bool {
    matches!(ch, '《' | '「' | '『' | '【' | '（' | '〔' | '〈' | '“' | '‘')
}

/// 按 UAX #14 + 中文避头尾 + UAX #9 双向视觉重排 + 标点挤压，对单段文本完成断行与整形。
pub fn layoutParagraph(
    text: &str,
    fontDesc: &FontDescriptor,
    fonts: &dyn FontProvider,
    shaper: &dyn Shaper,
    opts: &LineBreakOptions,
) -> Vec<LayoutLine> {
    if text.is_empty() {
        return Vec::new();
    }

    let maxWidth = opts.maxWidth.max(opts.fontSize.max(1.0));
    let baseLevel = opts.baseDirection.map(|d| match d {
        TextDirection::Ltr => Level::ltr(),
        TextDirection::Rtl => Level::rtl(),
    });
    let bidiInfo = BidiInfo::new(text, baseLevel);
    let defaultFont = resolveFontForText(text, fontDesc, fonts);

    let Some(baseFont) = defaultFont else {
        return Vec::new();
    };

    // 1. 收集 UAX #14 候选断点，并按避头尾规则过滤不允许的软断点
    let mut opportunities: Vec<(usize, bool)> = Vec::new();
    for (bytePos, kind) in linebreaks(text) {
        let mandatory = matches!(kind, BreakOpportunity::Mandatory);
        if !mandatory && opts.enableKinsoku && violatesKinsoku(text, bytePos) {
            continue;
        }
        opportunities.push((bytePos, mandatory));
    }
    if opportunities.last().map(|(p, _)| *p) != Some(text.len()) {
        opportunities.push((text.len(), true));
    }

    // 2. 贪心行切分（利用整形宽度精确测量）
    let mut lineRanges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut lineStart = 0usize;
    let mut lastGoodBreak = 0usize;

    for &(breakPos, mandatory) in &opportunities {
        if breakPos <= lineStart {
            continue;
        }
        let candidate = trimTrailingLineBreak(&text[lineStart..breakPos]);
        let measured = measureSegmentWidth(candidate, &baseFont, shaper, opts);

        if measured <= maxWidth || lastGoodBreak <= lineStart {
            lastGoodBreak = breakPos;
            if mandatory {
                lineRanges.push(lineStart..breakPos);
                lineStart = breakPos;
                lastGoodBreak = breakPos;
            }
        } else {
            lineRanges.push(lineStart..lastGoodBreak);
            lineStart = lastGoodBreak;
            // 若当前块自身就超过一行宽度，至少按断点推进，避免死循环
            let retryText = trimTrailingLineBreak(&text[lineStart..breakPos]);
            let retryWidth = measureSegmentWidth(retryText, &baseFont, shaper, opts);
            if mandatory || retryWidth > maxWidth {
                lineRanges.push(lineStart..breakPos);
                lineStart = breakPos;
                lastGoodBreak = breakPos;
            } else {
                lastGoodBreak = breakPos;
            }
        }
    }
    if lineStart < text.len() {
        lineRanges.push(lineStart..text.len());
    }

    // 3. 对每一行执行 UAX #9 视觉重排、整形与中文标点挤压
    let mut lines = Vec::with_capacity(lineRanges.len());
    for range in lineRanges {
        let lineText = trimTrailingLineBreak(&text[range.clone()]);
        let trimmedEnd = range.start + lineText.len();
        let trimmedRange = range.start..trimmedEnd;
        let line = shapeVisualLine(
            text,
            &trimmedRange,
            &bidiInfo,
            fontDesc,
            &baseFont,
            fonts,
            shaper,
            opts,
        );
        lines.push(line);
    }

    lines
}

fn violatesKinsoku(text: &str, breakPos: usize) -> bool {
    let prevChar = text[..breakPos].chars().next_back();
    let nextChar = text[breakPos..].chars().next();
    if let Some(n) = nextChar
        && isKinsokuLineStartForbidden(n)
    {
        return true;
    }
    if let Some(p) = prevChar
        && isKinsokuLineEndForbidden(p)
    {
        return true;
    }
    false
}

fn trimTrailingLineBreak(s: &str) -> &str {
    s.trim_end_matches(['\r', '\n'])
}

fn measureSegmentWidth(
    segment: &str,
    font: &FontDataRef,
    shaper: &dyn Shaper,
    opts: &LineBreakOptions,
) -> f32 {
    if segment.is_empty() {
        return 0.0;
    }
    let mut shaped = shaper.shapeRun(segment, font, opts.fontSize, TextDirection::Ltr);
    if opts.enablePunctuationCompression {
        applyCjkPunctuationCompression(segment, &mut shaped, opts.fontSize);
    }
    shaped.totalAdvance
}

#[allow(clippy::too_many_arguments)]
fn shapeVisualLine(
    fullText: &str,
    lineRange: &std::ops::Range<usize>,
    bidiInfo: &BidiInfo<'_>,
    fontDesc: &FontDescriptor,
    defaultFont: &FontDataRef,
    fonts: &dyn FontProvider,
    shaper: &dyn Shaper,
    opts: &LineBreakOptions,
) -> LayoutLine {
    if lineRange.is_empty() {
        let dummy = shaper.shapeRun("", defaultFont, opts.fontSize, TextDirection::Ltr);
        return LayoutLine {
            byteRange: lineRange.clone(),
            width: 0.0,
            ascent: dummy.metrics.ascent,
            descent: dummy.metrics.descent,
            height: opts.lineHeight.max(dummy.metrics.ascent - dummy.metrics.descent),
            runs: Vec::new(),
        };
    }

    // 找到覆盖该行的段落并按 UAX #9 视觉顺序切分
    let visualRuns: Vec<(std::ops::Range<usize>, TextDirection)> = bidiInfo
        .paragraphs
        .iter()
        .find(|p| p.range.start <= lineRange.start && lineRange.end <= p.range.end)
        .map(|para| {
            let (levels, runs) = bidiInfo.visual_runs(para, lineRange.clone());
            runs.into_iter()
                .map(|r| {
                    let dir = if levels.get(r.start).is_some_and(|l| l.is_rtl()) {
                        TextDirection::Rtl
                    } else {
                        TextDirection::Ltr
                    };
                    (r, dir)
                })
                .collect()
        })
        .unwrap_or_else(|| vec![(lineRange.clone(), TextDirection::Ltr)]);

    let mut runs = Vec::with_capacity(visualRuns.len());
    let mut cursorX = 0.0f32;
    let mut maxAscent = 0.0f32;
    let mut minDescent = 0.0f32;

    for (runRange, dir) in visualRuns {
        let slice = &fullText[runRange.clone()];
        let runFont =
            resolveFontForText(slice, fontDesc, fonts).unwrap_or_else(|| defaultFont.clone());
        #[cfg(target_os = "linux")]
        if !fontSupportsAllChars(&runFont, slice) {
            let mut subRuns = splitRunByFontCoverage(slice, fontDesc, &runFont, fonts);
            if dir == TextDirection::Rtl {
                subRuns.reverse();
            }
            for (localRange, segFont) in subRuns {
                let segSlice = &slice[localRange.clone()];
                let mut shaped = shaper.shapeRun(segSlice, &segFont, opts.fontSize, dir);
                if opts.enablePunctuationCompression {
                    applyCjkPunctuationCompression(segSlice, &mut shaped, opts.fontSize);
                }
                maxAscent = maxAscent.max(shaped.metrics.ascent);
                minDescent = minDescent.min(shaped.metrics.descent);
                let width = shaped.totalAdvance;
                runs.push(LayoutRun {
                    textRange: (runRange.start + localRange.start)..(runRange.start + localRange.end),
                    xOffset: cursorX,
                    shaped,
                });
                cursorX += width;
            }
            continue;
        }
        let mut shaped = shaper.shapeRun(slice, &runFont, opts.fontSize, dir);
        if opts.enablePunctuationCompression {
            applyCjkPunctuationCompression(slice, &mut shaped, opts.fontSize);
        }
        maxAscent = maxAscent.max(shaped.metrics.ascent);
        minDescent = minDescent.min(shaped.metrics.descent);
        let width = shaped.totalAdvance;
        runs.push(LayoutRun {
            textRange: runRange,
            xOffset: cursorX,
            shaped,
        });
        cursorX += width;
    }

    let naturalHeight = maxAscent - minDescent;
    LayoutLine {
        byteRange: lineRange.clone(),
        width: cursorX,
        ascent: maxAscent,
        descent: minDescent,
        height: opts.lineHeight.max(naturalHeight),
        runs,
    }
}

/// 当同一视觉段内存在主字体缺失字形的字符时，按字形覆盖将文本拆分为连续子段并分别匹配回退字体，避免混排豆腐块。
#[cfg(target_os = "linux")]
fn splitRunByFontCoverage(
    slice: &str,
    fontDesc: &FontDescriptor,
    primaryFont: &FontDataRef,
    fonts: &dyn FontProvider,
) -> Vec<(std::ops::Range<usize>, FontDataRef)> {
    let mut segments: Vec<(std::ops::Range<usize>, FontDataRef)> = Vec::new();
    let mut active: Option<(usize, usize, FontDataRef)> = None;

    for (charStart, ch) in slice.char_indices() {
        let charEnd = charStart + ch.len_utf8();
        if !shouldVerifySampleChar(ch) {
            if let Some((_, end, _)) = active.as_mut() {
                *end = charEnd;
            } else {
                active = Some((charStart, charEnd, primaryFont.clone()));
            }
            continue;
        }

        let chosenFont = if fontSupportsChar(primaryFont, ch) {
            primaryFont.clone()
        } else if let Some((_, _, curFont)) = active.as_ref()
            && curFont.fontId != primaryFont.fontId
            && fontSupportsChar(curFont, ch)
        {
            curFont.clone()
        } else {
            let mut perCharDesc = fontDesc.clone();
            perCharDesc.sampleChar = Some(ch);
            fonts
                .resolveFont(&perCharDesc)
                .unwrap_or_else(|| primaryFont.clone())
        };

        if let Some((start, end, curFont)) = active.take() {
            if curFont.fontId == chosenFont.fontId {
                active = Some((start, charEnd, curFont));
            } else {
                segments.push((start..end, curFont));
                active = Some((charStart, charEnd, chosenFont));
            }
        } else {
            active = Some((charStart, charEnd, chosenFont));
        }
    }

    if let Some((start, end, font)) = active {
        segments.push((start..end, font));
    }
    segments
}

/// 相邻全角中文标点挤压（如 `》，`、`）。`、`（《` 收紧约 0.45em）。
fn applyCjkPunctuationCompression(text: &str, shaped: &mut ShapedRun, fontSize: f32) {
    if shaped.glyphs.len() < 2 {
        return;
    }
    let squeeze = fontSize * 0.45;
    let mut reduced = 0.0f32;
    for idx in 0..(shaped.glyphs.len() - 1) {
        let c1 = charAtCluster(text, shaped.glyphs[idx].cluster);
        let c2 = charAtCluster(text, shaped.glyphs[idx + 1].cluster);
        if let (Some(a), Some(b)) = (c1, c2) {
            let pairCompress = (isCjkClosingPunct(a) && (isCjkClosingPunct(b) || isCjkOpeningPunct(b)))
                || (isCjkOpeningPunct(a) && isCjkOpeningPunct(b));
            if pairCompress && shaped.glyphs[idx].xAdvance > squeeze * 1.2 {
                shaped.glyphs[idx].xAdvance -= squeeze;
                reduced += squeeze;
            }
        }
    }
    shaped.totalAdvance = (shaped.totalAdvance - reduced).max(0.0);
}

fn charAtCluster(text: &str, cluster: u32) -> Option<char> {
    text.get((cluster as usize)..)?.chars().next()
}

/// 判断字符是否为强非拉丁文字（CJK / 假名 / 韩文 / 希腊 / 西里尔 / 阿拉伯 / 希伯来 / 天城文 / 泰文等），
/// 排除通用标点（如 `•`、`—`、`“`）与拉丁扩展字母，避免符号/拉丁字符抢占中文字体探测。
pub fn isStrongNonLatinChar(ch: char) -> bool {
    #[cfg(target_os = "linux")]
    if ch.is_whitespace() || ch.is_control() {
        return false;
    }
    let cp = ch as u32;
    matches!(
        cp,
        0x2E80..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF01..=0xFFEF
            | 0x20000..=0x3FFFF
    ) || (cp >= 0x0370 && !(0x1E00..=0x1EFF).contains(&cp) && ch.is_alphabetic())
}

/// 文本是否包含强非拉丁脚本字符（如中文/日文/韩文/阿拉伯文等）。
pub fn hasStrongNonLatinScript(text: &str) -> bool {
    text.chars().any(isStrongNonLatinChar)
}

/// 为整段文本挑选最具代表性的字体探测样例字符：
/// 强非拉丁文字（汉字/假名/韩文/阿拉伯文等）> 非 ASCII 字母 > 其他非 ASCII 符号 > 首个非空白字符。
pub fn pickFontSampleChar(text: &str) -> Option<char> {
    #[cfg(target_os = "linux")]
    {
        text.chars()
            .find(|c| isStrongNonLatinChar(*c))
            .or_else(|| text.chars().find(|c| !c.is_ascii() && c.is_alphabetic()))
            .or_else(|| {
                text.chars()
                    .find(|c| !c.is_ascii() && !c.is_whitespace() && !c.is_control())
            })
            .or_else(|| {
                text.chars()
                    .find(|c| !c.is_whitespace() && !c.is_control())
            })
    }
    #[cfg(not(target_os = "linux"))]
    {
        text.chars()
            .find(|c| isStrongNonLatinChar(*c))
            .or_else(|| text.chars().find(|c| !c.is_ascii() && c.is_alphabetic()))
            .or_else(|| text.chars().find(|c| !c.is_ascii()))
            .or_else(|| text.chars().find(|c| !c.is_ascii_whitespace()))
    }
}

fn resolveFontForText(
    text: &str,
    base: &FontDescriptor,
    fonts: &dyn FontProvider,
) -> Option<FontDataRef> {
    let sample = pickFontSampleChar(text)
        .filter(|c| isStrongNonLatinChar(*c))
        .or_else(|| base.sampleChar.filter(|c| isStrongNonLatinChar(*c)))
        .or_else(|| pickFontSampleChar(text))
        .or(base.sampleChar);
    let mut desc = base.clone();
    desc.sampleChar = sample;
    fonts.resolveFont(&desc)
}
