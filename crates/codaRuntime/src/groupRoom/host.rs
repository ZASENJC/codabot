//! 房间只持有共享的运行资源。成员配置和工具目录在每次出队后重新装配。
use super::{GroupRoom, mention::RosterMember, state::QueuedTrigger, worker::PreparedMember};
use crate::{activity::ActivityRegistry, interactions::Interactions};
use anyhow::Result;
use async_trait::async_trait;
use coda_core::storage::ScopedFiles;
use coda_kernel::embedded::CancellationToken;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::OwnedRwLockReadGuard;

pub(super) type SnapshotImage = fn(&ScopedFiles, &str, &str, &str) -> Result<Value>;

pub(crate) struct RoomServices {
    pub botsHome: PathBuf,
    pub sessionClient: String,
    pub activity: Arc<ActivityRegistry>,
    pub interactions: Arc<Interactions>,
    pub snapshotImage: SnapshotImage,
    pub adapter: Arc<dyn RoomAdapter>,
}

#[async_trait]
pub(crate) trait RoomAdapter: Send + Sync {
    /// 必须与宿主其他回合使用同一套停服准入和排空机制。
    fn enter(&self) -> Option<OwnedRwLockReadGuard<()>>;
    fn roster(&self, groupFile: &str) -> Result<Vec<RosterMember>>;
    fn displayName(&self, groupFile: &str) -> String;
    fn releaseMember(&self, workspace: &Path, sessionId: &str);
    async fn prepareMember(&self, request: MemberRequest<'_>) -> Result<PreparedMember>;
}

/// 一个已获活动租约的出队快照。宿主可投影一次当前窗口，不能操作房间写者或队列。
pub(crate) struct MemberRequest<'a> {
    pub member: &'a RosterMember,
    pub trigger: &'a QueuedTrigger,
    pub runId: &'a str,
    pub sessionId: &'a str,
    pub cancel: &'a CancellationToken,
    pub(super) room: &'a Arc<GroupRoom>,
    pub(super) roster: &'a [RosterMember],
    pub(super) rosterVersion: u64,
    pub(super) prevTurnLastSeenSeq: u64,
}

impl MemberRequest<'_> {
    pub fn groupFile(&self) -> &str {
        &self.room.groupFile
    }

    pub fn groupName(&self) -> String {
        self.room.groupDisplayName()
    }

    pub fn botsHome(&self) -> &Path {
        &self.room.botsHome
    }
}
