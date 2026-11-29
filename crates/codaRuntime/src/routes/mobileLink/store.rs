//! `mobileLink` 与 `cloudRelay` 持久化配置单一写者（经 `SettingsStore` 在 `WriteQueue` 内原子 0600 落盘）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{identity::isValidDeviceUuid, pairing::isValidAppVersion};
use crate::routes::settings::{SettingsStore, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) const defaultDirectPort: u16 = 43123;
pub(crate) const defaultRelayLanPort: u16 = 43124;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MobileLinkPairedDevice {
    pub id: String,
    pub name: String,
    pub tokenHash: String,
    pub uidBound: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appVersion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MobileLinkConfig {
    pub enabled: bool,
    pub port: u16,
    pub publicUrl: String,
    pub directories: Vec<String>,
    pub devices: Vec<MobileLinkPairedDevice>,
}

impl Default for MobileLinkConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: defaultDirectPort,
            publicUrl: String::new(),
            directories: Vec::new(),
            devices: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CloudRelayConfig {
    pub autoStart: bool,
    pub userDisabledRelay: bool,
    pub primaryWorkspace: bool,
    pub primaryDirectory: String,
    pub deviceId: String,
    pub lanPort: u16,
}

fn nowMillis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parseMobileLinkFromMap(root: &Map<String, Value>) -> (MobileLinkConfig, bool, bool) {
    let Some(raw) = root.get("mobileLink") else {
        return (MobileLinkConfig::default(), false, false);
    };
    let Some(obj) = raw.as_object() else {
        return (MobileLinkConfig::default(), true, false);
    };
    let enabled = obj
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let port = obj
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p >= 1)
        .unwrap_or(defaultDirectPort);
    let publicUrl = obj
        .get("publicUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let directories: Vec<String> = obj
        .get("directories")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let mut pruned = false;
    // 按插入顺序去重且后者覆盖前者，与 JS Map 行为一致。
    let mut order: Vec<String> = Vec::new();
    let mut deduped = std::collections::HashMap::<String, MobileLinkPairedDevice>::new();
    if let Some(rawDevices) = obj.get("devices").and_then(Value::as_array) {
        for item in rawDevices {
            let Some(dev) = item.as_object() else {
                pruned = true;
                continue;
            };
            let uidBound = dev.get("uidBound").and_then(Value::as_bool) == Some(true);
            let id = dev.get("id").and_then(Value::as_str).unwrap_or("");
            let tokenHash = dev.get("tokenHash").and_then(Value::as_str);
            if !uidBound || !isValidDeviceUuid(id) || tokenHash.is_none() {
                pruned = true;
                continue;
            }
            let normalizedId = id.trim().to_ascii_lowercase();
            if deduped.contains_key(&normalizedId) {
                pruned = true;
            } else {
                order.push(normalizedId.clone());
            }
            let name = dev
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(100).collect::<String>())
                .unwrap_or_else(|| "Coda Bot".to_owned());
            let appVersion = dev
                .get("appVersion")
                .and_then(Value::as_str)
                .filter(|v| isValidAppVersion(v))
                .map(str::to_owned);
            deduped.insert(
                normalizedId.clone(),
                MobileLinkPairedDevice {
                    id: normalizedId,
                    name,
                    tokenHash: tokenHash.unwrap().to_owned(),
                    uidBound: true,
                    appVersion,
                },
            );
        }
    }
    let devices = order
        .into_iter()
        .filter_map(|id| deduped.remove(&id))
        .collect();
    (
        MobileLinkConfig {
            enabled,
            port,
            publicUrl,
            directories,
            devices,
        },
        true,
        pruned,
    )
}

fn mobileLinkToValue(config: &MobileLinkConfig) -> Value {
    let devices: Vec<Value> = config
        .devices
        .iter()
        .map(|d| {
            let mut m = Map::new();
            m.insert("id".into(), Value::String(d.id.clone()));
            m.insert("name".into(), Value::String(d.name.clone()));
            m.insert("tokenHash".into(), Value::String(d.tokenHash.clone()));
            m.insert("uidBound".into(), Value::Bool(true));
            if let Some(ref v) = d.appVersion {
                m.insert("appVersion".into(), Value::String(v.clone()));
            }
            Value::Object(m)
        })
        .collect();
    json!({
        "enabled": config.enabled,
        "port": config.port,
        "publicUrl": config.publicUrl,
        "directories": config.directories,
        "devices": devices,
    })
}

/// 读取并清理旧设备记录；返回 `(config, initialized)`。
pub(crate) fn loadMobileLinkConfig(
    settings: &SettingsStore,
) -> Result<(MobileLinkConfig, bool), StoreError> {
    let root = settings.read()?;
    let (config, initialized, pruned) = parseMobileLinkFromMap(&root);
    if pruned && initialized {
        let updated = settings.updateIf(|map| {
            let (latest, exists, needsPrune) = parseMobileLinkFromMap(map);
            if needsPrune && exists {
                map.insert("mobileLink".into(), mobileLinkToValue(&latest));
                Ok(((latest, exists), true))
            } else {
                Ok(((latest, exists), false))
            }
        })?;
        return Ok(updated);
    }
    Ok((config, initialized))
}

/// 在写队列内修改 `mobileLink` 配置并原子落盘。
pub(crate) fn updateMobileLinkConfig<T>(
    settings: &SettingsStore,
    mutate: impl FnOnce(&mut MobileLinkConfig) -> Result<(T, bool), StoreError>,
) -> Result<T, StoreError> {
    settings.updateIf(|map| {
        let (mut config, _, _) = parseMobileLinkFromMap(map);
        let (out, shouldWrite) = mutate(&mut config)?;
        if shouldWrite {
            map.insert("mobileLink".into(), mobileLinkToValue(&config));
        }
        Ok((out, shouldWrite))
    })
}

fn parseCloudRelayFromMap(root: &Map<String, Value>, uniqueDeviceId: &str) -> (CloudRelayConfig, bool) {
    let saved = root.get("cloudRelay").and_then(Value::as_object);
    let primaryDirectory = saved
        .and_then(|o| o.get("primaryDirectory"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let primaryWorkspace = match saved.and_then(|o| o.get("primaryWorkspace")) {
        Some(Value::Bool(v)) => *v,
        _ => !primaryDirectory.is_empty(),
    };
    let userDisabledRelay = if primaryWorkspace {
        false
    } else {
        saved
            .and_then(|o| o.get("userDisabledRelay"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let autoStart = primaryWorkspace || !userDisabledRelay;
    let lanPort = saved
        .and_then(|o| o.get("lanPort"))
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p >= 1)
        .unwrap_or(defaultRelayLanPort);
    let savedDeviceId = saved.and_then(|o| o.get("deviceId")).and_then(Value::as_str);
    let needsSave = savedDeviceId != Some(uniqueDeviceId);
    (
        CloudRelayConfig {
            autoStart,
            userDisabledRelay,
            primaryWorkspace,
            primaryDirectory,
            deviceId: uniqueDeviceId.to_owned(),
            lanPort,
        },
        needsSave,
    )
}

fn cloudRelayToValue(config: &CloudRelayConfig) -> Value {
    json!({
        "autoStart": config.autoStart,
        "userDisabledRelay": config.userDisabledRelay,
        "primaryWorkspace": config.primaryWorkspace,
        "primaryDirectory": config.primaryDirectory,
        "deviceId": config.deviceId,
        "lanPort": config.lanPort,
    })
}

pub(crate) fn loadCloudRelayConfig(
    settings: &SettingsStore,
    uniqueDeviceId: &str,
) -> Result<CloudRelayConfig, StoreError> {
    let root = settings.read()?;
    let (config, needsSave) = parseCloudRelayFromMap(&root, uniqueDeviceId);
    if needsSave {
        return settings.updateIf(|map| {
            let (latest, dirty) = parseCloudRelayFromMap(map, uniqueDeviceId);
            if dirty {
                map.insert("cloudRelay".into(), cloudRelayToValue(&latest));
            }
            Ok((latest, dirty))
        });
    }
    Ok(config)
}

pub(crate) fn saveCloudRelayConfig(
    settings: &SettingsStore,
    uniqueDeviceId: &str,
    mutate: impl FnOnce(&mut CloudRelayConfig) -> Result<Option<String>, StoreError>,
) -> Result<CloudRelayConfig, StoreError> {
    settings.update(|map| {
        let (mut config, _) = parseCloudRelayFromMap(map, uniqueDeviceId);
        let maybeKnownDir = mutate(&mut config)?;
        map.insert("cloudRelay".into(), cloudRelayToValue(&config));
        if let Some(dir) = maybeKnownDir
            && !dir.is_empty()
        {
            ensureKnownProject(map, &dir);
        }
        Ok(config)
    })
}

fn ensureKnownProject(root: &mut Map<String, Value>, directory: &str) {
    let existing = root
        .get("knownProjects")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if existing
        .iter()
        .any(|item| item.get("directory").and_then(Value::as_str) == Some(directory))
    {
        return;
    }
    let name = Path::new(directory)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("主工作区");
    let mut next = Vec::with_capacity(existing.len() + 1);
    next.push(json!({
        "directory": directory,
        "name": name,
        "lastOpenedAt": nowMillis(),
    }));
    next.extend(existing);
    root.insert("knownProjects".into(), Value::Array(next));
}
