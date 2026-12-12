//! 同步工作区信任门的 Harness 中枢实现（设计 §6.8）：把审批层的 `SyncGate` 接到 `RemoteHub` 的待审项，
//! 并为回合上下文装配提供「待审的工作区 Agent 指令文件」查询。仅 `harness` feature 编入；未启用时信任门为空操作。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::approval::{GateTicket, SyncGate};
use crate::desktop::DesktopHost;
use async_trait::async_trait;
use coda_harness::remote::{RemoteHub, syncTools::GateCard};
use std::{path::Path, sync::Arc};

/// 运行时会自动载入的工作区级 Agent 指令文件名（根目录下）。
const autoLoadedInstructions: &[&str] = &["AGENTS.md"];

struct HubSyncGate {
    host: DesktopHost,
}

impl HubSyncGate {
    fn hub(&self) -> Result<Option<Arc<RemoteHub>>, String> {
        self.host.harnessHubForGate().map_err(|err| err.message)
    }
}

#[async_trait]
impl SyncGate for HubSyncGate {
    fn hasPending(&self, workspace: &str) -> Result<bool, String> {
        Ok(self.hub()?.is_some_and(|hub| hub.hasSyncReviews(workspace)))
    }

    async fn card(&self, workspace: &str) -> Result<Option<GateTicket>, String> {
        let hub = self.hub()?.ok_or("Harness 中枢不可用")?;
        Ok(hub.gateCard(workspace).await.map(|card| GateTicket {
            text: card.text.clone(),
            handle: Box::new(card),
        }))
    }

    async fn approve(&self, ticket: &GateTicket) -> Result<(), String> {
        let card = ticket.handle.downcast_ref::<GateCard>().ok_or("待审卡片已失效")?;
        let hub = self.hub()?.ok_or("Harness 中枢不可用")?;
        hub.approveGate(card).await.map_err(|error| error.message)
    }
}

pub(crate) fn syncGateFor(host: DesktopHost) -> Arc<dyn SyncGate> {
    Arc::new(HubSyncGate { host })
}

/// 工作区根目录下有待审改动、因此本回合不载入的 Agent 指令文件名。
pub(crate) fn withheldInstructions(
    host: &DesktopHost,
    workspace: &Path,
) -> Result<Vec<String>, crate::turn::TurnError> {
    let (Some(hub), Some(dir)) = (host.harnessHubForGate()?, workspace.to_str()) else {
        return Ok(Vec::new());
    };
    Ok(hub.withheldInstructionFiles(dir, autoLoadedInstructions))
}
