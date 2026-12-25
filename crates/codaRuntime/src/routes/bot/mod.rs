//! Bot 管理路由与例行任务入口，登记和写入共用 Bot 领域的单一注册表。
//!
//! 覆盖角色、群聊、记忆与内核授权管理路由（另有 `POST /api/bot`、`GET /api/bot/{list,state}`、
//! `POST /api/bot/workbenchResult` 已由 N1 `NativeDispatch` 原生接管并复用同一 `BotRegistryStore`）：
//! - `POST /api/bot/{avatar/save,clearLocalHistory,create,dock/order,folder/move,folder/save,intro,kernelAccess,kernelCatalog,members/save,model/save,persona/save,timer/save,workspace/save}`
//! - `DELETE /api/bot/{folder/remove,remove,timer/remove}`
#![allow(non_snake_case, non_upper_case_globals)]

#[cfg_attr(not(feature = "bot"), allow(dead_code))]
pub(crate) mod crud;
#[cfg(feature = "bot")]
mod group;
#[cfg(feature = "bot")]
mod intro;
#[cfg(all(feature = "bot",feature = "harness"))]
mod kernelAccess;
#[cfg(feature = "bot")]
mod memory;
// 保留现有 Rust 宿主对登记类型的公开导入路径。
pub use crate::bot::registry;
pub mod scheduler;

pub use registry::{BotRegistry, BotRegistryStore};
pub use scheduler::BotScheduler;

#[cfg(feature = "bot")]
use super::{Caller, Control, Fail, Out, guard};
#[cfg(feature = "bot")]
use axum::http::Method;
#[cfg(feature = "bot")]
use serde_json::{Map, Value};

#[cfg(feature = "bot")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    AvatarSave,
    ClearLocalHistory,
    Create,
    DockOrder,
    FolderMove,
    FolderRemove,
    FolderSave,
    GroupEvents,
    GroupSend,
    GroupStop,
    Intro,
    #[cfg(feature = "harness")]
    KernelAccess,
    #[cfg(feature = "harness")]
    KernelCatalog,
    #[cfg(feature = "harness")]
    KernelSave,
    MembersSave,
    MemoryGet,
    MemorySave,
    ModelSave,
    PersonaSave,
    Remove,
    RemovePreview,
    SkillCopyGlobal,
    TimerRemove,
    TimerSave,
    WorkspaceSave,
}

#[cfg(feature = "bot")]
impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = *method == Method::GET;
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        let delete = *method == Method::DELETE;
        Some(match path {
            "/api/bot/avatar/save" if post => Self::AvatarSave,
            "/api/bot/clearlocalhistory" if post => Self::ClearLocalHistory,
            "/api/bot/create" if post => Self::Create,
            "/api/bot/dock/order" if post => Self::DockOrder,
            "/api/bot/folder/move" if post => Self::FolderMove,
            "/api/bot/folder/remove" if delete => Self::FolderRemove,
            "/api/bot/folder/save" if post => Self::FolderSave,
            "/api/bot/group/events" if get => Self::GroupEvents,
            "/api/bot/group/send" if post => Self::GroupSend,
            "/api/bot/group/stop" if post => Self::GroupStop,
            "/api/bot/intro" if post => Self::Intro,
            #[cfg(feature = "harness")]
            "/api/bot/kernelaccess" if post => Self::KernelAccess,
            #[cfg(feature = "harness")]
            "/api/bot/kernelcatalog" if post => Self::KernelCatalog,
            #[cfg(feature = "harness")]
            "/api/bot/kernel" if post => Self::KernelSave,
            "/api/bot/members/save" if post => Self::MembersSave,
            "/api/bot/memory" if get => Self::MemoryGet,
            "/api/bot/memory" if put => Self::MemorySave,
            "/api/bot/model/save" if post => Self::ModelSave,
            "/api/bot/persona/save" if post => Self::PersonaSave,
            "/api/bot/remove" if delete => Self::Remove,
            "/api/bot/removepreview" if get => Self::RemovePreview,
            "/api/bot/skill/copyglobal" if post => Self::SkillCopyGlobal,
            "/api/bot/timer/remove" if delete => Self::TimerRemove,
            "/api/bot/timer/save" if post => Self::TimerSave,
            "/api/bot/workspace/save" if post => Self::WorkspaceSave,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        #[cfg(feature = "harness")]
        if matches!(self, Self::KernelAccess | Self::KernelCatalog | Self::KernelSave) {
            return true;
        }
        matches!(self, Self::MemoryGet | Self::MemorySave | Self::RemovePreview)
    }
}

#[cfg(feature = "bot")]
pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    if op == Op::Intro {
        return intro::handle(control, caller, input).await;
    }
    if op == Op::GroupSend {
        return group::send(control, caller, input).await;
    }
    if op == Op::GroupEvents {
        return group::events(control, caller, input).await;
    }
    if op == Op::GroupStop {
        return group::stop(control, caller, input).await;
    }
    let data = match op {
        Op::AvatarSave => crud::avatarSave(control, input).await?,
        Op::ClearLocalHistory => crud::clearLocalHistory(control, caller).await?,
        Op::Create => crud::create(control, caller, input).await?,
        Op::DockOrder => crud::dockOrder(control, input).await?,
        Op::FolderMove => crud::folderMove(control, input).await?,
        Op::FolderRemove => crud::folderRemove(control, input).await?,
        Op::FolderSave => crud::folderSave(control, input).await?,
        #[cfg(feature = "harness")]
        Op::KernelAccess => kernelAccess::handle(control, caller, input).await?,
        #[cfg(feature = "harness")]
        Op::KernelCatalog => {
            guard::strictLocalWith(caller, "请在电脑本机选择原生模型")?;
            if caller.agentOperation || !control.nativeBot {
                return Err(crate::turn::TurnError::forbidden("仅限本机 Bot 页面").into());
            }
            control.desktopHost.botKernelCatalog(Value::Object(input.clone()), None).await?
        }
        #[cfg(feature = "harness")]
        Op::KernelSave => {
            guard::strictLocalWith(caller, "仅限桌面本机切换内核")?;
            if caller.agentOperation {
                return Err(crate::turn::TurnError::forbidden("仅限桌面本机切换内核").into());
            }
            let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
            let kernels = super::settings::saveBotKernel(control, text("file"), text("kernel")).await?;
            serde_json::json!({ "botLocalKernels": kernels })
        }
        Op::MembersSave => crud::membersSave(control, input).await?,
        Op::MemoryGet => memory::getSessionMemory(control, caller, input).await?,
        Op::MemorySave => memory::saveSessionMemory(control, caller, input).await?,
        Op::ModelSave => crud::modelSave(control, caller, input).await?,
        Op::PersonaSave => crud::personaSave(control, input).await?,
        Op::Remove => crud::remove(control, caller, input).await?,
        Op::RemovePreview => memory::removePreview(control, input).await?,
        Op::SkillCopyGlobal => memory::copySessionSkillGlobal(control, input).await?,
        Op::TimerRemove => crud::timerRemove(control, input).await?,
        Op::TimerSave => crud::timerSave(control, caller, input).await?,
        Op::WorkspaceSave => crud::workspaceSave(control, caller, input).await?,
        Op::Intro | Op::GroupSend | Op::GroupEvents | Op::GroupStop => unreachable!(),
    };
    Ok(Out::Data(data))
}
