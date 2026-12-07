//! 科研原生能力运行时桥接（模型权威适配、工具目录执行器与进行中科研任务运行表）。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod modelBridge;
pub mod toolBridge;

use coda_science::roundtable::ActiveRoundtableHandle;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrRunStatus {
    pub currentPage: u32,
    pub totalPages: u32,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct OcrRunEntry {
    pub runUuid: uuid::Uuid,
    pub cancel: CancellationToken,
    currentPage: Arc<AtomicU32>,
    totalPages: Arc<AtomicU32>,
    status: Arc<RwLock<String>>,
    error: Arc<RwLock<Option<String>>>,
}

impl OcrRunEntry {
    pub fn new(cancel: CancellationToken, totalPages: u32) -> Self {
        Self {
            runUuid: uuid::Uuid::new_v4(),
            cancel,
            currentPage: Arc::new(AtomicU32::new(0)),
            totalPages: Arc::new(AtomicU32::new(totalPages)),
            status: Arc::new(RwLock::new("running".to_owned())),
            error: Arc::new(RwLock::new(None)),
        }
    }

    pub fn updateProgress(&self, currentPage: u32, totalPages: u32) {
        self.currentPage.store(currentPage, Ordering::Release);
        if totalPages > 0 {
            self.totalPages.store(totalPages, Ordering::Release);
        }
    }

    pub fn finish(&self, status: &str, error: Option<String>) {
        *self.status.write() = status.to_owned();
        *self.error.write() = error;
    }

    pub fn snapshot(&self) -> OcrRunStatus {
        OcrRunStatus {
            currentPage: self.currentPage.load(Ordering::Acquire),
            totalPages: self.totalPages.load(Ordering::Acquire),
            status: self.status.read().clone(),
            error: self.error.read().clone(),
        }
    }
}

pub type PendingApprovalsMap = Arc<Mutex<HashMap<String, oneshot::Sender<serde_json::Value>>>>;

#[derive(Clone)]
pub struct ChatRunEntry {
    pub runUuid: uuid::Uuid,
    pub cancel: CancellationToken,
    pub pendingApprovals: PendingApprovalsMap,
}

#[derive(Clone)]
pub struct RoundtableRunEntry {
    pub runUuid: uuid::Uuid,
    pub roundId: String,
    pub handle: ActiveRoundtableHandle,
    pub cancel: CancellationToken,
}

/// 进程内进行中科研任务注册表：负责按工作区与会话/文献键控制 OCR、单模型流式研讨及圆桌的取消与中途插话。
#[derive(Default)]
pub struct ScienceRunRegistry {
    ocrRuns: RwLock<HashMap<(PathBuf, String), OcrRunEntry>>,
    chatRuns: RwLock<HashMap<(PathBuf, String), ChatRunEntry>>,
    roundtableRuns: RwLock<HashMap<(PathBuf, String), RoundtableRunEntry>>,
}

fn canonicalKey(dir: &Path) -> PathBuf {
    coda_core::path::canonicalizePath(dir).unwrap_or_else(|_| dir.to_path_buf())
}

impl ScienceRunRegistry {
    pub fn registerOcr(
        &self,
        dir: &Path,
        slug: &str,
        cancel: CancellationToken,
        totalPages: u32,
    ) -> Result<OcrRunEntry, String> {
        let key = (canonicalKey(dir), slug.to_owned());
        let mut map = self.ocrRuns.write();
        if let Some(existing) = map.get(&key)
            && existing.status.read().as_str() == "running"
            && !existing.cancel.is_cancelled()
        {
            return Err("该文献正在执行 OCR 转写，请等待完成或先取消".to_owned());
        }
        let entry = OcrRunEntry::new(cancel, totalPages);
        map.insert(key, entry.clone());
        Ok(entry)
    }

    pub fn getOcrStatus(&self, dir: &Path, slug: &str) -> Option<OcrRunStatus> {
        let key = (canonicalKey(dir), slug.to_owned());
        self.ocrRuns.read().get(&key).map(OcrRunEntry::snapshot)
    }

    pub fn cancelOcr(&self, dir: &Path, slug: &str) -> bool {
        let key = (canonicalKey(dir), slug.to_owned());
        let guard = self.ocrRuns.read();
        if let Some(entry) = guard.get(&key) {
            entry.finish("cancelled", None);
            entry.cancel.cancel();
            return true;
        }
        false
    }

    pub fn removeOcr(&self, dir: &Path, slug: &str, runUuid: uuid::Uuid) {
        let key = (canonicalKey(dir), slug.to_owned());
        let mut map = self.ocrRuns.write();
        if let Some(entry) = map.get(&key)
            && entry.runUuid == runUuid
        {
            map.remove(&key);
        }
    }

    pub fn registerChat(
        &self,
        dir: &Path,
        sessionId: &str,
        cancel: CancellationToken,
    ) -> (uuid::Uuid, PendingApprovalsMap) {
        let key = (canonicalKey(dir), sessionId.to_owned());
        let runUuid = uuid::Uuid::new_v4();
        let pendingApprovals: PendingApprovalsMap = Arc::new(Mutex::new(HashMap::new()));
        let mut map = self.chatRuns.write();
        if let Some(prev) = map.insert(
            key,
            ChatRunEntry {
                runUuid,
                cancel,
                pendingApprovals: pendingApprovals.clone(),
            },
        ) {
            prev.cancel.cancel();
            prev.pendingApprovals.lock().clear();
        }
        (runUuid, pendingApprovals)
    }

    pub fn answerChatApproval(
        &self,
        dir: &Path,
        sessionId: &str,
        toolCallId: &str,
        payload: serde_json::Value,
    ) -> Result<(), &'static str> {
        let key = (canonicalKey(dir), sessionId.to_owned());
        let sender = {
            let guard = self.chatRuns.read();
            let Some(entry) = guard.get(&key) else {
                return Err("当前会话没有进行中的科研研讨");
            };
            if entry.cancel.is_cancelled() {
                return Err("当前研讨已停止或取消");
            }
            entry.pendingApprovals.lock().remove(toolCallId)
        };
        let Some(tx) = sender else {
            return Err("授权请求不存在或已超时");
        };
        tx.send(payload).map_err(|_| "授权通道已关闭")
    }

    pub fn cancelChat(&self, dir: &Path, sessionId: &str) -> bool {
        let key = (canonicalKey(dir), sessionId.to_owned());
        if let Some(prev) = self.chatRuns.write().remove(&key) {
            prev.cancel.cancel();
            prev.pendingApprovals.lock().clear();
            true
        } else {
            false
        }
    }

    pub fn clearChat(&self, dir: &Path, sessionId: &str, runUuid: uuid::Uuid) {
        let key = (canonicalKey(dir), sessionId.to_owned());
        let mut map = self.chatRuns.write();
        if map.get(&key).is_some_and(|e| e.runUuid == runUuid)
            && let Some(removed) = map.remove(&key)
        {
            removed.pendingApprovals.lock().clear();
        }
    }

    pub fn registerRoundtable(
        &self,
        dir: &Path,
        sessionId: &str,
        handle: ActiveRoundtableHandle,
        cancel: CancellationToken,
    ) -> uuid::Uuid {
        let key = (canonicalKey(dir), sessionId.to_owned());
        let runUuid = uuid::Uuid::new_v4();
        let mut map = self.roundtableRuns.write();
        if let Some(prev) = map.insert(
            key,
            RoundtableRunEntry {
                runUuid,
                roundId: String::new(),
                handle,
                cancel,
            },
        ) {
            prev.cancel.cancel();
        }
        runUuid
    }

    pub fn setRoundtableId(
        &self,
        dir: &Path,
        sessionId: &str,
        runUuid: uuid::Uuid,
        roundId: &str,
    ) {
        let key = (canonicalKey(dir), sessionId.to_owned());
        if let Some(entry) = self.roundtableRuns.write().get_mut(&key)
            && entry.runUuid == runUuid
        {
            entry.roundId = roundId.to_owned();
        }
    }

    pub fn getRoundtableHandle(
        &self,
        dir: &Path,
        sessionId: &str,
        expectedRoundId: Option<&str>,
    ) -> Result<ActiveRoundtableHandle, String> {
        let key = (canonicalKey(dir), sessionId.to_owned());
        let guard = self.roundtableRuns.read();
        let entry = guard
            .get(&key)
            .ok_or_else(|| "当前会话没有进行中的圆桌研讨".to_owned())?;
        if let Some(expected) = expectedRoundId.filter(|s| !s.is_empty())
            && !entry.roundId.is_empty()
            && entry.roundId != expected
        {
            return Err("目标圆桌轮次已结束或已切换".to_owned());
        }
        Ok(entry.handle.clone())
    }

    pub fn cancelRoundtable(&self, dir: &Path, sessionId: &str, roundId: Option<&str>) -> bool {
        let key = (canonicalKey(dir), sessionId.to_owned());
        let mut map = self.roundtableRuns.write();
        if let Some(entry) = map.get(&key) {
            if let Some(expected) = roundId.filter(|s| !s.is_empty())
                && !entry.roundId.is_empty()
                && entry.roundId != expected
            {
                return false;
            }
            if let Some(removed) = map.remove(&key) {
                removed.cancel.cancel();
                return true;
            }
        }
        false
    }

    pub fn clearRoundtable(&self, dir: &Path, sessionId: &str, runUuid: uuid::Uuid) {
        let key = (canonicalKey(dir), sessionId.to_owned());
        let mut map = self.roundtableRuns.write();
        if map.get(&key).is_some_and(|e| e.runUuid == runUuid) {
            map.remove(&key);
        }
    }

    pub fn isSessionActive(&self, dir: &Path, sessionId: &str) -> bool {
        let key = (canonicalKey(dir), sessionId.to_owned());
        self.chatRuns.read().contains_key(&key) || self.roundtableRuns.read().contains_key(&key)
    }
}
