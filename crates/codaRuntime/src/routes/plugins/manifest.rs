//! 插件管理路由的内置身份判定、清单错误映射与响应组装。
//! 对齐 `packages/contracts/src/pluginManifest.ts` 与 `packages/serverKit/src/plugins.ts`。
use super::badRequest;
use crate::{
    plugins::{installer::maxArtifactBytes, metadata},
    routes::{Fail, files::fsPath::fail},
};
use axum::http::StatusCode;
use coda_core::storage::{FileKind, ScopedFiles};
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, path::Path};

pub(super) const staticBuiltinNodes: &[&str] = &[
    "audioGenerationNode",
    "audioNode",
    "director3dNode",
    "frameAnalysisNode",
    "imageGenerationNode",
    "imageNode",
    "textNode",
    "videoGenerationNode",
    "videoNode",
];

pub(super) const staticBuiltinExts: &[&str] = &[
    "ext-canvasNode",
    "ext-image",
    "ext-md",
    "ext-media",
    "ext-txt",
];

pub(super) const retiredBundledTools: &[&str] = &["qqOnebot"];

use metadata::{CommonManifest, V1ToolMetadata};
pub(super) use metadata::{
    ExtMetadata, NodeMetadata, ToolClientBundle, validCamelName, validExtName,
};

pub(super) fn parseNodeMetadata(source: &str, name: &str) -> Result<NodeMetadata, Fail> {
    metadata::parseNodeMetadata(source, name).map_err(badRequest)
}

pub(super) fn parseExtMetadata(source: &str, name: &str) -> Result<ExtMetadata, Fail> {
    metadata::parseExtMetadata(source, name).map_err(badRequest)
}

pub(super) fn parseV1ToolMetadata(source: &str, name: &str) -> Result<V1ToolMetadata, Fail> {
    metadata::parseV1ToolMetadata(source, name).map_err(badRequest)
}

pub(super) fn parseToolClient(source: &str) -> Result<Option<ToolClientBundle>, Fail> {
    metadata::parseToolClient(source).map_err(badRequest)
}

pub(super) fn validateNodeConfig(
    rules: &[Map<String, Value>],
    config: &Map<String, Value>,
) -> Result<Map<String, Value>, Fail> {
    metadata::validateNodeConfig(rules, config).map_err(badRequest)
}

pub(super) fn validateExtConfig(
    rules: &[Map<String, Value>],
    config: &Map<String, Value>,
) -> Result<Map<String, Value>, Fail> {
    metadata::validateExtConfig(rules, config).map_err(badRequest)
}

pub(super) fn validSha256Hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn isRetiredTool(name: &str) -> bool {
    retiredBundledTools
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

fn readBundledJsonKeys(dir: &Path) -> Vec<String> {
    let Ok(files) = ScopedFiles::openUnleased(dir) else {
        return Vec::new();
    };
    let Ok(bytes) = files.read("bundled.json", 2 * 1024 * 1024) else {
        return Vec::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    map.into_iter()
        .map(|(k, _)| k)
        .filter(|k| !k.trim().is_empty())
        .collect()
}

pub(super) fn builtinNodeNames(dataRoot: &Path, bundleDir: Option<&Path>) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = staticBuiltinNodes.iter().map(|s| (*s).to_owned()).collect();
    if let Some(root) = bundleDir
        && let Ok(files) = ScopedFiles::openUnleased(root)
        && let Ok(entries) = files.list("")
    {
        for entry in entries {
            if entry.kind == FileKind::File
                && let Some(stem) = entry.name.strip_suffix(".umd.js")
                && validCamelName(stem)
            {
                names.insert(stem.to_owned());
            }
        }
    }
    names.extend(readBundledJsonKeys(&dataRoot.join("nodes")));
    names
}

pub(super) fn isBuiltinNode(dataRoot: &Path, bundleDir: Option<&Path>, name: &str) -> bool {
    builtinNodeNames(dataRoot, bundleDir)
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

pub(super) fn builtinExtNames(dataRoot: &Path, bundleDir: Option<&Path>) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = staticBuiltinExts.iter().map(|s| (*s).to_owned()).collect();
    if let Some(root) = bundleDir
        && let Ok(files) = ScopedFiles::openUnleased(root)
        && let Ok(entries) = files.list("")
    {
        for entry in entries {
            if entry.kind == FileKind::File
                && let Some(stem) = entry.name.strip_suffix(".umd.js")
                && validExtName(stem)
            {
                names.insert(stem.to_owned());
            }
        }
    }
    names.extend(readBundledJsonKeys(&dataRoot.join("ext")));
    names
}

pub(super) fn isBuiltinExt(dataRoot: &Path, bundleDir: Option<&Path>, name: &str) -> bool {
    builtinExtNames(dataRoot, bundleDir)
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

pub(super) fn commonJson(common: &CommonManifest) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("schemaVersion".into(), json!(common.schemaVersion));
    map.insert("apiVersion".into(), json!(common.apiVersion));
    map.insert("type".into(), json!(common.pluginType));
    map.insert("displayName".into(), json!(common.displayName));
    map.insert("description".into(), json!(common.description));
    map.insert("version".into(), json!(common.version));
    map.insert("author".into(), json!(common.author));
    map.insert("repository".into(), json!(common.repository));
    map.insert("license".into(), json!(common.license));
    map.insert("readme".into(), json!(common.readme));
    map.insert("environments".into(), json!(common.environments));
    map
}

pub(super) fn mapInstallerError(err: crate::plugins::InstallerError) -> Fail {
    fail(
        StatusCode::from_u16(u16::try_from(err.status).unwrap_or(500))
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        err.message,
    )
}

pub(super) fn ensureWithinLimit(bytesLen: usize, label: &str) -> Result<(), Fail> {
    if bytesLen > maxArtifactBytes {
        return Err(fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("{label}不能超过 20 MB"),
        ));
    }
    Ok(())
}
