//! 宿主审查、插件挂载与媒体执行器共用的内部路径及内置名称快照。
use super::{BuiltinKind, reservedNames};
use crate::settings::readOptionalJson;
use anyhow::{Context, Result, ensure};
use coda_core::storage::{FileKind, ScopedFiles};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// 复用桌面宿主同一份受保护路径清单（含 `<data>/toolsV2/{grants.json,bundled.json,.staging}`、`skills/.staging`、
/// 内置插件与 Bot 内部文件），供插件 `FsMounts` 与 ffmpeg/ASR 执行器写守卫共用。
pub fn protectedPaths(
    data: &Path,
    bots: &Path,
    bundleTools: Option<&Path>,
    protectedRoots: &[PathBuf],
) -> Result<Vec<PathBuf>> {
    let snapshot = collectProtectedPaths(data, bots, bundleTools, protectedRoots, true, false)?;
    Ok(snapshot.paths.into_iter().map(PathBuf::from).collect())
}

pub(crate) struct ProtectedSnapshot {
    pub builtinNames: BTreeMap<BuiltinKind, BTreeSet<String>>,
    pub paths: Vec<String>,
}

pub(crate) fn collectProtectedPaths(
    dataRoot: &Path,
    botsRoot: &Path,
    bundle: Option<&Path>,
    extraProtected: &[PathBuf],
    bot: bool,
    settingsEditable: bool,
) -> Result<ProtectedSnapshot> {
    let data = ScopedFiles::openUnleased(dataRoot)?;
    // 设备绑定和同步记录只允许宿主写入，保留对旧版数据目录的写保护。
    let mut paths = BTreeSet::from([
        dataRoot.join("botContinuity"),
        dataRoot.join("botSpaces"),
        dataRoot.join("account"),
    ]);
    let mut builtinNames = BTreeMap::new();
    for (kind, folder) in [
        (BuiltinKind::Tool, "tools"),
        (BuiltinKind::Node, "nodes"),
        (BuiltinKind::Ext, "ext"),
        (BuiltinKind::Skill, "skills"),
        (BuiltinKind::Agent, "agents"),
    ] {
        let mut entries = reservedNames(kind).clone();
        let source = bundle.and_then(|p| p.parent()).map(|p| p.join(folder));
        let mut sources: Vec<_> = source.into_iter().collect();
        for root in extraProtected {
            if root.file_name().is_some_and(|n| n == folder) {
                sources.push(root.clone());
            } else if root.file_name().is_some_and(|n| n == "packages") {
                if kind == BuiltinKind::Skill {
                    sources.push(root.join("skills"));
                }
            } else {
                sources.push(root.join(folder));
            }
        }
        for root in &sources {
            if !root.try_exists()? {
                continue;
            }
            let files = ScopedFiles::openUnleased(root)?;
            for item in files.list("")? {
                let name = match kind {
                    BuiltinKind::Skill | BuiltinKind::Agent if item.kind == FileKind::Directory => {
                        Some(item.name.as_str())
                    }
                    BuiltinKind::Tool if item.kind == FileKind::File => {
                        item.name.strip_suffix(".tool.js")
                    }
                    BuiltinKind::Node | BuiltinKind::Ext if item.kind == FileKind::File => {
                        item.name.strip_suffix(".umd.js")
                    }
                    _ => None,
                };
                if let Some(name) = name {
                    entries.insert(name.into());
                }
            }
            paths.insert(root.clone());
        }
        if matches!(
            kind,
            BuiltinKind::Tool | BuiltinKind::Node | BuiltinKind::Ext
        ) {
            paths.insert(dataRoot.join(folder).join("bundled.json"));
            if let Some(manifest) = readOptionalJson(&data, &format!("{folder}/bundled.json"))? {
                entries.extend(
                    manifest
                        .as_object()
                        .context("内置发行登记无效")?
                        .keys()
                        .cloned(),
                );
            }
        }
        for name in &entries {
            ensure!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                "内置资源名称无效"
            );
            let dir = dataRoot.join(folder);
            match kind {
                BuiltinKind::Tool | BuiltinKind::Node | BuiltinKind::Ext => {
                    let ext = if kind == BuiltinKind::Tool {
                        "tool.js"
                    } else {
                        "umd.js"
                    };
                    paths.insert(dir.join(format!("{name}.{ext}")));
                    paths.insert(dir.join(format!("{name}.removed")));
                }
                _ => {
                    paths.insert(dir.join(name));
                }
            }
        }
        if kind == BuiltinKind::Tool {
            if let Some(v2Bundle) = bundle.and_then(|p| p.parent()).map(|p| p.join("toolsV2"))
                && v2Bundle.try_exists()?
            {
                let files = ScopedFiles::openUnleased(&v2Bundle)?;
                for item in files.list("")? {
                    if item.kind == FileKind::File
                        && let Some(name) = item.name.strip_suffix(".tool.js")
                    {
                        entries.insert(name.into());
                    }
                }
                paths.insert(v2Bundle);
            }
            if let Some(manifest) = readOptionalJson(&data, "toolsV2/bundled.json")? {
                entries.extend(
                    manifest
                        .as_object()
                        .context("内置 v2 发行登记无效")?
                        .keys()
                        .cloned(),
                );
            }
            let v2Dir = dataRoot.join("toolsV2");
            paths.insert(v2Dir.join("grants.json"));
            // 权限连接器的授权、主人身份与待批（docs/imConnectorDesign.md §4.3）：只经宿主写入。
            // IM 连接的设置（主人账号、接收 Coda）与连接器、权限连接器的停用标记也只能经设置面板改，
            // 否则长期授权下的 bash 或写文件就能绕过「改 IM 连接永不长期授权」。
            // App 里主人的对话可以改 settings.json，QQ、例行任务等其余回合不行。
            paths.insert(dataRoot.join("toolData").join("permissionConnector"));
            paths.insert(
                dataRoot
                    .join("toolData")
                    .join("qqOfficial")
                    .join("nativeQqMeta.json"),
            );
            if !settingsEditable {
                paths.insert(dataRoot.join("settings.json"));
            }
            for name in ["qqOfficial", "qqOnebot", "permissionConnector"] {
                paths.insert(dataRoot.join(folder).join(format!("{name}.disabled")));
                paths.insert(v2Dir.join(format!("{name}.disabled")));
            }
            paths.insert(v2Dir.join("bundled.json"));
            paths.insert(v2Dir.join(".staging"));
            for name in &entries {
                paths.insert(v2Dir.join(format!("{name}.tool.js")));
                paths.insert(v2Dir.join(format!("{name}.removed")));
                paths.insert(v2Dir.join("packages").join(name));
            }
            for name in [
                "files",
                "documents",
                "workspace",
                "askUser",
                "canvas",
                "pluginBuilder",
            ] {
                paths.insert(dataRoot.join(folder).join(format!("{name}.disabled")));
                paths.insert(v2Dir.join(format!("{name}.disabled")));
            }
        }
        if kind == BuiltinKind::Skill {
            paths.insert(dataRoot.join("skills").join(".staging"));
        }
        builtinNames.insert(kind, entries);
    }
    if bot {
        for name in ["bots.json", ".agent", ".coda.json"] {
            paths.insert(botsRoot.join(name));
        }
        let skills = builtinNames.entry(BuiltinKind::Skill).or_default();
        for name in skills.iter() {
            paths.insert(botsRoot.join("skill").join(name));
        }
    }
    paths.extend(extraProtected.iter().cloned());
    paths.extend(bundle.map(Path::to_path_buf));
    let mut expanded = BTreeSet::new();
    for path in paths {
        ensure!(path.is_absolute(), "内部保护目录必须是绝对路径");
        let mut existing = path.as_path();
        while !existing.try_exists()? {
            existing = existing.parent().context("保护路径无法解析")?;
        }
        let real = coda_core::path::canonicalizePath(existing)?.join(path.strip_prefix(existing)?);
        for p in [real, path] {
            let text = p.to_str().context("保护路径不是 UTF-8")?;
            expanded.insert(text.to_owned());
            if cfg!(target_os = "macos") {
                if let Some(s) = text.strip_prefix("/private/") {
                    expanded.insert(format!("/{s}"));
                } else if text.starts_with("/var/") || text.starts_with("/tmp/") {
                    expanded.insert(format!("/private{text}"));
                }
            }
        }
    }
    Ok(ProtectedSnapshot {
        builtinNames,
        paths: expanded.into_iter().collect(),
    })
}
