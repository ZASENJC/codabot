//! Harness 远程 SSH 凭据的系统钥匙串实现：私钥正文、登录密码与口令只存钥匙串，磁盘与前端只见 43 字符句柄。
use coda_core::credentials::{CredentialHandle, Vault, VaultError};
use coda_harness::remote::{RemoteError, SecretStore};
use zeroize::Zeroizing;

/// 以 `Control` 的钥匙串 profile 为作用域；钥匙串不可用时直接报错，绝不降级为明文。
pub(crate) struct VaultSecrets {
    profile: String,
}

impl VaultSecrets {
    pub(crate) fn new(profile: &str) -> Self {
        Self {
            profile: profile.to_owned(),
        }
    }

    fn vault(&self) -> Result<Vault, RemoteError> {
        Vault::harnessSsh(&self.profile).map_err(vaultFail)
    }
}

fn handleOf(handle: &str) -> Result<CredentialHandle, RemoteError> {
    CredentialHandle::fromWire(handle).map_err(|_| RemoteError::bad("凭据句柄无效"))
}

fn vaultFail(error: VaultError) -> RemoteError {
    match error {
        VaultError::Invalid => RemoteError::bad("凭据内容无效"),
        VaultError::TooLarge => RemoteError::new(413, None, "凭据过长（上限 16 KiB）"),
        VaultError::Missing => RemoteError::new(
            409,
            Some("AUTH_UNAVAILABLE"),
            "系统钥匙串中找不到已保存的凭据，请重新输入",
        ),
        VaultError::Forbidden | VaultError::Unavailable | VaultError::Busy | VaultError::Timeout => {
            RemoteError::unavailable("VAULT_UNAVAILABLE", "系统钥匙串暂不可用，凭据未保存")
        }
    }
}

impl SecretStore for VaultSecrets {
    fn store(&self, secret: &str) -> Result<String, RemoteError> {
        let handle = self.vault()?.bindHarnessSecret(secret).map_err(vaultFail)?;
        Ok(handle.toWire())
    }

    fn load(&self, handle: &str) -> Result<Zeroizing<String>, RemoteError> {
        self.vault()?
            .loadHarnessSecret(&handleOf(handle)?)
            .map_err(vaultFail)
    }

    fn remove(&self, handle: &str) -> Result<(), RemoteError> {
        match self.vault()?.removeHarnessSecret(&handleOf(handle)?) {
            // 句柄已不在钥匙串里，视为已删除。
            Err(VaultError::Missing) => Ok(()),
            other => other.map_err(vaultFail),
        }
    }
}
