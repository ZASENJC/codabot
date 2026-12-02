//! Zotero 桌面本机只读桥接路由（受限配对与接力设备禁止读取本地 Zotero 附件和题录库）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    isDesktopLocalOwner, mapScienceError, paperMetaToApiJson, relayIdentityFor,
    requireAuthorizedWriteLease, requireDesktopLocalOwner, requireDirectoryField,
    requireModelAuthority, resolveAuthorizedDir,
};
use crate::{
    routes::{Caller, Control, Fail, invalidField},
    science::modelBridge::AuthorityScienceVisionClient,
};
use coda_science::{
    ocr::{ImportPaperOptions, OcrMode, PaperImportServices, PaperImportSource, importPaperIntoWorkspace},
    zotero::{ZoteroItem, queryZoteroLibrary, zoteroStatus},
};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

fn optionalDataDir(input: &Map<String, Value>) -> Option<PathBuf> {
    input
        .get("dataDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn mapZoteroItem(item: ZoteroItem) -> Value {
    let primaryPdf = item.attachments.iter().find(|a| {
        a.exists
            && a.contentType
                .as_deref()
                .is_none_or(|c| c.to_ascii_lowercase().contains("pdf"))
    });
    let pdfPath = primaryPdf.and_then(|a| a.resolvedPath.clone());
    let pdfName = pdfPath
        .as_deref()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .map(str::to_owned);
    json!({
        "key": item.itemKey,
        "title": item.title,
        "authors": item.authors,
        "year": item.year,
        "venue": item.venue,
        "doi": item.doi,
        "itemType": item.itemType,
        "hasPdf": primaryPdf.is_some(),
        "pdfPath": pdfPath,
        "pdfName": pdfName,
        "abstractText": item.abstractText,
        "tags": item.tags,
    })
}

pub(super) async fn status(caller: &Caller, input: &Map<String, Value>) -> Result<Value, Fail> {
    if !isDesktopLocalOwner(caller) {
        return Ok(json!({
            "detected": false,
            "localApiAvailable": false,
            "message": "Zotero 本机只读桥接仅限桌面客户端本机访问，当前连接不可读取本机 Zotero 数据",
        }));
    }
    let dir = optionalDataDir(input);
    let st = zoteroStatus(dir.as_deref()).await;
    Ok(json!({
        "detected": st.available,
        "dataDir": st.dataDir,
        "localApiAvailable": st.runningLocalApi,
        "collectionCount": st.collectionCount,
        "itemCount": st.itemCount,
        "message": st.message,
    }))
}

pub(super) async fn collections(
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    requireDesktopLocalOwner(caller, "仅限桌面本机访问 Zotero 分类")?;
    let dir = optionalDataDir(input);
    let resp = queryZoteroLibrary(dir.as_deref(), None, None, 1)
        .await
        .map_err(mapScienceError)?;
    let out: Vec<Value> = resp
        .collections
        .into_iter()
        .map(|c| {
            json!({
                "key": c.collectionKey,
                "name": c.name,
                "parentKey": c.parentKey,
                "itemCount": c.itemCount,
            })
        })
        .collect();
    Ok(Value::Array(out))
}

pub(super) async fn items(caller: &Caller, input: &Map<String, Value>) -> Result<Value, Fail> {
    requireDesktopLocalOwner(caller, "仅限桌面本机读取 Zotero 题录")?;
    let dir = optionalDataDir(input);
    let collectionKey = input
        .get("collectionKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let query = input
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let limit = input
        .get("limit")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(1, 200))
        .unwrap_or(100);
    let resp = queryZoteroLibrary(dir.as_deref(), collectionKey, query, limit)
        .await
        .map_err(mapScienceError)?;
    let out: Vec<Value> = resp.items.into_iter().map(mapZoteroItem).collect();
    Ok(Value::Array(out))
}

pub(super) async fn sync(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    requireDesktopLocalOwner(caller, "仅限桌面本机同步 Zotero 文献入库")?;
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(control, caller, &dir, lease)?;

    let itemKeys: Vec<String> = input
        .get("itemKeys")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if itemKeys.is_empty() {
        return Err(invalidField("itemKeys"));
    }

    let zoteroDir = optionalDataDir(input);
    let runOcr = input.get("runOcr").and_then(Value::as_bool).unwrap_or(false);
    let visionModelId = input
        .get("visionModelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let (ocrMode, visionClient) = if runOcr && visionModelId.is_some() {
        let authority = requireModelAuthority(control)?;
        (
            OcrMode::Vision,
            Some(AuthorityScienceVisionClient::new(
                authority.clone(),
                dir.clone(),
                true,
                relayIdentityFor(caller),
            )),
        )
    } else {
        (OcrMode::TextLayer, None)
    };

    let cancel = CancellationToken::new();
    let outbound = control.scienceOutbound()?;
    let mut imported = Vec::new();
    let mut skipped = 0usize;

    for key in itemKeys {
        let res = importPaperIntoWorkspace(
            &dir,
            leaseOwned.as_deref(),
            PaperImportSource::Zotero {
                zoteroDir: zoteroDir.clone(),
                itemKey: key,
                attachmentKey: None,
            },
            ImportPaperOptions {
                ocrMode,
                visionModelId: visionModelId.clone(),
                ..Default::default()
            },
            PaperImportServices {
                outbound: Some(&outbound),
                visionClient: visionClient.as_ref().map(|c| c as &dyn coda_science::ocr::ScienceVisionClient),
                progress: None,
            },
            &cancel,
        )
        .await;
        match res {
            Ok(out) => imported.push(paperMetaToApiJson(&out.meta, None)),
            Err(err) if err.code == "NOT_FOUND" => {
                skipped += 1;
            }
            Err(err) => return Err(mapScienceError(err)),
        }
    }

    Ok(json!({
        "imported": imported,
        "skipped": skipped,
    }))
}
