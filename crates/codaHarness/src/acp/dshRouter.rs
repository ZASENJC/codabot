//! `dsh` 模型路由插件在一个进程上的状态（设计 `docs/harnessDshDesign.md` §4.6、§5.2～§5.7）：连接状态、两条路由的注册与目录
//! 摘要、权限预设表与各会话当前预设，以及把预设表合成为会话的「权限」模式配置项。
//! 一个 `dsh` 进程（工程目录连接）对应一份，键是模型桥登记号；纯数据与转换，不碰中枢的锁与广播。

use super::api::{
    AcpConfigChoice, AcpConfigOption, AcpRouterReason, AcpRouterRoute, AcpRouterRouteId,
    AcpRouterState, AcpRouterStatus,
};
use super::dshHost::DshPluginEvent;
use super::mapper::modeConfigId;
use super::protocol::AcpConnection;
use std::collections::HashMap;
use std::sync::Arc;

/// 完全访问预设（沙箱不限制、审批策略 `never`）。
pub(super) const fullAccessPreset: &str = "danger-full-access";
/// 回落用的默认预设：设置里没有记住的预设，又要把会话从完全访问切回来时用它。
pub(super) const workspacePreset: &str = "workspace-write";

/// 一次事件对中枢意味着什么。
pub(super) enum Change {
    /// 没有需要推给页面的变化。
    Nothing,
    /// 连接状态或路由摘要变了（该进程所有会话都要带上新的 `router`）。
    Status,
    /// 预设表变了（该进程所有会话的模式项要重新合成）。
    Presets,
    /// 某个会话的当前预设变了。
    Session(String),
}

pub(super) struct RouterEntry {
    /// 这个进程对应的连接（启动后才填）。
    pub conn: Option<Arc<AcpConnection>>,
    pub state: AcpRouterState,
    /// 是否换到过运行令牌：丢失事件按它区分「从没加载上」与「中途断开」。
    pub everConnected: bool,
    pub routes: Vec<AcpRouterRoute>,
    /// 权限预设表；插件还没上报前为 `None`。
    pub presets: Option<Vec<String>>,
    pub defaultPreset: Option<String>,
    pub sessionPresets: HashMap<String, String>,
}

/// 事件处理后交给中枢推送的快照（避免持着登记表的锁去动会话表）。
#[derive(Clone)]
pub(super) struct RouterView {
    pub conn: Option<Arc<AcpConnection>>,
    pub status: AcpRouterStatus,
    pub presets: Option<Vec<String>>,
    pub defaultPreset: Option<String>,
    pub sessionPresets: HashMap<String, String>,
}

impl RouterEntry {
    /// 刚登记、插件还没来换令牌。
    pub fn new() -> Self {
        let route = |id| AcpRouterRoute {
            id,
            registered: false,
            collision: false,
            models: 0,
            reason: None,
        };
        Self {
            conn: None,
            state: AcpRouterState::Pending,
            everConnected: false,
            routes: vec![
                route(AcpRouterRouteId::Coda),
                route(AcpRouterRouteId::CodaCustom),
            ],
            presets: None,
            defaultPreset: None,
            sessionPresets: HashMap::new(),
        }
    }

    pub fn status(&self) -> AcpRouterStatus {
        AcpRouterStatus {
            state: self.state,
            routes: self.routes.clone(),
        }
    }

    pub fn view(&self) -> RouterView {
        RouterView {
            conn: self.conn.clone(),
            status: self.status(),
            presets: self.presets.clone(),
            defaultPreset: self.defaultPreset.clone(),
            sessionPresets: self.sessionPresets.clone(),
        }
    }

    fn route(&mut self, id: &str) -> Option<&mut AcpRouterRoute> {
        let wanted = routeId(id)?;
        self.routes.iter_mut().find(|route| route.id == wanted)
    }

    /// 应用一条插件事件。
    pub fn apply(&mut self, event: DshPluginEvent) -> Change {
        match event {
            DshPluginEvent::Connected => {
                self.state = AcpRouterState::Connected;
                self.everConnected = true;
                Change::Status
            }
            DshPluginEvent::Registered { routes } => {
                for (id, ok, error) in routes {
                    if let Some(route) = self.route(&id) {
                        route.registered = ok;
                        route.collision = !ok && error.as_deref().is_some_and(isNameCollision);
                    }
                }
                Change::Status
            }
            DshPluginEvent::Catalog { routes } => {
                for (id, models, reason) in routes {
                    if let Some(route) = self.route(&id) {
                        route.models = u32::try_from(models).unwrap_or(u32::MAX);
                        route.reason = if models == 0 {
                            reason.as_deref().and_then(parseReason)
                        } else {
                            None
                        };
                    }
                }
                Change::Status
            }
            DshPluginEvent::Presets {
                options,
                defaultPreset,
            } => {
                self.presets = Some(options);
                self.defaultPreset = defaultPreset;
                Change::Presets
            }
            DshPluginEvent::SessionPreset { sessionId, preset } => {
                self.sessionPresets.insert(sessionId.clone(), preset);
                Change::Session(sessionId)
            }
            // 实时分片由中枢直接处理，不经这里。
            DshPluginEvent::Live { .. } => Change::Nothing,
            DshPluginEvent::Lost => {
                // 从没连上（加载失败）或中途断开超过 30 秒：都按不可用显示，插件重新连上时模型桥会再报 `Connected`。
                if self.everConnected {
                    tracing::warn!("dsh 模型路由插件与模型桥断开超过 30 秒");
                }
                if self.state == AcpRouterState::NotLoaded {
                    return Change::Nothing;
                }
                self.state = AcpRouterState::NotLoaded;
                Change::Status
            }
        }
    }
}

fn routeId(id: &str) -> Option<AcpRouterRouteId> {
    match id {
        "coda" => Some(AcpRouterRouteId::Coda),
        "coda-custom" => Some(AcpRouterRouteId::CodaCustom),
        _ => None,
    }
}

fn parseReason(text: &str) -> Option<AcpRouterReason> {
    match text {
        "notLoggedIn" => Some(AcpRouterReason::NotLoggedIn),
        "noProviders" => Some(AcpRouterReason::NoProviders),
        "unavailable" => Some(AcpRouterReason::Unavailable),
        _ => None,
    }
}

/// 注册失败的原因是不是撞名（`dsh` 的报错形如 `an adapter for provider "coda" is already registered`）。
fn isNameCollision(error: &str) -> bool {
    let lowered = error.to_ascii_lowercase();
    lowered.contains("already registered") || lowered.contains("collision")
}

/// 预设的显示名；预设表只有键名，三个基础预设由 Coda 自配，用户自定义的原样显示。
fn presetName(id: &str) -> String {
    match id {
        "read-only" => "只读".to_owned(),
        "workspace-write" => "工作区可写".to_owned(),
        "danger-full-access" => "完全访问".to_owned(),
        other => other.to_owned(),
    }
}

/// 把预设表合成为一个会话模式类配置项（做法同 `agy` 旧版 `modes` 的合成）；当前预设不在表里（如 `custom`）时补一项，
/// 让盾牌显示实际值。
pub(super) fn presetModeOption(table: &[String], current: &str) -> AcpConfigOption {
    let mut values: Vec<&str> = table.iter().map(String::as_str).collect();
    if !values.contains(&current) {
        values.push(current);
    }
    AcpConfigOption {
        id: modeConfigId.to_owned(),
        name: "权限".to_owned(),
        category: Some("mode".to_owned()),
        currentValue: current.to_owned(),
        options: values
            .into_iter()
            .map(|id| AcpConfigChoice {
                value: id.to_owned(),
                name: presetName(id),
                description: None,
                group: None,
                groupName: None,
            })
            .collect(),
    }
}
