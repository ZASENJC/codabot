//! PPT 模板化生成器（`CDT-D7`、`docs/codaDocsPptDesign.md` §2.4）。
//!
//! 职责：
//! - 内置 4 套配色方案（浅色「纸墨」`paperInk`、深色「曜石」`obsidian`、商务蓝 `businessBlue`、科研青 `scienceTeal`）；
//! - 内置 8 种 16:9 版式骨架（`cover` 封面、`toc` 目录、`section` 章节页、`bullets` 单栏要点、
//!   `twoColumn` 双栏对比、`imageLeftTextRight` 左图右文、`table` 数据表格、`summary` 总结页）；
//! - 支持 Markdown 大纲或结构化 JSON 输入；使用 `codaDocs::text` 实测文本排版高度，超框时先缩字，
//!   缩至最小可读字号仍超框则自动拆出续页（`（续）`），并返回 `PptGenerationSummary` 布局摘要；
//! - 生成标准 100% 合规 ECMA-376 `.pptx` 归档，可被 PowerPoint / Keynote / WPS 与本引擎直接打开编辑。

use crate::{
    error::DocError,
    ooxml::xmlPatch::{escapeXmlAttr, escapeXmlText},
    ppt::{
        compat::LegacyPresentation,
        ir::{defaultSlideHeightEmu, defaultSlideWidthEmu},
        pptxPatcher::{
            buildMinimalNotesXml, detectSafeImageMagic, notesSlideContentType, slideContentType,
        },
        pptxRender::measureTextBlockHeightPt,
    },
    text::{HarfRustShaper, SystemFontProvider},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as base64Std};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// 4 套内置演示文稿配色方案。
#[derive(Debug, Clone, Copy)]
struct BuiltinTheme {
    id: &'static str,
    name: &'static str,
    bgHex: &'static str,
    surfaceHex: &'static str,
    titleHex: &'static str,
    bodyHex: &'static str,
    mutedHex: &'static str,
    accentHex: &'static str,
    accent2Hex: &'static str,
    accentTextHex: &'static str,
    borderHex: &'static str,
    darkMode: bool,
}

const builtinThemes: &[BuiltinTheme] = &[
    BuiltinTheme {
        id: "paperInk",
        name: "纸墨",
        bgHex: "F8FAFC",
        surfaceHex: "FFFFFF",
        titleHex: "14171D",
        bodyHex: "334155",
        mutedHex: "64748B",
        accentHex: "2F8ADC",
        accent2Hex: "14171D",
        accentTextHex: "FFFFFF",
        borderHex: "E2E8F0",
        darkMode: false,
    },
    BuiltinTheme {
        id: "obsidian",
        name: "曜石",
        bgHex: "0D0E11",
        surfaceHex: "17181C",
        titleHex: "F1F5F9",
        bodyHex: "CBD5E1",
        mutedHex: "94A3B8",
        accentHex: "86C5FA",
        accent2Hex: "38BDF8",
        accentTextHex: "0B233B",
        borderHex: "2A2D35",
        darkMode: true,
    },
    BuiltinTheme {
        id: "businessBlue",
        name: "商务蓝",
        bgHex: "FFFFFF",
        surfaceHex: "F0F6FF",
        titleHex: "0F294D",
        bodyHex: "2C3E50",
        mutedHex: "5D728A",
        accentHex: "1D4ED8",
        accent2Hex: "2563EB",
        accentTextHex: "FFFFFF",
        borderHex: "CBD5E1",
        darkMode: false,
    },
    BuiltinTheme {
        id: "scienceTeal",
        name: "科研青",
        bgHex: "F6FAFA",
        surfaceHex: "FFFFFF",
        titleHex: "0F2F33",
        bodyHex: "24474C",
        mutedHex: "557A80",
        accentHex: "0D9488",
        accent2Hex: "0F766E",
        accentTextHex: "FFFFFF",
        borderHex: "CCE4E2",
        darkMode: false,
    },
];

fn resolveTheme(name: Option<&str>) -> &'static BuiltinTheme {
    let key = name.map(str::trim).unwrap_or("paperInk").to_ascii_lowercase();
    match key.as_str() {
        "obsidian" | "dark" | "曜石" | "深色" => &builtinThemes[1],
        "businessblue" | "business" | "blue" | "商务蓝" => &builtinThemes[2],
        "scienceteal" | "science" | "teal" | "科研青" => &builtinThemes[3],
        _ => &builtinThemes[0],
    }
}

/// 结构化创建单张幻灯片的输入规格。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSlideSpec {
    /// 版式类型：`cover` | `toc` | `section` | `bullets` | `twoColumn` | `imageLeftTextRight` | `table` | `summary`
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub bullets: Vec<String>,
    #[serde(default)]
    pub leftTitle: Option<String>,
    #[serde(default)]
    pub leftBullets: Vec<String>,
    #[serde(default)]
    pub rightTitle: Option<String>,
    #[serde(default)]
    pub rightBullets: Vec<String>,
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
    #[serde(default)]
    pub imageBase64: Option<String>,
    #[serde(default)]
    pub imageCaption: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

/// 结构化创建整份演示文稿的输入规格。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePresentationSpec {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub slides: Vec<CreateSlideSpec>,
}

/// 生成完成后返回给调用方 / Agent 的排版摘要（`CDT-D7`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptGenerationSummary {
    pub slideCount: usize,
    pub theme: String,
    pub shrunkSlides: Vec<usize>,
    pub splitSlides: Vec<usize>,
    pub notesCount: usize,
}

/// 将 Markdown 大纲解析为结构化 `CreatePresentationSpec`。
///
/// 约定：
/// - `# 标题` 作为封面标题，紧随的普通文本或引用作为副标题；
/// - `## 页标题` 或 `---` 开启新一页；
/// - 含 Markdown 表格自动选用 `table` 版式；
/// - 含两个 `###` 小节自动选用 `twoColumn` 双栏对比版式；
/// - 含 `> Notes:` / `> 备注:` 的引用行进入演讲者备注。
pub fn parseMarkdownToPresentationSpec(
    markdown: &str,
    titleOverride: Option<&str>,
    theme: Option<&str>,
) -> CreatePresentationSpec {
    let mut docTitle = titleOverride
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut docSubtitle: Option<String> = None;
    let mut slides: Vec<CreateSlideSpec> = Vec::new();

    #[derive(Default)]
    struct Draft {
        title: String,
        subtitle: Option<String>,
        bullets: Vec<String>,
        subSections: Vec<(String, Vec<String>)>,
        tableLines: Vec<String>,
        notes: Vec<String>,
    }

    let mut current: Option<Draft> = None;
    let mut seenFirstSlide = false;

    let flushDraft = |draft: Draft, out: &mut Vec<CreateSlideSpec>| {
        if draft.title.is_empty()
            && draft.bullets.is_empty()
            && draft.subSections.is_empty()
            && draft.tableLines.is_empty()
        {
            return;
        }
        let notes = if draft.notes.is_empty() {
            None
        } else {
            Some(draft.notes.join("\n"))
        };

        // 解析表格
        let (headers, rows) = parseMarkdownTableLines(&draft.tableLines);
        if !headers.is_empty() || !rows.is_empty() {
            out.push(CreateSlideSpec {
                layout: Some("table".to_owned()),
                title: draft.title,
                headers,
                rows,
                notes,
                ..Default::default()
            });
            return;
        }

        // 双栏对比
        if draft.subSections.len() >= 2 {
            let (lt, lb) = draft.subSections[0].clone();
            let (rt, rb) = draft.subSections[1].clone();
            out.push(CreateSlideSpec {
                layout: Some("twoColumn".to_owned()),
                title: draft.title,
                leftTitle: Some(lt),
                leftBullets: lb,
                rightTitle: Some(rt),
                rightBullets: rb,
                notes,
                ..Default::default()
            });
            return;
        }

        let mut allBullets = draft.bullets;
        for (st, sb) in draft.subSections {
            if !st.is_empty() {
                allBullets.push(st);
            }
            allBullets.extend(sb);
        }

        let lowerTitle = draft.title.to_ascii_lowercase();
        let layout = if allBullets.is_empty() && draft.subtitle.is_some() {
            "section"
        } else if lowerTitle.contains("目录")
            || lowerTitle.contains("agenda")
            || lowerTitle.contains("contents")
        {
            "toc"
        } else if lowerTitle.contains("总结")
            || lowerTitle.contains("结论")
            || lowerTitle.contains("summary")
            || lowerTitle.contains("takeaway")
        {
            "summary"
        } else if allBullets.is_empty() {
            "section"
        } else {
            "bullets"
        };

        out.push(CreateSlideSpec {
            layout: Some(layout.to_owned()),
            title: draft.title,
            subtitle: draft.subtitle,
            bullets: allBullets,
            notes,
            ..Default::default()
        });
    };

    for rawLine in markdown.replace("\r\n", "\n").lines() {
        let trimmed = rawLine.trim();
        if trimmed == "---" || trimmed == "***" {
            if let Some(d) = current.take() {
                flushDraft(d, &mut slides);
            }
            seenFirstSlide = true;
            continue;
        }

        if let Some(h1) = trimmed.strip_prefix("# ") {
            let t = h1.trim().to_owned();
            if !seenFirstSlide && docTitle.is_none() {
                docTitle = Some(t);
            } else {
                if let Some(d) = current.take() {
                    flushDraft(d, &mut slides);
                }
                seenFirstSlide = true;
                current = Some(Draft {
                    title: t,
                    ..Default::default()
                });
            }
            continue;
        }

        if let Some(h2) = trimmed.strip_prefix("## ") {
            if let Some(d) = current.take() {
                flushDraft(d, &mut slides);
            }
            seenFirstSlide = true;
            current = Some(Draft {
                title: h2.trim().to_owned(),
                ..Default::default()
            });
            continue;
        }

        if let Some(h3) = trimmed.strip_prefix("### ") {
            seenFirstSlide = true;
            let d = current.get_or_insert_with(Draft::default);
            d.subSections.push((h3.trim().to_owned(), Vec::new()));
            continue;
        }

        if trimmed.is_empty() {
            continue;
        }

        // 演讲者备注（> Notes: ... / > 备注: ...）
        if let Some(quoted) = trimmed.strip_prefix('>') {
            let q = quoted.trim();
            if let Some(noteBody) = q
                .strip_prefix("Notes:")
                .or_else(|| q.strip_prefix("notes:"))
                .or_else(|| q.strip_prefix("备注："))
                .or_else(|| q.strip_prefix("备注:"))
            {
                let d = current.get_or_insert_with(Draft::default);
                d.notes.push(noteBody.trim().to_owned());
                continue;
            }
            if !seenFirstSlide && docSubtitle.is_none() {
                docSubtitle = Some(q.to_owned());
                continue;
            }
        }

        // 表格行
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            seenFirstSlide = true;
            let d = current.get_or_insert_with(Draft::default);
            d.tableLines.push(trimmed.to_owned());
            continue;
        }

        // 项目符号或普通段落
        let cleanText = stripListPrefix(trimmed);
        if !seenFirstSlide && current.is_none() {
            if docSubtitle.is_none() {
                docSubtitle = Some(cleanText.to_owned());
            } else {
                seenFirstSlide = true;
                let d = current.get_or_insert_with(|| Draft {
                    title: docTitle.clone().unwrap_or_else(|| "概览".to_owned()),
                    ..Default::default()
                });
                d.bullets.push(cleanText.to_owned());
            }
        } else {
            let d = current.get_or_insert_with(Draft::default);
            if let Some((_, lastSub)) = d.subSections.last_mut() {
                lastSub.push(cleanText.to_owned());
            } else {
                d.bullets.push(cleanText.to_owned());
            }
        }
    }

    if let Some(d) = current.take() {
        flushDraft(d, &mut slides);
    }

    // 自动插入封面页（若首张不是 cover 且有标题）
    if let Some(ref t) = docTitle {
        let firstIsCover = slides
            .first()
            .and_then(|s| s.layout.as_deref())
            .is_some_and(|l| l == "cover");
        if !firstIsCover {
            slides.insert(
                0,
                CreateSlideSpec {
                    layout: Some("cover".to_owned()),
                    title: t.clone(),
                    subtitle: docSubtitle.clone(),
                    ..Default::default()
                },
            );
        }
    }

    if slides.is_empty() {
        slides.push(CreateSlideSpec {
            layout: Some("cover".to_owned()),
            title: docTitle
                .clone()
                .unwrap_or_else(|| "未命名演示文稿".to_owned()),
            subtitle: docSubtitle.clone(),
            ..Default::default()
        });
    }

    CreatePresentationSpec {
        title: docTitle,
        subtitle: docSubtitle,
        author: Some("Coda Docs".to_owned()),
        theme: theme.map(str::to_owned),
        slides,
    }
}

fn stripListPrefix(line: &str) -> &str {
    let s = line.trim();
    if let Some(r) = s
        .strip_prefix("- ")
        .or_else(|| s.strip_prefix("* "))
        .or_else(|| s.strip_prefix("• "))
    {
        return r.trim();
    }
    if let Some((numPart, rest)) = s.split_once(". ")
        && !numPart.is_empty()
        && numPart.bytes().all(|b| b.is_ascii_digit())
    {
        return rest.trim();
    }
    s
}

fn parseMarkdownTableLines(lines: &[String]) -> (Vec<String>, Vec<Vec<String>>) {
    let mut parsed: Vec<Vec<String>> = Vec::new();
    for line in lines {
        let inner = line.trim().trim_matches('|');
        let cells: Vec<String> = inner.split('|').map(|c| c.trim().to_owned()).collect();
        if cells.is_empty() {
            continue;
        }
        // 跳过分隔线（| --- | --- |）
        let isSep = cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')));
        if isSep {
            continue;
        }
        parsed.push(cells);
    }
    if parsed.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let headers = parsed.remove(0);
    (headers, parsed)
}

/// 将旧版 `.ppt`/`.pps`/`.pot`/`.odp` 只读大纲升级为可编辑原生 `.pptx`。
pub fn upgradeLegacyPresentationToPptx(
    legacy: &LegacyPresentation,
    theme: Option<&str>,
) -> Result<(Vec<u8>, PptGenerationSummary), DocError> {
    let mut slides = Vec::with_capacity(legacy.slides.len());
    for (idx, item) in legacy.slides.iter().enumerate() {
        let layout = if idx == 0 && item.bodyLines.len() <= 2 {
            "cover"
        } else {
            "bullets"
        };
        slides.push(CreateSlideSpec {
            layout: Some(layout.to_owned()),
            title: item.title.clone(),
            subtitle: if layout == "cover" && !item.bodyLines.is_empty() {
                Some(item.bodyLines.join(" · "))
            } else {
                None
            },
            bullets: if layout == "cover" {
                Vec::new()
            } else {
                item.bodyLines.clone()
            },
            notes: if item.notesText.trim().is_empty() {
                None
            } else {
                Some(item.notesText.clone())
            },
            ..Default::default()
        });
    }
    let title = legacy.slides.first().map(|s| s.title.clone());
    buildPptxFromSpec(&CreatePresentationSpec {
        title,
        subtitle: None,
        author: Some("Coda Docs".to_owned()),
        theme: theme.map(str::to_owned),
        slides,
    })
}

/// 从结构化 `CreatePresentationSpec` 生成完整 `.pptx` 字节与排版摘要（含溢出检测与自动拆续页）。
pub fn buildPptxFromSpec(
    spec: &CreatePresentationSpec,
) -> Result<(Vec<u8>, PptGenerationSummary), DocError> {
    let theme = resolveTheme(spec.theme.as_deref());
    let fontProvider = SystemFontProvider::new(None);
    let shaper = HarfRustShaper::default();

    let rawSlides = if spec.slides.is_empty() {
        vec![CreateSlideSpec {
            layout: Some("cover".to_owned()),
            title: spec
                .title
                .clone()
                .unwrap_or_else(|| "未命名演示文稿".to_owned()),
            subtitle: spec.subtitle.clone(),
            ..Default::default()
        }]
    } else {
        spec.slides.clone()
    };

    const maxGeneratedSlides: usize = 200;
    const maxTotalMediaBytes: usize = 64 * 1024 * 1024;
    if rawSlides.len() > maxGeneratedSlides {
        return Err(DocError::bad("单份演示文稿生成页数超过上限（200 页）"));
    }

    // 展开溢出拆页并计算自适应字号
    let mut expandedSlides: Vec<(CreateSlideSpec, f32)> = Vec::new();
    let mut shrunkSlides = Vec::new();
    let mut splitSlides = Vec::new();

    for mut slide in rawSlides {
        let layout = slide
            .layout
            .as_deref()
            .unwrap_or("bullets")
            .to_ascii_lowercase();
        // 非 imageLeftTextRight 版式不嵌入图片，避免续页拆分放大 imageBase64 内存占用
        if layout != "imagelefttextright" {
            slide.imageBase64 = None;
        }
        if matches!(layout.as_str(), "bullets" | "toc" | "summary") && !slide.bullets.is_empty() {
            // 可用正文框：840 pt × 345 pt
            let boxW = 820.0f32;
            let boxH = 340.0f32;
            let baseSize = 18.0f32;
            let minSize = 13.0f32;

            let (chosenSize, chunks) = fitBulletsWithContinuation(
                &slide.bullets,
                boxW,
                boxH,
                baseSize,
                minSize,
                &fontProvider,
                &shaper,
            );
            let isSplit = chunks.len() > 1;
            for (cIdx, chunk) in chunks.into_iter().enumerate() {
                if expandedSlides.len() >= maxGeneratedSlides {
                    return Err(DocError::bad("单份演示文稿生成页数超过上限（200 页）"));
                }
                let pageNum = expandedSlides.len() + 1;
                if chosenSize < baseSize - 0.1 {
                    shrunkSlides.push(pageNum);
                }
                if isSplit && cIdx > 0 {
                    splitSlides.push(pageNum);
                }
                let mut cloned = slide.clone();
                if cIdx > 0 {
                    cloned.title = format!("{}（续）", slide.title);
                    cloned.notes = None;
                    cloned.imageBase64 = None;
                }
                cloned.bullets = chunk;
                expandedSlides.push((cloned, chosenSize));
            }
        } else {
            if expandedSlides.len() >= maxGeneratedSlides {
                return Err(DocError::bad("单份演示文稿生成页数超过上限（200 页）"));
            }
            expandedSlides.push((slide, 18.0));
        }
    }

    let mut mediaParts: Vec<(String, Vec<u8>, &'static str)> = Vec::new();
    let mut totalMediaBytes = 0usize;
    let mut slideFiles: Vec<(String, Vec<u8>, String, Option<String>)> = Vec::new();
    let mut notesCount = 0usize;

    for (idx, (slideSpec, bodyFontPt)) in expandedSlides.iter().enumerate() {
        let slideNum = idx + 1;
        let slidePart = format!("ppt/slides/slide{slideNum}.xml");
        let mut slideRels = vec![(
            "rId1".to_owned(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout"
                .to_owned(),
            "../slideLayouts/slideLayout1.xml".to_owned(),
        )];

        // 可选嵌入图片（仅 imageLeftTextRight 版式生效，非法 Base64 或非安全位图直接报错并受累计 64 MiB 上限约束）
        let mut imgRelId: Option<String> = None;
        let isImgLayout = slideSpec
            .layout
            .as_deref()
            .unwrap_or("")
            .eq_ignore_ascii_case("imageLeftTextRight");
        if isImgLayout
            && let Some(ref b64) = slideSpec.imageBase64
            && !b64.trim().is_empty()
        {
            let bytes = base64Std
                .decode(b64.trim())
                .map_err(|_| DocError::bad(format!("第 {slideNum} 页图片 Base64 编码无效")))?;
            let (ext, ct) = detectSafeImageMagic(&bytes)?;
            totalMediaBytes = totalMediaBytes.saturating_add(bytes.len());
            if totalMediaBytes > maxTotalMediaBytes {
                return Err(DocError::tooLarge("单份演示文稿累计嵌入图片超过 64 MiB 上限"));
            }
            let mIdx = mediaParts.len() + 1;
            let mediaName = format!("image{mIdx}.{ext}");
            let mediaPath = format!("ppt/media/{mediaName}");
            mediaParts.push((mediaPath, bytes, ct));
            let rid = format!("rId{}", slideRels.len() + 1);
            slideRels.push((
                rid.clone(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image"
                    .to_owned(),
                format!("../media/{mediaName}"),
            ));
            imgRelId = Some(rid);
        }

        let notesOpt = slideSpec
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if notesOpt.is_some() {
            notesCount += 1;
            let rid = format!("rId{}", slideRels.len() + 1);
            slideRels.push((
                rid,
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide"
                    .to_owned(),
                format!("../notesSlides/notesSlide{slideNum}.xml"),
            ));
        }

        let slideXml = renderSlideXmlFromTemplate(
            slideSpec,
            slideNum,
            expandedSlides.len(),
            theme,
            *bodyFontPt,
            imgRelId.as_deref(),
            spec.author.as_deref(),
        );
        let relsXml = buildRelsXml(&slideRels);
        slideFiles.push((slidePart, slideXml, relsXml, notesOpt));
    }

    // 组装标准 OOXML ZIP
    let mut cursor = Cursor::new(Vec::with_capacity(64 * 1024));
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        // [Content_Types].xml
        let ctXml = buildContentTypesXml(&slideFiles, &mediaParts);
        zip.start_file("[Content_Types].xml", deflated)
            .map_err(|_| DocError::bad("写入 [Content_Types].xml 失败"))?;
        zip.write_all(ctXml.as_bytes())
            .map_err(|_| DocError::bad("写入 [Content_Types].xml 内容失败"))?;

        // _rels/.rels
        let rootRels = buildRelsXml(&[
            (
                "rId1".to_owned(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"
                    .to_owned(),
                "ppt/presentation.xml".to_owned(),
            ),
            (
                "rId2".to_owned(),
                "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties"
                    .to_owned(),
                "docProps/core.xml".to_owned(),
            ),
            (
                "rId3".to_owned(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties"
                    .to_owned(),
                "docProps/app.xml".to_owned(),
            ),
        ]);
        zip.start_file("_rels/.rels", deflated)
            .map_err(|_| DocError::bad("写入 _rels/.rels 失败"))?;
        zip.write_all(rootRels.as_bytes())
            .map_err(|_| DocError::bad("写入 _rels/.rels 内容失败"))?;

        // docProps/core.xml & app.xml
        let docTitle = spec.title.as_deref().unwrap_or("Coda 演示文稿");
        let docAuthor = spec.author.as_deref().unwrap_or("Coda Docs");
        let coreXml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:creator>{}</dc:creator></cp:coreProperties>"#,
            escapeXmlText(docTitle),
            escapeXmlText(docAuthor)
        );
        zip.start_file("docProps/core.xml", deflated)
            .map_err(|_| DocError::bad("写入 core.xml 失败"))?;
        zip.write_all(coreXml.as_bytes())
            .map_err(|_| DocError::bad("写入 core.xml 内容失败"))?;

        let appXml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Coda Docs</Application><Slides>{}</Slides></Properties>"#,
            slideFiles.len()
        );
        zip.start_file("docProps/app.xml", deflated)
            .map_err(|_| DocError::bad("写入 app.xml 失败"))?;
        zip.write_all(appXml.as_bytes())
            .map_err(|_| DocError::bad("写入 app.xml 内容失败"))?;

        // ppt/presentation.xml & ppt/_rels/presentation.xml.rels
        let mut presRels = vec![
            (
                "rId1".to_owned(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster"
                    .to_owned(),
                "slideMasters/slideMaster1.xml".to_owned(),
            ),
            (
                "rId2".to_owned(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme"
                    .to_owned(),
                "theme/theme1.xml".to_owned(),
            ),
        ];
        let mut sldIdXml = String::new();
        for (i, _) in slideFiles.iter().enumerate() {
            let rid = format!("rId{}", i + 3);
            let sid = 256 + i as u32;
            presRels.push((
                rid.clone(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide"
                    .to_owned(),
                format!("slides/slide{}.xml", i + 1),
            ));
            sldIdXml.push_str(&format!(r#"<p:sldId id="{sid}" r:id="{rid}"/>"#));
        }
        let presXml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>{sldIdXml}</p:sldIdLst><p:sldSz cx="{defaultSlideWidthEmu}" cy="{defaultSlideHeightEmu}" type="screen16x9"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
        );
        zip.start_file("ppt/presentation.xml", deflated)
            .map_err(|_| DocError::bad("写入 presentation.xml 失败"))?;
        zip.write_all(presXml.as_bytes())
            .map_err(|_| DocError::bad("写入 presentation.xml 内容失败"))?;

        zip.start_file("ppt/_rels/presentation.xml.rels", deflated)
            .map_err(|_| DocError::bad("写入 presentation.xml.rels 失败"))?;
        zip.write_all(buildRelsXml(&presRels).as_bytes())
            .map_err(|_| DocError::bad("写入 presentation.xml.rels 内容失败"))?;

        // theme1.xml / slideMaster1.xml / slideLayout1.xml
        zip.start_file("ppt/theme/theme1.xml", deflated)
            .map_err(|_| DocError::bad("写入 theme1.xml 失败"))?;
        zip.write_all(buildThemeXml(theme).as_bytes())
            .map_err(|_| DocError::bad("写入 theme1.xml 内容失败"))?;

        zip.start_file("ppt/slideMasters/slideMaster1.xml", deflated)
            .map_err(|_| DocError::bad("写入 slideMaster1.xml 失败"))?;
        zip.write_all(buildSlideMasterXml(theme).as_bytes())
            .map_err(|_| DocError::bad("写入 slideMaster1.xml 内容失败"))?;

        let masterRels = buildRelsXml(&[
            (
                "rId1".to_owned(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout"
                    .to_owned(),
                "../slideLayouts/slideLayout1.xml".to_owned(),
            ),
            (
                "rId2".to_owned(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme"
                    .to_owned(),
                "../theme/theme1.xml".to_owned(),
            ),
        ]);
        zip.start_file("ppt/slideMasters/_rels/slideMaster1.xml.rels", deflated)
            .map_err(|_| DocError::bad("写入 slideMaster1.xml.rels 失败"))?;
        zip.write_all(masterRels.as_bytes())
            .map_err(|_| DocError::bad("写入 slideMaster1.xml.rels 内容失败"))?;

        zip.start_file("ppt/slideLayouts/slideLayout1.xml", deflated)
            .map_err(|_| DocError::bad("写入 slideLayout1.xml 失败"))?;
        zip.write_all(buildSlideLayoutXml().as_bytes())
            .map_err(|_| DocError::bad("写入 slideLayout1.xml 内容失败"))?;

        let layoutRels = buildRelsXml(&[(
            "rId1".to_owned(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster"
                .to_owned(),
            "../slideMasters/slideMaster1.xml".to_owned(),
        )]);
        zip.start_file("ppt/slideLayouts/_rels/slideLayout1.xml.rels", deflated)
            .map_err(|_| DocError::bad("写入 slideLayout1.xml.rels 失败"))?;
        zip.write_all(layoutRels.as_bytes())
            .map_err(|_| DocError::bad("写入 slideLayout1.xml.rels 内容失败"))?;

        // slides & notes
        for (idx, (part, xml, rels, notesOpt)) in slideFiles.iter().enumerate() {
            let num = idx + 1;
            zip.start_file(part, deflated)
                .map_err(|_| DocError::bad("写入 slide XML 失败"))?;
            zip.write_all(xml)
                .map_err(|_| DocError::bad("写入 slide XML 内容失败"))?;

            zip.start_file(format!("ppt/slides/_rels/slide{num}.xml.rels"), deflated)
                .map_err(|_| DocError::bad("写入 slide rels 失败"))?;
            zip.write_all(rels.as_bytes())
                .map_err(|_| DocError::bad("写入 slide rels 内容失败"))?;

            if let Some(notesText) = notesOpt {
                zip.start_file(format!("ppt/notesSlides/notesSlide{num}.xml"), deflated)
                    .map_err(|_| DocError::bad("写入 notesSlide 失败"))?;
                zip.write_all(&buildMinimalNotesXml(notesText))
                    .map_err(|_| DocError::bad("写入 notesSlide 内容失败"))?;

                let nRels = buildRelsXml(&[(
                    "rId1".to_owned(),
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide"
                        .to_owned(),
                    format!("../slides/slide{num}.xml"),
                )]);
                zip.start_file(
                    format!("ppt/notesSlides/_rels/notesSlide{num}.xml.rels"),
                    deflated,
                )
                .map_err(|_| DocError::bad("写入 notesSlide rels 失败"))?;
                zip.write_all(nRels.as_bytes())
                    .map_err(|_| DocError::bad("写入 notesSlide rels 内容失败"))?;
            }
        }

        // media
        for (mPath, bytes, _) in &mediaParts {
            zip.start_file(mPath, stored)
                .map_err(|_| DocError::bad("写入内嵌媒体失败"))?;
            zip.write_all(bytes)
                .map_err(|_| DocError::bad("写入内嵌媒体内容失败"))?;
        }

        zip.finish()
            .map_err(|_| DocError::bad("封装生成 .pptx ZIP 包失败"))?;
    }

    Ok((
        cursor.into_inner(),
        PptGenerationSummary {
            slideCount: slideFiles.len(),
            theme: theme.id.to_owned(),
            shrunkSlides,
            splitSlides,
            notesCount,
        },
    ))
}

fn fitBulletsWithContinuation(
    bullets: &[String],
    boxW: f32,
    boxH: f32,
    baseSize: f32,
    minSize: f32,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> (f32, Vec<Vec<String>>) {
    // 尝试逐级缩字（18 → 16 → 14.5 → 13 pt）
    for &sz in &[baseSize, 16.0, 14.5, minSize] {
        let h = measureTextBlockHeightPt(bullets, boxW, sz, 1.35, 10.0, false, fontProvider, shaper);
        if h <= boxH {
            return (sz, vec![bullets.to_vec()]);
        }
    }

    // 缩至 minSize 仍溢出：按实际测量高度拆分续页
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut curH = 0.0f32;
    for item in bullets {
        let singleH = measureTextBlockHeightPt(
            std::slice::from_ref(item),
            boxW,
            minSize,
            1.35,
            10.0,
            false,
            fontProvider,
            shaper,
        );
        if !cur.is_empty() && curH + singleH > boxH {
            chunks.push(std::mem::take(&mut cur));
            curH = 0.0;
        }
        cur.push(item.clone());
        curH += singleH;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    (minSize, chunks)
}

#[allow(clippy::too_many_arguments)]
fn renderSlideXmlFromTemplate(
    spec: &CreateSlideSpec,
    slideNum: usize,
    totalSlides: usize,
    theme: &BuiltinTheme,
    bodyFontPt: f32,
    imgRelId: Option<&str>,
    author: Option<&str>,
) -> Vec<u8> {
    let layout = spec
        .layout
        .as_deref()
        .unwrap_or("bullets")
        .to_ascii_lowercase();

    let mut shapes = String::new();
    let bgHex = if layout == "section" {
        theme.accent2Hex
    } else {
        theme.bgHex
    };

    match layout.as_str() {
        "cover" => {
            // 左侧强调竖条
            shapes.push_str(&rectShapeXml(
                2,
                "Accent Bar",
                0,
                0,
                320_000,
                defaultSlideHeightEmu,
                theme.accentHex,
                None,
                None,
            ));
            // 装饰圆角卡片
            shapes.push_str(&roundRectShapeXml(
                3,
                "Cover Badge",
                914_400,
                1_500_000,
                1_600_000,
                360_000,
                theme.accentHex,
                Some((theme.name, 12.0, theme.accentTextHex, true, "ctr")),
            ));
            // 主标题
            shapes.push_str(&textBoxXml(
                4,
                "Cover Title",
                Some("ctrTitle"),
                914_400,
                2_050_000,
                10_300_000,
                1_800_000,
                std::slice::from_ref(&spec.title),
                44.0,
                theme.titleHex,
                true,
                "l",
                false,
            ));
            // 副标题
            if let Some(ref sub) = spec.subtitle
                && !sub.trim().is_empty()
            {
                shapes.push_str(&textBoxXml(
                    5,
                    "Cover Subtitle",
                    Some("subTitle"),
                    914_400,
                    3_950_000,
                    9_800_000,
                    900_000,
                    &[sub.trim().to_owned()],
                    20.0,
                    theme.mutedHex,
                    false,
                    "l",
                    false,
                ));
            }
            // 底部作者
            if let Some(a) = author.filter(|s| !s.trim().is_empty()) {
                shapes.push_str(&textBoxXml(
                    6,
                    "Cover Author",
                    None,
                    914_400,
                    5_600_000,
                    6_000_000,
                    400_000,
                    &[a.to_owned()],
                    14.0,
                    theme.mutedHex,
                    false,
                    "l",
                    false,
                ));
            }
        }
        "section" => {
            let textCol = if theme.darkMode { "0B233B" } else { "FFFFFF" };
            shapes.push_str(&rectShapeXml(
                2,
                "Section Accent",
                914_400,
                2_100_000,
                1_200_000,
                70_000,
                theme.accentHex,
                None,
                None,
            ));
            shapes.push_str(&textBoxXml(
                3,
                "Section Title",
                Some("title"),
                914_400,
                2_350_000,
                10_300_000,
                1_500_000,
                std::slice::from_ref(&spec.title),
                40.0,
                textCol,
                true,
                "l",
                false,
            ));
            if let Some(ref sub) = spec.subtitle
                && !sub.trim().is_empty()
            {
                shapes.push_str(&textBoxXml(
                    4,
                    "Section Subtitle",
                    Some("subTitle"),
                    914_400,
                    4_000_000,
                    9_800_000,
                    800_000,
                    &[sub.trim().to_owned()],
                    18.0,
                    textCol,
                    false,
                    "l",
                    false,
                ));
            }
        }
        "toc" => {
            shapes.push_str(&headerBarXml(&spec.title, theme));
            let items = if spec.bullets.is_empty() {
                vec!["议题一".to_owned(), "议题二".to_owned(), "议题三".to_owned()]
            } else {
                spec.bullets.clone()
            };
            let count = items.len().min(8);
            let cardH = (4_500_000 / count.max(1) as i64).min(780_000);
            for (i, item) in items.iter().take(count).enumerate() {
                let y = 1_550_000 + (i as i64) * (cardH + 110_000);
                let sid = 10 + (i as u32) * 2;
                shapes.push_str(&roundRectShapeXml(
                    sid,
                    &format!("TOC Num {}", i + 1),
                    685_800,
                    y,
                    640_000,
                    cardH - 40_000,
                    theme.accentHex,
                    Some((&format!("{:02}", i + 1), 16.0, theme.accentTextHex, true, "ctr")),
                ));
                shapes.push_str(&roundRectShapeXml(
                    sid + 1,
                    &format!("TOC Item {}", i + 1),
                    1_460_000,
                    y,
                    10_046_200,
                    cardH - 40_000,
                    theme.surfaceHex,
                    Some((item, bodyFontPt.min(18.0), theme.titleHex, false, "l")),
                ));
            }
        }
        "twocolumn" => {
            shapes.push_str(&headerBarXml(&spec.title, theme));
            // 左栏卡
            shapes.push_str(&roundRectShapeXml(
                10,
                "Left Card",
                685_800,
                1_550_000,
                5_200_000,
                4_650_000,
                theme.surfaceHex,
                None,
            ));
            if let Some(ref lt) = spec.leftTitle {
                shapes.push_str(&textBoxXml(
                    11,
                    "Left Title",
                    None,
                    880_000,
                    1_720_000,
                    4_800_000,
                    500_000,
                    std::slice::from_ref(lt),
                    20.0,
                    theme.accentHex,
                    true,
                    "l",
                    false,
                ));
            }
            shapes.push_str(&textBoxXml(
                12,
                "Left Body",
                Some("body"),
                880_000,
                2_300_000,
                4_800_000,
                3_700_000,
                &spec.leftBullets,
                bodyFontPt.min(16.0),
                theme.bodyHex,
                false,
                "l",
                true,
            ));

            // 右栏卡
            shapes.push_str(&roundRectShapeXml(
                13,
                "Right Card",
                6_306_200,
                1_550_000,
                5_200_000,
                4_650_000,
                theme.surfaceHex,
                None,
            ));
            if let Some(ref rt) = spec.rightTitle {
                shapes.push_str(&textBoxXml(
                    14,
                    "Right Title",
                    None,
                    6_500_000,
                    1_720_000,
                    4_800_000,
                    500_000,
                    std::slice::from_ref(rt),
                    20.0,
                    theme.accentHex,
                    true,
                    "l",
                    false,
                ));
            }
            shapes.push_str(&textBoxXml(
                15,
                "Right Body",
                None,
                6_500_000,
                2_300_000,
                4_800_000,
                3_700_000,
                &spec.rightBullets,
                bodyFontPt.min(16.0),
                theme.bodyHex,
                false,
                "l",
                true,
            ));
        }
        "imagelefttextright" => {
            shapes.push_str(&headerBarXml(&spec.title, theme));
            if let Some(rid) = imgRelId {
                shapes.push_str(&format!(
                    r#"<p:pic><p:nvPicPr><p:cNvPr id="10" name="Slide Image"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="685800" y="1550000"/><a:ext cx="5100000" cy="4300000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
                    escapeXmlAttr(rid)
                ));
            } else {
                let caption = spec.imageCaption.as_deref().unwrap_or("图示占位区");
                shapes.push_str(&roundRectShapeXml(
                    10,
                    "Image Placeholder",
                    685_800,
                    1_550_000,
                    5_100_000,
                    4_300_000,
                    theme.surfaceHex,
                    Some((caption, 16.0, theme.mutedHex, false, "ctr")),
                ));
            }
            shapes.push_str(&textBoxXml(
                11,
                "Right Points",
                Some("body"),
                6_200_000,
                1_650_000,
                5_300_000,
                4_400_000,
                &spec.bullets,
                bodyFontPt.min(17.0),
                theme.bodyHex,
                false,
                "l",
                true,
            ));
        }
        "table" => {
            shapes.push_str(&headerBarXml(&spec.title, theme));
            shapes.push_str(&tableFrameXml(10, &spec.headers, &spec.rows, theme));
        }
        "summary" => {
            shapes.push_str(&headerBarXml(&spec.title, theme));
            shapes.push_str(&roundRectShapeXml(
                10,
                "Summary Card",
                685_800,
                1_550_000,
                10_820_400,
                4_550_000,
                theme.surfaceHex,
                None,
            ));
            shapes.push_str(&rectShapeXml(
                11,
                "Summary Accent",
                685_800,
                1_550_000,
                140_000,
                4_550_000,
                theme.accentHex,
                None,
                None,
            ));
            shapes.push_str(&textBoxXml(
                12,
                "Summary Bullets",
                Some("body"),
                1_100_000,
                1_800_000,
                10_100_000,
                4_100_000,
                &spec.bullets,
                bodyFontPt,
                theme.titleHex,
                false,
                "l",
                true,
            ));
        }
        _ => {
            // 默认 bullets 单栏要点
            shapes.push_str(&headerBarXml(&spec.title, theme));
            shapes.push_str(&textBoxXml(
                10,
                "Body Bullets",
                Some("body"),
                685_800,
                1_580_000,
                10_820_400,
                4_650_000,
                &spec.bullets,
                bodyFontPt,
                theme.bodyHex,
                false,
                "l",
                true,
            ));
        }
    }

    // 页码角标（非封面页）
    if layout != "cover" {
        let footerColor = if layout == "section" && !theme.darkMode {
            "E2E8F0"
        } else {
            theme.mutedHex
        };
        shapes.push_str(&textBoxXml(
            99,
            "Slide Number",
            Some("sldNum"),
            10_400_000,
            6_350_000,
            1_100_000,
            320_000,
            &[format!("{slideNum} / {totalSlides}")],
            11.0,
            footerColor,
            false,
            "r",
            false,
        ));
    }

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="{bgHex}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
    )
    .into_bytes()
}

fn headerBarXml(title: &str, theme: &BuiltinTheme) -> String {
    let mut s = textBoxXml(
        2,
        "Slide Title",
        Some("title"),
        685_800,
        420_000,
        10_820_400,
        820_000,
        &[title.to_owned()],
        28.0,
        theme.titleHex,
        true,
        "l",
        false,
    );
    s.push_str(&rectShapeXml(
        3,
        "Header Rule",
        685_800,
        1_310_000,
        10_820_400,
        24_000,
        theme.borderHex,
        None,
        None,
    ));
    s.push_str(&rectShapeXml(
        4,
        "Header Accent",
        685_800,
        1_310_000,
        1_200_000,
        36_000,
        theme.accentHex,
        None,
        None,
    ));
    s
}

#[allow(clippy::too_many_arguments)]
fn rectShapeXml(
    id: u32,
    name: &str,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    fillHex: &str,
    borderHex: Option<&str>,
    text: Option<(&str, f32, &str, bool, &str)>,
) -> String {
    let lnXml = borderHex
        .map(|b| format!(r#"<a:ln w="9525"><a:solidFill><a:srgbClr val="{b}"/></a:solidFill></a:ln>"#))
        .unwrap_or_default();
    let txXml = text
        .map(|(t, sz, col, bold, algn)| singleLineTxBodyXml(t, sz, col, bold, algn))
        .unwrap_or_default();
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="{fillHex}"/></a:solidFill>{lnXml}</p:spPr>{txXml}</p:sp>"#,
        escapeXmlAttr(name)
    )
}

#[allow(clippy::too_many_arguments)]
fn roundRectShapeXml(
    id: u32,
    name: &str,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    fillHex: &str,
    text: Option<(&str, f32, &str, bool, &str)>,
) -> String {
    let txXml = text
        .map(|(t, sz, col, bold, algn)| singleLineTxBodyXml(t, sz, col, bold, algn))
        .unwrap_or_default();
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 8000"/></a:avLst></a:prstGeom><a:solidFill><a:srgbClr val="{fillHex}"/></a:solidFill></p:spPr>{txXml}</p:sp>"#,
        escapeXmlAttr(name)
    )
}

fn singleLineTxBodyXml(text: &str, sizePt: f32, colorHex: &str, bold: bool, algn: &str) -> String {
    let bAttr = if bold { r#" b="1""# } else { "" };
    let sz = (sizePt * 100.0).round() as i64;
    format!(
        r#"<p:txBody><a:bodyPr wrap="square" lIns="114300" tIns="57150" rIns="114300" bIns="57150" anchor="ctr"/><a:lstStyle/><a:p><a:pPr algn="{algn}"><a:buNone/></a:pPr><a:r><a:rPr lang="zh-CN" sz="{sz}"{bAttr}><a:solidFill><a:srgbClr val="{colorHex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p></p:txBody>"#,
        escapeXmlText(text)
    )
}

#[allow(clippy::too_many_arguments)]
fn textBoxXml(
    id: u32,
    name: &str,
    phType: Option<&str>,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    lines: &[String],
    sizePt: f32,
    colorHex: &str,
    bold: bool,
    algn: &str,
    bulleted: bool,
) -> String {
    let phXml = phType
        .map(|t| format!(r#"<p:ph type="{t}"/>"#))
        .unwrap_or_default();
    let bAttr = if bold { r#" b="1""# } else { "" };
    let sz = (sizePt * 100.0).round() as i64;
    let buXml = if bulleted {
        r#"<a:buChar char="•"/>"#
    } else {
        "<a:buNone/>"
    };
    let marLAttr = if bulleted { r#" marL="228600" indent="-228600""# } else { "" };

    let mut paras = String::new();
    if lines.is_empty() {
        paras.push_str(r#"<a:p><a:endParaRPr lang="zh-CN"/></a:p>"#);
    } else {
        for line in lines {
            paras.push_str(&format!(
                r#"<a:p><a:pPr algn="{algn}"{marLAttr}><a:lnSpc><a:spcPct val="130000"/></a:lnSpc><a:spcAft><a:spcPts val="800"/></a:spcAft>{buXml}</a:pPr><a:r><a:rPr lang="zh-CN" sz="{sz}"{bAttr}><a:solidFill><a:srgbClr val="{colorHex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
                escapeXmlText(line)
            ));
        }
    }

    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{}"/><p:cNvSpPr txBox="1"/><p:nvPr>{phXml}</p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="t"/><a:lstStyle/>{paras}</p:txBody></p:sp>"#,
        escapeXmlAttr(name)
    )
}

fn tableFrameXml(
    id: u32,
    headers: &[String],
    rows: &[Vec<String>],
    theme: &BuiltinTheme,
) -> String {
    let colCount = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .clamp(1, 12);
    let totalW = 10_820_400i64;
    let totalH = 4_400_000i64;
    let renderedDataRows = rows.len().min(20);
    let totalRows = (usize::from(!headers.is_empty()) + renderedDataRows).max(1);
    let colW = totalW / colCount as i64;
    let rowH = (totalH / totalRows as i64).clamp(360_000, 700_000);

    let mut gridXml = String::new();
    for _ in 0..colCount {
        gridXml.push_str(&format!(r#"<a:gridCol w="{colW}"/>"#));
    }

    let buildCell = |text: &str, fillHex: &str, textHex: &str, bold: bool| -> String {
        let bAttr = if bold { r#" b="1""# } else { "" };
        format!(
            r#"<a:tc><a:txBody><a:bodyPr anchor="ctr" lIns="91440" tIns="45720" rIns="91440" bIns="45720"/><a:lstStyle/><a:p><a:pPr algn="l"><a:buNone/></a:pPr><a:r><a:rPr lang="zh-CN" sz="1300"{bAttr}><a:solidFill><a:srgbClr val="{textHex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p></a:txBody><a:tcPr><a:lnL w="9525"><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:lnL><a:lnR w="9525"><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:lnR><a:lnT w="9525"><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:lnT><a:lnB w="9525"><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:lnB><a:solidFill><a:srgbClr val="{fillHex}"/></a:solidFill></a:tcPr></a:tc>"#,
            escapeXmlText(text),
            theme.borderHex,
            theme.borderHex,
            theme.borderHex,
            theme.borderHex
        )
    };

    let mut rowsXml = String::new();
    if !headers.is_empty() {
        rowsXml.push_str(&format!(r#"<a:tr h="{rowH}">"#));
        for c in 0..colCount {
            let txt = headers.get(c).map(String::as_str).unwrap_or("");
            rowsXml.push_str(&buildCell(txt, theme.accentHex, theme.accentTextHex, true));
        }
        rowsXml.push_str("</a:tr>");
    }

    for (rIdx, row) in rows.iter().take(20).enumerate() {
        let fill = if rIdx % 2 == 0 {
            theme.surfaceHex
        } else {
            theme.bgHex
        };
        rowsXml.push_str(&format!(r#"<a:tr h="{rowH}">"#));
        for c in 0..colCount {
            let txt = row.get(c).map(String::as_str).unwrap_or("");
            rowsXml.push_str(&buildCell(txt, fill, theme.bodyHex, false));
        }
        rowsXml.push_str("</a:tr>");
    }

    if rowsXml.is_empty() {
        rowsXml.push_str(&format!(r#"<a:tr h="{rowH}">"#));
        for _ in 0..colCount {
            rowsXml.push_str(&buildCell("", theme.surfaceHex, theme.bodyHex, false));
        }
        rowsXml.push_str("</a:tr>");
    }

    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="Data Table"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="685800" y="1580000"/><a:ext cx="{totalW}" cy="{}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>{gridXml}</a:tblGrid>{rowsXml}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
        rowH * totalRows as i64
    )
}

fn buildRelsXml(items: &[(String, String, String)]) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (id, relType, target) in items {
        out.push_str(&format!(
            r#"<Relationship Id="{}" Type="{}" Target="{}"/>"#,
            escapeXmlAttr(id),
            escapeXmlAttr(relType),
            escapeXmlAttr(target)
        ));
    }
    out.push_str("</Relationships>");
    out
}

fn buildContentTypesXml(
    slideFiles: &[(String, Vec<u8>, String, Option<String>)],
    mediaParts: &[(String, Vec<u8>, &'static str)],
) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#,
    );
    let mut seenExt = std::collections::HashSet::new();
    for (path, _, ct) in mediaParts {
        if let Some((_, ext)) = path.rsplit_once('.')
            && seenExt.insert(ext.to_ascii_lowercase())
        {
            out.push_str(&format!(
                r#"<Default Extension="{}" ContentType="{}"/>"#,
                escapeXmlAttr(ext),
                escapeXmlAttr(ct)
            ));
        }
    }
    out.push_str(
        r#"<Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#,
    );
    for (idx, (_, _, _, notesOpt)) in slideFiles.iter().enumerate() {
        let num = idx + 1;
        out.push_str(&format!(
            r#"<Override PartName="/ppt/slides/slide{num}.xml" ContentType="{slideContentType}"/>"#
        ));
        if notesOpt.is_some() {
            out.push_str(&format!(
                r#"<Override PartName="/ppt/notesSlides/notesSlide{num}.xml" ContentType="{notesSlideContentType}"/>"#
            ));
        }
    }
    out.push_str("</Types>");
    out
}

fn buildThemeXml(theme: &BuiltinTheme) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="{}"><a:themeElements><a:clrScheme name="{}"><a:dk1><a:srgbClr val="{}"/></a:dk1><a:lt1><a:srgbClr val="{}"/></a:lt1><a:dk2><a:srgbClr val="{}"/></a:dk2><a:lt2><a:srgbClr val="{}"/></a:lt2><a:accent1><a:srgbClr val="{}"/></a:accent1><a:accent2><a:srgbClr val="{}"/></a:accent2><a:accent3><a:srgbClr val="10B981"/></a:accent3><a:accent4><a:srgbClr val="F59E0B"/></a:accent4><a:accent5><a:srgbClr val="8B5CF6"/></a:accent5><a:accent6><a:srgbClr val="EC4899"/></a:accent6><a:hlink><a:srgbClr val="{}"/></a:hlink><a:folHlink><a:srgbClr val="7C3AED"/></a:folHlink></a:clrScheme><a:fontScheme name="Coda"><a:majorFont><a:latin typeface="Calibri Light"/><a:ea typeface="PingFang SC"/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface="PingFang SC"/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Coda"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#,
        escapeXmlAttr(theme.name),
        escapeXmlAttr(theme.name),
        theme.titleHex,
        theme.bgHex,
        theme.bodyHex,
        theme.surfaceHex,
        theme.accentHex,
        theme.accent2Hex,
        theme.accentHex
    )
}

fn buildSlideMasterXml(theme: &BuiltinTheme) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="{}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle><a:lvl1pPr algn="l"><a:defRPr sz="3200" b="1"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:lvl1pPr></p:titleStyle><p:bodyStyle><a:lvl1pPr algn="l"><a:defRPr sz="1800"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:lvl1pPr></p:bodyStyle><p:otherStyle><a:defPPr><a:defRPr sz="1400"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:defPPr></p:otherStyle></p:txStyles></p:sldMaster>"#,
        theme.bgHex
    )
}

fn buildSlideLayoutXml() -> String {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank" preserve="1"><p:cSld name="空白版式"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#.to_owned()
}
