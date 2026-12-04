//! Science 工程管理与工作区目录树路由。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    mapScienceError, paperMetaToApiJson, parseMarkdownItemFromEntry, requireAuthorizedWriteLease,
    requireDirectoryField, resolveAuthorizedDir, summaryToApiJson,
};
use crate::{
    dispatch::RequestSource,
    routes::{
        Caller, Control, Fail, invalidField, resolveWorkspace, trimmed, unavailable,
        workspace::avatarDirectoryGuard,
    },
    turn::TurnError,
};
use coda_science::{
    figures::{DataIntegrityState, checkFigureDataIntegrity, listFigures},
    workspace::{
        CreateScienceProjectRequest, createScienceProject, ensureWorkspaceDirs, listScienceProjects,
        openScienceProject, readProjectManifest, removeScienceProject, sanitizeSlug,
    },
};
use serde_json::{Map, Value, json};
use std::path::{Component, Path, PathBuf};

const windowsPosixPathHint: &str = "Windows 下请点击「选择文件夹」从左侧 Linux 选择 WSL 目录，或填写 \\\\wsl.localhost\\<发行版>\\... 格式的完整路径";

fn resolveCreateTargetDirectory(
    control: &Control,
    caller: &Caller,
    rawDir: &str,
    parentRaw: Option<&str>,
    title: &str,
) -> Result<PathBuf, Fail> {
    let authorizeAncestor = |target: &Path| -> Result<PathBuf, Fail> {
        if coda_core::path::isWindowsPosixPath(&target.to_string_lossy()) {
            return Err(TurnError::bad(windowsPosixPathHint).into());
        }
        if !target.is_absolute() {
            return Err(invalidField("directory"));
        }
        avatarDirectoryGuard(&control.bots, caller, &target.to_string_lossy())?;
        let mut cur = target;
        while !cur.exists() {
            cur = cur
                .parent()
                .ok_or_else(|| TurnError::bad("目标目录缺少已存在的父文件夹"))?;
        }
        let authAnchor = resolveAuthorizedDir(control, caller, &cur.to_string_lossy())?;
        let tail = target
            .strip_prefix(cur)
            .map_err(|_| TurnError::bad("目录拼接路径无效"))?;
        for c in tail.components() {
            match c {
                Component::Normal(_) => {}
                _ => return Err(TurnError::bad("子目录名不能包含非法片段").into()),
            }
        }
        Ok(authAnchor.join(tail))
    };

    let dirCleaned = coda_core::path::normalizeDirectoryInput(rawDir);
    if let Some(parentStr) = parentRaw
        .map(coda_core::path::normalizeDirectoryInput)
        .filter(|s| !s.is_empty())
    {
        if coda_core::path::isWindowsPosixPath(&parentStr) {
            return Err(TurnError::bad(windowsPosixPathHint).into());
        }
        let authParent = resolveAuthorizedDir(control, caller, &parentStr)?;
        let childPath = if dirCleaned.is_empty() {
            PathBuf::from(sanitizeSlug(title, "science-project", 64))
        } else {
            let p = Path::new(&dirCleaned);
            if p.is_absolute() || coda_core::path::isWindowsPosixPath(&dirCleaned) {
                if let Some(rel) = coda_core::path::stripLogicalPrefix(Path::new(&parentStr), p)
                    && !rel.as_os_str().is_empty()
                {
                    rel
                } else {
                    return authorizeAncestor(p);
                }
            } else {
                p.to_path_buf()
            }
        };
        let mut finalPath = authParent;
        for c in childPath.components() {
            match c {
                Component::Normal(seg) => finalPath.push(seg),
                _ => return Err(TurnError::bad("子目录名只能包含常规目录片段").into()),
            }
        }
        return Ok(finalPath);
    }

    if dirCleaned.is_empty() {
        return Err(invalidField("directory"));
    }
    authorizeAncestor(Path::new(&dirCleaned))
}

pub(super) async fn list(control: &Control, caller: &Caller) -> Result<Value, Fail> {
    let dataRoot = control.data.clone();
    let botsRoot = control.bots.clone();
    let caller = caller.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let items = listScienceProjects(&dataRoot, true).map_err(mapScienceError)?;
        let paired = matches!(caller.source, RequestSource::Paired(_));
        let mut out = Vec::with_capacity(items.len());
        for s in items {
            if paired
                && s.exists
                && resolveWorkspace(&dataRoot, &botsRoot, &caller, &s.directory).is_err()
            {
                continue;
            }
            if paired && !s.exists {
                continue;
            }
            out.push(summaryToApiJson(&s));
        }
        Ok(Value::Array(out))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn create(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    if matches!(caller.source, RequestSource::Paired(_)) {
        return Err(TurnError::forbidden("配对设备不可新建论文工作区").into());
    }
    let title = trimmed(input, "title", 1, 200)?.to_owned();
    let rawDir = input
        .get("directory")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let parentDir = input
        .get("parentDirectory")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let topicSeed = input
        .get("topicSeed")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let targetDir = resolveCreateTargetDirectory(
        control,
        caller,
        &rawDir,
        parentDir.as_deref(),
        &title,
    )?;
    let (leaseOwned, checkExisting) = if targetDir.exists() {
        (
            requireAuthorizedWriteLease(&targetDir, lease)?,
            true,
        )
    } else {
        (
            lease
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            false,
        )
    };
    let _ = checkExisting;

    let dataRoot = control.data.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let summary = createScienceProject(
            &dataRoot,
            leaseOwned.as_deref(),
            CreateScienceProjectRequest {
                directory: targetDir,
                name: Some(title),
                topic: topicSeed,
                createOutline: true,
            },
        )
        .map_err(mapScienceError)?;
        let createdPath = PathBuf::from(&summary.directory);
        if let Some(ref cid) = leaseOwned {
            let _ = coda_core::lease::Leases::open(&createdPath, cid).and_then(|l| l.claim());
        }
        let _ = coda_science::paperIndex::syncWorkspaceIndex(&createdPath);
        Ok(summaryToApiJson(&summary))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn open(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = lease
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let dataRoot = control.data.clone();
    let isPaired = matches!(caller.source, RequestSource::Paired(_));
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let hasManifest = readProjectManifest(&dir)
            .map_err(mapScienceError)?
            .is_some();
        let summary = if hasManifest {
            ensureWorkspaceDirs(
                &dir,
                leaseOwned.as_deref(),
                &[
                    "literature",
                    "knowledge",
                    "figures",
                    "manuscript",
                    ".coda/sessions",
                    ".coda/science",
                    ".coda/science/ocrCache",
                    ".coda/science/suggestions",
                ],
            )
            .map_err(mapScienceError)?;
            openScienceProject(&dataRoot, &dir)
                .map_err(mapScienceError)?
                .project
        } else {
            if isPaired {
                return Err(TurnError::forbidden("配对设备不可初始化新工程目录").into());
            }
            createScienceProject(
                &dataRoot,
                leaseOwned.as_deref(),
                CreateScienceProjectRequest {
                    directory: dir,
                    name: None,
                    topic: None,
                    createOutline: false,
                },
            )
            .map_err(mapScienceError)?
        };
        Ok(summaryToApiJson(&summary))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn remove(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    if matches!(caller.source, RequestSource::Paired(_)) {
        return Err(TurnError::forbidden("配对设备不可修改桌面工作区列表").into());
    }
    let rawDir = coda_core::path::normalizeDirectoryInput(requireDirectoryField(input, "directory")?);
    let rawPath = PathBuf::from(rawDir);
    if !rawPath.is_absolute() {
        return Err(invalidField("directory"));
    }
    let dataRoot = control.data.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let removed = removeScienceProject(&dataRoot, &rawPath).map_err(mapScienceError)?;
        Ok(json!({ "removed": removed }))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn tree(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let dataRoot = control.data.clone();
    let runs = control.scienceRuns.clone();
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let snapshot = openScienceProject(&dataRoot, &dir).map_err(mapScienceError)?;
        let literature: Vec<Value> = snapshot
            .papers
            .iter()
            .map(|p| {
                let liveOcr = runs.getOcrStatus(&dir, &p.paperSlug);
                paperMetaToApiJson(p, liveOcr)
            })
            .collect();
        let knowledge: Vec<Value> = snapshot
            .knowledgeCards
            .iter()
            .map(|e| parseMarkdownItemFromEntry(&dir, "knowledge", e))
            .collect();
        let manuscripts: Vec<Value> = snapshot
            .manuscripts
            .iter()
            .map(|e| parseMarkdownItemFromEntry(&dir, "manuscript", e))
            .collect();

        let manifests = listFigures(&dir).map_err(mapScienceError)?;
        let figures: Vec<Value> = manifests
            .into_iter()
            .map(|m| {
                let currentVer = m
                    .versions
                    .iter()
                    .find(|v| v.version == m.currentVersion)
                    .or_else(|| m.versions.last());
                let integrityStatus = currentVer
                    .map(|v| match checkFigureDataIntegrity(&dir, &v.inputFiles).0 {
                        DataIntegrityState::Verified => "verified",
                        DataIntegrityState::Modified => "modified",
                        DataIntegrityState::Missing => "missing",
                    })
                    .unwrap_or("verified");
                json!({
                    "figId": m.figId,
                    "title": m.title,
                    "currentVersion": m.currentVersion,
                    "versionCount": m.versions.len(),
                    "integrityStatus": integrityStatus,
                    "updatedAt": m.updatedAt,
                })
            })
            .collect();

        Ok(json!({
            "directory": snapshot.project.directory,
            "title": snapshot.project.name,
            "literature": literature,
            "knowledge": knowledge,
            "figures": figures,
            "manuscripts": manuscripts,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}
