use super::*;
use crate::policy::{BuiltinKind, PermissionMode, TrustedReviewContext};
use coda_core::storage::{FileKind, ScopedFiles, StorageError};
use std::{collections::BTreeSet, path::Path};

fn optional<T>(value: Result<T, StorageError>) -> Result<Option<T>> {
    match value {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn jsonFile(files: &ScopedFiles, path: &str) -> Result<Option<Value>> {
    optional(files.read(path, 16 * 1024 * 1024))?
        .map(|b| Ok(serde_json::from_slice(&b)?))
        .transpose()
}
fn names(value: &Value) -> Result<BTreeSet<String>> {
    Ok(serde_json::from_value(value.clone())?)
}
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(super) struct Claims {
    pub tools: Option<BTreeSet<String>>,
    pub(super) workspace: Option<String>,
}
impl Claims {
    pub fn bindings(&self) -> Bindings {
        Bindings {
            tools: self.tools.clone(),
        }
    }
}
#[derive(Clone)]
pub(super) struct Roots {
    pub data: PathBuf,
    pub bots: PathBuf,
    pub bundle: Option<PathBuf>,
    pub protected: Vec<PathBuf>,
}
impl Roots {
    pub fn conf(&self) -> Result<Value> {
        let data = ScopedFiles::openUnleased(&self.data)?;
        let value = jsonFile(&data, "settings.json")?.unwrap_or_else(|| json!({}));
        ensure!(value.is_object(), "设置结构无效");
        Ok(value)
    }
    pub fn claims(&self, file: Option<&str>) -> Result<Claims> {
        let Some(file) = file else {
            return Ok(Claims::default());
        };
        let data = ScopedFiles::openUnleased(&self.bots)?;
        let Some(value) = jsonFile(&data, "bots.json")? else {
            return Ok(Claims::default());
        };
        ensure!(value["formatVersion"] == 1, "Bot 登记版本无效");
        let bots = value["bots"].as_object().context("Bot 登记结构无效")?;
        let mut result = Claims::default();
        if let Some(row) = bots.get(file) {
            ensure!(row.is_object(), "Bot 登记项无效");
            let tools = row
                .get("plugins")
                .map(|p| {
                    ensure!(p.is_object(), "Bot 插件绑定无效");
                    p.get("tools")
                        .map(names)
                        .transpose()
                        .map(Option::unwrap_or_default)
                })
                .transpose()?;
            result.tools = tools;
            result.workspace = row
                .get("workspace")
                .map(|v| v.as_str().map(str::to_owned).context("Bot 绑定目录无效"))
                .transpose()?;
        }
        Ok(result)
    }
    pub fn mode(&self, conf: &Value) -> Result<WorkspaceMode> {
        let Some((_, true)) = self.plugin("files")? else {
            return Ok(WorkspaceMode::Unavailable);
        };
        let cfg = conf.pointer("/toolConfigs/files");
        if let Some(v) = cfg {
            ensure!(v.is_object(), "工作区配置无效");
        }
        let ro = cfg
            .and_then(|v| v.get("readOnly"))
            .map(|v| v.as_bool().context("工作区只读配置无效"))
            .transpose()?
            .unwrap_or(false);
        Ok(if ro {
            WorkspaceMode::ReadOnly
        } else {
            WorkspaceMode::ReadWrite
        })
    }
    pub fn plugin(&self, id: &str) -> Result<Option<(String, bool)>> {
        crate::plugins::installedTool(&self.data, self.bundle.as_deref(), id)
    }
    /// `settingsEditable`：App 里主人的对话可以改 `settings.json`（见 `Profile::editsSettings`），
    /// 其余回合把它当受保护路径。
    pub fn review(
        &self,
        home: &Path,
        cwd: &Path,
        bot: bool,
        settingsEditable: bool,
    ) -> Result<TrustedReviewContext> {
        let conf = self.conf()?;
        let mode = conf
            .pointer("/settings/botPermissionMode")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?
            .unwrap_or(PermissionMode::Auto);
        let protected = collectProtectedPaths(
            &self.data,
            &self.bots,
            self.bundle.as_deref(),
            &self.protected,
            bot,
            settingsEditable,
        )?;
        let readonlyOperations = crate::registry::operations::appOperations()
            .iter()
            .filter(|op| op.readOnly)
            .map(|op| op.name.clone())
            .collect();
        Ok(TrustedReviewContext {
            mode,
            workspace: Some(cwd.to_str().context("工作目录无效")?.into()),
            home: home.to_str().context("用户目录无效")?.into(),
            protectedPluginPaths: protected.paths,
            isBuiltinTeamContext: false,
            readonlyOperations,
            builtinNames: protected.builtinNames,
            tainted: false,
            remoteOrigin: false,
        })
    }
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
    let mut paths = BTreeSet::new();
    let mut builtinNames = BTreeMap::new();
    for (kind, folder) in [
        (BuiltinKind::Tool, "tools"),
        (BuiltinKind::Node, "nodes"),
        (BuiltinKind::Ext, "ext"),
        (BuiltinKind::Skill, "skills"),
        (BuiltinKind::Agent, "agents"),
    ] {
        let mut entries = staticNames(kind);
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
            if let Some(manifest) = jsonFile(&data, &format!("{folder}/bundled.json"))? {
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
            if let Some(manifest) = jsonFile(&data, "toolsV2/bundled.json")? {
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
            paths.insert(dataRoot.join("toolData").join("qqOfficial").join("nativeQqMeta.json"));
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
            for name in ["files", "documents", "workspace", "askUser", "canvas", "pluginBuilder"] {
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

/// QJS 也拒绝修改这些静态名称。即使文件尚未安装，仍须保护对应的落盘位置。
fn staticNames(kind: BuiltinKind) -> BTreeSet<String> {
    let names: &[&str] = match kind {
        BuiltinKind::Tool => &[
            "files",
            "documents",
            "workspace",
            "askUser",
            "canvas",
            "webSearch",
            "webFetch",
            "browser",
            "ffmpeg",
            "mediaGeneration",
            "skillOperator",
            "pluginBuilder",
            "fishPet",
            "biliEyes",
            "mailbox",
            "qqOfficial",
            "qqOnebot",
            "permissionConnector",
            // 2026-12-08 随全局素材库移除的内置工具，保留名称，避免自定义插件接手旧的绑定、停用标记与 toolData 配置。
            "assetOperator",
        ],
        BuiltinKind::Node => &[
            "audioGenerationNode",
            "audioNode",
            "director3dNode",
            "fileNode",
            "frameAnalysisNode",
            "imageGenerationNode",
            "imageNode",
            "textNode",
            "videoGenerationNode",
            "videoNode",
        ],
        BuiltinKind::Ext => &[
            "ext-canvasNode",
            "ext-excel",
            "ext-image",
            "ext-md",
            "ext-media",
            "ext-pdf",
            "ext-ppt",
            "ext-txt",
            "ext-word",
        ],
        BuiltinKind::Skill => &["canvas", "episodeWorkflow", "memoryImport", "workflow"],
        BuiltinKind::Agent => &["storyboardTeam"],
    };
    names.iter().map(|name| (*name).to_owned()).collect()
}
