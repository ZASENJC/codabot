//! 入口只接收宿主注入的设备选择与服务。公开请求头不能改变执行设备或声明接力身份。
use axum::{
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use std::{future::Future, pin::Pin, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExecutionDevice {
    Local,
    Remote,
    Switching,
}

impl ExecutionDevice {
    pub fn executesLocally(self, method: &Method, path: &str) -> bool {
        match self {
            Self::Local => true,
            Self::Remote => localWhenConnected(method, path),
            Self::Switching => false,
        }
    }
}

// 连接另一台电脑时仍在本机执行的白名单（沿用 N5-B 前桌面外壳 connection.ts 的规则）。非规范写法留给连接层完成规范化与拒绝。
fn localWhenConnected(method: &Method, path: &str) -> bool {
    if path.contains(['%', '\\']) || path.split('/').any(|part| part == "." || part == "..") {
        return false;
    }
    let lower = path.trim_end_matches('/').to_ascii_lowercase();
    lower == "/api/connection"
        || lower.starts_with("/api/connection/")
        || lower.starts_with("/api/desktop/account/")
        || lower.starts_with("/api/desktop/providers/")
        // 模块独立窗口是本机界面，连接另一台电脑时同样由本机外壳处理。
        || lower.starts_with("/api/desktop/window/")
        || (matches!(*method, Method::GET | Method::HEAD) && lower == "/api/desktop/update")
        || (method == Method::POST
            && matches!(
                lower.as_str(),
                "/api/desktop/ready"
                    | "/api/desktop/devtools"
                    | "/api/desktop/clipboard/read"
                    | "/api/desktop/clipboard/write"
                    | "/api/desktop/selectsavefile"
                    | "/api/desktop/savefile"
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
    /// 当执行设备为 `ExecutionDevice::Remote` 且请求不在本机白名单时，经远端客户端代理处理。
    fn handleRemote(
        &self,
        _request: Request,
        _publicOrigin: &str,
        _origin: PageOrigin,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        Box::pin(async { StatusCode::NOT_FOUND.into_response() })
    }
}

pub(super) struct Dispatch {
    pub routes: Arc<dyn NativeRoutes>,
    pub device: Arc<dyn Fn() -> ExecutionDevice + Send + Sync>,
}
