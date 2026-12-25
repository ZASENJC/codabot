use super::{
    History, Result, Selection, WorkHistory, legacy, limit, now, pending, sha, snapshot, uid,
};
use chrono::DateTime;
use coda_core::{
    lease::Leases,
    storage::{LockKind, PathKey, ScopedFiles, WriteGuard, WriteMode, WriteQueue},
};
use coda_kernel::KernelError;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// 绑定宿主已授权的工作区、客户端和会话子目录。工作区接管及确认仍由原有 lease 接口处理。
#[derive(Clone)]
pub struct HistoryDirectory {
    pub(super) workspace: String,
    directory: String,
    path: PathBuf,
    rootKey: PathKey,
    lease: Leases,
}

#[derive(Clone)]
pub(super) struct Disk {
    pub(super) files: ScopedFiles,
    pub(super) lease: Leases,
    pub(super) guard: Arc<WriteGuard>,
    pub(super) file: String,
    pub(super) revision: [u8; 32],
    scope: String,
    // 待转换原件只在首次实际写入时备份；读取列表和详情不触发迁移。
    original: Option<Vec<u8>>,
}

fn historyKeys(directory: &PathKey, file: &str) -> [PathKey; 3] {
    [
        directory.joinParts(&[file]),
        directory.joinParts(&[&format!("{file}.pending")]),
        directory.joinParts(&[&format!("{file}.resend")]),
    ]
}

pub(super) fn validFile(file: &str) -> bool {
    file.strip_suffix(".jsonl").is_some_and(|stem| {
        !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

impl Disk {
    /// 与整轮 Owner 共用 scope。短写锁覆盖一次发布或合并，读者只会拿到同一批快照。
    pub(super) fn lockJournal(&self) -> Result<WriteGuard> {
        let guard = WriteQueue::global().acquireLocal(
            &historyKeys(self.files.rootKey(), &self.file),
            LockKind::Write,
            false,
            Some(&self.scope),
            None,
        )?;
        self.lease.renew()?;
        Ok(guard)
    }

    pub(super) fn check(&self) -> Result<()> {
        self.lease.renew()?;
        if sha(&self.files.read(&self.file, limit)?) != self.revision {
            return Err(KernelError("ESTALE"));
        }
        Ok(())
    }

    pub(super) fn save(&mut self, bytes: &[u8]) -> Result<()> {
        self.lease.renew()?;
        if let Some(source) = &self.original {
            self.check()?;
            let backup = format!("{}.piOriginal", self.file);
            match self
                .files
                .write(&backup, source, WriteMode::Exclusive, None)
            {
                Ok(()) => (),
                Err(e) if e.code() == "EEXIST" => {
                    if self.files.read(&backup, limit)? != *source {
                        return Err(KernelError("ESTALE"));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        self.files
            .write(&self.file, bytes, WriteMode::Atomic, Some(&self.revision))?;
        self.saved(bytes);
        Ok(())
    }

    pub(super) fn prepare(&mut self, bytes: &[u8]) -> Result<()> {
        if self.original.is_some() {
            self.save(bytes)
        } else {
            self.check()
        }
    }

    pub(super) fn saved(&mut self, bytes: &[u8]) {
        self.revision = sha(bytes);
        self.original = None;
    }
}

impl HistoryDirectory {
    /// 活动注册表使用相对 sessions 的线程名，不能让设备线程命中主人同名会话。
    pub(crate) fn threadName(&self, file: &str) -> String {
        self.directory.strip_prefix(".agent/sessions/").map_or_else(|| file.to_owned(), |dir| format!("{dir}/{file}"))
    }

    pub fn open(workspace: &str, directory: &str, trustedClient: &str) -> Result<Self> {
        let root = Path::new(workspace);
        if !root.is_absolute()
            || !(directory == ".agent/sessions" || directory.starts_with(".agent/sessions/"))
            || directory
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(KernelError("INVALID_SESSION_DIRECTORY"));
        }
        let lease = Leases::open(root, trustedClient)?;
        let rootKey = PathKey::resolve(root)?.joinParts(&directory.split('/').collect::<Vec<_>>());
        let path = root.join(directory);
        Ok(Self {
            workspace: workspace.into(),
            directory: directory.into(),
            path,
            rootKey,
            lease,
        })
    }

    fn locked(&self, file: &str, create: bool) -> Result<Disk> {
        if !validFile(file) {
            return Err(KernelError("INVALID_SESSION_FILE"));
        }
        // 不能隐式接管另一持有人，或让已撤销的客户端通过重新 claim 恢复自身权限。
        self.lease.renew()?;
        let scope = uid();
        let files = match self.lease.scopeInQueue(&self.directory, Some(&scope)) {
            Err(e) if create && e.code() == "ENOENT" => {
                self.lease.scope("")?.mkdir(&self.directory, true)?;
                self.lease.scopeInQueue(&self.directory, Some(&scope))?
            }
            other => other?,
        };
        // 整轮占有主件与两份日志，阻止并发修改和目录拆搬。发布之间仍允许列表和跨会话读取。
        let guard = WriteQueue::global().acquireLocal(
            &historyKeys(&self.rootKey, file),
            LockKind::Owner,
            true,
            Some(&scope),
            None,
        )?;
        self.lease.renew()?;
        Ok(Disk {
            files,
            lease: self.lease.clone(),
            guard: Arc::new(guard),
            scope,
            file: file.into(),
            revision: [0; 32],
            original: None,
        })
    }

    /// 管理/运行写者的唯一入口。先恢复日志，随后才允许选择叶或开始下一轮。
    pub fn take(&self, file: &str, selection: Selection<'_>) -> Result<History> {
        let mut disk = self.locked(file, false)?;
        let guard = disk.lockJournal()?;
        let mut source = disk.files.read(file, limit)?;
        if let Some(journal) = pending::load(&disk.files, file)? {
            source = pending::recover(&disk.files, file, &self.workspace, &source, &journal)?;
        }
        if let Some(marker) = super::resend::Marker::load(&disk.files, file)? {
            source = marker.recover(&disk.files, file, &source, &self.workspace)?;
        }
        drop(guard);
        let checked = legacy::inspect(&source, &self.workspace)?;
        let tree = checked.tree.ok_or(KernelError("HISTORY_READONLY"))?;
        disk.revision = sha(&source);
        let bytes = if checked.backupSuffix.is_some() {
            disk.original = Some(source);
            snapshot(&tree)?
        } else {
            source
        };
        History::document(&self.workspace, tree, bytes, selection, Some(disk))
    }

    pub(crate) fn createWith(
        &self,
        file: &str,
        parentFile: Option<&str>,
        initialHostRows: &[Value],
        populate: impl FnOnce(&mut History) -> Result<()>,
    ) -> Result<History> {
        let mut disk = self.locked(file, true)?;
        if pending::load(&disk.files, file)?.is_some()
            || super::resend::Marker::load(&disk.files, file)?.is_some()
        {
            return Err(KernelError("ESTALE"));
        }
        let mut history = History::newMemory(&self.workspace, parentFile)?;
        for body in initialHostRows {
            history.appendHostDeferred(body.clone())?;
        }
        populate(&mut history)?;
        history.audit()?;
        disk.files
            .write(file, &history.bytes, WriteMode::Exclusive, None)?;
        disk.saved(&history.bytes);
        history.disk = Some(disk);
        Ok(history)
    }

    /// 独占发布包含全部初始配置的快照；重试遇同名文件返回 EEXIST。
    pub fn create(
        &self,
        file: &str,
        parentFile: Option<&str>,
        initialHostRows: &[Value],
    ) -> Result<History> {
        self.createWith(file, parentFile, initialHostRows, |_| Ok(()))
    }

    /// Work 的空对话也保存模型和思考设置。子会话的档名及运行状态由宿主写入。
    pub fn createWork(
        &self,
        child: Option<&Value>,
        model: Option<&str>,
        thinking: Option<&str>,
    ) -> Result<History> {
        self.createWorkWith(child, model, thinking, |_| Ok(()))
    }

    /// 原子创建 Work 会话，并在首次落盘前允许调用方追加初始快照行；任一步失败均不在磁盘残留文件。
    pub fn createWorkWith(
        &self,
        child: Option<&Value>,
        model: Option<&str>,
        thinking: Option<&str>,
        populate: impl FnOnce(&mut History) -> Result<()>,
    ) -> Result<History> {
        let file = format!("{}_{}.jsonl", now().replace([':', '.'], "-"), uid());
        let mut rows = Vec::new();
        let childText = |key: &str| child.and_then(|c| c[key].as_str());
        let level = childText("thinkingLevel").or(thinking);
        rows.push(
            json!({"type":"custom","customType":"codaReasoning","data":{"thinkingLevel":level}}),
        );
        if let Some(child) = child {
            if !childText("parentFile").is_some_and(validFile) {
                return Err(KernelError("INVALID_PARENT_SESSION"));
            }
            if let Some(context) = child.get("context") {
                match context.as_str() {
                    Some("fresh") => {}
                    Some("fork") => {
                        let Some(forkedFrom) = child.get("forkedFrom").and_then(Value::as_object)
                        else {
                            return Err(KernelError("INVALID_CHILD"));
                        };
                        if !forkedFrom
                            .get("file")
                            .and_then(Value::as_str)
                            .is_some_and(validFile)
                        {
                            return Err(KernelError("INVALID_CHILD"));
                        }
                        if forkedFrom
                            .get("leafId")
                            .is_some_and(|v| !v.as_str().is_some_and(|s| !s.is_empty()))
                        {
                            return Err(KernelError("INVALID_CHILD"));
                        }
                    }
                    _ => return Err(KernelError("INVALID_CHILD")),
                }
            }
            rows.push(json!({"type":"session_info","name":childText("name").ok_or(KernelError("INVALID_SESSION_NAME"))?}));
            let mut info = child.clone();
            info["file"] = json!(file);
            info["status"] = json!("running");
            rows.push(json!({"type":"custom","customType":"codaSubAgentInfo","data":info}));
            if let (Some(provider), Some(model)) = (childText("providerId"), childText("modelId")) {
                rows.push(json!({"type":"model_change","provider":provider,"modelId":model}));
            }
        }
        if let Some(model) = model {
            rows.push(json!({"type":"model_change","provider":"newApi","modelId":model}));
        }
        if let Some(level) = level {
            rows.push(json!({"type":"thinking_level_change","thinkingLevel":level}));
        }
        self.createWith(&file, childText("parentFile"), &rows, populate)
    }

    /// 原子创建从既有对话分叉出的顶层 Work 会话，首轮即落盘初始配置与快照；任一步失败均不留残留文件。
    pub fn createForkedWork(
        &self,
        initialHostRows: &[Value],
        populate: impl FnOnce(&mut History) -> Result<()>,
    ) -> Result<History> {
        let file = format!("{}_{}.jsonl", now().replace([':', '.'], "-"), uid());
        self.createWith(&file, None, initialHostRows, populate)
    }

    fn readSource(&self, file: &str) -> Result<Vec<u8>> {
        if !validFile(file) {
            return Err(KernelError("INVALID_SESSION_FILE"));
        }
        let scope = uid();
        let guard = WriteQueue::global().acquireLocal(
            &historyKeys(&self.rootKey, file),
            LockKind::Read,
            false,
            Some(&scope),
            None,
        )?;
        let files = self.lease.scopeInQueue(&self.directory, Some(&scope))?;
        let source = files.read(file, limit)?;
        let journal = pending::load(&files, file)?;
        let marker = super::resend::Marker::load(&files, file)?;
        drop(guard);
        let source = match journal {
            Some(journal) => pending::view(&self.workspace, &source, &journal)?,
            None => source,
        };
        match marker {
            Some(marker) => marker.view(&source, &self.workspace),
            None => Ok(source),
        }
    }

    /// 只给空闲同步索引做短时缓存提示。存在未合并日志时必须读取完整视图。
    /// 会话文件及其恢复日志都确实不存在。读取失败、权限错误等一律不算缺失。
    pub(crate) fn absent(&self, file: &str) -> bool {
        validFile(file)
            && self.lease.scope(&self.directory).is_ok_and(|files| {
                ["", ".pending", ".resend"].iter().all(|suffix| {
                    files
                        .stat(&format!("{file}{suffix}"))
                        .is_err_and(|e| e.code() == "ENOENT")
                })
            })
    }
    pub(crate) fn syncStamp(&self, file: &str) -> Option<coda_core::storage::FileMeta> {
        if !validFile(file) {
            return None;
        }
        let files = self.lease.scope(&self.directory).ok()?;
        for suffix in ["pending", "resend"] {
            if !files
                .stat(&format!("{file}.{suffix}"))
                .is_err_and(|e| e.code() == "ENOENT")
            {
                return None;
            }
        }
        files.stat(file).ok()
    }

    /// 实例身份只取自受租约保护的会话头。旧格式仍由完整会话读取器判定。
    pub(crate) fn syncIdentity(&self, file: &str) -> Result<String> {
        use std::io::{BufRead, BufReader, Read};
        if !validFile(file) {
            return Err(super::invalid);
        }
        let files = self.lease.scope(&self.directory)?;
        let line = files.readStreaming(file, |input| {
            let mut line = String::new();
            BufReader::new(input.take(64 * 1024)).read_line(&mut line)?;
            Ok(line)
        })?;
        if line.ends_with('\n')
            && let Ok(value) = legacy::strictValue(line.trim_end())
            && value["type"] == "session"
            && value["format"] == "codaSession"
            && value["version"] == 2
            && value["workspace"] == self.workspace
            && let Some(id) = value["id"].as_str().filter(|s| !s.is_empty())
        {
            return Ok(id.to_owned());
        }
        self.read(file)?
            .work
            .rows()
            .first()
            .and_then(|row| row["id"].as_str())
            .map(str::to_owned)
            .ok_or(super::invalid)
    }

    /// 展示合并后的 pending 视图但不产生磁盘副作用。空 rows 表示损坏且无法投影。
    pub fn read(&self, file: &str) -> Result<HistoryView> {
        self.view(&self.readSource(file)?)
    }

    fn view(&self, source: &[u8]) -> Result<HistoryView> {
        let checked = legacy::inspect(source, &self.workspace)?;
        let work = match checked.tree {
            Some(tree) => WorkHistory::fromCoda(&tree)?,
            None => WorkHistory::fromHostRows(&checked.rows)?,
        };
        Ok(HistoryView {
            work,
            readonlyReason: checked.reason,
        })
    }

    /// 普通发送及子会话父链的预检。无开始标记的 C3 只读头，含 Unicode 转义时仍完整解析。
    pub(crate) fn requireResolved(&self, file: &str) -> Result<(Option<String>, super::RecoveryGate)> {
        let source = self.readSource(file)?;
        let text = std::str::from_utf8(&source).map_err(|_| super::invalid)?;
        if !text.contains("codaToolStart") && !text.contains("\\u") {
            let header = legacy::strictValue(text.lines().next().ok_or(super::invalid)?)?;
            if header["type"] == "session" && header["format"] == "codaSession"
                && header["version"] == 2 && header["workspace"] == self.workspace
            {
                let parent = header["parentSession"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                return Ok((parent, super::RecoveryGate::default()));
            }
        }
        let view = self.view(&source)?;
        if view.readonlyReason.is_some() {
            return Err(super::readonly);
        }
        let gate = view.work.recoveryGate(view.work.lastLeaf())?;
        Ok((view.work.parentSession().map(str::to_owned), gate))
    }

    /// 活跃会话从调用者拥有的回合内存取摘要。目录枚举不等待某个长回合持有的子文件锁。
    /// 枚举只提供候选名称；实际返回的非活跃项全部由同一 lease 派生的目录能力读取并校验。
    pub fn list(&self, mut active: impl FnMut(&str) -> Option<WorkHistory>) -> Result<Vec<Value>> {
        self.lease.scope(&self.directory)?;
        let names = std::fs::read_dir(&self.path)
            .map_err(|e| KernelError(coda_core::storage::StorageError::from(e).code()))?;
        let mut items = Vec::new();
        for entry in names {
            let entry = entry.map_err(|_| KernelError("EIO"))?;
            if !entry.file_type().map_err(|_| KernelError("EIO"))?.is_file() {
                continue;
            }
            let Some(file) = entry
                .file_name()
                .to_str()
                .filter(|f| validFile(f))
                .map(str::to_owned)
            else {
                continue;
            };
            let work = match active(&file) {
                Some(work) => work,
                None => match self.read(&file) {
                    Ok(v) => v.work,
                    Err(e @ KernelError("EIO")) => return Err(e),
                    Err(_) => continue,
                },
            };
            if work.parentSession().is_none_or(str::is_empty) {
                items.push(work.summary(&file));
            }
        }
        let time = |v: &Value| {
            v["modified"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        };
        items.sort_by_cached_key(|v| std::cmp::Reverse(time(v)));
        Ok(items)
    }
}

pub struct HistoryView {
    pub work: WorkHistory,
    pub readonlyReason: Option<String>,
}

/// 批量旧会话转换的单文件结果（对应 `utils/workspace/convertHistories.ts`）。
pub enum ConvertStatus {
    Converted,
    Current,
    Readonly(String),
}

/// 在与回合、删除、重命名共用的会话锁和无主租约校验下，将单个旧 pi 会话转为 Coda v2 并独占备份原件。
pub fn convertHistoryFile(
    workspace: &Path,
    subdir: &str,
    file: &str,
) -> Result<ConvertStatus> {
    if !workspace.is_absolute()
        || !validFile(file)
        || (!subdir.is_empty()
            && subdir
                .split('/')
                .any(|part| matches!(part, "" | "." | "..")))
    {
        return Err(KernelError("INVALID_SESSION_FILE"));
    }
    let workspaceStr = workspace
        .to_str()
        .ok_or(KernelError("INVALID_SESSION_DIRECTORY"))?;
    let relDir = if subdir.is_empty() {
        ".agent/sessions".to_owned()
    } else {
        format!(".agent/sessions/{subdir}")
    };
    let sessionDir = workspace.join(&relDir);
    let dirMeta = std::fs::symlink_metadata(&sessionDir)
        .map_err(|e| KernelError(coda_core::storage::StorageError::from(e).code()))?;
    if !dirMeta.is_dir() || dirMeta.file_type().is_symlink() {
        return Err(KernelError("ELOOP"));
    }
    let canonicalDir = coda_core::path::canonicalizePath(&sessionDir)
        .map_err(|e| KernelError(coda_core::storage::StorageError::from(e).code()))?;
    if !coda_core::path::isSameOrWithinPath(&sessionDir, &canonicalDir)
        || !coda_core::path::isSameOrWithinPath(&canonicalDir, &sessionDir)
    {
        return Err(KernelError("ELOOP"));
    }

    let parts: Vec<&str> = relDir.split('/').collect();
    let directory = PathKey::resolve(workspace)?.joinParts(&parts);
    let scope = uid();
    let _guard = WriteQueue::global().acquireLocal(
        &historyKeys(&directory, file),
        LockKind::Write,
        true,
        Some(&scope),
        None,
    )?;
    // 不传 clientId：若该工程当前被页面或他端占用，直接报 conflict，绝不强行抢占。
    Leases::assertWrite(workspace, None)?;

    let filePath = sessionDir.join(file);
    let fileMeta = std::fs::symlink_metadata(&filePath)
        .map_err(|e| KernelError(coda_core::storage::StorageError::from(e).code()))?;
    if !fileMeta.is_file() || fileMeta.file_type().is_symlink() {
        return Err(KernelError("INVALID_SESSION_FILE"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fileMeta.nlink() != 1 {
            return Err(KernelError("INVALID_SESSION_FILE"));
        }
    }

    let files = ScopedFiles::openUnleasedScoped(&sessionDir, &scope)?;
    let mut source = files.read(file, limit)?;
    if let Some(journal) = pending::load(&files, file)? {
        source = pending::recover(&files, file, workspaceStr, &source, &journal)?;
    }
    if let Some(marker) = super::resend::Marker::load(&files, file)? {
        source = marker.recover(&files, file, &source, workspaceStr)?;
    }
    let checked = match legacy::inspect(&source, workspaceStr) {
        Ok(checked) => checked,
        Err(KernelError("WORKSPACE_DENIED")) => {
            return Ok(ConvertStatus::Readonly(
                "会话记录的工作区与当前工作区不符".into(),
            ));
        }
        Err(error) => return Err(error),
    };
    let Some(tree) = checked.tree else {
        return Ok(ConvertStatus::Readonly(
            checked
                .reason
                .unwrap_or_else(|| "会话记录的结构不符合可无损转换的格式".into()),
        ));
    };
    let Some(suffix) = checked.backupSuffix else {
        return Ok(ConvertStatus::Current);
    };
    let converted = snapshot(&tree)?;
    let revision = sha(&source);
    if sha(&files.read(file, limit)?) != revision {
        return Err(KernelError("ESTALE"));
    }
    let backup = format!("{file}{suffix}");
    match files.write(&backup, &source, WriteMode::Exclusive, None) {
        Ok(()) => {}
        Err(error) if error.code() == "EEXIST" => {
            if files.read(&backup, limit)? != source {
                return Err(KernelError("ESTALE"));
            }
        }
        Err(error) => return Err(error.into()),
    }
    if sha(&files.read(file, limit)?) != revision {
        return Err(KernelError("ESTALE"));
    }
    files.write(file, &converted, WriteMode::Atomic, Some(&revision))?;
    Ok(ConvertStatus::Converted)
}
