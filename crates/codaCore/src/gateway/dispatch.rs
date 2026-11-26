//! 入口只接收宿主注入的设备选择与服务。公开请求头不能改变执行设备或声明接力身份。
use axum::{extract::Request, http::Method, response::Response};
use std::{future::Future, pin::Pin, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExecutionDevice {
    Local,
    Remote,
    Switching,
    /// 宿主尚未读到受信的连接状态，此时仍由旧连接路由决定。
    Unknown,
}

impl ExecutionDevice {
    pub(super) fn executesLocally(self, method: &Method, path: &str) -> bool {
        match self {
            Self::Local => true,
            Self::Remote => localWhenConnected(method, path),
            Self::Unknown | Self::Switching => false,
        }
    }
}

// 对应桌面 connection.ts 的本机白名单。非规范写法留给原连接层完成规范化与拒绝。
fn localWhenConnected(method: &Method, path: &str) -> bool {
    if path.contains(['%', '\\']) || path.split('/').any(|part| part == "." || part == "..") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    lower == "/api/connection"
        || lower.starts_with("/api/connection/")
        || lower.starts_with("/api/desktop/account/")
        || lower.starts_with("/api/desktop/providers/")
        || (method == Method::GET && path == "/api/desktop/update")
        || (method == Method::POST
            && matches!(
                path,
                "/api/desktop/ready"
                    | "/api/desktop/devtools"
                    | "/api/desktop/clipboard/read"
                    | "/api/desktop/clipboard/write"
                    | "/api/desktop/selectSaveFile"
                    | "/api/desktop/saveFile"
            ))
}

/// 只表示公开回环入口核验了浏览器来源。工作区头和 lease 仍须由具体能力校验。
#[derive(Clone, Copy)]
pub struct PageOrigin {
    pub fromApp: bool,
}

pub trait NativeRoutes: Send + Sync {
    /// 切换开始后不进入任何执行器，由同一产品语言服务生成原 409 响应。
    fn switching(&self, acceptLanguage: Option<&str>) -> Response;
    fn owns(&self, method: &Method, path: &str) -> bool;
    fn handle(
        &self,
        request: Request,
        origin: PageOrigin,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>>;
}

pub(super) struct Dispatch {
    pub routes: Arc<dyn NativeRoutes>,
    pub device: Arc<dyn Fn() -> ExecutionDevice + Send + Sync>,
}
