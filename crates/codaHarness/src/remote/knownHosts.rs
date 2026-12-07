//! 服务器公钥指纹与本机 `~/.ssh/known_hosts` 的**只读**参考（含 `|1|` 哈希主机名与 `[host]:port` 形式）。
//! 绝不写入该文件：Coda 自己确认过的指纹只存 `knownHosts.json`。

use russh::keys::known_hosts::known_host_keys_path;
use russh::keys::{HashAlg, PublicKey};
use std::path::PathBuf;

/// OpenSSH 格式指纹：`SHA256:<base64>`。
pub(crate) fn fingerprintOf(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

fn userKnownHostsPath() -> Option<PathBuf> {
    std::env::home_dir().map(|h| h.join(".ssh").join("known_hosts"))
}

/// 本机 `known_hosts` 的比对结果（`Mismatch` 按指纹变更硬阻断，不进入首次确认弹窗）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UserKnownHosts {
    Match,
    Mismatch,
    Absent,
}

/// 对照本机 `known_hosts`：同类型密钥一致为 `Match`，同类型但不同为 `Mismatch`，没有同类型记录为 `Absent`。
/// 阻塞读文件，调用方应放进 `spawn_blocking`。
pub(crate) fn checkUserKnownHosts(host: &str, port: u16, key: &PublicKey) -> UserKnownHosts {
    let Some(path) = userKnownHostsPath() else { return UserKnownHosts::Absent };
    let Ok(entries) = known_host_keys_path(&host.to_ascii_lowercase(), port, path) else {
        return UserKnownHosts::Absent;
    };
    let mut sameType = false;
    for (_, recorded) in entries {
        if recorded.algorithm() != key.algorithm() {
            continue;
        }
        if &recorded == key {
            return UserKnownHosts::Match;
        }
        sameType = true;
    }
    if sameType { UserKnownHosts::Mismatch } else { UserKnownHosts::Absent }
}
