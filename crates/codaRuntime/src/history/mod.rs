//! Work、Coda 与临时会话共用的历史树。阻塞磁盘操作由宿主在 blocking worker 中调用。
#![allow(non_snake_case, non_upper_case_globals)]

mod fork;
#[cfg(target_os = "ios")]
pub(crate) mod ios;
mod legacy;
mod native;
mod pending;
mod resend;
pub mod roomMessage;
mod storage;
pub mod work;

use chrono::{DateTime, SecondsFormat, Utc};
use coda_kernel::{KernelError, SessionFile};
pub use fork::{
    ForkRange, ForkSnapshot, ForkTarget, buildForkSnapshot, buildForkSnapshotFromRange,
    locateConversationForkRange, locateForkRange,
};
pub use native::{HistoryReader, NativeTurn};
use ring::digest::{SHA256, digest};
use serde_json::{Value, json};
use std::time::SystemTime;
use storage::Disk;
pub use storage::{ConvertStatus, HistoryDirectory, HistoryView, convertHistoryFile};
use uuid::Uuid;
pub use work::{DeleteTarget, WorkHistory};
pub(crate) use work::recovery::{RecoveryDecision, RecoveryGate, toolStart};

pub type Result<T> = std::result::Result<T, KernelError>;
const limit: usize = 128 * 1024 * 1024;
const readonly: KernelError = KernelError("HISTORY_READONLY");
const invalid: KernelError = KernelError("INVALID_SESSION_FILE");
const conflict: KernelError = KernelError("ESTALE");

fn uid() -> String {
    Uuid::new_v4().to_string()
}
fn now() -> String {
    DateTime::<Utc>::from(SystemTime::now()).to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn sha(bytes: &[u8]) -> [u8; 32] {
    digest(&SHA256, bytes)
        .as_ref()
        .try_into()
        .expect("SHA-256 固定 32 字节")
}
fn snapshot(tree: &SessionFile) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    tree.write(&mut bytes)
        .map_err(|_| KernelError("SESSION_WRITE"))?;
    Ok(bytes)
}

/// 区分空根与没有指定叶；后者按文件中最后追加的行恢复。
#[derive(Clone, Copy)]
pub enum Selection<'a> {
    Last,
    Root,
    Entry(&'a str),
}

impl Selection<'_> {
    fn resolve(self, tree: &SessionFile) -> Result<Option<String>> {
        match self {
            Self::Last => tree.selectedLeaf(None).map_err(|_| invalid),
            Self::Root => Ok(None),
            Self::Entry(id) => tree
                .selectedLeaf(Some(id))
                .map_err(|_| KernelError("UNKNOWN_LEAF")),
        }
    }
}

/// 活跃时由回合持有。内存和磁盘提交都先验证完整新树，提交成功后再将其发布给读者。
pub struct History {
    workspace: String,
    id: String,
    tree: SessionFile,
    bytes: Vec<u8>,
    leaf: Option<String>,
    disk: Option<Disk>,
    unavailable: bool,
    resend: Option<(String, Option<resend::Marker>)>,
}

impl History {
    fn document(
        workspace: &str,
        tree: SessionFile,
        bytes: Vec<u8>,
        selection: Selection<'_>,
        disk: Option<Disk>,
    ) -> Result<Self> {
        let header = legacy::strictValue(tree.header())?;
        Ok(Self {
            workspace: workspace.into(),
            id: header["id"].as_str().ok_or(invalid)?.into(),
            leaf: selection.resolve(&tree)?,
            tree,
            bytes,
            disk,
            unavailable: false,
            resend: None,
        })
    }

    pub fn newMemory(workspace: &str, parent: Option<&str>) -> Result<Self> {
        let mut header = json!({"type":"session","format":"codaSession","version":2,"id":uid(),"workspace":workspace,"timestamp":now()});
        if let Some(parent) = parent {
            header["parentSession"] = json!(parent);
        }
        let tree = SessionFile::new(&header.to_string()).map_err(|_| invalid)?;
        let bytes = snapshot(&tree)?;
        Self::document(workspace, tree, bytes, Selection::Root, None)
    }

    pub fn resumeMemory(workspace: &str, bytes: &[u8], selection: Selection<'_>) -> Result<Self> {
        if bytes.len() > limit {
            return Err(KernelError("EFBIG"));
        }
        let checked = legacy::inspect(bytes, workspace)?;
        let tree = checked.tree.ok_or(readonly)?;
        let bytes = if checked.backupSuffix.is_some() {
            snapshot(&tree)?
        } else {
            bytes.to_vec()
        };
        Self::document(workspace, tree, bytes, selection, None)
    }

    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn file(&self) -> Option<&str> {
        self.disk.as_ref().map(|d| d.file.as_str())
    }
    pub fn leaf(&self) -> Option<&str> {
        self.leaf.as_deref()
    }
    pub fn available(&self) -> bool {
        !self.unavailable
    }
    fn writable(&self) -> Result<()> {
        if self.unavailable {
            Err(readonly)
        } else {
            Ok(())
        }
    }
    /// 磁盘重发日志未清时，主档要给回滚锚点留出的字节。
    /// ACT: 用户行已接收、finishResend 之前仍照留，最多少用一行锚点的长度。
    fn reserved(&self) -> usize {
        match &self.resend {
            Some((_, Some(marker))) => marker.reserve(),
            _ => 0,
        }
    }

    /// 显式转换可无损续写的旧档。已转换的 C3 只核对打开时的修订。
    pub fn prepare(&mut self) -> Result<()> {
        self.writable()?;
        if let Some(disk) = &mut self.disk {
            disk.prepare(&self.bytes)?;
        }
        Ok(())
    }
    pub fn bytes(&self) -> Result<&[u8]> {
        self.writable()?;
        Ok(&self.bytes)
    }
    pub fn work(&self) -> Result<WorkHistory> {
        self.writable()?;
        WorkHistory::fromCoda(&self.tree)
    }
    /// E 读取选定祖先的原始 C3 行，未选择的兄弟、根之前的行均不参与计算。
    pub fn branch(&self) -> Result<Vec<&str>> {
        self.writable()?;
        match self.leaf() {
            Some(id) => self.tree.branch(Some(id)).map_err(|_| invalid),
            None => Ok(Vec::new()),
        }
    }
    pub fn select(&mut self, selection: Selection<'_>) -> Result<()> {
        self.writable()?;
        if self.resend.is_some() {
            return Err(KernelError("SESSION_BUSY"));
        }
        self.leaf = selection.resolve(&self.tree)?;
        Ok(())
    }

    fn commit(&mut self, bytes: Vec<u8>, selection: Selection<'_>) -> Result<()> {
        self.writable()?;
        if bytes.len() > limit {
            return Err(KernelError("EFBIG"));
        }
        let tree = SessionFile::read(bytes.as_slice()).map_err(|_| invalid)?;
        legacy::audit(&tree, &self.workspace)?;
        let leaf = selection.resolve(&tree)?;
        if let Some(disk) = &mut self.disk {
            disk.save(&bytes)?;
        }
        self.bytes = bytes;
        self.tree = tree;
        self.leaf = leaf;
        Ok(())
    }

    fn appendLineInner(
        &mut self,
        line: &str,
        reserve: usize,
        runAudit: bool,
        decisionBytes: Option<usize>,
    ) -> Result<String> {
        self.writable()?;
        let size = self
            .bytes
            .len()
            .saturating_add(line.len() + 1)
            .saturating_add(reserve);
        if size > limit || !self.fitsDecisions(limit - size, decisionBytes)? {
            return Err(KernelError("EFBIG"));
        }
        // SessionFile::append 与内核共用同一引用和 C3 校验。提交失败时撤销本次追加。
        let oldSize = self.bytes.len();
        self.bytes.extend_from_slice(line.as_bytes());
        self.bytes.push(b'\n');
        let result = self.tree.appendThen(line, |tree| {
            if runAudit {
                legacy::audit(tree, &self.workspace)?;
            }
            let leaf = tree
                .selectedLeaf(None)
                .map_err(|_| invalid)?
                .ok_or(invalid)?;
            if let Some(disk) = &mut self.disk {
                disk.save(&self.bytes)?;
            }
            Ok(leaf)
        });
        match result {
            Ok(id) => {
                self.leaf = Some(id.clone());
                Ok(id)
            }
            Err(e) => {
                self.bytes.truncate(oldSize);
                Err(e)
            }
        }
    }

    fn appendLine(&mut self, line: &str, reserve: usize) -> Result<String> {
        self.appendLineInner(line, reserve, true, None)
    }

    fn hostEntry(&self, mut body: Value, parent: Option<&str>) -> Result<Value> {
        if !body.is_object() {
            return Err(KernelError("INVALID_ENTRY"));
        }
        let id = uid();
        if body["type"] == "compaction"
            && body
                .get("firstKeptEntryId")
                .is_none_or(|v| v.is_null() || v.as_str() == Some(""))
        {
            body["firstKeptEntryId"] = json!(id);
        }
        body["id"] = json!(id);
        body["timestamp"] = json!(now());
        body["parentId"] = json!(parent);
        legacy::convertPiEntry(&body)
    }

    /// 追加宿主格式的行主体。节点 ID、parent 和 timestamp 由持锁的历史分配。
    pub fn appendHost(&mut self, body: Value) -> Result<String> {
        let row = self.hostEntry(body, self.leaf())?;
        self.appendLine(&row.to_string(), self.reserved())
    }

    /// 一次追加多行宿主格式的主体，整批只审计和落盘一次；任何一行无效时全部不写。
    pub(crate) fn appendHostBatch(&mut self, rows: Vec<Value>) -> Result<()> {
        self.writable()?;
        let mut bytes = self.bytes.clone();
        let mut leaf = self.leaf().map(str::to_owned);
        for body in rows {
            let row = self.hostEntry(body, leaf.as_deref())?;
            leaf = row["id"].as_str().map(str::to_owned);
            bytes.extend_from_slice(row.to_string().as_bytes());
            bytes.push(b'\n');
        }
        let size = bytes.len().saturating_add(self.reserved());
        if size > limit || !self.fitsDecisions(limit - size, None)? {
            return Err(KernelError("EFBIG"));
        }
        self.commit(bytes, Selection::Last)
    }

    /// 活跃 `RoomLog` 单行快速追加：保留单行转换、128 MiB 上限、`SessionFile::push` 实时校验与原子落盘，
    /// 仅跳过 O(N) 全树 `legacy::audit` 复查（见 `botGroupChatDesign` §4.1）。
    pub(crate) fn appendHostFast(&mut self, body: Value) -> Result<String> {
        let row = self.hostEntry(body, self.leaf())?;
        self.appendLineInner(&row.to_string(), self.reserved(), false, None)
    }

    /// 供内存批量建档（如分叉快照）使用的 O(N) 追加：保留单行转换、128 MiB 上限与
    /// `SessionFile::push` 实时引用/祖先校验，仅延迟全树 `legacy::audit` 至建档完成统一执行。
    /// 已绑定磁盘时退回 `appendHost`。
    pub(crate) fn appendHostDeferred(&mut self, body: Value) -> Result<String> {
        if self.disk.is_some() {
            return self.appendHost(body);
        }
        self.writable()?;
        let row = self.hostEntry(body, self.leaf())?;
        self.appendLineInner(&row.to_string(), self.reserved(), false, None)
    }

    /// 对当前历史树执行完整回放与引用审计（配合 `appendHostDeferred` 一次性校验）。
    pub(crate) fn audit(&self) -> Result<()> {
        self.writable()?;
        legacy::audit(&self.tree, &self.workspace)
    }
    /// 只能在离线构建的内存树中保留已验证的消息时间，条目 ID 与父链仍由宿主生成。
    pub(crate) fn appendSyncRow(&mut self, body:Value, at:&str)->Result<String>{
        if self.disk.is_some() || DateTime::parse_from_rfc3339(at).is_err(){return Err(invalid);}
        let mut row=self.hostEntry(body,self.leaf())?;
        row["timestamp"]=json!(at);
        self.appendLineInner(&row.to_string(),0,false,None)
    }

    pub(crate) fn beginSyncBranch(&mut self, before: Option<&str>) -> Result<()> {
        if self.disk.is_some() {
            return Err(invalid);
        }
        let view = self.work()?;
        let (model, thinking) = view.lastSelection(self.leaf())?;
        let branch = view.branch(self.leaf())?;
        let cut = match before {
            Some(id) => branch
                .iter()
                .position(|row| row["id"] == id)
                .ok_or(invalid)?,
            None => 0,
        };
        if view.appliedAfter(&branch[cut..])
            || view
                .sessionGoal(self.leaf())?
                .is_some_and(|g| !g.status.isTerminal())
        {
            return Err(KernelError("TOOL_RECOVERY_REQUIRED"));
        }
        let parent = branch.get(cut).and_then(|r| r["parentId"].as_str());
        // 不能让回退选中的前缀带回一个已结束的会话目标。
        if parent.is_some()
            && view
                .sessionGoal(parent)?
                .is_some_and(|g| !g.status.isTerminal())
        {
            return Err(KernelError("TOOL_RECOVERY_REQUIRED"));
        }
        self.select(parent.map(Selection::Entry).unwrap_or(Selection::Root))?;
        if let Some(id) = model {
            self.appendHostDeferred(
                json!({"type":"model_change","provider":"newApi","modelId":id}),
            )?;
            self.appendHostDeferred(json!({"type":"custom","customType":"codaReasoning","data":{"thinkingLevel":thinking}}))?;
        }
        Ok(())
    }

    /// 与普通写入持有同一 owner 锁。批量构造在内存里完成，通过完整审计后一次 CAS 发布。
    pub(crate) fn mergeMessages(&mut self, edit:impl FnOnce(&mut Self)->Result<()>)->Result<()>{
        self.requireResolved()?;
        let mut draft=Self::resumeMemory(&self.workspace,self.bytes()?,Selection::Last)?;
        edit(&mut draft)?;
        self.commit(draft.bytes,Selection::Last)
    }

    pub fn rename(&mut self, name: &str) -> Result<()> {
        let row = work::renameRow(&uid(), self.leaf(), &now(), name)?;
        self.appendLine(&row, self.reserved()).map(|_| ())
    }
    pub fn setArchived(&mut self, archived: bool) -> Result<()> {
        self.appendHost(json!({
            "type": "custom",
            "customType": "codaArchive",
            "data": { "archived": archived }
        }))
        .map(|_| ())
    }
    pub fn deleteMessages(&mut self, target: DeleteTarget<'_>) -> Result<()> {
        self.writable()?;
        if self.resend.is_some() {
            return Err(KernelError("SESSION_BUSY"));
        }
        self.requireResolved()?;
        if let Some(bytes) = work::deleteMessages(&self.tree, self.leaf(), target, &now())? {
            let leaf = self.leaf.clone();
            self.commit(
                bytes,
                leaf.as_deref().map_or(Selection::Root, Selection::Entry),
            )?;
        }
        Ok(())
    }

    /// 将当前分支回退到指定用户消息之前：在目标父节点下追加 `codaRewind` 锚点，
    /// 使后续默认按最后一行恢复时跳过该消息及之后全部轮次，原树分支仍无损保留在文件中。
    pub fn rewindToBefore(&mut self, entryId: &str) -> Result<()> {
        self.writable()?;
        if self.resend.is_some() {
            return Err(KernelError("SESSION_BUSY"));
        }
        let view = self.work()?;
        view.recoveryGate(self.leaf())?;
        let (parent, _) = view
            .resendAnchor(self.leaf(), entryId)
            .map_err(|err| {
                if err.0 == "INVALID_RESEND_TARGET" {
                    KernelError("INVALID_REWIND_TARGET")
                } else {
                    err
                }
            })?;
        let row = self.hostEntry(
            json!({
                "type": "custom",
                "customType": "codaRewind",
                "data": { "targetId": entryId }
            }),
            parent,
        )?;
        self.appendLine(&row.to_string(), self.reserved()).map(|_| ())
    }

    /// 返回原消息保存的提及。交给下一次 prompt 前，调用方照常追加本轮模型与工具选择。
    pub fn startResend(&mut self, entryId: &str) -> Result<Vec<Value>> {
        self.writable()?;
        if self.resend.is_some() {
            return Err(KernelError("SESSION_BUSY"));
        }
        let view = self.work()?;
        view.recoveryGate(self.leaf())?;
        let (parent, mentions) = view.resendAnchor(self.leaf(), entryId)?;
        let old = self.leaf.clone().ok_or(conflict)?;
        let marker = if let Some(disk) = &mut self.disk {
            let marker = resend::Marker::new(&self.bytes, &self.id, &old, parent)?;
            disk.prepare(&self.bytes)?;
            marker.publish(&disk.files, &disk.file)?;
            Some(marker)
        } else {
            None
        };
        self.resend = Some((old, marker));
        self.leaf = parent.map(str::to_owned);
        Ok(mentions)
    }

    /// 仅用户行被接收后保留新叶。早退时在旧叶追加模型行，使重新打开仍指向原分支。
    pub fn finishResend(&mut self, accepted: bool, provider: &str, modelId: &str) -> Result<()> {
        self.completeResend(accepted, json!({"type":"model_change","provider":provider,"modelId":modelId}))
    }

    #[cfg(feature = "harness")]
    pub(crate) fn finishLocalResend(&mut self, accepted: bool) -> Result<()> {
        self.completeResend(accepted, json!({"type":"custom","customType":"codaResendRollback"}))
    }

    fn completeResend(&mut self, accepted: bool, rollback: Value) -> Result<()> {
        self.writable()?;
        let (old, marker) = self
            .resend
            .as_ref()
            .ok_or(KernelError("NO_PENDING_RESEND"))?;
        if !accepted
            && !marker
                .as_ref()
                .is_some_and(|m| Some(m.anchorId()) == self.leaf())
        {
            let mut row = self.hostEntry(rollback, Some(old))?;
            let mut line = row.to_string();
            if let Some(marker) = marker {
                row["id"] = json!(marker.anchorId());
                line = row.to_string();
                // 模型行比预留长且放不下时，改写恢复用的固定锚点；它的位置自重发开始就已留出。
                if self.bytes.len().saturating_add(line.len() + 1) > limit {
                    line = marker.anchorLine();
                }
            }
            self.appendLine(&line, 0)?;
        }
        if let (Some(disk), Some((_, Some(marker)))) = (&self.disk, &self.resend) {
            disk.check()?;
            marker.discard(&disk.files, &disk.file)?;
        }
        self.resend = None;
        Ok(())
    }
}
