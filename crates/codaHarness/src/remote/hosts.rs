//! 主机档案与指纹存储：`<data>/harness/sshHosts.json`、`knownHosts.json`（经 `WriteQueue` 原子写），
//! 以及 `~/.ssh/config` 只读导入与 `~/.ssh/known_hosts` 只读参考（设计 §3.1）。
//! 骨架：由 H1a-1 工作包 A 实现（实现时删除下一行的 allow）。
#![allow(dead_code, unused_variables)]

use super::SecretStore;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) struct HostStore {
    harnessDir: PathBuf,
    secrets: Arc<dyn SecretStore>,
}

impl HostStore {
    pub(crate) fn new(harnessDir: PathBuf, secrets: Arc<dyn SecretStore>) -> Self {
        Self { harnessDir, secrets }
    }
}
