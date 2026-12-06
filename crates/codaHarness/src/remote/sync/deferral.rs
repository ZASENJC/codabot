//! 本机回合读过的文件的远端改动延迟落盘（设计 §6.5 第 6 项）与本机写者申请的判定（§6.2）。
//! 运行时登记「某回合读过镜像目录内的哪些文件」；这些路径的远端改动在回合结束、超时或写者屏障运行时才落盘，
//! 回合结束后立即补一次检查，延迟不会丢失也不会比回合更久。

use super::super::RemoteHub;
use super::runtime::Runtime;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::task::JoinHandle;

/// 延迟的安全上限：回合结束事件万一丢失，到点也会放行。
const holdLimit: Duration = Duration::from_secs(30 * 60);
/// 单个回合在单个绑定里最多登记的路径数，防止内存无界增长。
const maxFilesPerTurn: usize = 20_000;

struct Turn {
    files: HashSet<String>,
    timer: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Inner {
    turns: HashMap<String, Turn>,
    /// 已因延迟而搁置、等回合结束后重试的路径。
    deferred: HashSet<String>,
}

/// 单个绑定的延迟登记。
#[derive(Default)]
pub(crate) struct Deferral {
    inner: Mutex<Inner>,
    bypass: AtomicUsize,
}

/// 写者屏障运行期间的放行凭证：持有期间不延迟任何落盘。
pub(crate) struct BypassGuard<'a>(&'a Deferral);

impl Drop for BypassGuard<'_> {
    fn drop(&mut self) {
        self.0.bypass.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Deferral {
    pub(crate) fn bypass(&self) -> BypassGuard<'_> {
        self.bypass.fetch_add(1, Ordering::AcqRel);
        BypassGuard(self)
    }

    /// 该路径是否被某个进行中的回合读过；是则记入搁置集合，等回合结束后重试。
    pub(crate) fn holds(&self, rel: &str) -> bool {
        if self.bypass.load(Ordering::Acquire) > 0 {
            return false;
        }
        let mut inner = self.inner.lock();
        let held = inner.turns.values().any(|t| t.files.contains(rel));
        if held {
            inner.deferred.insert(rel.to_owned());
        }
        held
    }

    /// 登记回合读过的路径；返回该回合在本绑定里是否为首次登记。
    fn note(&self, turnId: &str, rel: &str) -> bool {
        let mut inner = self.inner.lock();
        let created = !inner.turns.contains_key(turnId);
        let turn = inner.turns.entry(turnId.to_owned()).or_insert_with(|| Turn { files: HashSet::new(), timer: None });
        if turn.files.len() < maxFilesPerTurn {
            turn.files.insert(rel.to_owned());
        }
        created
    }

    fn setTimer(&self, turnId: &str, handle: JoinHandle<()>) {
        match self.inner.lock().turns.get_mut(turnId) {
            Some(turn) => turn.timer = Some(handle),
            None => handle.abort(),
        }
    }

    /// 回合结束：清除其登记，返回不再被任何回合持有、需要立即重试的搁置路径。
    fn end(&self, turnId: &str) -> Vec<String> {
        let mut inner = self.inner.lock();
        if let Some(turn) = inner.turns.remove(turnId)
            && let Some(timer) = turn.timer
        {
            timer.abort();
        }
        let free: Vec<String> = inner.deferred.iter().filter(|rel| !inner.turns.values().any(|t| t.files.contains(*rel))).cloned().collect();
        for rel in &free {
            inner.deferred.remove(rel);
        }
        free
    }
}

fn canon(path: &Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 绝对路径相对绑定根目录的路径（分隔符统一为 `/`）；文件尚不存在时按其父目录解析。
fn relativeTo(rt: &Runtime, path: &str) -> Option<String> {
    let root = rt.binding.lock().localDirectory.clone();
    let path = Path::new(path);
    let full = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => canon(parent).join(name),
        _ => canon(path),
    };
    let rel = full.strip_prefix(canon(Path::new(&root))).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

impl RemoteHub {
    /// 本机在 `path` 写入前是否需要先申请写者：所属绑定是实时双向且写者在远端时返回绑定编号（纯内存判断，无绑定时零开销）。
    pub fn syncWriterWanted(&self, path: &str) -> Option<String> {
        let rt = self.bindingFor(path)?;
        let binding = rt.binding.lock();
        (binding.delivery == super::super::syncApi::SyncDelivery::Live && binding.writer == super::super::syncApi::SyncSide::Remote).then(|| rt.id.clone())
    }

    /// 本机回合读取了镜像目录内的文件：登记后，该文件的远端改动延迟到回合结束、超时或写者屏障时才落盘。
    pub fn noteTurnRead(&self, turnId: &str, path: &str) {
        let Some(rt) = self.bindingFor(path) else {
            return;
        };
        let Some(rel) = relativeTo(&rt, path) else {
            return;
        };
        if !rt.deferral.note(turnId, &rel) {
            return;
        }
        let Ok(hub) = self.arcSelf() else {
            return;
        };
        let weak = Arc::downgrade(&hub);
        let id = turnId.to_owned();
        let timer = tokio::spawn(async move {
            tokio::time::sleep(holdLimit).await;
            if let Some(hub) = weak.upgrade() {
                hub.endTurnReads(&id);
            }
        });
        rt.deferral.setTimer(turnId, timer);
    }

    /// 回合结束（完成、出错、取消）：放行该回合持有的路径，并立即重试期间被搁置的远端改动。
    pub fn endTurnReads(&self, turnId: &str) {
        for rt in self.sync.all() {
            let free = rt.deferral.end(turnId);
            if !free.is_empty() {
                rt.markDirtyRemote(free);
            }
        }
    }
}
