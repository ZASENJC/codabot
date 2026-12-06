//! 同步工作区信任门的 Harness 中枢实现（设计 §6.8）：把审批层的 `SyncGate` 接到 `RemoteHub` 的待审项，
//! 并为回合上下文装配提供「待审的工作区 Agent 指令文件」查询。仅 `harness` feature 编入；未启用时信任门为空操作。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::approval::{GateTicket, SyncGate};
use crate::desktop::DesktopHost;
use async_trait::async_trait;
use coda_harness::remote::{RemoteHub, syncTools::GateCard};
use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

/// 运行时会自动载入的工作区级 Agent 指令文件名（根目录下）。
const autoLoadedInstructions: &[&str] = &["AGENTS.md"];

struct HubSyncGate {
    host: DesktopHost,
}

impl HubSyncGate {
    fn hub(&self) -> Option<Arc<RemoteHub>> {
        self.host.harnessHubForGate()
    }
}

#[async_trait]
impl SyncGate for HubSyncGate {
    fn hasPending(&self, workspace: &str) -> bool {
        self.hub().is_some_and(|hub| hub.hasSyncReviews(workspace))
    }

    async fn card(&self, workspace: &str) -> Option<GateTicket> {
        let card = self.hub()?.gateCard(workspace).await?;
        Some(GateTicket { text: card.text.clone(), handle: Box::new(card) })
    }

    async fn approve(&self, ticket: &GateTicket) -> Result<(), String> {
        let card = ticket.handle.downcast_ref::<GateCard>().ok_or("待审卡片已失效")?;
        let hub = self.hub().ok_or("Harness 中枢不可用")?;
        hub.approveGate(card).await.map_err(|error| error.message)
    }

    fn writerWanted(&self, workspace: &str, path: &str) -> Option<String> {
        self.hub()?.syncWriterWanted(&absolutePath(workspace, path)?)
    }

    async fn claimWriter(&self, workspace: &str, path: &str) -> Result<(), String> {
        let hub = self.hub().ok_or("Harness 中枢不可用")?;
        let absolute = absolutePath(workspace, path).ok_or("路径无法解析")?;
        hub.requestLocalWriter(&absolute).await.map(|_| ()).map_err(|error| error.message)
    }

    fn noteRead(&self, runId: &str, workspace: &str, path: &str) {
        if let (Some(hub), Some(absolute)) = (self.hub(), absolutePath(workspace, path)) {
            hub.noteTurnRead(runId, &absolute);
        }
    }

    fn endRun(&self, runId: &str) {
        if let Some(hub) = self.hub() {
            hub.endTurnReads(runId);
        }
    }
}

/// 工具参数里的路径换成绝对路径：相对路径按工作区解析，`~` 开头的路径不处理（不会落在绑定内）。
fn absolutePath(workspace: &str, path: &str) -> Option<String> {
    if path.starts_with('~') {
        return None;
    }
    let joined = Path::new(workspace).join(path);
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out.to_str().map(str::to_owned)
}

pub(crate) fn syncGateFor(host: DesktopHost) -> Arc<dyn SyncGate> {
    Arc::new(HubSyncGate { host })
}

/// 工作区根目录下有待审改动、因此本回合不载入的 Agent 指令文件名。
pub(crate) fn withheldInstructions(host: &DesktopHost, workspace: &Path) -> Vec<String> {
    let (Some(hub), Some(dir)) = (host.harnessHubForGate(), workspace.to_str()) else {
        return Vec::new();
    };
    hub.withheldInstructionFiles(dir, autoLoadedInstructions)
}
