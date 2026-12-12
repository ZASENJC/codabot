//! PDF 数字签名与 DocMDP 权限检测（`docs/codaDocsPdfDesign.md` §4.3，`CDP-D6`）。
//!
//! 职责边界：
//! - 不做签名签署与加密学验签；
//! - 只检测文档是否含有效数字签名（`/FT /Sig` 且存在非空 `/V` 字典）与 `/Perms /DocMDP` / `/TransformParams /P` 权限级别；
//! - 按 `P` 值判定当前会话编辑是否超出签名许可，保存前返回明确中文提示并禁止原位整份重写。

use crate::pdf::outline::dictString;
use hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, ObjectIdentifier},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const maxSigWalkDepth: usize = 64;
const maxSigFields: usize = 256;

/// 当前编辑操作对数字签名与 DocMDP 的影响级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum PdfEditImpact {
    #[default]
    None,
    /// 仅填写表单（DocMDP P >= 2 允许）
    FormFillOnly,
    /// 增删改批注与填表（DocMDP P >= 3 允许）
    AnnotAndForm,
    /// 页面旋转/重排/删除/水印/书签/元数据/表单拍平（任何 DocMDP 均超限）
    StructuralOrContent,
}

/// PDF 数字签名与 DocMDP 检测摘要。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfSignatureSummary {
    pub hasSignatures: bool,
    pub signatureCount: u32,
    /// DocMDP 权限级别：`1` 禁止改动、`2` 允许填表与签名、`3` 允许填表/签名/批注；无 DocMDP 认证时为 `None`。
    pub docMdpPermission: Option<u8>,
    pub fieldNames: Vec<String>,
    pub warning: Option<String>,
}

impl PdfSignatureSummary {
    /// 根据本次编辑的影响级别判断是否会触发签名变更提示；返回 `Some(中文提示)` 表示需要主人确认或另存副本。
    pub fn warningForImpact(&self, impact: PdfEditImpact) -> Option<String> {
        if !self.hasSignatures || impact == PdfEditImpact::None {
            return None;
        }
        match self.docMdpPermission {
            Some(1) => Some(
                "该 PDF 包含认证数字签名（DocMDP P=1，不允许任何改动），保存后签名将显示为文档已更改；请确认继续增量保存或另存副本"
                    .to_owned(),
            ),
            Some(2) => {
                if impact > PdfEditImpact::FormFillOnly {
                    Some(
                        "该 PDF 包含认证数字签名（DocMDP P=2，仅允许填表与签名），本次改动超出许可范围，保存后签名将显示为文档已更改；请确认继续增量保存或另存副本"
                            .to_owned(),
                    )
                } else {
                    None
                }
            }
            Some(3) => {
                if impact > PdfEditImpact::AnnotAndForm {
                    Some(
                        "该 PDF 包含认证数字签名（DocMDP P=3，仅允许填表与批注），本次改动超出许可范围，保存后签名将显示为文档已更改；请确认继续增量保存或另存副本"
                            .to_owned(),
                    )
                } else {
                    None
                }
            }
            _ => Some(
                "该 PDF 包含数字签名，保存后签名将显示为文档已更改；请确认继续增量保存或另存副本"
                    .to_owned(),
            ),
        }
    }
}

/// 检测 `hayro_syntax::Pdf` 中的数字签名与 DocMDP 权限（带环引用保护与深度上限 ≤ 64）。
pub fn inspectPdfSignatures(pdf: &Pdf) -> PdfSignatureSummary {
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return PdfSignatureSummary::default();
    };

    let mut fieldNames = Vec::new();
    let mut docMdpPerm: Option<u8> = None;
    let mut hasPermsDocMdp = false;
    let mut visited = HashSet::new();

    // 1. 检查 Catalog /Perms /DocMDP（即使缺少 /Reference 或不在 /AcroForm /Fields 中，也视作已认证签名文档）
    if let Some(perms) = root.get::<Dict<'_>>(b"Perms")
        && let Some(docMdpSig) = perms.get::<Dict<'_>>(b"DocMDP")
    {
        hasPermsDocMdp = true;
        if let Some(p) = extractDocMdpP(&docMdpSig) {
            docMdpPerm = Some(match docMdpPerm {
                Some(prev) => prev.min(p),
                None => p,
            });
        }
    }

    // 2. 遍历 /AcroForm /Fields 找所有已签署的 /FT /Sig 字段
    if let Some(acroForm) = root.get::<Dict<'_>>(b"AcroForm")
        && let Some(fieldsArr) = acroForm.get::<Array<'_>>(b"Fields")
    {
        for field in fieldsArr.iter::<Dict<'_>>() {
            walkSigField(
                &field,
                "",
                None,
                0,
                &mut visited,
                &mut fieldNames,
                &mut docMdpPerm,
            );
            if fieldNames.len() >= maxSigFields {
                break;
            }
        }
    }

    let signatureCount = fieldNames.len() as u32;
    let hasSignatures = signatureCount > 0 || hasPermsDocMdp || docMdpPerm.is_some();
    let warning = if !hasSignatures {
        None
    } else if let Some(p) = docMdpPerm {
        Some(format!(
            "文档包含数字签名（DocMDP P={p}），编辑保存将采用增量追加以不改写已签名字节区间"
        ))
    } else {
        Some("文档包含数字签名，保存后签名可能显示为文档已更改（仅支持增量追加或另存副本）".to_owned())
    };

    PdfSignatureSummary {
        hasSignatures,
        signatureCount: signatureCount.max(u32::from(hasSignatures)),
        docMdpPermission: docMdpPerm,
        fieldNames,
        warning,
    }
}

fn walkSigField(
    dict: &Dict<'_>,
    parentName: &str,
    inheritedFt: Option<&str>,
    depth: usize,
    visited: &mut HashSet<ObjectIdentifier>,
    fieldNames: &mut Vec<String>,
    docMdpPerm: &mut Option<u8>,
) {
    if depth >= maxSigWalkDepth || fieldNames.len() >= maxSigFields {
        return;
    }
    if let Some(id) = dict.obj_id()
        && !visited.insert(id)
    {
        return;
    }

    let partial = dictString(dict, b"T").unwrap_or_default();
    let fullName = match (parentName.is_empty(), partial.is_empty()) {
        (true, true) => String::new(),
        (true, false) => partial,
        (false, true) => parentName.to_owned(),
        (false, false) => format!("{parentName}.{partial}"),
    };
    let ownFt = dict.get::<Name<'_>>(b"FT").map(|n| n.as_str().to_owned());
    let effectiveFt = ownFt.as_deref().or(inheritedFt);

    if effectiveFt == Some("Sig")
        && let Some(sigDict) = dict.get::<Dict<'_>>(b"V")
    {
        let isSigned = sigDict.contains_key(b"ByteRange")
            || sigDict.contains_key(b"Contents")
            || sigDict
                .get::<Name<'_>>(b"Type")
                .is_some_and(|t| t.as_str() == "Sig");
        if isSigned {
            let label = if fullName.is_empty() {
                format!("Signature{}", fieldNames.len() + 1)
            } else {
                fullName.clone()
            };
            fieldNames.push(label);
            if let Some(p) = extractDocMdpP(&sigDict) {
                *docMdpPerm = Some(match *docMdpPerm {
                    Some(prev) => prev.min(p),
                    None => p,
                });
            }
        }
    }

    if let Some(kids) = dict.get::<Array<'_>>(b"Kids") {
        for kid in kids.iter::<Dict<'_>>() {
            walkSigField(
                &kid,
                &fullName,
                effectiveFt,
                depth + 1,
                visited,
                fieldNames,
                docMdpPerm,
            );
            if fieldNames.len() >= maxSigFields {
                break;
            }
        }
    }
}

fn extractDocMdpP(sigDict: &Dict<'_>) -> Option<u8> {
    let refs = sigDict.get::<Array<'_>>(b"Reference")?;
    let mut strictest: Option<u8> = None;
    for item in refs.iter::<Dict<'_>>().take(16) {
        let method = item
            .get::<Name<'_>>(b"TransformMethod")
            .map(|n| n.as_str().to_owned())
            .unwrap_or_default();
        if method == "DocMDP" {
            let p = item
                .get::<Dict<'_>>(b"TransformParams")
                .and_then(|tp| tp.get::<i64>(b"P"))
                .unwrap_or(2)
                .clamp(1, 3) as u8;
            strictest = Some(match strictest {
                Some(prev) => prev.min(p),
                None => p,
            });
        }
    }
    strictest
}
