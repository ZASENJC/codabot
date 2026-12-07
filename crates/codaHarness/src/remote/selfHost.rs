//! 本机主机警告（设计 harnessRemoteLinkDesign §10，`L-D11`）：把本机自己添加成「远端主机」时，远程终端就是本机上真实的 shell，
//! 单向隔离对它不起作用。这里只做只读判定，不阻断连接：回环端口上的容器、虚拟机端口转发都是正常用法。

use super::api::SelfHostCheck;
use super::knownHosts::fingerprintOf;
use super::{RemoteError, RemoteHub};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::time::Duration;

impl RemoteHub {
    /// `GET /hosts/:hostId/selfCheck`：地址解析为回环或本机网卡地址，或已确认的主机指纹与本机 sshd 主机公钥相同。
    pub async fn selfHostCheck(&self, hostId: &str) -> Result<SelfHostCheck, RemoteError> {
        let view = self
            .hosts
            .views()
            .await?
            .into_iter()
            .find(|h| h.hostId == hostId)
            .ok_or_else(|| RemoteError::notFound("HOST_NOT_FOUND", "主机不存在"))?;
        let mut reasons = Vec::new();
        // 经跳板连接时地址由跳板解析，与本机网卡无关
        if view.jumpHostId.is_none() {
            let target = format!("{}:{}", view.host.trim_start_matches('[').trim_end_matches(']'), view.port);
            let addrs: Vec<SocketAddr> = tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host(target))
                .await
                .ok()
                .and_then(Result::ok)
                .map(Iterator::collect)
                .unwrap_or_default();
            if addrs.iter().any(|a| a.ip().is_loopback()) {
                reasons.push("地址解析为回环地址".to_owned());
            } else if addrs.iter().any(|a| localAddress(a.ip())) {
                reasons.push("地址是本机网卡地址".to_owned());
            }
        }
        if let Some(fingerprint) = view.fingerprint.clone() {
            let local = tokio::task::spawn_blocking(localHostKeys).await.unwrap_or_default();
            if local.contains(&fingerprint) {
                reasons.push("主机指纹与本机 sshd 的主机公钥相同".to_owned());
            }
        }
        Ok(SelfHostCheck { selfHost: !reasons.is_empty(), reasons })
    }
}

/// 能在该地址上绑定端口即为本机网卡地址（只绑定随即释放，不发任何数据）。
fn localAddress(ip: IpAddr) -> bool {
    !ip.is_unspecified() && !ip.is_multicast() && UdpSocket::bind(SocketAddr::new(ip, 0)).is_ok()
}

/// 本机 sshd 主机公钥的指纹（读不到时为空）。
fn localHostKeys() -> Vec<String> {
    let dir = if cfg!(windows) {
        std::env::var_os("ProgramData").map(|d| PathBuf::from(d).join("ssh"))
    } else {
        Some(PathBuf::from("/etc/ssh"))
    };
    let Some(dir) = dir else { return Vec::new() };
    ["ed25519", "ecdsa", "rsa"]
        .iter()
        .filter_map(|kind| std::fs::read_to_string(dir.join(format!("ssh_host_{kind}_key.pub"))).ok())
        .filter_map(|text| russh::keys::PublicKey::from_openssh(text.trim()).ok())
        .map(|key| fingerprintOf(&key))
        .collect()
}
