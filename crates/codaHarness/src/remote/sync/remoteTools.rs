//! 远端打包工具的探测：直接同步拉取文件时据此选择传输方式。

use super::super::{RemoteError, RemoteHub};
use super::remoteScan::runSh;
use std::time::Duration;

/// 远端工具可用性（每个连接代次探测一次）。
#[derive(Clone, Debug, Default)]
pub(crate) struct Tools {
    pub tar: bool,
    pub zstd: bool,
    pub gzip: bool,
}

pub(crate) async fn probeTools(hub: &RemoteHub, hostId: &str) -> Result<Tools, RemoteError> {
    let script = "for t in tar zstd gzip; do command -v $t >/dev/null 2>&1 && echo \"has $t\"; done\nexit 0\n";
    let out = String::from_utf8_lossy(&runSh(hub, hostId, script, None, Duration::from_secs(20)).await?).into_owned();
    let has = |name: &str| out.lines().any(|l| l.trim() == format!("has {name}"));
    Ok(Tools { tar: has("tar"), zstd: has("zstd"), gzip: has("gzip") })
}
