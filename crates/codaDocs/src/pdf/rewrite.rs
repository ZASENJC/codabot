//! PDF 整份重写引擎（`docs/codaDocsPdfDesign.md` §4.2、`CDP-D5`、`CDP-D6`）。
//!
//! 负责：
//! - 删除页面默认 Full Rewrite（物理删除被移除页面及其所有不可达内容流与图片对象，避免已删内容滞留文件）；
//! - `pdf.pageExtract`（提取指定页码区间为独立纯净 PDF）；
//! - `pdf.pageMerge`（合并多份 PDF 或指定页区间，对象重新编号、资源去冲突、丢弃未引用对象）；
//! - `pdf.pageSplit`（按多个页码分组拆分为独立 PDF）；
//! - 加密 PDF 确认后另存为未加密副本。

use crate::error::DocError;
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeMap, HashSet, VecDeque};

const maxRewriteObjects: usize = 250_000;
const maxMergeSources: usize = 64;
const maxRewriteStreamDecompressBytes: usize = 64 * 1024 * 1024;

/// 整份重写指定工作 PDF 字节流：丢弃不可达对象（含已被逻辑删除的页面与历史版本孤儿流）、清理悬空引用、重新编号并输出干净未加密 PDF。
pub fn rewritePdfClean(workingBytes: &[u8], password: &str) -> Result<Vec<u8>, DocError> {
    let mut doc = loadAndDecryptForRewrite(workingBytes, password)?;
    // 1. 收集当前页树存活页并在剪枝阶段拒绝任何未在存活集合里的 /Page 节点，确保已删页面内容与流彻底物理清除
    let keptPages: HashSet<ObjectId> = collectDocumentPageIds(&doc)?.into_iter().collect();
    // 清理加密、原签名标记以及指向已删除页面的 AcroForm 字段，避免剪枝后留存悬空或无效字段
    doc.trailer.remove(b"Encrypt");
    doc.encryption_state = None;
    stripDocMdpPerms(&mut doc);
    pruneDeletedPageAcroFormFields(&mut doc, &keptPages);
    pruneUnreachableObjects(&mut doc, Some(&keptPages))?;
    doc.renumber_objects();
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| DocError::bad(format!("整份重写 PDF 失败：{e}")))?;
    Ok(out)
}

/// 提取指定 1-based 页码列表为全新的独立纯净 PDF（`pdf.pageExtract` 与 `pdf.pageSplit` 共用）。
pub fn extractPagesToNewPdf(
    sourceBytes: &[u8],
    password: &str,
    pages1Based: &[u32],
) -> Result<Vec<u8>, DocError> {
    if pages1Based.is_empty() {
        return Err(DocError::bad("提取页面列表不能为空"));
    }
    let mut doc = loadAndDecryptForRewrite(sourceBytes, password)?;
    let orderedPages = collectDocumentPageIds(&doc)?;
    let total = orderedPages.len();
    if total == 0 {
        return Err(DocError::bad("源 PDF 不包含任何页面"));
    }

    // 先验证所有目标页码并对其唯一页对象固化继承属性
    let mut uniqueSourceIds = Vec::new();
    let mut uniqueSeen = HashSet::new();
    for &p in pages1Based {
        if p == 0 || (p as usize) > total {
            return Err(DocError::bad(format!("提取页码越界：{p}（总页数 {total}）")));
        }
        let pid = orderedPages[(p - 1) as usize];
        if uniqueSeen.insert(pid) {
            uniqueSourceIds.push(pid);
        }
    }
    materializeInheritedPageProps(&mut doc, &uniqueSourceIds);

    // 若调用方传入重复页码（如 `[1, 1]`），克隆 Page 字典分配独立 ObjectId，避免 `/Pages /Kids` 出现重复引用触发环检查失败
    let mut selectedIds = Vec::with_capacity(pages1Based.len());
    let mut usedPageIds = HashSet::new();
    for &p in pages1Based {
        let origId = orderedPages[(p - 1) as usize];
        if usedPageIds.insert(origId) {
            selectedIds.push(origId);
        } else if let Some(clonedPage) = doc.objects.get(&origId).cloned() {
            let dupId = doc.new_object_id();
            let mut dupObj = clonedPage;
            if let Ok(d) = dupObj.as_dict_mut() {
                d.remove(b"StructParents");
            }
            doc.objects.insert(dupId, dupObj);
            selectedIds.push(dupId);
        }
    }

    rewriteDocumentPagesList(&mut doc, &selectedIds)?;
    // 提取子集时移除旧大纲与权限，并裁剪指向非保留页的 AcroForm 字段
    if let Ok(rootId) = doc.trailer.get(b"Root").and_then(Object::as_reference)
        && let Ok(rootDict) = doc.get_object_mut(rootId).and_then(Object::as_dict_mut)
    {
        rootDict.remove(b"Outlines");
        rootDict.remove(b"Perms");
    }
    let keptSet: HashSet<ObjectId> = selectedIds.iter().copied().collect();
    pruneDeletedPageAcroFormFields(&mut doc, &keptSet);
    doc.trailer.remove(b"Encrypt");
    doc.encryption_state = None;
    pruneUnreachableObjects(&mut doc, Some(&keptSet))?;
    doc.renumber_objects();
    doc.compress();

    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| DocError::bad(format!("写出提取 PDF 失败：{e}")))?;
    Ok(out)
}

/// 按多组 1-based 页码区间把源 PDF 拆分为多份独立纯净 PDF（`pdf.pageSplit`）。
pub fn splitPdfByRanges(
    sourceBytes: &[u8],
    password: &str,
    ranges: &[Vec<u32>],
) -> Result<Vec<Vec<u8>>, DocError> {
    if ranges.is_empty() {
        return Err(DocError::bad("拆分范围列表不能为空"));
    }
    if ranges.len() > 128 {
        return Err(DocError::bad("单次拆分最多输出 128 份文件"));
    }
    let mut outputs = Vec::with_capacity(ranges.len());
    for group in ranges {
        outputs.push(extractPagesToNewPdf(sourceBytes, password, group)?);
    }
    Ok(outputs)
}

/// 单个待合并源描述。
pub struct MergePdfSource<'a> {
    pub bytes: &'a [u8],
    pub password: Option<&'a str>,
    /// 可选 1-based 页码子集；`None` 或空数组表示合并该文档全部页面。
    pub pages: Option<&'a [u32]>,
}

/// 合并多份 PDF 为一份全新纯净 PDF：对象重编号去冲突、固化页面继承属性、统一 `/Pages` 页树并丢弃未引用对象（`pdf.pageMerge`）。
pub fn mergePdfDocuments(sources: &[MergePdfSource<'_>]) -> Result<Vec<u8>, DocError> {
    if sources.is_empty() {
        return Err(DocError::bad("合并源 PDF 列表不能为空"));
    }
    if sources.len() > maxMergeSources {
        return Err(DocError::bad("单次合并最多支持 64 份 PDF 文档"));
    }

    let mut merged = Document::with_version("1.7");
    let catalogId = merged.new_object_id();
    let pagesId = merged.new_object_id();
    let mut mergedPageIds: Vec<ObjectId> = Vec::new();
    let mut cumulativeObjects: usize = 2;

    for src in sources {
        let mut doc = loadAndDecryptForRewrite(src.bytes, src.password.unwrap_or(""))?;
        let allPages = collectDocumentPageIds(&doc)?;
        if allPages.is_empty() {
            continue;
        }
        let chosenPages: Vec<ObjectId> = match src.pages {
            Some(list) if !list.is_empty() => {
                let mut v = Vec::with_capacity(list.len());
                for &p in list {
                    if p == 0 || (p as usize) > allPages.len() {
                        return Err(DocError::bad(format!(
                            "合并源页码越界：{p}（总页数 {}）",
                            allPages.len()
                        )));
                    }
                    v.push(allPages[(p - 1) as usize]);
                }
                v
            }
            _ => allPages,
        };

        // 先将所选页面的继承属性固化，再只拷贝这些页面可达的对象子图，避免整份源文档冗余对象进入结果
        materializeInheritedPageProps(&mut doc, &chosenPages);
        let chosenSet: HashSet<ObjectId> = chosenPages.iter().copied().collect();
        let reachable = collectReachableFromSeeds(&doc, &chosenPages, Some(&chosenSet))?;
        cumulativeObjects = cumulativeObjects.saturating_add(reachable.len());
        if cumulativeObjects > maxRewriteObjects {
            return Err(DocError::new(
                400,
                "RESOURCE_LIMIT",
                "合并后的 PDF 对象总数超过安全上限（250,000）",
            ));
        }

        let mut idMap: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        for &oldId in &reachable {
            let newId = merged.new_object_id();
            idMap.insert(oldId, newId);
        }

        for &oldId in &reachable {
            if let Some(obj) = doc.objects.get(&oldId) {
                let mut cloned = obj.clone();
                remapReferencesInObject(&mut cloned, &idMap);
                let newId = idMap[&oldId];
                merged.objects.insert(newId, cloned);
            }
        }

        let mut seenNewPages: HashSet<ObjectId> = HashSet::new();
        for oldPageId in chosenPages {
            let baseNewPageId = idMap[&oldPageId];
            let targetPageId = if seenNewPages.insert(baseNewPageId) {
                baseNewPageId
            } else {
                cumulativeObjects = cumulativeObjects.saturating_add(1);
                if cumulativeObjects > maxRewriteObjects {
                    return Err(DocError::new(
                        400,
                        "RESOURCE_LIMIT",
                        "合并后的 PDF 对象总数超过安全上限（250,000）",
                    ));
                }
                let dupId = merged.new_object_id();
                if let Some(clonedPage) = merged.objects.get(&baseNewPageId).cloned() {
                    merged.objects.insert(dupId, clonedPage);
                }
                dupId
            };
            if let Ok(pageDict) = merged
                .get_object_mut(targetPageId)
                .and_then(Object::as_dict_mut)
            {
                pageDict.set("Parent", Object::Reference(pagesId));
                // 移除跨文档失效的 /StructParents 与交互表单外链，保留页面内容与批注外观
                pageDict.remove(b"StructParents");
            }
            mergedPageIds.push(targetPageId);
        }
    }

    if mergedPageIds.is_empty() {
        return Err(DocError::bad("待合并的 PDF 文档均不包含有效页面"));
    }

    let mut pagesDict = Dictionary::new();
    pagesDict.set("Type", Object::Name(b"Pages".to_vec()));
    pagesDict.set(
        "Kids",
        Object::Array(mergedPageIds.iter().map(|&id| Object::Reference(id)).collect()),
    );
    pagesDict.set("Count", Object::Integer(mergedPageIds.len() as i64));
    merged
        .objects
        .insert(pagesId, Object::Dictionary(pagesDict));

    let mut catalogDict = Dictionary::new();
    catalogDict.set("Type", Object::Name(b"Catalog".to_vec()));
    catalogDict.set("Pages", Object::Reference(pagesId));
    merged
        .objects
        .insert(catalogId, Object::Dictionary(catalogDict));
    merged.trailer.set("Root", Object::Reference(catalogId));

    merged.renumber_objects();
    merged.compress();
    let mut out = Vec::new();
    merged
        .save_to(&mut out)
        .map_err(|e| DocError::bad(format!("写出合并 PDF 失败：{e}")))?;
    Ok(out)
}

fn loadAndDecryptForRewrite(bytes: &[u8], password: &str) -> Result<Document, DocError> {
    let mut loadOpts = lopdf::LoadOptions::with_password(password);
    loadOpts.max_decompressed_size = Some(maxRewriteStreamDecompressBytes);
    let mut doc = Document::load_mem_with_options(bytes, loadOpts).map_err(|err| match err {
        lopdf::Error::InvalidPassword | lopdf::Error::Decryption(_) => {
            if password.is_empty() {
                DocError::encrypted("PDF 已加密，需要提供密码才能执行重写/提取/合并")
            } else {
                DocError::encrypted("PDF 密码不正确，无法执行重写/提取/合并")
            }
        }
        lopdf::Error::Decompress(_) => DocError::new(
            400,
            "RESOURCE_LIMIT",
            "PDF 内部对象流解压体积超过 64 MiB 安全上限",
        ),
        _ => DocError::new(400, "MALFORMED", "PDF 文件结构无效，无法执行重写"),
    })?;
    if doc.is_encrypted() {
        doc.decrypt(password).map_err(|_| {
            if password.is_empty() {
                DocError::encrypted("PDF 已加密，需要提供密码才能执行重写/提取/合并")
            } else {
                DocError::encrypted("PDF 密码不正确，无法执行重写/提取/合并")
            }
        })?;
    }
    Ok(doc)
}

fn stripDocMdpPerms(doc: &mut Document) {
    if let Ok(rootId) = doc.trailer.get(b"Root").and_then(Object::as_reference)
        && let Ok(rootDict) = doc.get_object_mut(rootId).and_then(Object::as_dict_mut)
    {
        rootDict.remove(b"Perms");
    }
}

/// 在可达性剪枝前清理 `/AcroForm /Fields` 中指向已删除页面的控件，避免已删页面上的表单控件残留。
fn pruneDeletedPageAcroFormFields(doc: &mut Document, keptPages: &HashSet<ObjectId>) {
    let Ok(rootId) = doc.trailer.get(b"Root").and_then(Object::as_reference) else {
        return;
    };
    let acroFormLoc = match doc
        .get_object(rootId)
        .and_then(Object::as_dict)
        .and_then(|d| d.get(b"AcroForm"))
    {
        Ok(Object::Reference(id)) => Some(Some(*id)),
        Ok(Object::Dictionary(_)) => Some(None),
        _ => None,
    };
    let Some(acroFormIdOpt) = acroFormLoc else {
        return;
    };

    // 收集所有存活页 `/Annots` 引用的对象，作为合法留存控件白名单补充
    let mut keptPageAnnots: HashSet<ObjectId> = HashSet::new();
    for &pid in keptPages {
        if let Ok(pDict) = doc.get_object(pid).and_then(Object::as_dict)
            && let Ok(annotsObj) = pDict.get(b"Annots")
        {
            let arrOpt = match annotsObj {
                Object::Array(a) => Some(a.as_slice()),
                Object::Reference(r) => doc.get_object(*r).and_then(Object::as_array).ok().map(Vec::as_slice),
                _ => None,
            };
            if let Some(arr) = arrOpt {
                for item in arr {
                    if let Ok(aid) = item.as_reference() {
                        keptPageAnnots.insert(aid);
                    }
                }
            }
        }
    }

    let mut survivingFieldIds: HashSet<ObjectId> = HashSet::new();
    let mut visited: HashSet<ObjectId> = HashSet::new();

    let fieldsRefId = match acroFormIdOpt {
        Some(afId) => doc
            .get_object(afId)
            .and_then(Object::as_dict)
            .and_then(|d| d.get(b"Fields"))
            .and_then(Object::as_reference)
            .ok(),
        None => doc
            .get_object(rootId)
            .and_then(Object::as_dict)
            .and_then(|d| d.get(b"AcroForm"))
            .and_then(Object::as_dict)
            .and_then(|d| d.get(b"Fields"))
            .and_then(Object::as_reference)
            .ok(),
    };

    let rawFields: Vec<Object> = match fieldsRefId {
        Some(fid) => doc
            .get_object(fid)
            .and_then(Object::as_array)
            .cloned()
            .unwrap_or_default(),
        None => match acroFormIdOpt {
            Some(afId) => doc
                .get_object(afId)
                .and_then(Object::as_dict)
                .and_then(|d| d.get(b"Fields"))
                .and_then(Object::as_array)
                .cloned()
                .unwrap_or_default(),
            None => doc
                .get_object(rootId)
                .and_then(Object::as_dict)
                .and_then(|d| d.get(b"AcroForm"))
                .and_then(Object::as_dict)
                .and_then(|d| d.get(b"Fields"))
                .and_then(Object::as_array)
                .cloned()
                .unwrap_or_default(),
        },
    };
    let keptFields: Vec<Object> = rawFields
        .into_iter()
        .filter(|item| {
            item.as_reference().ok().is_some_and(|fid| {
                pruneFieldTreeForKeptPages(
                    doc,
                    fid,
                    keptPages,
                    &keptPageAnnots,
                    &mut visited,
                    &mut survivingFieldIds,
                )
            })
        })
        .collect();

    if let Some(fid) = fieldsRefId {
        if let Ok(arr) = doc.get_object_mut(fid).and_then(Object::as_array_mut) {
            *arr = keptFields;
        }
    } else if let Some(afId) = acroFormIdOpt {
        if let Ok(afDict) = doc.get_object_mut(afId).and_then(Object::as_dict_mut) {
            afDict.set("Fields", Object::Array(keptFields));
        }
    } else if let Ok(rootDict) = doc.get_object_mut(rootId).and_then(Object::as_dict_mut)
        && let Ok(afDict) = rootDict.get_mut(b"AcroForm").and_then(Object::as_dict_mut)
    {
        afDict.set("Fields", Object::Array(keptFields));
    }

    // 同步清理 /AcroForm /CO（计算顺序数组），防止已删页控件借 /CO 被重新拉回可达图
    let coRefId = match acroFormIdOpt {
        Some(afId) => doc
            .get_object(afId)
            .and_then(Object::as_dict)
            .and_then(|d| d.get(b"CO"))
            .and_then(Object::as_reference)
            .ok(),
        None => doc
            .get_object(rootId)
            .and_then(Object::as_dict)
            .and_then(|d| d.get(b"AcroForm"))
            .and_then(Object::as_dict)
            .and_then(|d| d.get(b"CO"))
            .and_then(Object::as_reference)
            .ok(),
    };
    if let Some(cid) = coRefId {
        if let Ok(arr) = doc.get_object_mut(cid).and_then(Object::as_array_mut) {
            arr.retain(|item| {
                item.as_reference()
                    .ok()
                    .is_some_and(|id| survivingFieldIds.contains(&id))
            });
        }
    } else if let Some(afId) = acroFormIdOpt {
        if let Ok(afDict) = doc.get_object_mut(afId).and_then(Object::as_dict_mut)
            && let Ok(arr) = afDict.get_mut(b"CO").and_then(Object::as_array_mut)
        {
            arr.retain(|item| {
                item.as_reference()
                    .ok()
                    .is_some_and(|id| survivingFieldIds.contains(&id))
            });
        }
    } else if let Ok(rootDict) = doc.get_object_mut(rootId).and_then(Object::as_dict_mut)
        && let Ok(afDict) = rootDict.get_mut(b"AcroForm").and_then(Object::as_dict_mut)
        && let Ok(arr) = afDict.get_mut(b"CO").and_then(Object::as_array_mut)
    {
        arr.retain(|item| {
            item.as_reference()
                .ok()
                .is_some_and(|id| survivingFieldIds.contains(&id))
        });
    }
}

/// 递归剪枝 `/AcroForm` 字段树（含多层嵌套与跨页容器 `/Kids`），物理移除所有落在已删页上的表单控件。
fn pruneFieldTreeForKeptPages(
    doc: &mut Document,
    fid: ObjectId,
    keptPages: &HashSet<ObjectId>,
    keptPageAnnots: &HashSet<ObjectId>,
    visited: &mut HashSet<ObjectId>,
    surviving: &mut HashSet<ObjectId>,
) -> bool {
    if !visited.insert(fid) {
        return surviving.contains(&fid);
    }
    let (pRef, hasRect, isWidget, kidsInfo) = {
        let Ok(fDict) = doc.get_object(fid).and_then(Object::as_dict) else {
            return false;
        };
        let pRef = fDict.get(b"P").and_then(Object::as_reference).ok();
        let hasRect = fDict.has(b"Rect");
        let isWidget = fDict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget");
        let kidsInfo = match fDict.get(b"Kids").ok() {
            Some(Object::Array(a)) => Some((None, a.clone())),
            Some(Object::Reference(r)) => doc
                .get_object(*r)
                .and_then(Object::as_array)
                .ok()
                .map(|a| (Some(*r), a.clone())),
            _ => None,
        };
        (pRef, hasRect, isWidget, kidsInfo)
    };

    if let Some((kidsRefId, rawKids)) = kidsInfo {
        let mut keptKids = Vec::with_capacity(rawKids.len());
        for item in rawKids {
            match item {
                Object::Reference(kidId) => {
                    if pruneFieldTreeForKeptPages(
                        doc,
                        kidId,
                        keptPages,
                        keptPageAnnots,
                        visited,
                        surviving,
                    ) {
                        keptKids.push(Object::Reference(kidId));
                    }
                }
                Object::Dictionary(ref kd) => {
                    let inlineKept = kd
                        .get(b"P")
                        .and_then(Object::as_reference)
                        .ok()
                        .is_some_and(|pr| keptPages.contains(&pr));
                    if inlineKept {
                        keptKids.push(item);
                    }
                }
                _ => {}
            }
        }
        if let Some(kidArrId) = kidsRefId {
            if let Ok(arr) = doc.get_object_mut(kidArrId).and_then(Object::as_array_mut) {
                *arr = keptKids.clone();
            }
        } else if let Ok(fDict) = doc.get_object_mut(fid).and_then(Object::as_dict_mut) {
            fDict.set("Kids", Object::Array(keptKids.clone()));
        }
        let selfOnKeptPage = pRef.is_some_and(|pr| keptPages.contains(&pr))
            || keptPageAnnots.contains(&fid);
        let keep = !keptKids.is_empty() || selfOnKeptPage;
        if keep {
            surviving.insert(fid);
        }
        return keep;
    }

    let keep = if let Some(pr) = pRef {
        keptPages.contains(&pr)
    } else if keptPageAnnots.contains(&fid) {
        true
    } else {
        !hasRect && !isWidget
    };
    if keep {
        surviving.insert(fid);
    }
    keep
}

fn collectDocumentPageIds(doc: &Document) -> Result<Vec<ObjectId>, DocError> {
    let rootId = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| DocError::new(400, "MALFORMED", "PDF 缺少 Catalog 根对象"))?;
    let pagesId = doc
        .get_object(rootId)
        .and_then(Object::as_dict)
        .and_then(|d| d.get(b"Pages"))
        .and_then(Object::as_reference)
        .map_err(|_| DocError::new(400, "MALFORMED", "PDF 缺少 /Pages 对象"))?;

    let mut out = Vec::new();
    let mut visited = HashSet::new();
    walkDocPages(doc, pagesId, 0, &mut visited, &mut out)?;
    Ok(out)
}

fn walkDocPages(
    doc: &Document,
    nodeId: ObjectId,
    depth: usize,
    visited: &mut HashSet<ObjectId>,
    out: &mut Vec<ObjectId>,
) -> Result<(), DocError> {
    if depth >= 64 || !visited.insert(nodeId) {
        return Err(DocError::new(400, "MALFORMED", "PDF 页树存在循环引用或深度越限"));
    }
    let Ok(dict) = doc.get_object(nodeId).and_then(Object::as_dict) else {
        return Ok(());
    };
    if dict
        .get(b"Type")
        .ok()
        .and_then(|o| o.as_name().ok())
        == Some(b"Page")
    {
        out.push(nodeId);
        return Ok(());
    }
    if let Ok(kidsObj) = dict.get(b"Kids") {
        let kids = match kidsObj {
            Object::Array(a) => a.as_slice(),
            Object::Reference(r) => doc
                .get_object(*r)
                .and_then(Object::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            _ => &[],
        };
        for kid in kids {
            if let Ok(kidId) = kid.as_reference() {
                walkDocPages(doc, kidId, depth + 1, visited, out)?;
            }
        }
    }
    Ok(())
}

fn materializeInheritedPageProps(doc: &mut Document, pageIds: &[ObjectId]) {
    for &pid in pageIds {
        let mut mediaBox = None;
        let mut cropBox = None;
        let mut rotate = None;
        let mut resources = None;
        let mut cur = Some(pid);
        let mut guard = 0usize;
        while let Some(id) = cur
            && guard < 64
        {
            guard += 1;
            let Ok(d) = doc.get_object(id).and_then(Object::as_dict) else {
                break;
            };
            if mediaBox.is_none()
                && let Ok(v) = d.get(b"MediaBox")
            {
                mediaBox = Some(v.clone());
            }
            if cropBox.is_none()
                && let Ok(v) = d.get(b"CropBox")
            {
                cropBox = Some(v.clone());
            }
            if rotate.is_none()
                && let Ok(v) = d.get(b"Rotate")
            {
                rotate = Some(v.clone());
            }
            if resources.is_none()
                && let Ok(v) = d.get(b"Resources")
            {
                resources = Some(v.clone());
            }
            cur = d.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
        }
        if let Ok(pDict) = doc.get_object_mut(pid).and_then(Object::as_dict_mut) {
            if !pDict.has(b"MediaBox")
                && let Some(mb) = mediaBox
            {
                pDict.set("MediaBox", mb);
            }
            if !pDict.has(b"CropBox")
                && let Some(cb) = cropBox
            {
                pDict.set("CropBox", cb);
            }
            if !pDict.has(b"Rotate")
                && let Some(rot) = rotate
            {
                pDict.set("Rotate", rot);
            }
            if !pDict.has(b"Resources")
                && let Some(res) = resources
            {
                pDict.set("Resources", res);
            }
        }
    }
}

fn rewriteDocumentPagesList(doc: &mut Document, orderedPages: &[ObjectId]) -> Result<(), DocError> {
    let rootId = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| DocError::new(400, "MALFORMED", "PDF 缺少 Catalog"))?;
    let pagesId = doc
        .get_object(rootId)
        .and_then(Object::as_dict)
        .and_then(|d| d.get(b"Pages"))
        .and_then(Object::as_reference)
        .map_err(|_| DocError::new(400, "MALFORMED", "PDF 缺少 /Pages"))?;

    for &pid in orderedPages {
        if let Ok(pDict) = doc.get_object_mut(pid).and_then(Object::as_dict_mut) {
            pDict.set("Parent", Object::Reference(pagesId));
        }
    }
    if let Ok(pagesDict) = doc.get_object_mut(pagesId).and_then(Object::as_dict_mut) {
        pagesDict.set(
            "Kids",
            Object::Array(orderedPages.iter().map(|&id| Object::Reference(id)).collect()),
        );
        pagesDict.set("Count", Object::Integer(orderedPages.len() as i64));
    }
    Ok(())
}

/// 从 trailer `/Root` 与 `/Info` 出发做 BFS 可达性标记，彻底剪除已删除页面及不可达流/对象，
/// 并在 `renumber_objects()` 之前清除全部残留悬空引用，防止重编号把悬空 ID 错绑到其他存活对象。
fn pruneUnreachableObjects(
    doc: &mut Document,
    allowedPages: Option<&HashSet<ObjectId>>,
) -> Result<(), DocError> {
    let mut seeds = Vec::new();
    for key in [b"Root".as_slice(), b"Info".as_slice()] {
        if let Ok(r) = doc.trailer.get(key).and_then(Object::as_reference) {
            seeds.push(r);
        }
    }
    let reachable = collectReachableFromSeeds(doc, &seeds, allowedPages)?;
    doc.objects.retain(|id, _| reachable.contains(id));
    stripDanglingReferencesInDoc(doc);
    Ok(())
}

fn stripDanglingReferencesInDoc(doc: &mut Document) {
    let liveIds: HashSet<ObjectId> = doc.objects.keys().copied().collect();
    // 1. 清理 trailer 悬空引用
    let mut deadTrailerKeys = Vec::new();
    for (k, v) in doc.trailer.iter_mut() {
        if let Object::Reference(id) = v
            && !liveIds.contains(id)
        {
            deadTrailerKeys.push(k.clone());
        } else {
            stripDanglingRefsInObject(v, &liveIds, 0);
        }
    }
    for k in deadTrailerKeys {
        doc.trailer.remove(&k);
    }
    // 2. 清理所有存活对象内部的悬空引用
    for obj in doc.objects.values_mut() {
        stripDanglingRefsInObject(obj, &liveIds, 0);
    }
}

fn arrayHasDeadRef(arr: &[Object], liveIds: &HashSet<ObjectId>) -> bool {
    arr.iter()
        .any(|item| matches!(item, Object::Reference(id) if !liveIds.contains(id)))
}

fn stripDanglingRefsInObject(obj: &mut Object, liveIds: &HashSet<ObjectId>, depth: usize) {
    if depth >= 64 {
        return;
    }
    match obj {
        Object::Array(arr) => {
            arr.retain(|item| !matches!(item, Object::Reference(id) if !liveIds.contains(id)));
            for item in arr.iter_mut() {
                stripDanglingRefsInObject(item, liveIds, depth + 1);
            }
        }
        Object::Dictionary(dict) => {
            let mut dropKeys = Vec::new();
            for (k, v) in dict.iter_mut() {
                if let Object::Reference(id) = v
                    && !liveIds.contains(id)
                {
                    dropKeys.push(k.clone());
                    continue;
                }
                // /Dest、/D（间接 /GoTo 动作字典）或内联 /A 指向已删除页时整键移除，避免留下无页码的残缺 Dest 数组
                if (k == b"Dest" || k == b"D")
                    && let Object::Array(arr) = v
                    && arrayHasDeadRef(arr, liveIds)
                {
                    dropKeys.push(k.clone());
                    continue;
                }
                if k == b"A"
                    && let Object::Dictionary(act) = v
                    && act.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo")
                    && let Ok(Object::Array(dArr)) = act.get(b"D")
                    && arrayHasDeadRef(dArr, liveIds)
                {
                    dropKeys.push(k.clone());
                    continue;
                }
                stripDanglingRefsInObject(v, liveIds, depth + 1);
            }
            for k in dropKeys {
                dict.remove(&k);
            }
        }
        Object::Stream(st) => {
            let mut dropKeys = Vec::new();
            for (k, v) in st.dict.iter_mut() {
                if let Object::Reference(id) = v
                    && !liveIds.contains(id)
                {
                    dropKeys.push(k.clone());
                    continue;
                }
                stripDanglingRefsInObject(v, liveIds, depth + 1);
            }
            for k in dropKeys {
                st.dict.remove(&k);
            }
        }
        _ => {}
    }
}

fn collectReachableFromSeeds(
    doc: &Document,
    seeds: &[ObjectId],
    allowedPages: Option<&HashSet<ObjectId>>,
) -> Result<HashSet<ObjectId>, DocError> {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for &s in seeds {
        if visited.insert(s) {
            queue.push_back(s);
        }
    }
    while let Some(id) = queue.pop_front() {
        if visited.len() > maxRewriteObjects {
            return Err(DocError::new(
                400,
                "RESOURCE_LIMIT",
                "PDF 对象数量超过整份重写安全上限",
            ));
        }
        let Some(obj) = doc.objects.get(&id) else {
            continue;
        };
        let mut refs = Vec::new();
        collectRefsInObject(obj, &mut refs, 0);
        for r in refs {
            if !doc.objects.contains_key(&r) {
                continue;
            }
            if let Some(allowed) = allowedPages
                && isPageObject(doc, r)
                && !allowed.contains(&r)
            {
                // 即使旧书签或旧表单字段仍引用已删除页，也拒绝将其拉回可达图
                continue;
            }
            if visited.insert(r) {
                queue.push_back(r);
            }
        }
    }
    Ok(visited)
}

fn isPageObject(doc: &Document, id: ObjectId) -> bool {
    doc.objects
        .get(&id)
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get(b"Type").ok())
        .and_then(|t| t.as_name().ok())
        == Some(b"Page")
}

fn collectRefsInObject(obj: &Object, out: &mut Vec<ObjectId>, depth: usize) {
    if depth >= 64 {
        return;
    }
    match obj {
        Object::Reference(id) => out.push(*id),
        Object::Array(arr) => {
            for item in arr {
                collectRefsInObject(item, out, depth + 1);
            }
        }
        Object::Dictionary(dict) => {
            let isPageTreeNode = matches!(
                dict.get(b"Type").and_then(Object::as_name).ok(),
                Some(b"Page") | Some(b"Pages")
            );
            for (k, v) in dict.iter() {
                // 仅在 /Page 与 /Pages 节点上跳过指向原父页树的 /Parent（防止合并不相干兄弟页），其他对象正常遍历
                if isPageTreeNode && k == b"Parent" {
                    continue;
                }
                collectRefsInObject(v, out, depth + 1);
            }
        }
        Object::Stream(st) => {
            for (_, v) in st.dict.iter() {
                collectRefsInObject(v, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn remapReferencesInObject(obj: &mut Object, map: &BTreeMap<ObjectId, ObjectId>) {
    remapReferencesInner(obj, map, 0);
}

fn remapReferencesInner(obj: &mut Object, map: &BTreeMap<ObjectId, ObjectId>, depth: usize) {
    if depth >= 64 {
        return;
    }
    match obj {
        Object::Reference(id) => {
            if let Some(&mapped) = map.get(id) {
                *id = mapped;
            }
        }
        Object::Array(arr) => {
            arr.retain(|item| !matches!(item, Object::Reference(id) if !map.contains_key(id)));
            for item in arr.iter_mut() {
                remapReferencesInner(item, map, depth + 1);
            }
        }
        Object::Dictionary(dict) => {
            let mut dropKeys = Vec::new();
            for (k, v) in dict.iter_mut() {
                if let Object::Reference(id) = v
                    && !map.contains_key(id)
                {
                    dropKeys.push(k.clone());
                    continue;
                }
                if (k == b"Dest" || k == b"D")
                    && let Object::Array(arr) = v
                    && arr
                        .iter()
                        .any(|item| matches!(item, Object::Reference(id) if !map.contains_key(id)))
                {
                    dropKeys.push(k.clone());
                    continue;
                }
                if k == b"A"
                    && let Object::Dictionary(act) = v
                    && act.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo")
                    && let Ok(Object::Array(dArr)) = act.get(b"D")
                    && dArr
                        .iter()
                        .any(|item| matches!(item, Object::Reference(id) if !map.contains_key(id)))
                {
                    dropKeys.push(k.clone());
                    continue;
                }
                remapReferencesInner(v, map, depth + 1);
            }
            for k in dropKeys {
                dict.remove(&k);
            }
        }
        Object::Stream(st) => {
            let mut dropKeys = Vec::new();
            for (k, v) in st.dict.iter_mut() {
                if let Object::Reference(id) = v
                    && !map.contains_key(id)
                {
                    dropKeys.push(k.clone());
                    continue;
                }
                remapReferencesInner(v, map, depth + 1);
            }
            for k in dropKeys {
                st.dict.remove(&k);
            }
        }
        _ => {}
    }
}
