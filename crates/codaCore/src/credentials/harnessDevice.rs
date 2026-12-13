//! 设备签名与电脑批准记录使用互不通用的 Keychain 槽。页面只能得到签名后的请求。
use super::{Vault, VaultError, scopeId};
use crate::desktopAccount::DesktopAccountSnapshot;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    rand::SystemRandom,
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub key: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    pub key: String,
    pub nonce: Uuid,
    pub at: u64,
    pub ticket: String,
    pub body: String,
    signature: String,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Proof {
    fn message(
        &self,
        account: &DesktopAccountSnapshot,
        host: &str,
        operation: &str,
    ) -> Result<Vec<u8>, VaultError> {
        serde_json::to_vec(&(
            "coda.harness.device.v1",
            &account.issuer,
            account.tenant.asStr(),
            &account.userId,
            host,
            operation,
            &self.key,
            self.nonce,
            self.at,
            &self.ticket,
            &self.body,
        ))
        .map_err(|_| VaultError::Invalid)
    }

    pub fn verify(
        &self,
        account: &DesktopAccountSnapshot,
        host: &str,
        operation: &str,
    ) -> Result<(), VaultError> {
        if self.key.len() != 43
            || self.signature.len() != 86
            || self.ticket.len() > 64
            || self.at.abs_diff(now()) > 30
            || self.nonce.is_nil()
        {
            return Err(VaultError::Forbidden);
        }
        let parse = |s: &str| URL_SAFE_NO_PAD.decode(s).map_err(|_| VaultError::Forbidden);
        UnparsedPublicKey::new(&ED25519, parse(&self.key)?)
            .verify(
                &self.message(account, host, operation)?,
                &parse(&self.signature)?,
            )
            .map_err(|_| VaultError::Forbidden)
    }
}

fn scoped(
    profile: &str,
    account: &DesktopAccountSnapshot,
    host: &str,
    purpose: &str,
) -> Result<Vault, VaultError> {
    Ok(Vault {
        scope: scopeId(&[
            "harnessRelay",
            purpose,
            profile,
            &account.issuer,
            account.tenant.asStr(),
            &account.userId,
            host,
        ])?,
    })
}

pub struct DeviceKey(Ed25519KeyPair);

impl DeviceKey {
    pub async fn open(
        installation: &str,
        account: &DesktopAccountSnapshot,
        host: &str,
    ) -> Result<Self, VaultError> {
        let vault = scoped(installation, account, host, "sign")?;
        let key = match vault.loadSlotAsync("sign", "ed25519.v1").await {
            Ok(bytes) => Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| VaultError::Unavailable)?,
            Err(VaultError::Missing) => {
                let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                    .map_err(|_| VaultError::Unavailable)?;
                let key = Ed25519KeyPair::from_pkcs8(bytes.as_ref())
                    .map_err(|_| VaultError::Unavailable)?;
                vault
                    .storeSlotAsync("sign", "ed25519.v1", bytes.as_ref().to_vec())
                    .await?;
                key
            }
            Err(e) => return Err(e),
        };
        Ok(Self(key))
    }

    pub fn sign(
        &self,
        account: &DesktopAccountSnapshot,
        host: &str,
        operation: &str,
        ticket: String,
        body: String,
    ) -> Result<Proof, VaultError> {
        let mut proof = Proof {
            key: URL_SAFE_NO_PAD.encode(self.0.public_key()),
            nonce: Uuid::new_v4(),
            at: now(),
            ticket,
            body,
            signature: String::new(),
        };
        proof.signature =
            URL_SAFE_NO_PAD.encode(self.0.sign(&proof.message(account, host, operation)?));
        Ok(proof)
    }
}

pub struct Grants(Vault);

impl Grants {
    pub fn open(
        profile: &str,
        account: &DesktopAccountSnapshot,
        host: &str,
    ) -> Result<Self, VaultError> {
        scoped(profile, account, host, "trust").map(Self)
    }

    /// 使用同一台设备的公钥，批准记录和签名动作与 Harness 隔离。
    pub fn forBot(profile: &str, account: &DesktopAccountSnapshot, host: &str) -> Result<Self, VaultError> {
        scoped(profile, account, host, "botTrust").map(Self)
    }

    pub async fn list(&self) -> Result<Vec<Grant>, VaultError> {
        match self.0.loadSlotAsync("devices", "grants.v1").await {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| VaultError::Unavailable),
            Err(VaultError::Missing) => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    pub async fn save(&self, grants: &[Grant]) -> Result<(), VaultError> {
        let data = serde_json::to_vec(grants).map_err(|_| VaultError::Invalid)?;
        self.0.storeSlotAsync("devices", "grants.v1", data).await
    }
}
