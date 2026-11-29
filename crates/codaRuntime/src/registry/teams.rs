//! 原生团队目录读取、校验与私有资料读写（迁移自 `apps/desktop/server/src/utils/teams/{index,files}.ts`）。
//!
//! 供原生 `runTeam` / `subAgent` 工具声明列出可用团队，以及 `DelegationHost` 打开本地团队和读写 `teamResources`。
//! 远端 A2A 执行与团队私有 v1 插件继续经工具桥过渡（分属 N4-G / N2-E）。
use crate::delegation::team::{Member, Team};
use anyhow::{Context, Result, bail, ensure};
use coda_core::storage::{FileKind, ScopedFiles, WriteMode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

const maxTeamFiles: usize = 2000;
const maxTeamBytes: usize = 20 * 1024 * 1024;
const installRecord: &str = ".codaInstall.json";

#[derive(Deserialize)]
struct Manifest {
    name: String,
    #[serde(default)]
    displayName: String,
    #[serde(default)]
    description: String,
    entry: String,
    members: HashMap<String, ManifestMember>,
}

#[derive(Deserialize)]
struct ManifestMember {
    #[serde(default)]
    description: String,
    instructions: String,
    #[serde(default)]
    tools: Option<Vec<String>>,
    #[serde(default)]
    delegates: Vec<String>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    knowledge: Vec<String>,
}

pub fn validTeamName(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && name.len() <= 96
        && chars.all(|c| c.is_ascii_alphanumeric())
        && !matches!(
            name,
            "constructor" | "prototype" | "__proto__" | "toString" | "valueOf"
        )
}

fn editablePath(path: &str) -> bool {
    if path == "team.json" {
        return true;
    }
    if let Some(rest) = path.strip_prefix("members/") {
        return !rest.is_empty() && rest.to_ascii_lowercase().ends_with(".md");
    }
    path.strip_prefix("skills/")
        .or_else(|| path.strip_prefix("knowledge/"))
        .is_some_and(|rest| !rest.is_empty())
}

fn safeRelativePath(path: &str) -> Result<String> {
    ensure!(
        !path.is_empty()
            && path.encode_utf16().count() <= 1024
            && !path.contains('\\')
            && !path.starts_with('/')
            && !path.ends_with('/'),
        "资料路径无效"
    );
    for seg in path.split('/') {
        ensure!(
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && !seg.chars().any(|c| c.is_control() || "<>:\"|?*".contains(c))
                && !seg.ends_with(['.', ' ']),
            "资料路径无效"
        );
    }
    Ok(path.to_owned())
}

fn readTeamFiles(agentsDir: &Path, name: &str) -> Result<BTreeMap<String, Vec<u8>>> {
    ensure!(validTeamName(name), "团队名称无效");
    let teamDir = agentsDir.join(name);
    let rootMeta = std::fs::symlink_metadata(agentsDir).context("团队目录不存在")?;
    ensure!(
        rootMeta.is_dir() && !rootMeta.file_type().is_symlink(),
        "团队目录必须是普通目录"
    );
    let dirMeta = std::fs::symlink_metadata(&teamDir).context("团队不存在")?;
    ensure!(
        dirMeta.is_dir() && !dirMeta.file_type().is_symlink(),
        "团队目录必须是普通目录"
    );
    let files = ScopedFiles::openUnleased(&teamDir)?;
    let mut collected = BTreeMap::new();
    let mut lowerNames = HashSet::new();
    let mut totalBytes = 0usize;
    let mut entryCount = 0usize;

    fn collect(
        scope: &ScopedFiles,
        prefix: &str,
        collected: &mut BTreeMap<String, Vec<u8>>,
        lowerNames: &mut HashSet<String>,
        totalBytes: &mut usize,
        entryCount: &mut usize,
    ) -> Result<()> {
        for entry in scope.list(prefix)? {
            if prefix.is_empty() && entry.name == installRecord {
                continue;
            }
            let rel = if prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{prefix}/{}", entry.name)
            };
            *entryCount += 1;
            ensure!(*entryCount <= maxTeamFiles, "团队最多包含 2000 个文件和目录");
            ensure!(
                lowerNames.insert(rel.to_ascii_lowercase()),
                "团队目录包含大小写冲突的路径"
            );
            match entry.kind {
                FileKind::Directory => {
                    collect(scope, &rel, collected, lowerNames, totalBytes, entryCount)?;
                }
                FileKind::File => {
                    let remain = maxTeamBytes.saturating_sub(*totalBytes);
                    let bytes = scope.read(&rel, remain)?;
                    *totalBytes += bytes.len();
                    ensure!(*totalBytes <= maxTeamBytes, "团队文件总大小不能超过 20 MB");
                    collected.insert(rel, bytes);
                }
            }
        }
        Ok(())
    }

    collect(
        &files,
        "",
        &mut collected,
        &mut lowerNames,
        &mut totalBytes,
        &mut entryCount,
    )?;
    Ok(collected)
}

fn isDisabled(agentsDir: &Path, name: &str) -> Result<bool> {
    let marker = agentsDir.join(format!("{name}.disabled"));
    match std::fs::symlink_metadata(&marker) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn decodeUtf8(bytes: &[u8]) -> Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| anyhow::anyhow!("团队文件不是有效的 UTF-8 文本"))
}

fn parseManifest(name: &str, files: &BTreeMap<String, Vec<u8>>) -> Result<Manifest> {
    let raw = files.get("team.json").context("团队包缺少 team.json")?;
    let manifest: Manifest =
        serde_json::from_str(&decodeUtf8(raw)?).context("team.json 格式无效")?;
    ensure!(manifest.name == name, "团队名称、目录及安装文件名必须一致");
    ensure!(
        manifest.members.contains_key(&manifest.entry),
        "团队入口成员不存在"
    );
    for member in manifest.members.values() {
        let bytes = files
            .get(&member.instructions)
            .context("团队成员说明文件不存在")?;
        let _ = decodeUtf8(bytes)?;
        for delegate in &member.delegates {
            ensure!(manifest.members.contains_key(delegate), "委派目标成员不存在");
        }
        for skill in &member.skills {
            let skillFile = format!("skills/{skill}/SKILL.md");
            let bytes = files.get(&skillFile).context("团队技能 SKILL.md 不存在")?;
            let _ = decodeUtf8(bytes)?;
        }
    }
    Ok(manifest)
}

fn buildTeam(manifest: &Manifest, files: &BTreeMap<String, Vec<u8>>) -> Result<Team> {
    let mut members = HashMap::new();
    for (memberName, item) in &manifest.members {
        let bytes = files
            .get(&item.instructions)
            .context("团队成员说明文件不存在")?;
        let mut resources = vec![item.instructions.clone()];
        for skill in &item.skills {
            resources.push(format!("skills/{skill}"));
        }
        for path in &item.knowledge {
            resources.push(format!("knowledge/{path}"));
        }
        members.insert(
            memberName.clone(),
            Member {
                description: item.description.clone(),
                instructions: decodeUtf8(bytes)?,
                tools: item.tools.clone(),
                delegates: item.delegates.clone(),
                resources,
            },
        );
    }
    Ok(Team {
        name: manifest.name.clone(),
        displayName: if manifest.displayName.is_empty() {
            manifest.name.clone()
        } else {
            manifest.displayName.clone()
        },
        entry: manifest.entry.clone(),
        members,
    })
}

fn hasRemoteTeam(data: &Path, name: &str) -> bool {
    crate::desktop::readJson(data, "settings.json")
        .ok()
        .and_then(|conf| conf.get("remoteConnections")?.get(name).cloned())
        .is_some_and(|v| v.is_object())
}

/// 列出全部已启用且有效的本地团队与远端 A2A 团队摘要，用于构造 `runTeam` / `subAgent` 描述。
pub fn listEnabledTeams(data: &Path) -> Vec<Value> {
    let mut items: Vec<(String, Value)> = Vec::new();
    let agentsDir = data.join("agents");
    if let Ok(entries) = std::fs::read_dir(&agentsDir) {
        for entry in entries.flatten() {
            let Ok(meta) = entry.file_type() else {
                continue;
            };
            if !meta.is_dir() || meta.is_symlink() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !validTeamName(&name) || isDisabled(&agentsDir, &name).unwrap_or(true) {
                continue;
            }
            let Ok(files) = readTeamFiles(&agentsDir, &name) else {
                continue;
            };
            let Ok(manifest) = parseManifest(&name, &files) else {
                continue;
            };
            items.push((
                manifest.name.clone(),
                json!({
                    "name": manifest.name,
                    "description": manifest.description,
                    "kind": "local"
                }),
            ));
        }
    }
    if let Ok(conf) = crate::desktop::readJson(data, "settings.json")
        && let Some(remotes) = conf["remoteConnections"].as_object()
    {
        for (key, record) in remotes {
            if record["enabled"] != Value::Bool(true) {
                continue;
            }
            let name = record["name"].as_str().unwrap_or(key);
            let description = record["card"]["description"].as_str().unwrap_or_default();
            items.push((
                name.to_owned(),
                json!({
                    "name": name,
                    "description": description,
                    "kind": "remote"
                }),
            ));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items.into_iter().map(|(_, v)| v).collect()
}

/// 打开一个已启用的本地团队。若名称属于远端 A2A 团队，返回 `Ok(None)` 交由远端传输处理。
pub fn openLocalTeam(data: &Path, name: &str) -> Result<Option<Team>> {
    ensure!(validTeamName(name), "团队名称须为不超过 96 字符的小驼峰名称");
    if hasRemoteTeam(data, name) {
        return Ok(None);
    }
    let agentsDir = data.join("agents");
    let files = readTeamFiles(&agentsDir, name)?;
    let manifest = parseManifest(name, &files)?;
    ensure!(!isDisabled(&agentsDir, name)?, "团队 {name} 已禁用");
    Ok(Some(buildTeam(&manifest, &files)?))
}

fn isBuiltinTeam(name: &str, bundleTools: Option<&Path>, protectedRoots: &[std::path::PathBuf]) -> bool {
    if name.eq_ignore_ascii_case("storyboardTeam") {
        return true;
    }
    let mut dirs = Vec::new();
    if let Some(parent) = bundleTools.and_then(Path::parent) {
        dirs.push(parent.join("agents"));
    }
    for root in protectedRoots {
        if root.file_name().is_some_and(|n| n == "agents") {
            dirs.push(root.clone());
        }
    }
    dirs.into_iter().any(|dir| dir.join(name).is_dir())
}

/// 原生执行团队成员的 `teamResources`（list/read/write），保护内置团队与成员授权边界。
pub fn executeTeamResources(
    data: &Path,
    bundleTools: Option<&Path>,
    protectedRoots: &[std::path::PathBuf],
    teamName: &str,
    memberName: &str,
    args: &Value,
) -> Result<Value> {
    let agentsDir = data.join("agents");
    let files = readTeamFiles(&agentsDir, teamName)?;
    let manifest = parseManifest(teamName, &files)?;
    ensure!(!isDisabled(&agentsDir, teamName)?, "团队已禁用");
    let team = buildTeam(&manifest, &files)?;
    let member = team.members.get(memberName).context("团队成员不存在")?;
    let allowed = |path: &str| {
        member.resources.iter().any(|root| {
            path == root
                || path
                    .strip_prefix(root)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
    };
    let action = args["action"].as_str().context("无效资料操作")?;
    if action == "list" {
        let list: Vec<&String> = files.keys().filter(|p| allowed(p)).collect();
        return Ok(json!({ "files": list }));
    }
    let path = safeRelativePath(args["path"].as_str().context("缺少资料路径")?)?;
    ensure!(allowed(&path), "资料不属于当前成员的授权范围");
    match action {
        "read" => {
            let bytes = files.get(&path).context("团队资料不存在")?;
            Ok(json!({ "path": path, "content": decodeUtf8(bytes)? }))
        }
        "write" => {
            ensure!(
                !isBuiltinTeam(teamName, bundleTools, protectedRoots),
                "不能修改内置团队"
            );
            ensure!(
                editablePath(&path),
                "只能编辑团队配置、成员说明、技能或知识文件"
            );
            let content = args["content"].as_str().context("写入资料需要 content")?;
            ensure!(!content.contains('\0'), "文件内容不能包含空字符");
            ensure!(content.len() <= maxTeamBytes, "团队文件不能超过 20 MB");
            let mut updated = files;
            updated.insert(path.clone(), content.as_bytes().to_vec());
            let _ = parseManifest(teamName, &updated)?;
            let scope = ScopedFiles::openUnleased(&agentsDir.join(teamName))?;
            if let Some((parent, _)) = path.rsplit_once('/')
                && !scope.directoryExists(parent)?
            {
                scope.mkdir(parent, true)?;
            }
            scope.write(&path, content.as_bytes(), WriteMode::Atomic, None)?;
            Ok(json!({ "path": path, "saved": true }))
        }
        _ => bail!("无效资料操作"),
    }
}
