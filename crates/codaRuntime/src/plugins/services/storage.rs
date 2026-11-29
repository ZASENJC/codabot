//! 实例级私有存储：KV 与凭据库。每次调用按宿主确认的身份挂载，不来自插件参数。
//! 受限回合不挂载，插件调用 `kv.*`、`secretStore.*` 与带凭据的 `fetch` 一律 403。
use super::{InstanceTarget, InvocationExtension};
use crate::plugins::{CallKind, TrustedContext};
use coda_contracts::{HostCapabilities, HostFailure};
use coda_host::{Invocation, KvScope, KvStore, VaultContext};
use std::path::PathBuf;

pub(crate) struct InstanceStorage {
    pub root: PathBuf,
    pub profile: String,
}

impl InvocationExtension for InstanceStorage {
    fn extend(
        &self,
        mut invocation: Invocation,
        context: &TrustedContext,
        _: CallKind,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        target: &InstanceTarget<'_>,
    ) -> Result<Invocation, HostFailure> {
        if context.restricted {
            return Ok(invocation);
        }
        let account = context
            .accountScope
            .clone()
            .unwrap_or_else(|| "local".into());
        if declared.kv == Some(true) {
            let kv = KvStore::open(
                self.root.clone(),
                KvScope {
                    profile: self.profile.clone(),
                    principal: target.pluginId.to_owned(),
                    instance: target.instanceId.to_owned(),
                },
            )?;
            invocation = invocation.attachKv(declared, granted, kv);
        }
        let credentials = declared
            .network
            .as_ref()
            .is_some_and(|network| !network.credentials.is_empty());
        if declared.secret_store == Some(true) || credentials {
            let vault =
                VaultContext::new(&self.profile, target.pluginId, target.instanceId, account)?;
            invocation = invocation.attachVault(declared, granted, vault)?;
        }
        Ok(invocation)
    }
}
