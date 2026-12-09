//! 实例级私有存储：KV 与凭据库。每次调用按宿主确认的身份与当前账号挂载，不来自插件参数。
//! 受限回合不挂载，插件调用 `kv.*`、`secretStore.*` 与带凭据的 `fetch` 一律 403。
use super::{InstanceTarget, InvocationExtension};
use crate::plugins::{CallKind, TrustedContext};
use coda_contracts::{HostCapabilities, HostFailure};
use coda_core::desktopAccount::DesktopAccountAuthority;
use coda_host::{Invocation, KvScope, KvStore, VaultContext};
use std::path::{Path, PathBuf};

/// 打开与插件工具 `kv.*` 完全同路径、同锁、同作用域的 `KvStore` 实例。
pub(crate) fn openPluginKv(
    kvRoot: &Path,
    profile: &str,
    pluginId: &str,
    instanceId: &str,
    accountScope: Option<&str>,
) -> Result<KvStore, HostFailure> {
    let kvInstance = match accountScope {
        Some(scope) if !instanceId.ends_with(&format!("@{scope}")) => {
            format!("{instanceId}@{scope}")
        }
        _ => instanceId.to_owned(),
    };
    KvStore::open(
        kvRoot.to_path_buf(),
        KvScope {
            profile: profile.to_owned(),
            principal: pluginId.to_owned(),
            instance: kvInstance,
        },
    )
}

/// 从桌面账号权威解析当前已登录账号的隔离范围（`<tenant>:<userId>`）；未登录返回 `None`。
/// 走本机 `currentAccount()` 而非 `status()`，避免为了读当前账号范围发起额外的 `/api/sso/sites` 网络请求。
pub(crate) async fn currentAccountScope(
    account: Option<&DesktopAccountAuthority>,
) -> Option<String> {
    let authority = account?;
    let view = authority.currentAccount().await.ok()?;
    if !view.signedIn {
        return None;
    }
    let tenant = view.tenant?.asStr().trim();
    let userId = view.user?.id;
    let userId = userId.trim();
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
            let kv = openPluginKv(
                &self.root,
                &self.profile,
                target.pluginId,
                target.instanceId,
                context.accountScope.as_deref(),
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
