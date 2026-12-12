use super::{
    Disk, History, Result, Selection, WorkHistory, conflict, invalid, legacy, limit, pending, readonly,
    sha,
};
use coda_kernel::{
    HistoryWriter, Kernel, KernelError, SessionFile,
    embedded::{ModelTransport, ToolHost},
};
use parking_lot::RwLock;
use serde_json::Value;
use std::sync::Arc;

type ViewSource = Arc<dyn Fn() -> anyhow::Result<(WorkHistory, Option<String>)> + Send + Sync>;

/// 供委派层（Delegation）读取运行中父会话带 pending 快照的只读句柄；克隆体共享同一绑定槽。
#[derive(Clone, Default)]
pub struct HistoryReader {
    inner: Arc<RwLock<Option<ViewSource>>>,
}

impl HistoryReader {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn bind(&self, source: ViewSource) {
        *self.inner.write() = Some(source);
    }
    pub fn unbind(&self) {
        *self.inner.write() = None;
    }
    pub fn view(&self) -> anyhow::Result<(WorkHistory, Option<String>)> {
        let source = self
            .inner
            .read()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("运行中历史尚未就绪"))?;
        source()
    }
}

/// 内核保留原生树，活动视图只在其末叶挂一次宿主行。大文件的两段提交共用同一个写者。
/// 调用方先等待内核终态再调用 finish；失去最终快照的内存会话必须丢弃。
pub struct NativeTurn<'a> {
    doc: &'a mut History,
    kernel: Kernel,
    pending: Vec<Value>,
    managed: bool,
    journal: Option<Vec<u8>>,
    decisionBytes: usize,
    finished: bool,
}

impl History {
    pub fn beginNative(
        &mut self,
        model: Arc<dyn ModelTransport>,
        tools: Arc<dyn ToolHost>,
    ) -> Result<NativeTurn<'_>> {
        self.writable()?;
        let leaf = self.leaf.as_deref();
        let kernel = if let Some(disk) = &mut self.disk {
            disk.prepare(&self.bytes)?;
            let kernel = Kernel::new(&self.workspace, disk.files.clone(), model, tools)?;
            kernel.resumeLocked(
                &disk.file,
                &self.bytes,
                leaf,
                disk.lease.clone(),
                disk.guard.clone(),
            )?;
            kernel
        } else {
            let kernel = Kernel::memoryOnly(&self.workspace, model, tools)?;
            kernel.resumeMemory(
                &self.workspace,
                std::str::from_utf8(&self.bytes).map_err(|_| invalid)?,
                leaf,
            )?;
            kernel
        };
        if leaf.is_none() {
            kernel.selectRoot(&self.id)?;
        }
        let managed = if let Some(disk) = &self.disk
            && self.bytes.len() >= 8 * 1024 * 1024
        {
            kernel.setHistoryWriter(
                &self.id,
                Box::new(TurnWriter {
                    disk: disk.clone(),
                    workspace: self.workspace.clone(),
                    base: pending::Baseline {
                        sessionId: self.id.clone(),
                        leaf: self.leaf.clone(),
                        offset: self.bytes.len(),
                        revision: disk.revision,
                        entries: self.tree.entries().len(),
                    },
                    journal: None,
                    nativeCount: 0,
                    host: Vec::new(),
                    full: false,
                }),
            )?;
            true
        } else {
            false
        };
        kernel.reserveHistory(&self.id, self.reserved())?;
        Ok(NativeTurn {
            doc: self,
            kernel,
            pending: Vec::new(),
            managed,
            journal: None,
            decisionBytes: 0,
            finished: false,
        })
    }
}

/// 合并时只有首行改挂到原生末叶：没有原生行时仍是原叶，否则是内核生成的 UUID。两者取大。
fn mergedSize(rows: &[Value]) -> usize {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let mut size = row.to_string().len();
            if i == 0 {
                let mut moved = row.clone();
                moved["parentId"] = serde_json::json!(super::uid());
                size = size.max(moved.to_string().len());
            }
            size + 1
        })
        .sum()
}

impl NativeTurn<'_> {
    pub fn kernel(&self) -> &Kernel {
        &self.kernel
    }
    pub fn sessionId(&self) -> &str {
        &self.doc.id
    }

    pub fn appendHost(&mut self, body: Value) -> Result<String> {
        self.appendChecked(body, None)
    }

    /// 受管写者在内核记录锁下同时核对基线和本轮意图所在的日志。小会话仍按主件摘要核对。
    pub(crate) fn appendToolStart(&mut self, body: Value) -> Result<()> {
        let revision = self.kernel.diskRevision(&self.doc.id)?.ok_or(readonly)?;
        self.appendChecked(body, Some(&revision))?;
        // 此时日志已经发布；失租仍保留标记，不能把已写入的 pending 弹出。
        self.doc.disk.as_ref().ok_or(readonly)?.lease.renew()?;
        Ok(())
    }

    fn appendChecked(&mut self, body: Value, revision: Option<&str>) -> Result<String> {
        let leaf = self
            .pending
            .last()
            .and_then(|row| row["id"].as_str())
            .or(self.doc.leaf());
        let row = self.doc.hostEntry(body, leaf)?;
        let id = row["id"].as_str().ok_or(invalid)?.to_owned();
        if !SessionFile::isEntry(&row) {
            return Err(KernelError("INVALID_ENTRY"));
        }
        // 串行派发须先持久化上一项的权威回执，下一开始行才可复用同一个决议预留。
        let decisionBytes = if revision.is_some() {
            let data = &row["data"]["value"];
            self.doc.finalDecisionSize(
                data["intentId"].as_str().ok_or(invalid)?,
                data["callId"].as_str().ok_or(invalid)?,
                &id,
            )?
        } else {
            self.decisionBytes
        };
        self.pending.push(row);
        let saved = (|| {
            let reserve = self
                .doc
                .reserved()
                .saturating_add(decisionBytes)
                .saturating_add(mergedSize(&self.pending));
            if self.managed {
                return self.kernel.publishHost(&self.doc.id, reserve, &self.pending);
            }
            // ACT: 小会话日志写失败时不回退预留，多占的位置只收紧内核额度，下次追加按实际行数重算。
            self.kernel.reserveHistory(&self.doc.id, reserve)?;
            if let Some(disk) = &self.doc.disk {
                let _guard = disk.lockJournal()?;
                self.journal = Some(pending::save(
                    disk,
                    &self.doc.id,
                    self.doc.leaf(),
                    &self.doc.bytes,
                    &self.pending,
                    self.journal.as_deref(),
                    revision,
                )?);
            } else {
                self.view()?;
            }
            Ok(())
        })();
        if let Err(e) = saved {
            self.pending.pop();
            return Err(e);
        }
        self.decisionBytes = decisionBytes;
        Ok(id)
    }

    /// 运行中可给页面或上下文读取带 pending 的快照，内核仍持有唯一可写主树。
    pub fn view(&self) -> Result<(WorkHistory, Option<String>)> {
        let (leaf, bytes) = self.kernel.historySnapshot(&self.doc.id)?;
        if !bytes.starts_with(&self.doc.bytes) {
            return Err(conflict);
        }
        let (tree, leaf) = merged(&self.doc.workspace, &bytes, leaf.as_deref(), &self.pending)?;
        Ok((WorkHistory::fromCoda(&tree)?, leaf))
    }

    pub fn finish(mut self) -> Result<()> {
        let (leaf, native) = self.kernel.closeHistory(&self.doc.id)?;
        let bytes = if self.managed {
            // closeHistory 已在唯一写者内合并日志，不能再次挂接活动视图的宿主行。
            native
        } else if let Some(disk) = &self.doc.disk {
            let revision = sha(&native);
            let _guard = disk.lockJournal()?;
            if let Some(journal) = &self.journal {
                let sealed = pending::seal(&disk.files, &disk.file, journal, revision)?;
                let source = disk.files.read(&disk.file, limit)?;
                if sha(&source) != revision {
                    return Err(conflict);
                }
                pending::recover(
                    &disk.files,
                    &disk.file,
                    &self.doc.workspace,
                    &source,
                    &sealed,
                )?
            } else {
                if sha(&disk.files.read(&disk.file, limit)?) != revision {
                    return Err(conflict);
                }
                native
            }
        } else {
            let (tree, _) = merged(&self.doc.workspace, &native, leaf.as_deref(), &self.pending)?;
            super::snapshot(&tree)?
        };
        if !bytes.starts_with(&self.doc.bytes) {
            return Err(conflict);
        }
        let tree = SessionFile::read(bytes.as_slice()).map_err(|_| readonly)?;
        legacy::audit(&tree, &self.doc.workspace)?;
        let selected = self
            .pending
            .last()
            .and_then(|row| row["id"].as_str())
            .or(leaf.as_deref());
        let leaf = selected
            .map_or(Selection::Root, Selection::Entry)
            .resolve(&tree)?;
        if let Some(disk) = &mut self.doc.disk {
            disk.saved(&bytes);
        }
        self.doc.tree = tree;
        self.doc.leaf = leaf;
        self.doc.bytes = bytes;
        self.finished = true;
        Ok(())
    }
}

impl Drop for NativeTurn<'_> {
    fn drop(&mut self) {
        if !self.finished {
            // 未来的写者须从已提交的盘档和日志重新接管。内存没有第二份权威快照。
            self.doc.unavailable = true;
        }
    }
}

fn merged(
    workspace: &str,
    bytes: &[u8],
    leaf: Option<&str>,
    host: &[Value],
) -> Result<(SessionFile, Option<String>)> {
    if bytes.len() > limit {
        return Err(conflict);
    }
    let mut tree = SessionFile::read(bytes).map_err(|_| invalid)?;
    let mut leaf = leaf.map(str::to_owned);
    if let Some(id) = leaf.as_deref() {
        tree.selectedLeaf(Some(id)).map_err(|_| conflict)?;
    }
    let mut size = bytes.len();
    for row in host {
        let mut next = row.clone();
        next["parentId"] = serde_json::json!(leaf);
        let line = next.to_string();
        size = size.saturating_add(line.len() + 1);
        if size > limit {
            return Err(KernelError("EFBIG"));
        }
        tree.append(&line).map_err(|_| conflict)?;
        leaf = Some(row["id"].as_str().ok_or(invalid)?.to_owned());
    }
    legacy::audit(&tree, workspace)?;
    Ok((tree, leaf))
}

/// 只在内核记录锁内调用。disk.revision 始终指向物理主件，日志仅记录已经发布的两段。
struct TurnWriter {
    disk: Disk,
    workspace: String,
    base: pending::Baseline,
    journal: Option<Vec<u8>>,
    nativeCount: usize,
    host: Vec<Value>,
    full: bool,
}

impl TurnWriter {
    fn flush(&self) -> Result<Vec<u8>> {
        let disk = &self.disk;
        let source = disk.files.read(&disk.file, limit)?;
        if sha(&source) != disk.revision {
            return Err(conflict);
        }
        let Some(journal) = &self.journal else {
            if pending::load(&disk.files, &disk.file)?.is_some() {
                return Err(conflict);
            }
            return Ok(source);
        };
        pending::recover(&disk.files, &disk.file, &self.workspace, &source, journal)
    }

    fn commit(&mut self, tree: &SessionFile, leaf: Option<&str>, nativeBytes: usize) -> Result<()> {
        let _guard = self.disk.lockJournal()?;
        if !self.full {
            let count = tree
                .entries()
                .len()
                .checked_sub(self.base.entries)
                .ok_or(conflict)?;
            if count == 0 && self.host.is_empty() {
                return self.flush().map(drop);
            }
            let tail = nativeBytes.checked_sub(self.base.offset).ok_or(conflict)?;
            if tail.saturating_add(mergedSize(&self.host)) <= 1024 * 1024
                && let Some(journal) = pending::publishIncremental(
                    &self.disk.files,
                    &self.disk.file,
                    &self.base,
                    tree,
                    &self.host,
                    self.journal.as_deref(),
                    self.nativeCount,
                )?
            {
                self.journal = Some(journal);
                self.nativeCount = count;
                return Ok(());
            }
            // 先固化上一批。即使下一次整份 CAS 失败，旧叶和宿主行也仍可从新主件恢复。
            if self.journal.is_some() {
                let bytes = self.flush()?;
                self.disk.saved(&bytes);
                self.journal = None;
            }
            self.full = true;
        }
        if pending::load(&self.disk.files, &self.disk.file)?.is_some() {
            return Err(conflict);
        }
        let native = super::snapshot(tree)?;
        if self.host.is_empty() {
            legacy::audit(tree, &self.workspace)?;
            return self.disk.save(&native);
        }
        // 原生树不含宿主行。每次整份发布时按新的原生末叶重挂，保持同一回合的行序。
        let (tree, _) = merged(&self.workspace, &native, leaf, &self.host)?;
        self.disk.save(&super::snapshot(&tree)?)
    }
}

impl HistoryWriter for TurnWriter {
    fn revision(&self) -> [u8; 32] {
        self.disk.revision
    }

    fn save(
        &mut self,
        tree: &SessionFile,
        leaf: Option<&str>,
        nativeBytes: usize,
        host: Option<&[Value]>,
    ) -> Result<()> {
        if let Some(rows) = host {
            let (row, previous) = rows.split_last().ok_or(conflict)?;
            if previous != self.host.as_slice() {
                return Err(conflict);
            }
            self.host.push(row.clone());
        }
        let result = self.commit(tree, leaf, nativeBytes);
        if result.is_err() && host.is_some() {
            self.host.pop();
        }
        result
    }

    fn finish(&mut self) -> Result<Vec<u8>> {
        let _guard = self.disk.lockJournal()?;
        self.flush()
    }
}
