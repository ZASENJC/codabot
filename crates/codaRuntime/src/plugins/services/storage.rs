//! 实例级私有存储：KV 与凭据库。每次调用按宿主确认的身份与当前账号挂载，不来自插件参数。
//! 受限回合不挂载，插件调用 `kv.*`、`secretStore.*` 与带凭据的 `fetch` 一律 403。
use super::{InstanceTarget, InvocationExtension};
use crate::plugins::{CallKind, TrustedContext};
use coda_contracts::{HostCapabilities, HostFailure};
use coda_core::desktopAccount::DesktopAccountAuthority;
use coda_host::{Invocation, KvScope, KvStore, VaultContext};
use std::path::PathBuf;

/// 从桌面账号权威解析当前已登录账号的隔离范围（`<tenant>:<userId>`）；未登录返回 `None`。
pub(crate) async fn currentAccountScope(
    account: Option<&DesktopAccountAuthority>,
) -> Option<String> {
    let authority = account?;
    let status = authority.status().await.ok()?;
    let value = serde_json::to_value(status).ok()?;
    if value["signedIn"].as_bool() != Some(true) {
        return None;
    }
    let tenant = value["tenant"].as_str()?.trim();
    let userId = value["user"]["id"].as_str()?.trim();
    if tenant.is_empty()
        || userId.is_empty()
        || tenant.chars().any(char::is_control)
        || userId.chars().any(char::is_control)
    {
        return None;
    }
    Some(format!("{tenant}:{userId}"))
}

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
            let kvInstance = match &context.accountScope {
                Some(scope) if !target.instanceId.ends_with(&format!("@{scope}")) => {
                    format!("{}@{scope}", target.instanceId)
                }
                _ => target.instanceId.to_owned(),
            };
            let kv = KvStore::open(
                self.root.clone(),
                KvScope {
                    profile: self.profile.clone(),
                    principal: target.pluginId.to_owned(),
                    instance: kvInstance,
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
