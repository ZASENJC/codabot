//! 工具与技能安装的事务日志。安装器持有原有写锁，这里只保存和恢复同一次替换。
use super::{
    artifact::sha256Hex,
    grant,
    installError::InstallerError,
    metadata::{validSkillName, validToolId},
};
use crate::privateFile::writeAtomicFile;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpgradeJournal {
    id: String,
    kind: String,
    phase: String,
    stagingDir: String,
    backupDir: String,
    targetDir: String,
    hadPrevious: bool,
    previousSha256: Option<String>,
    newSha256: String,
    #[serde(default)]
    previousGrant: Option<grant::GrantRecord>,
}

impl UpgradeJournal {
    pub(super) fn tool(
        name: &str,
        runId: &str,
        hadPrevious: bool,
        previousSha256: Option<String>,
        newSha256: &str,
        previousGrant: Option<grant::GrantRecord>,
    ) -> Self {
        Self {
            id: name.to_owned(),
            kind: "tool".to_owned(),
            phase: "replacing".to_owned(),
            stagingDir: format!(".staging/{runId}/pkg"),
            backupDir: format!(".staging/{runId}/backup"),
            targetDir: format!("packages/{name}"),
            hadPrevious,
            previousSha256,
            newSha256: newSha256.to_owned(),
            previousGrant,
        }
    }

    pub(super) fn skill(name: &str, runId: &str, hadPrevious: bool, newSha256: String) -> Self {
        Self {
            id: name.to_owned(),
            kind: "skill".to_owned(),
            phase: "replacing".to_owned(),
            stagingDir: format!(".staging/{runId}/new"),
            backupDir: format!(".staging/{runId}/backup"),
            targetDir: name.to_owned(),
            hadPrevious,
            previousSha256: None,
            newSha256,
            previousGrant: None,
        }
    }

    pub(super) fn write(&self, journalPath: &Path, runDir: &Path) -> Result<(), InstallerError> {
        let journalBytes = serde_json::to_vec_pretty(self)
            .map_err(|e| InstallerError::gateway(500, format!("无法序列化事务日志：{e}")))?;
        if let Err(err) = writeAtomicFile(journalPath, &journalBytes) {
            let _ = fs::remove_dir_all(runDir);
            return Err(InstallerError::gateway(
                500,
                format!("写入事务日志失败：{err}"),
            ));
        }
        Ok(())
    }

    pub(super) fn commit(mut self, journalPath: &Path, runDir: &Path) {
        self.phase = "committed".to_owned();
        if let Ok(bytes) = serde_json::to_vec_pretty(&self) {
            let _ = writeAtomicFile(journalPath, &bytes);
        }
        let _ = fs::remove_file(journalPath);
        let _ = fs::remove_dir_all(runDir);
    }
}

/// 启动时恢复所有未提交的升级/安装事务（仅限宿主单实例启动期调用，不在并发安装期间全量扫描）。
pub fn recoverInterrupted(dataRoot: &Path) {
    recoverKind(dataRoot, "toolsV2");
    recoverKind(dataRoot, "skills");
}

fn validStagingRunId(runId: &str) -> bool {
    !runId.is_empty()
        && runId.len() <= 160
        && runId != "."
        && runId != ".."
        && runId
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn isSymlinkPath(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn validateJournal(
    expectedKind: &str,
    journalPath: &Path,
    baseDir: &Path,
    journal: &UpgradeJournal,
) -> Option<(PathBuf, PathBuf, PathBuf, PathBuf)> {
    if journal.kind != expectedKind || !matches!(journal.phase.as_str(), "replacing" | "committed")
    {
        return None;
    }
    let fileStem = journalPath
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_suffix(".journal.json"))?;
    if fileStem != journal.id {
        return None;
    }
    let expectedStagingLeaf = match expectedKind {
        "tool" => {
            if !validToolId(&journal.id) || journal.targetDir != format!("packages/{}", journal.id)
            {
                return None;
            }
            "pkg"
        }
        "skill" => {
            if !validSkillName(&journal.id) || journal.targetDir != journal.id {
                return None;
            }
            "new"
        }
        _ => return None,
    };
    let stagingRun = journal
        .stagingDir
        .strip_prefix(".staging/")?
        .strip_suffix(&format!("/{expectedStagingLeaf}"))?;
    let backupRun = journal
        .backupDir
        .strip_prefix(".staging/")?
        .strip_suffix("/backup")?;
    if stagingRun != backupRun || !validStagingRunId(stagingRun) {
        return None;
    }
    for raw in [&journal.targetDir, &journal.stagingDir, &journal.backupDir] {
        let p = Path::new(raw);
        if p.is_absolute()
            || raw.contains('\\')
            || p.components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return None;
        }
    }
    let targetDir = baseDir.join(&journal.targetDir);
    let stagingDir = baseDir.join(&journal.stagingDir);
    let backupDir = baseDir.join(&journal.backupDir);
    let runDir = baseDir.join(".staging").join(stagingRun);
    if isSymlinkPath(journalPath)
        || isSymlinkPath(baseDir)
        || isSymlinkPath(&baseDir.join(".staging"))
        || isSymlinkPath(&runDir)
        || isSymlinkPath(&stagingDir)
        || isSymlinkPath(&backupDir)
        || isSymlinkPath(&targetDir)
    {
        return None;
    }
    if expectedKind == "tool" {
        let packagesDir = baseDir.join("packages");
        let published = baseDir.join(format!("{}.tool.js", journal.id));
        if isSymlinkPath(&packagesDir) || isSymlinkPath(&published) {
            return None;
        }
    }
    Some((targetDir, stagingDir, backupDir, runDir))
}

fn recoverJournalFile(
    dataRoot: &Path,
    expectedKind: &str,
    baseDir: &Path,
    stagingRoot: &Path,
    journalPath: &Path,
) {
    if isSymlinkPath(journalPath) {
        let _ = fs::remove_file(journalPath);
        return;
    }
    let Ok(raw) = fs::read(journalPath) else {
        let _ = fs::remove_file(journalPath);
        return;
    };
    let Ok(journal) = serde_json::from_slice::<UpgradeJournal>(&raw) else {
        let _ = fs::remove_file(journalPath);
        return;
    };
    let Some((targetDir, stagingDir, backupDir, runDir)) =
        validateJournal(expectedKind, journalPath, baseDir, &journal)
    else {
        // 非法或疑似伪造事务日志：只删除日志文件本身，不做恢复、不写授权、不删目录。
        let _ = fs::remove_file(journalPath);
        return;
    };
    let _ = &stagingDir;
    if journal.phase != "committed" {
        if journal.hadPrevious && backupDir.exists() {
            if targetDir.exists() {
                let _ = fs::remove_dir_all(&targetDir);
            }
            if let Some(parent) = targetDir.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if fs::rename(&backupDir, &targetDir).is_ok() && journal.kind == "tool" {
                let restoredBundle = targetDir.join("plugin.tool.js");
                if !isSymlinkPath(&restoredBundle)
                    && let Ok(bytes) = fs::read(&restoredBundle)
                {
                    let published = baseDir.join(format!("{}.tool.js", journal.id));
                    let _ = writeAtomicFile(&published, &bytes);
                }
            }
        } else if !journal.hadPrevious {
            if targetDir.exists() {
                let _ = fs::remove_dir_all(&targetDir);
            }
            if journal.kind == "tool" {
                let published = baseDir.join(format!("{}.tool.js", journal.id));
                if let Ok(bytes) = fs::read(&published)
                    && sha256Hex(&bytes) == journal.newSha256
                {
                    let _ = fs::remove_file(&published);
                }
            }
        }
        if journal.kind == "tool"
            && let Err(err) =
                grant::restoreGrant(dataRoot, &journal.id, journal.previousGrant.as_ref())
        {
            tracing::warn!("插件「{}」中断恢复旧授权记录失败：{}", journal.id, err);
        }
    }
    if runDir.starts_with(stagingRoot) && runDir != stagingRoot && !isSymlinkPath(&runDir) {
        let _ = fs::remove_dir_all(&runDir);
    }
    let _ = fs::remove_file(journalPath);
}

/// 仅在已持有同名 `WriteQueue` 写锁后调用，只恢复当前同名插件/技能遗留的单个事务日志，不干扰其他并发安装。
pub(super) fn recoverNamedJournal(dataRoot: &Path, folder: &str, id: &str) {
    let expectedKind = if folder == "toolsV2" { "tool" } else { "skill" };
    let baseDir = dataRoot.join(folder);
    let stagingRoot = baseDir.join(".staging");
    let journalPath = stagingRoot.join(format!("{id}.journal.json"));
    if fs::symlink_metadata(&journalPath).is_ok_and(|m| m.is_file()) {
        recoverJournalFile(dataRoot, expectedKind, &baseDir, &stagingRoot, &journalPath);
    }
}

fn recoverKind(dataRoot: &Path, folder: &str) {
    let expectedKind = if folder == "toolsV2" { "tool" } else { "skill" };
    let baseDir = dataRoot.join(folder);
    let stagingRoot = baseDir.join(".staging");
    if isSymlinkPath(&baseDir) || isSymlinkPath(&stagingRoot) {
        return;
    }
    let Ok(entries) = fs::read_dir(&stagingRoot) else {
        return;
    };
    let mut journals = Vec::new();
    let mut otherDirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".journal.json")
            && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() || m.file_type().is_symlink())
        {
            journals.push(path);
        } else {
            otherDirs.push(path);
        }
    }
    for journalPath in journals {
        recoverJournalFile(dataRoot, expectedKind, &baseDir, &stagingRoot, &journalPath);
    }
    for orphan in otherDirs {
        let Ok(meta) = fs::symlink_metadata(&orphan) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            let _ = fs::remove_file(&orphan);
        } else {
            let _ = fs::remove_dir_all(&orphan);
        }
    }
}
