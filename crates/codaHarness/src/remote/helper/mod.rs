//! 可选会话级远端助手（设计 §6.10，`H-D16`，H2b）：经主人逐主机确认后上传已签名的助手二进制，
//! 只在 SSH `exec` 通道存活期间运行，通道关闭即退出，不装服务、不留常驻进程。
//! 提供 inotify 实时监听、远端目录列举与哈希、分块差分传输；任何环节失败都回退设计 §6.5 的无代理方案。
//!
//! 对同步引擎的接口刻意很窄：每台主机至多一个 [`HelperSession`]，由 [`RemoteHub::helperSession`] 给出（`Option`）。

mod artifact;
mod delta;
mod deploy;
mod engine;
mod session;

pub(crate) use delta::tryPulls;
pub(crate) use engine::{hashViaHelper, scanViaHelper};
pub use artifact::storeDir;
pub(crate) use artifact::validVersion;
pub(crate) use session::{HelperError, HelperSession};

use super::api::{HelperArtifactInfo, HelperConsent, HelperConsentRequest, HelperState, HelperStatus};
use super::{RemoteError, RemoteHub};
use artifact::Arch;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 助手协议版本（与助手包 `main.rs` 的 `protocol` 一致）。
pub const protocolVersion: u32 = 2;
/// 失败后在同一连接代次内不再重试的时长。
const retryAfter: Duration = Duration::from_secs(600);
/// 远端部署位置的固定写法（展示用，不含本机或服务器上的具体路径）。
const locationText: &str = "~/.cache/coda-harness/agent/<版本>/";

#[derive(Default)]
struct Slot {
    epoch: u64,
    session: Option<Arc<HelperSession>>,
    failure: Option<(Instant, String)>,
    arch: Option<Arch>,
    deployed: Option<String>,
}

/// 各主机的助手会话与授权缓存。
#[derive(Default)]
pub(crate) struct HelperHub {
    slots: Mutex<HashMap<String, Slot>>,
    consent: Mutex<HashMap<String, HelperConsent>>,
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl HelperHub {
    fn gate(&self, hostId: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.gates.lock().entry(hostId.to_owned()).or_default().clone()
    }

    /// 记录一次失败并丢弃会话（会话丢弃即关闭通道、助手退出）；同一连接代次内一段时间不再重试。
    fn fail(&self, hostId: &str, epoch: u64, reason: &str) {
        let mut slots = self.slots.lock();
        let slot = slots.entry(hostId.to_owned()).or_default();
        slot.epoch = epoch;
        slot.session = None;
        slot.failure = Some((Instant::now(), reason.to_owned()));
    }

    pub(crate) fn forget(&self, hostId: &str) {
        self.slots.lock().remove(hostId);
    }

    /// 当前代次里仍存活的会话；发现会话已死则记为失败（含退出码），进入重试等待。
    fn liveSession(&self, hostId: &str, epoch: u64) -> Option<Arc<HelperSession>> {
        let mut slots = self.slots.lock();
        let slot = slots.get_mut(hostId).filter(|s| s.epoch == epoch)?;
        let session = slot.session.clone()?;
        if session.alive() {
            return Some(session);
        }
        let reason = match session.exitCode() {
            Some(Some(code)) => format!("助手已退出（退出码 {code}）"),
            _ => "助手会话已结束".to_owned(),
        };
        slot.session = None;
        slot.failure = Some((Instant::now(), reason));
        None
    }

    /// 主人主动要用助手时调用：清掉失败记录与已结束的会话，不等重试间隔。
    pub(crate) fn retryNow(&self, hostId: &str) {
        if let Some(slot) = self.slots.lock().get_mut(hostId) {
            slot.failure = None;
            if slot.session.as_ref().is_some_and(|s| !s.alive()) {
                slot.session = None;
            }
        }
    }

    fn recentlyFailed(&self, hostId: &str, epoch: u64) -> bool {
        self.slots.lock().get(hostId).is_some_and(|s| s.epoch == epoch && s.failure.as_ref().is_some_and(|(at, _)| at.elapsed() < retryAfter))
    }
}

impl RemoteHub {
    /// 登记助手失败：同步引擎随后在重试等待期内改走无代理方案。
    pub(crate) fn helperFail(&self, hostId: &str, reason: &str) {
        self.helper.fail(hostId, self.connections.epoch(hostId).unwrap_or(0), reason);
    }

    /// 调用方拿到错误后统一登记：通道故障使会话作废，助手拒绝单个请求则会话照常使用。
    pub(crate) fn helperNoteError(&self, hostId: &str, error: &HelperError) {
        if matches!(error, HelperError::Broken(_)) {
            self.helperFail(hostId, &error.text());
        }
    }

    async fn consentOf(&self, hostId: &str) -> Result<HelperConsent, RemoteError> {
        if let Some(c) = self.helper.consent.lock().get(hostId) {
            return Ok(*c);
        }
        let consent = self.hosts.get(hostId).await?.helperConsent;
        self.helper.consent.lock().insert(hostId.to_owned(), consent);
        Ok(consent)
    }

    /// 该主机当前可用的助手会话；未授权、未连接、近期失败或无法启动时返回 `None`（调用方走无代理方案）。
    pub(crate) async fn helperSession(&self, hostId: &str) -> Option<Arc<HelperSession>> {
        if self.consentOf(hostId).await.ok()? != HelperConsent::Allowed {
            return None;
        }
        let epoch = self.connections.epoch(hostId)?;
        if let Some(session) = self.helper.liveSession(hostId, epoch) {
            return Some(session);
        }
        if self.helper.recentlyFailed(hostId, epoch) {
            return None;
        }
        let gate = self.helper.gate(hostId);
        let _turn = gate.lock().await;
        if let Some(session) = self.helper.liveSession(hostId, epoch) {
            return Some(session);
        }
        match self.startHelper(hostId, epoch).await {
            Ok(session) => Some(session),
            Err(reason) => {
                self.helper.slots.lock().insert(hostId.to_owned(), failedSlot(epoch, reason));
                None
            }
        }
    }

    async fn startHelper(&self, hostId: &str, epoch: u64) -> Result<Arc<HelperSession>, String> {
        let arch = deploy::probeArch(self, hostId).await?;
        let artifact = artifact::resolve(self.hosts.dataDir(), arch)?;
        let session = deploy::start(self, hostId, &artifact).await?;
        let mut slots = self.helper.slots.lock();
        let slot = slots.entry(hostId.to_owned()).or_default();
        *slot = Slot { epoch, session: Some(session.clone()), failure: None, arch: Some(arch), deployed: Some(artifact.version) };
        Ok(session)
    }

    /// 当前连接代次里已部署并在用的助手版本（远程联调写 `coda-local` 包装脚本时用）。
    pub(crate) fn helperDeployed(&self, hostId: &str) -> Option<String> {
        let epoch = self.connections.epoch(hostId)?;
        self.helper.slots.lock().get(hostId).filter(|s| s.epoch == epoch && s.session.is_some()).and_then(|s| s.deployed.clone())
    }

    /// 本模块的数据目录（`<data>/harness/`），供路由层推算助手包目录。
    pub fn harnessDir(&self) -> std::path::PathBuf {
        self.hosts.dataDir().to_path_buf()
    }

    /// `GET /hosts/:hostId/helper`：只读状态，不触发上传或启动。
    pub async fn helperStatus(&self, hostId: &str) -> Result<HelperStatus, RemoteError> {
        let consent = self.consentOf(hostId).await?;
        let epoch = self.connections.epoch(hostId);
        let (state, reason, arch, deployed, counters) = {
            let slots = self.helper.slots.lock();
            let slot = slots.get(hostId).filter(|s| Some(s.epoch) == epoch);
            let live = slot.and_then(|s| s.session.clone()).filter(|s| s.alive());
            let failure = slot.and_then(|s| s.failure.as_ref().map(|(_, r)| r.clone()));
            let state = match (consent, &live, &failure, epoch) {
                (c, _, _, _) if c != HelperConsent::Allowed => HelperState::Off,
                (_, Some(_), _, _) => HelperState::Active,
                (_, _, Some(_), _) => HelperState::Fallback,
                _ => HelperState::Idle,
            };
            let reason = match state {
                HelperState::Fallback => failure,
                HelperState::Idle if epoch.is_none() => Some("主机未连接".to_owned()),
                _ => None,
            };
            (state, reason, slot.and_then(|s| s.arch), slot.and_then(|s| s.deployed.clone()), live.map_or((0, 0), |s| s.counters()))
        };
        let artifact = artifact::peek(self.hosts.dataDir()).map(|a| HelperArtifactInfo { version: a.version, sizeBytes: a.size, signed: a.signed });
        Ok(HelperStatus {
            hostId: hostId.to_owned(),
            consent,
            state,
            reason,
            arch: arch.map(|a| a.label().to_owned()),
            deployedVersion: deployed,
            artifact,
            location: locationText.to_owned(),
            bytesIn: counters.0,
            bytesOut: counters.1,
        })
    }

    /// `POST /hosts/:hostId/helper`：记录主人的选择。允许后在下一次用到时（扫描、列举、监听）按需上传并启动；
    /// 选择「不使用」立即结束现有助手会话（通道关闭，助手随之退出）。
    pub async fn setHelperConsent(&self, hostId: &str, request: HelperConsentRequest) -> Result<HelperStatus, RemoteError> {
        if request.consent == HelperConsent::Unset {
            return Err(RemoteError::bad("授权只能是 allowed 或 declined"));
        }
        self.hosts.setHelperConsent(hostId, request.consent).await?;
        self.helper.consent.lock().insert(hostId.to_owned(), request.consent);
        self.helper.forget(hostId);
        if request.consent == HelperConsent::Allowed {
            self.nudgeSync(hostId);
        }
        self.helperStatus(hostId).await
    }
}

fn failedSlot(epoch: u64, reason: String) -> Slot {
    Slot { epoch, failure: Some((Instant::now(), reason)), ..Slot::default() }
}
