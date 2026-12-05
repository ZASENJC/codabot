//! [`RemoteHub`] 的主机与连接方法（路由 `/hosts*`）。
//! 骨架：由 H1a-1 工作包 A 实现（实现时删除下一行的 allow）。
#![allow(unused_variables)]

use super::api::{ConnectRequest, ConnectResult, HostInput, HostList, HostPatch, HostView, ImportPreview, ImportRequest};
use super::{RemoteError, RemoteHub};

impl RemoteHub {
    pub async fn listHosts(&self) -> Result<HostList, RemoteError> {
        todo!("H1a-1 工作包 A")
    }

    pub async fn createHost(&self, input: HostInput) -> Result<HostView, RemoteError> {
        todo!("H1a-1 工作包 A")
    }

    pub async fn updateHost(&self, hostId: &str, patch: HostPatch) -> Result<HostView, RemoteError> {
        todo!("H1a-1 工作包 A")
    }

    /// 删除主机档案、其钥匙串凭据与已确认指纹；已连接时先断开。
    pub async fn deleteHost(&self, hostId: &str) -> Result<(), RemoteError> {
        todo!("H1a-1 工作包 A")
    }

    /// `aliases` 缺省时只返回预览；给出时导入所选条目。
    pub async fn importHosts(&self, request: ImportRequest) -> Result<ImportPreview, RemoteError> {
        todo!("H1a-1 工作包 A")
    }

    pub async fn connect(&self, hostId: &str, request: ConnectRequest) -> Result<ConnectResult, RemoteError> {
        todo!("H1a-1 工作包 A")
    }

    /// 断开连接（该主机上的终端随通道关闭而结束）。
    pub async fn disconnect(&self, hostId: &str) -> Result<(), RemoteError> {
        todo!("H1a-1 工作包 A")
    }
}
