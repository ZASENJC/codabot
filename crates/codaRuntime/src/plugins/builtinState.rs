//! 内置工具的停用、卸载和首装标记，以及历史随包插件对账。
use super::{
    builtin::BuiltinCatalog,
    installer::{matchesBundledHash, sha256Hex},
    validId,
};
use crate::privateFile::writeAtomicFile;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const maxLegacyToolBytes: usize = 20 * 1024 * 1024;

fn checkMarkerFiles(dataRoot: &Path, id: &str, suffix: &str) -> Result<bool, String> {
    if !validId(id) {
        return Err("工具名称无效".into());
    }
    for folder in ["tools", "toolsV2"] {
        let path = dataRoot.join(folder).join(format!("{id}.{suffix}"));
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if !meta.is_file() {
                    return Err("工具状态文件无效".into());
                }
                return Ok(true);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("无法读取工具状态：{err}")),
        }
    }
    Ok(false)
}

/// 检查内置工具是否已被用户卸载（`<data>/tools/<id>.removed` 或 `<data>/toolsV2/<id>.removed`）。
pub fn isRemoved(dataRoot: &Path, id: &str) -> Result<bool, String> {
    checkMarkerFiles(dataRoot, id, "removed")
}

/// 检查内置工具是否已被停用（`<data>/tools/<id>.disabled` 或 `<data>/toolsV2/<id>.disabled`）。
pub fn isDisabled(dataRoot: &Path, id: &str) -> Result<bool, String> {
    checkMarkerFiles(dataRoot, id, "disabled")
}

fn pathExistsOrSymlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn readBundledHashes(path: &Path) -> BTreeMap<String, String> {
    let Ok(bytes) = fs::read(path) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            let hash = v.get("hash").and_then(Value::as_str)?.to_owned();
            Some((k, hash))
        })
        .collect()
}

fn readConfiguredToolIds(path: &Path) -> BTreeSet<String> {
    let Ok(bytes) = fs::read(path) else {
        return BTreeSet::new();
    };
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeSet::new();
    };
    let Some(Value::Object(configs)) = root.get("toolConfigs") else {
        return BTreeSet::new();
    };
    configs.keys().cloned().collect()
}

pub(crate) fn isCodaBotToolHeader(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let first = text.lines().next().unwrap_or("").trim_end_matches('\r');
    let Some(jsonStr) = first
        .strip_prefix("/*! codaTool:")
        .and_then(|s| s.strip_suffix(" */"))
    else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<Value>(jsonStr) else {
        return false;
    };
    val.get("author").and_then(Value::as_str) == Some("Coda Bot")
}

/// 启动期对账已注册的原生内置工具：
/// 1. 处理 `disabledOnFirstInstall`（仅全新数据目录首次启动时写入 `<data>/tools/<id>.disabled` 与 `.initialized`，绝不覆盖老用户状态）；
/// 2. 清理 `<data>/toolsV2/<id>.tool.js` 遗留内置文件；若检测到用户非官方自定义同名文件，备份为 `<id>.userBackup.tool.js` 后移除原文件，避免遮蔽。
pub(crate) fn reconcileStartup(
    builtins: BuiltinCatalog,
    dataRoot: &Path,
    builtinDir: Option<&Path>,
) {
    let plugins = builtins.all();
    if plugins.is_empty() {
        return;
    }
    let toolsDir = dataRoot.join("tools");
    let toolsV2Dir = dataRoot.join("toolsV2");
    let toolDataDir = dataRoot.join("toolData");
    let bundledV2 = readBundledHashes(&toolsV2Dir.join("bundled.json"));
    let bundledV1 = readBundledHashes(&toolsDir.join("bundled.json"));
    let configuredIds = readConfiguredToolIds(&dataRoot.join("settings.json"));

    for &plugin in plugins {
        let id = plugin.id();
        if !validId(id) {
            continue;
        }

        if plugin.disabledOnFirstInstall() {
            let initPath = toolsDir.join(format!("{id}.initialized"));
            if !pathExistsOrSymlink(&initPath) {
                let hasPriorTrace = pathExistsOrSymlink(&toolsDir.join(format!("{id}.disabled")))
                    || pathExistsOrSymlink(&toolsV2Dir.join(format!("{id}.disabled")))
                    || pathExistsOrSymlink(&toolsDir.join(format!("{id}.removed")))
                    || pathExistsOrSymlink(&toolsV2Dir.join(format!("{id}.removed")))
                    || pathExistsOrSymlink(&toolsV2Dir.join(format!("{id}.tool.js")))
                    || pathExistsOrSymlink(&toolDataDir.join(id))
                    || configuredIds.contains(id)
                    || bundledV1.contains_key(id)
                    || bundledV2.contains_key(id);
                if !hasPriorTrace {
                    let _ = writeAtomicFile(&toolsDir.join(format!("{id}.disabled")), b"");
                }
                let _ = writeAtomicFile(&initPath, b"");
            }
        }

        let v2File = toolsV2Dir.join(format!("{id}.tool.js"));
        let Ok(meta) = fs::symlink_metadata(&v2File) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(bytes) = fs::read(&v2File) else {
            continue;
        };
        if bytes.len() > maxLegacyToolBytes {
            continue;
        }
        let sha256 = sha256Hex(&bytes);
        let matchesV2Bundled = bundledV2
            .get(id)
            .is_some_and(|hash| matchesBundledHash(hash, &bytes, &sha256));
        let matchesV1Bundled = bundledV1
            .get(id)
            .is_some_and(|hash| matchesBundledHash(hash, &bytes, &sha256));
        let matchesBuiltinDir = builtinDir
            .and_then(|dir| fs::read(dir.join(format!("{id}.tool.js"))).ok())
            .is_some_and(|orig| orig == bytes);
        let isOfficial = matchesV2Bundled
            || matchesV1Bundled
            || matchesBuiltinDir
            || isCodaBotToolHeader(&bytes);

        if isOfficial {
            let _ = fs::remove_file(&v2File);
        } else {
            let backupPath = toolsV2Dir.join(format!("{id}.userBackup.tool.js"));
            if !pathExistsOrSymlink(&backupPath) {
                if fs::rename(&v2File, &backupPath).is_err() {
                    let _ = writeAtomicFile(&backupPath, &bytes);
                    let _ = fs::remove_file(&v2File);
                }
            } else {
                let _ = fs::remove_file(&v2File);
            }
        }
    }
}
