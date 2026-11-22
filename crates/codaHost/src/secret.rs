//! Trusted OS-backed credential vault (`secretStore.bind`, `secretStore.remove`, and
//! `fetch` with `HttpRequestCredential::PluginAccount`).
//!
//! No API in this module ever returns a plaintext secret or exposes a `getToken` path.
//! The vault scope is derived strictly from the host-trusted `VaultContext`
//! (`profile`, `principal`, `instance`, `account`), never from guest call arguments.
use crate::{
    failure, fetch, forbidden,
    service::{fallbackCodeForStatus, sanitizeFailure},
};
use coda_contracts::{
    HostCapabilitiesNetwork, HostCapabilitiesNetworkCredentialsItem, HostFailure, HostId,
    HostSecretStoreBindInput, HostSecretStoreRemoveInput,
};
use coda_core::credentials::{CredentialHandle, Vault, VaultError};
use serde_json::Value;
use std::collections::HashSet;
use tokio::task::spawn_blocking;

/// Host-trusted 4-tuple scoping a plugin's OS keyring namespace.
/// Cross-instance or cross-account handles are rejected by `coda_core::credentials::Vault`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultContext {
    pub profile: String,
    pub principal: String,
    pub instance: String,
    pub account: String,
}

impl VaultContext {
    pub fn new(
        profile: impl Into<String>,
        principal: impl Into<String>,
        instance: impl Into<String>,
        account: impl Into<String>,
    ) -> Result<Self, HostFailure> {
        let context = Self {
            profile: profile.into(),
            principal: principal.into(),
            instance: instance.into(),
            account: account.into(),
        };
        context.validate()?;
        Ok(context)
    }

    fn validate(&self) -> Result<(), HostFailure> {
        for part in [
            &self.profile,
            &self.principal,
            &self.instance,
            &self.account,
        ] {
            if part.trim().is_empty() || part.len() > 2048 || part.chars().any(char::is_control) {
                return Err(failure(400, "INVALID_INPUT", "Invalid vault context"));
            }
        }
        Ok(())
    }

    pub(crate) fn openVault(&self) -> Result<Vault, HostFailure> {
        self.validate()?;
        Vault::plugin(
            &self.profile,
            &self.principal,
            &self.instance,
            &self.account,
        )
        .map_err(vaultFailure)
    }
}

pub(crate) fn intersectCredentials(
    declared: &Option<HostCapabilitiesNetwork>,
    granted: &Option<HostCapabilitiesNetwork>,
) -> HashSet<HostCapabilitiesNetworkCredentialsItem> {
    let (Some(req), Some(app)) = (declared, granted) else {
        return HashSet::new();
    };
    let approved: HashSet<HostCapabilitiesNetworkCredentialsItem> =
        app.credentials.iter().copied().collect();
    req.credentials
        .iter()
        .copied()
        .filter(|item| approved.contains(item))
        .collect()
}

pub(crate) fn vaultFailure(err: VaultError) -> HostFailure {
    let status = i64::from(err.status());
    let code = HostId::try_from(err.code()).unwrap_or_else(|_| fallbackCodeForStatus(status));
    let message = match err {
        VaultError::Invalid => "Invalid credential request",
        VaultError::Forbidden => "Credential access forbidden",
        VaultError::Missing => "Credential not found",
        VaultError::Unavailable => "Credential store unavailable",
        VaultError::Busy => "Credential store busy",
        VaultError::Timeout => "Credential fetch timed out",
        VaultError::TooLarge => "Credential payload exceeds limit",
    };
    sanitizeFailure(HostFailure {
        status,
        code,
        message: message.into(),
    })
}

fn validHostId(id: &HostId) -> bool {
    let raw = id.as_str();
    !raw.is_empty() && raw.encode_utf16().count() <= 256 && !raw.chars().any(char::is_control)
}

pub(crate) async fn bind(
    vault: &Vault,
    origins: &HashSet<String>,
    input: HostSecretStoreBindInput,
) -> Result<Value, HostFailure> {
    // Validate `input.account` as a well-formed HostId, but never let guest input
    // alter the host-trusted `Vault` scope.
    if !validHostId(&input.account) {
        return Err(failure(400, "INVALID_INPUT", "Invalid account identifier"));
    }
    let origin = input.origin.as_str();
    if !fetch::validOrigin(origin) || !origins.contains(origin) {
        return Err(forbidden());
    }
    let secret: String = input.secret.into();
    if secret.is_empty() {
        return Err(failure(400, "INVALID_INPUT", "Secret must not be empty"));
    }
    let vault = vault.clone();
    let originOwned = origin.to_owned();
    let handle = spawn_blocking(move || vault.bind(&originOwned, &secret))
        .await
        .map_err(|_| failure(503, "UNAVAILABLE", "Credential store unavailable"))?
        .map_err(vaultFailure)?;
    Ok(Value::String(handle.toWire()))
}

pub(crate) async fn remove(
    vault: &Vault,
    input: HostSecretStoreRemoveInput,
) -> Result<Value, HostFailure> {
    let handle = CredentialHandle::fromWire(input.handle.as_str())
        .map_err(|_| failure(400, "INVALID_INPUT", "Invalid credential handle"))?;
    let vault = vault.clone();
    spawn_blocking(move || vault.remove(&handle))
        .await
        .map_err(|_| failure(503, "UNAVAILABLE", "Credential store unavailable"))?
        .map_err(vaultFailure)?;
    Ok(Value::Null)
}
