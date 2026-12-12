//! SmartArt 已排版图形部件读取（`CDT-D5`：`ppt/diagrams/drawingN.xml`）。
//!
//! 遵循 `docs/codaDocsPptDesign.md` §1.2 (`CDT-D5`) 与 §2.1：
//! - PowerPoint 保存含 SmartArt 的演示文稿时，会在幻灯片关系中写入类型为 `diagramDrawing`
//!   （`http://schemas.microsoft.com/office/2007/relationships/diagramDrawing`）的已排版图形部件；
//! - 本模块读取该部件中的 `dsp:spTree` 形状树并转换为只读 `Vec<SlideElement>`，由 `pptxRender`
//!   按普通形状树渲染；若包内不含该部件则返回 `None`，渲染层与前端显示原生对象占位框。

use crate::{
    container::ZipPackage,
    ooxml::opc::{Relationships, resolveOpcTarget, validateSafeXml},
    ppt::{cascade::SlideResolveContext, ir::SlideElement, pptxReader::parseShapeTreeXml},
};

use std::io::{Read, Seek};

pub const diagramDrawingRelType: &str =
    "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing";
pub const diagramDataRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData";

/// 查找并解析 SmartArt 对应的 `ppt/diagrams/drawingN.xml` 形状树。
///
/// `relId` 通常来自 `<dgm:relIds r:dm="..."/>` 或直接指向 `diagramDrawing`；
/// 当 `r:dm` 指向 `dataN.xml` 时，同步尝试：
/// 1. 幻灯片自身 `.rels` 中同序或任意 `diagramDrawing` 关系；
/// 2. 由 `ppt/diagrams/dataN.xml` 推导同名 `ppt/diagrams/drawingN.xml` 并校验是否在包内存在。
pub fn loadSmartArtDrawingElements<R: Read + Seek>(
    zip: &mut ZipPackage<R>,
    slidePart: &str,
    slideRels: &Relationships,
    dataRelId: Option<&str>,
    ctx: &SlideResolveContext<'_>,
) -> Option<Vec<SlideElement>> {
    let mut candidateDrawingPart: Option<String> = None;

    // 路径 1：由 dgm:relIds/@r:dm 指向的 dataN.xml 推导同编号 drawingN.xml
    if let Some(dmId) = dataRelId
        && let Some(rel) = slideRels.findById(dmId)
        && !rel.external
        && let Ok(dataPart) = resolveOpcTarget(slidePart, &rel.target)
        && let Some(idxSuffix) = extractDiagramNumber(&dataPart)
    {
        let inferred = format!("ppt/diagrams/drawing{idxSuffix}.xml");
        if zip.entryInfo(&inferred).is_some() {
            candidateDrawingPart = Some(inferred);
        }
    }

    // 路径 2：直接从幻灯片 .rels 查找 diagramDrawing 关系
    if candidateDrawingPart.is_none()
        && let Some(rel) = slideRels.findByType(diagramDrawingRelType)
        && !rel.external
        && let Ok(part) = resolveOpcTarget(slidePart, &rel.target)
        && zip.entryInfo(&part).is_some()
    {
        candidateDrawingPart = Some(part);
    }

    let drawingPart = candidateDrawingPart?;
    let drawingXml = zip.readEntry(&drawingPart).ok().flatten()?;
    validateSafeXml(&drawingXml).ok()?;
    let drawingRelsPart = crate::ooxml::opc::relsPathForPart(&drawingPart);
    let drawingRels = zip
        .readEntry(&drawingRelsPart)
        .ok()
        .flatten()
        .and_then(|b| Relationships::parse(&b).ok())
        .unwrap_or_default();

    let (elements, _spans, _hasDup) =
        parseShapeTreeXml(&drawingXml, &drawingPart, &drawingRels, zip, ctx, true).ok()?;
    if elements.is_empty() {
        None
    } else {
        Some(elements)
    }
}

fn extractDiagramNumber(partPath: &str) -> Option<&str> {
    let file = partPath.rsplit('/').next()?;
    let stem = file.strip_suffix(".xml")?;
    let digits = stem.strip_prefix("data")?;
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        Some(digits)
    } else {
        None
    }
}
