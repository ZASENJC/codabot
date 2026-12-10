//! `dsh` 模型路由插件的宿主接口（设计 `docs/harnessDshDesign.md` §5）：`AcpHub` 启动 `dsh` 前向宿主登记一个进程，
//! 拿到模型桥地址与一次性引导令牌（只进覆盖层文件）；插件之后经模型桥上报的事件由登记时的回调交回中枢。
//! 实现由 `crates/codaRuntime` 的本机模型桥提供，本 crate 不反向依赖它，也不接触任何模型凭据。

use serde_json::Value;
use std::{future::Future, pin::Pin, sync::Arc};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 一次登记的结果：写进覆盖层的全部材料。
#[derive(Clone)]
pub struct DshTicket {
    /// 登记号（不是令牌），用于之后的吊销、预设切换与目录刷新。
    pub id: String,
    /// `http://127.0.0.1:<端口>`。
    pub bridgeUrl: String,
    /// 一次性引导令牌（插件首个请求用它换运行令牌；绝不进日志）。
    pub bootstrap: String,
    /// 初始目录（插件 `config.catalog`）：`{ "rev": n, "routes": { "coda": { "models": [..] }, "coda-custom": { "models": [..] } } }`。
    pub catalog: Value,
    /// 目录里第一个支持图片的模型（路由、模型 ID），供覆盖层改 `acp` 行默认模型；没有时为 `None`。
    pub imageModel: Option<(String, String)>,
}

/// 插件上报的事件，经登记时的回调交给 `dsh` 中枢（回调可能在任意线程被调用，须只做轻量工作）。
#[derive(Clone, Debug)]
pub enum DshPluginEvent {
    /// 插件换到了运行令牌（也在 `Lost` 之后插件重新连上事件流时再发一次）。
    Connected,
    /// 路由注册结果：（路由、是否成功、撞名等错误说明）。
    Registered { routes: Vec<(String, bool, Option<String>)> },
    /// 目录有了新修订：（路由、模型数、模型数为 0 时的原因 `notLoggedIn` / `noProviders` / `unavailable`）。
    Catalog { routes: Vec<(String, usize, Option<String>)> },
    /// 权限预设表。
    Presets { options: Vec<String>, defaultPreset: Option<String> },
    /// 某会话当前的权限预设。
    SessionPreset { sessionId: String, preset: String },
    /// 插件丢了：登记后 30 秒没来换令牌，或事件流断开超过 30 秒。
    Lost,
}

/// 模型桥对 `dsh` 中枢的接口。
pub trait DshModelHost: Send + Sync {
    /// 启动 `dsh` 前：为工程目录登记一个进程，签引导令牌、算初始目录。`events` 在插件上报时被调用。
    fn register(
        &self,
        directory: String,
        events: Arc<dyn Fn(DshPluginEvent) + Send + Sync>,
    ) -> BoxFuture<'_, Result<DshTicket, String>>;
    /// 进程退出：吊销登记与令牌，断开事件流，取消在途生成。
    fn revoke(&self, ticketId: &str);
    /// 下发权限预设切换，等插件回执（超时 10 秒）。
    fn setPreset(
        &self,
        ticketId: &str,
        sessionId: &str,
        preset: &str,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// 要求重算目录（打开模型弹层、页面聚焦、发提示词前）；有变化才推送。
    fn refreshCatalog(&self, ticketId: &str);
}
