//! 宿主机远程控制设置的持久化管理（`<dataDir>/remoteDesktop/settings.json`）。
//!
//! 仅保存非机密偏好配置（总开关、公共 STUN 开关、选路策略、设备信任天数），
//! 不保存任何私钥、PIN 派生值或 TURN 共享密钥。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::remoteDesktop::{
    IceServerConfig, RoutePolicy,
    security::{defaultTrustDays, maxTrustDays},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

/// 默认内置的可关闭公共 STUN 地址（§11 A4）；仅在 `publicStunEnabled == true` 时下发。
pub const defaultPublicStunUrl: &str = "stun:stun.cloudflare.com:3478";

fn defaultPublicStunEnabled() -> bool {
    true
}

fn defaultTrustDaysValue() -> u32 {
    defaultTrustDays
}

/// 宿主机远程控制持久化配置。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDesktopSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "defaultPublicStunEnabled")]
    pub publicStunEnabled: bool,
    #[serde(default)]
    pub routePolicy: RoutePolicy,
    #[serde(default = "defaultTrustDaysValue")]
    pub trustDays: u32,
}

impl Default for RemoteDesktopSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            publicStunEnabled: true,
            routePolicy: RoutePolicy::Auto,
            trustDays: defaultTrustDays,
        }
    }
}

/// 远程控制设置的部分更新补丁。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDesktopSettingsPatch {
    pub enabled: Option<bool>,
    pub publicStunEnabled: Option<bool>,
    pub routePolicy: Option<RoutePolicy>,
    pub trustDays: Option<u32>,
}

/// 根据当前设置构建下发给查看端的 ICE 服务器清单。
pub fn buildIceServers(settings: &RemoteDesktopSettings) -> Vec<IceServerConfig> {
    if !settings.publicStunEnabled {
        return Vec::new();
    }
    vec![IceServerConfig {
        urls: vec![defaultPublicStunUrl.to_owned()],
        username: None,
        credential: None,
    }]
}

/// 线程安全的宿主机远程控制配置句柄。
pub struct SettingsHandle {
    path: PathBuf,
    current: Mutex<RemoteDesktopSettings>,
}

impl SettingsHandle {
    pub fn new(dataDir: PathBuf) -> Self {
        let path = dataDir.join("remoteDesktop").join("settings.json");
        let loaded = loadSettings(&path).unwrap_or_default();
        Self {
            path,
            current: Mutex::new(loaded),
        }
    }

    pub fn get(&self) -> RemoteDesktopSettings {
        self.current.lock().clone()
    }

    pub fn update(
        &self,
        patch: RemoteDesktopSettingsPatch,
    ) -> Result<RemoteDesktopSettings, String> {
        if let Some(days) = patch.trustDays
            && !(1..=maxTrustDays).contains(&days)
        {
            return Err(format!("设备信任有效期须为 1 至 {maxTrustDays} 天"));
        }

        let mut guard = self.current.lock();
        let mut next = guard.clone();
        if let Some(enabled) = patch.enabled {
            next.enabled = enabled;
        }
        if let Some(publicStunEnabled) = patch.publicStunEnabled {
            next.publicStunEnabled = publicStunEnabled;
        }
        if let Some(routePolicy) = patch.routePolicy {
            next.routePolicy = routePolicy;
        }
        if let Some(trustDays) = patch.trustDays {
            next.trustDays = trustDays;
        }

        let payload = serde_json::to_vec_pretty(&next)
            .map_err(|_| "序列化远程控制设置失败".to_owned())?;
        writeAtomicPrivate(&self.path, &payload)?;
        *guard = next.clone();
        Ok(next)
    }
}

fn loadSettings(path: &Path) -> Option<RemoteDesktopSettings> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let raw = fs::read(path).ok()?;
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Some(RemoteDesktopSettings::default());
    }
    let mut parsed = serde_json::from_slice::<RemoteDesktopSettings>(&raw).ok()?;
    parsed.trustDays = parsed.trustDays.clamp(1, maxTrustDays);
    Some(parsed)
}

fn ensureSafeDir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::create_dir_all(dir).map_err(|_| "创建远程控制配置目录失败".to_owned())?;
    }
    let meta = fs::symlink_metadata(dir).map_err(|_| "读取远程控制配置目录状态失败".to_owned())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("远程控制配置目录不安全".to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn writeAtomicPrivate(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "远程控制配置文件路径无效".to_owned())?;
    ensureSafeDir(dir)?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err("远程控制配置文件不安全".to_owned());
    }
    let mut temp =
        NamedTempFile::new_in(dir).map_err(|_| "创建远程控制临时配置文件失败".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = temp
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600));
    }
    temp.write_all(bytes)
        .map_err(|_| "写入远程控制配置文件失败".to_owned())?;
    temp.as_file()
        .sync_all()
        .map_err(|_| "刷盘远程控制配置文件失败".to_owned())?;
    temp.persist(path)
        .map_err(|_| "原子替换远程控制配置文件失败".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
