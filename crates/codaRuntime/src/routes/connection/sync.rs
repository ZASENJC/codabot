//! 同账号设备列表聚合（`/api/connection/devices`）与主工作区自动同步（`/api/connection/syncPrimary`）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    runtime::{ConnectFail, RemoteClient, SyncingResetGuard, nowMillis},
    store::{DirectRemoteConnection, RemoteConnection},
};
use crate::routes::mobileLink::{
    identity::{hostName, nodePlatform},
    store::loadCloudRelayConfig,
};
use axum::http::StatusCode;
use coda_core::desktopAccount::RelayDevicesResult;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

impl RemoteClient {
    pub(crate) async fn devicesPayload(&self) -> Value {
        self.publishClientPresence();
        let settings = self.settings.clone();
        let devId = self.localDeviceId.clone();
        let relayCfg = tokio::task::spawn_blocking(move || loadCloudRelayConfig(&settings, &devId))
            .await
            .ok()
            .and_then(Result::ok);
        let localPrimary = relayCfg.as_ref().is_some_and(|c| c.primaryWorkspace);
        let localPrimaryDirectory = relayCfg
            .as_ref()
            .map(|c| c.primaryDirectory.clone())
            .unwrap_or_default();
        let relayStatus = match &self.mobileLink {
            Some(link) => link.cloudRelayStatus().await.ok(),
            None => None,
        };
        let deviceName = relayStatus
            .as_ref()
            .and_then(|v| v.get("deviceName"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(hostName);
        let lanAddresses = relayStatus
            .as_ref()
            .and_then(|v| v.get("lanAddresses"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let relayConnected = relayStatus
            .as_ref()
            .and_then(|v| v.get("connected"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let relayEnabled = relayStatus
            .as_ref()
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let pairedConnection = self
            .state
            .lock()
            .savedDirect
            .as_ref()
            .map_or(Value::Null, DirectRemoteConnection::pairedSummary);

        let listedResult = match &self.account {
            Some(account) => {
                account
                    .listRelayDevices(Some(self.localDeviceId.as_str()), None)
                    .await
            }
            None => Ok(RelayDevicesResult {
                account: None,
                signedIn: false,
                tenant: None,
                user: None,
                selfDevice: None,
                devices: Vec::new(),
                clients: Vec::new(),
            }),
        };

        let mut listed = match listedResult {
            Ok(res) => res,
            Err(err) => {
                let current = match &self.account {
                    Some(account) => account.currentAccount().await.ok(),
                    None => None,
                };
                let mut payload = json!({
                    "signedIn": current.as_ref().is_some_and(|c| c.signedIn),
                    "tenant": current.as_ref().and_then(|c| c.tenant.map(|t| t.asStr())),
                    "localDeviceId": self.localDeviceId,
                    "localPrimary": localPrimary,
                    "localPrimaryDirectory": localPrimaryDirectory,
                    "pairedConnection": pairedConnection,
                    "devices": [],
                    "clients": [],
                    "error": if err.status() >= 500 {
                        "服务暂时不可用，请稍后再试"
                    } else {
                        err.message()
                    },
                });
                if let Some(u) = current
                    .and_then(|c| c.user)
                    .and_then(|u| serde_json::to_value(u).ok())
                {
                    payload["user"] = u;
                }
                return payload;
            }
        };

        if listed.signedIn && !listed.devices.is_empty() {
            self.enrichDevicesWithLanProbe(&mut listed).await;
        }

        let mut clientMap: HashMap<String, Value> = HashMap::new();
        for client in &listed.clients {
            if client.id != self.localDeviceId
                && let Ok(val) = serde_json::to_value(client)
            {
                clientMap.insert(client.id.clone(), val);
            }
        }
        if let Some(lanClients) = relayStatus
            .as_ref()
            .and_then(|v| v.get("clients"))
            .and_then(Value::as_array)
        {
            for item in lanClients {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if id == self.localDeviceId {
                    continue;
                }
                let channel = item
                    .get("channel")
                    .and_then(Value::as_str)
                    .unwrap_or("relay");
                clientMap.insert(
                    id.to_owned(),
                    json!({
                        "id": id,
                        "clientId": id,
                        "name": item.get("name").and_then(Value::as_str).unwrap_or(""),
                        "platform": item.get("platform").and_then(Value::as_str).unwrap_or(""),
                        "appVersion": item.get("appVersion").and_then(Value::as_str).unwrap_or(""),
                        "online": true,
                        "connectedDeviceId": self.localDeviceId,
                        "connectedDeviceName": deviceName,
                        "transport": if channel == "lan" { "lan" } else { "relay" },
                        "lastSeenAt": item.get("lastSeenAt").and_then(Value::as_u64).unwrap_or_else(nowMillis),
                    }),
                );
            }
        }

        let now = nowMillis();
        let mut selfDevice = listed
            .selfDevice
            .as_ref()
            .and_then(|d| serde_json::to_value(d).ok())
            .unwrap_or_else(|| {
                json!({
                    "deviceId": self.localDeviceId,
                    "name": deviceName,
                    "platform": nodePlatform(),
                    "appVersion": self.appVersion.clone().unwrap_or_default(),
                    "online": relayConnected || !lanAddresses.is_empty(),
                    "enabled": relayEnabled || localPrimary,
                    "primary": localPrimary,
                    "primaryDirectory": localPrimaryDirectory,
                    "lanAddresses": lanAddresses,
                    "connectedAt": now,
                    "lastSeenAt": now,
                })
            });
        if let Some(obj) = selfDevice.as_object_mut() {
            if !lanAddresses.is_empty() {
                obj.insert("lanAddresses".into(), Value::Array(lanAddresses));
                obj.insert("online".into(), Value::Bool(true));
            }
            if localPrimary {
                obj.insert("primary".into(), Value::Bool(true));
            }
            if !localPrimaryDirectory.is_empty() {
                obj.insert("primaryDirectory".into(), json!(localPrimaryDirectory));
            }
            if relayConnected {
                obj.insert("online".into(), Value::Bool(true));
            }
            if relayEnabled || localPrimary {
                obj.insert("enabled".into(), Value::Bool(true));
            }
        }

        let mut clients: Vec<Value> = clientMap.into_values().collect();
        clients.sort_by(|a, b| {
            let oa = a.get("online").and_then(Value::as_bool).unwrap_or(false);
            let ob = b.get("online").and_then(Value::as_bool).unwrap_or(false);
            ob.cmp(&oa).then_with(|| {
                let ta = a.get("lastSeenAt").and_then(Value::as_u64).unwrap_or(0);
                let tb = b.get("lastSeenAt").and_then(Value::as_u64).unwrap_or(0);
                tb.cmp(&ta)
            })
        });

        let devices = serde_json::to_value(&listed.devices).unwrap_or_else(|_| json!([]));
        let mut payload = json!({
            "signedIn": listed.signedIn,
            "tenant": listed.tenant.map(|t| t.asStr()),
            "selfDevice": selfDevice,
            "localDeviceId": self.localDeviceId,
            "localPrimary": localPrimary,
            "localPrimaryDirectory": localPrimaryDirectory,
            "pairedConnection": pairedConnection,
            "devices": devices,
            "clients": clients,
        });
        if let Some(u) = listed
            .user
            .as_ref()
            .and_then(|u| serde_json::to_value(u).ok())
        {
            payload["user"] = u;
        }
        payload
    }

    pub(crate) async fn syncPrimary(
        self: &Arc<Self>,
        force: bool,
        forceRelay: bool,
    ) -> Result<Value, ConnectFail> {
        let settings = self.settings.clone();
        let devId = self.localDeviceId.clone();
        let localPrimary = tokio::task::spawn_blocking(move || {
            loadCloudRelayConfig(&settings, &devId)
                .map(|c| c.primaryWorkspace)
                .unwrap_or(false)
        })
        .await
        .unwrap_or(false);
        if localPrimary {
            return Ok(json!({ "synced": false, "reason": "selfPrimary" }));
        }

        let (myGen, wasManualDisconnect) = {
            let mut st = self.state.lock();
            if st.changing || st.committing {
                return Err(ConnectFail::conflict("正在切换连接，请稍候"));
            }
            if !force && st.manualDisconnect {
                return Ok(json!({ "synced": false, "reason": "manualDisconnect" }));
            }
            if st.syncingPrimary {
                return Ok(json!({ "synced": false, "reason": "syncing" }));
            }
            if self.busyCheck.as_ref().is_some_and(|check| check()) {
                return Ok(json!({ "synced": false, "reason": "busy" }));
            }
            st.syncingPrimary = true;
            (st.changeGeneration, st.manualDisconnect)
        };
        let _syncGuard = SyncingResetGuard { client: self };

        let isSuperseded = || {
            let st = self.state.lock();
            st.changeGeneration != myGen || (!force && st.manualDisconnect)
        };

        let preloadedListed = if wasManualDisconnect {
            match &self.account {
                Some(account) => Some(
                    account
                        .listRelayDevices(Some(self.localDeviceId.as_str()), None)
                        .await
                        .map_err(|err| {
                            ConnectFail::new(
                                StatusCode::from_u16(err.status())
                                    .unwrap_or(StatusCode::BAD_GATEWAY),
                                if err.status() >= 500 {
                                    "服务暂时不可用，请稍后再试"
                                } else {
                                    err.message()
                                },
                            )
                        })?,
                ),
                None => None,
            }
        } else {
            None
        };
        if isSuperseded() {
            return Ok(json!({ "synced": false, "reason": "superseded" }));
        }
        if wasManualDisconnect && !preloadedListed.as_ref().is_some_and(|l| l.signedIn) {
            return Ok(json!({ "synced": false, "reason": "unsigned" }));
        }

        let activeDirect = match &self.state.lock().active {
            Some(RemoteConnection::Direct(d)) => Some(d.clone()),
            _ => None,
        };
        if !forceRelay && let Some(direct) = activeDirect {
            let directOk = self.probeDirect(&direct).await;
            if isSuperseded() {
                return Ok(json!({ "synced": false, "reason": "superseded" }));
            }
            if directOk {
                let mut st = self.state.lock();
                st.online = Some(true);
                st.lastSuccess = nowMillis();
                return Ok(json!({
                    "synced": false,
                    "alreadyConnected": true,
                    "reason": "preferDirect",
                    "name": direct.name,
                    "url": direct.url,
                }));
            }
        }

        let savedDirectCandidate = {
            let st = self.state.lock();
            if st.active.is_none() {
                st.savedDirect.clone()
            } else {
                None
            }
        };
        if !forceRelay && let Some(savedDirect) = savedDirectCandidate {
            let directOk = self.probeDirect(&savedDirect).await;
            if isSuperseded() {
                return Ok(json!({ "synced": false, "reason": "superseded" }));
            }
            if directOk {
                if self.busyCheck.as_ref().is_some_and(|check| check()) {
                    return Ok(json!({ "synced": false, "reason": "busy" }));
                }
                let committed = self
                    .saveConnection(
                        Some(RemoteConnection::Direct(savedDirect.clone())),
                        false,
                        myGen,
                    )
                    .await?;
                if !committed {
                    return Ok(json!({ "synced": false, "reason": "superseded" }));
                }
                let me = Arc::clone(self);
                tokio::spawn(async move {
                    me.refreshConnection().await;
                });
                return Ok(json!({
                    "synced": true,
                    "mode": "remote",
                    "url": savedDirect.url,
                    "name": savedDirect.name,
                    "restart": self.restartValue(),
                }));
            }
        }

        let mut listed = match preloadedListed {
            Some(l) => l,
            None => match &self.account {
                Some(account) => account
                    .listRelayDevices(Some(self.localDeviceId.as_str()), None)
                    .await
                    .map_err(|err| {
                        ConnectFail::new(
                            StatusCode::from_u16(err.status()).unwrap_or(StatusCode::BAD_GATEWAY),
                            if err.status() >= 500 {
                                "服务暂时不可用，请稍后再试"
                            } else {
                                err.message()
                            },
                        )
                    })?,
                None => return Ok(json!({ "synced": false, "reason": "unsigned" })),
            },
        };
        if isSuperseded() {
            return Ok(json!({ "synced": false, "reason": "superseded" }));
        }
        if !listed.signedIn {
            return Ok(json!({ "synced": false, "reason": "unsigned" }));
        }
        if !listed.devices.is_empty() {
            self.enrichDevicesWithLanProbe(&mut listed).await;
        }
        if isSuperseded() {
            return Ok(json!({ "synced": false, "reason": "superseded" }));
        }

        let onlineCount = listed.devices.iter().filter(|d| d.online).count();
        let primaryDevice = listed
            .devices
            .iter()
            .find(|d| d.primary && d.online)
            .or_else(|| {
                listed
                    .devices
                    .iter()
                    .find(|d| !d.primaryDirectory.is_empty() && d.online)
            })
            .or_else(|| {
                if onlineCount == 1 {
                    listed.devices.iter().find(|d| d.online)
                } else {
                    None
                }
            })
            .cloned();

        let Some(primaryDevice) = primaryDevice else {
            return Ok(json!({ "synced": false, "reason": "noPrimary" }));
        };
        let alreadyOnPrimary = matches!(
            &self.state.lock().active,
            Some(RemoteConnection::Relay(r)) if r.deviceId == primaryDevice.deviceId
        );
        if alreadyOnPrimary {
            return Ok(json!({
                "synced": false,
                "alreadyConnected": true,
                "deviceId": primaryDevice.deviceId,
                "name": primaryDevice.name,
                "primaryDirectory": primaryDevice.primaryDirectory,
            }));
        }

        if self.busyCheck.as_ref().is_some_and(|check| check()) {
            return Ok(json!({ "synced": false, "reason": "busy" }));
        }
        let Some(mut connected) = self
            .connectToRelayDevice(&primaryDevice.deviceId, myGen)
            .await?
        else {
            return Ok(json!({ "synced": false, "reason": "superseded" }));
        };
        if let Some(obj) = connected.as_object_mut() {
            obj.insert("synced".into(), Value::Bool(true));
        }
        Ok(connected)
    }
}
