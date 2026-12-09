//! 同账号接力（SSO 中继 `workerOrigin`、局域网 HTTPS 探测、信任证书持久化与心跳刷新）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    runtime::{
        ClientMeta, ConnectFail, LanProbeHit, RemoteClient, lanProbeCooldownMs, nowMillis,
        onlineWindowMs,
    },
    store::{
        RelayRemoteConnection, RemoteConnection, buildLanCandidates, connectionFile,
        filterHttpsLanAddresses, filterHttpsLanAddressesFromJson, isHttpsLanAddress,
        normalizeLanCertificatePem, readAppVersion, relayServerUrl, writeJsonAtomic,
    },
};
use crate::routes::mobileLink::{
    identity::isValidDeviceUuid,
    pairing::isValidAppVersion,
};
use axum::http::{HeaderMap, StatusCode};
use coda_core::desktopAccount::{
    DesktopAccountAuthority, DesktopAccountSnapshot, RelayDeviceItem, RelayDevicesResult,
    sameAccountSnapshot,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Semaphore, task::JoinSet};
use tokio_util::sync::CancellationToken;

const lanProbeTimeout: Duration = Duration::from_millis(1200);
static lanProbeSlots: Semaphore = Semaphore::const_new(16);

async fn probeLanWithAccount(
    account: Arc<DesktopAccountAuthority>,
    clientMeta: &ClientMeta,
    deviceId: &str,
    candidates: &[String],
    lanCertificate: &str,
    expectedSnapshot: &DesktopAccountSnapshot,
    cancel: Option<&CancellationToken>,
) -> Option<LanProbeHit> {
    let validCert = normalizeLanCertificatePem(lanCertificate, deviceId)?;
    let httpsCandidates = filterHttpsLanAddresses(candidates);
    if httpsCandidates.is_empty() {
        return None;
    }
    let mut clientHeaders = HeaderMap::new();
    clientMeta.appendRelayHeaders(&mut clientHeaders);

    let mut set = JoinSet::new();
    for candidate in httpsCandidates {
        let acc = account.clone();
        let devId = deviceId.to_owned();
        let cert = validCert.clone();
        let snap = expectedSnapshot.clone();
        let headers = clientHeaders.clone();
        set.spawn(async move {
            let Ok(_permit) = lanProbeSlots.acquire().await else {
                return None;
            };
            let body = acc
                .probeRelayLan(&candidate, &devId, &cert, &snap, &headers, lanProbeTimeout)
                .await
                .ok()?;
            if body.get("code").and_then(Value::as_u64) != Some(200) {
                return None;
            }
            let data = body.get("data")?;
            if data.get("deviceId").and_then(Value::as_str) != Some(devId.as_str()) {
                return None;
            }
            Some(LanProbeHit {
                url: candidate,
                name: data.get("name").and_then(Value::as_str).map(str::to_owned),
                appVersion: readAppVersion(data.get("appVersion")),
                primary: data.get("primary").and_then(Value::as_bool),
                primaryDirectory: data
                    .get("primaryDirectory")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                lanAddresses: filterHttpsLanAddressesFromJson(data.get("lanAddresses")),
            })
        });
    }

    loop {
        let next = match cancel {
            Some(tok) => tokio::select! {
                biased;
                _ = tok.cancelled() => {
                    set.abort_all();
                    return None;
                }
                res = set.join_next() => res,
            },
            None => set.join_next().await,
        };
        match next {
            Some(Ok(Some(hit))) => {
                set.abort_all();
                return Some(hit);
            }
            Some(_) => continue,
            None => return None,
        }
    }
}

impl RemoteClient {
    pub(super) async fn readCurrentAccountSnapshot(
        &self,
    ) -> Result<DesktopAccountSnapshot, ConnectFail> {
        let Some(ref account) = self.account else {
            return Err(ConnectFail::new(StatusCode::UNAUTHORIZED, "尚未登录账号"));
        };
        let view = account.currentAccount().await.map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                if err.status() >= 500 {
                    "服务暂时不可用，请稍后再试"
                } else {
                    err.message()
                },
            )
        })?;
        if !view.signedIn {
            return Err(ConnectFail::new(StatusCode::UNAUTHORIZED, "尚未登录账号"));
        }
        view.snapshot
            .ok_or_else(|| ConnectFail::new(StatusCode::UNAUTHORIZED, "尚未登录账号"))
    }

    pub(crate) async fn probeRelayLanCandidates(
        &self,
        deviceId: &str,
        candidates: &[String],
        lanCertificate: &str,
        expectedSnapshot: &DesktopAccountSnapshot,
        cancel: Option<&CancellationToken>,
    ) -> Option<LanProbeHit> {
        let account = self.account.clone()?;
        let meta = self.clientMeta();
        probeLanWithAccount(
            account,
            &meta,
            deviceId,
            candidates,
            lanCertificate,
            expectedSnapshot,
            cancel,
        )
        .await
    }

    pub(crate) async fn runActiveLanProbe(
        &self,
        candidates: &[String],
        lanCertificate: &str,
        expectedSnapshot: &DesktopAccountSnapshot,
        force: bool,
        cancel: Option<&CancellationToken>,
    ) -> Option<LanProbeHit> {
        let _probeGuard = self.activeLanProbeLock.lock().await;
        let deviceId = {
            let st = self.state.lock();
            if !force
                && st.lastLanProbeFailedAt > 0
                && nowMillis().saturating_sub(st.lastLanProbeFailedAt) < lanProbeCooldownMs
            {
                return None;
            }
            match &st.active {
                Some(RemoteConnection::Relay(r)) => r.deviceId.clone(),
                _ => return None,
            }
        };
        let hit = self
            .probeRelayLanCandidates(&deviceId, candidates, lanCertificate, expectedSnapshot, cancel)
            .await;
        let mut guard = self.state.lock();
        let st = &mut *guard;
        if let Some(RemoteConnection::Relay(ref mut r)) = st.active
            && r.deviceId == deviceId
        {
            if let Some(ref found) = hit {
                st.lastLanProbeFailedAt = 0;
                st.activeLanUrl = Some(found.url.clone());
                st.online = Some(true);
                st.lastSuccess = nowMillis();
                if let Some(ref v) = found.appVersion {
                    st.remoteAppVersion = Some(v.clone());
                }
                if let Some(p) = found.primary {
                    r.primary = p;
                }
                if !found.primaryDirectory.is_empty() {
                    r.primaryDirectory = found.primaryDirectory.clone();
                }
                if !found.lanAddresses.is_empty() {
                    r.lanAddresses = found.lanAddresses.clone();
                }
            } else {
                st.lastLanProbeFailedAt = nowMillis();
            }
        }
        hit
    }

    async fn persistRelayTrustIfChanged(
        &self,
        deviceId: &str,
        owner: &DesktopAccountSnapshot,
        certificatePem: &str,
        nextLanAddresses: &[String],
    ) {
        let Some(validCert) = normalizeLanCertificatePem(certificatePem, deviceId) else {
            return;
        };
        let Some(ref account) = self.account else {
            return;
        };
        if account.assertAccountSnapshot(owner).await.is_err() {
            return;
        }
        let (changed, expectedGen, diskValue) = {
            let mut guard = self.state.lock();
            let st = &mut *guard;
            let Some(RemoteConnection::Relay(ref mut r)) = st.active else {
                return;
            };
            if r.deviceId != deviceId {
                return;
            }
            let changed = r.issuer.as_deref() != Some(owner.issuer.as_str())
                || r.userId.as_deref() != Some(owner.userId.as_str())
                || r.tenant != Some(owner.tenant)
                || r.lanCertificate.as_deref() != Some(validCert.as_str());
            r.issuer = Some(owner.issuer.clone());
            r.userId = Some(owner.userId.clone());
            r.tenant = Some(owner.tenant);
            r.lanCertificate = Some(validCert);
            if !nextLanAddresses.is_empty() {
                r.lanAddresses = filterHttpsLanAddresses(nextLanAddresses);
            }
            (changed, st.changeGeneration, r.toDiskValue())
        };
        if !changed {
            return;
        }
        let _commitGuard = self.commitLock.lock().await;
        {
            let st = self.state.lock();
            let matchesActive = matches!(
                &st.active,
                Some(RemoteConnection::Relay(r)) if r.deviceId == deviceId
            );
            if st.changeGeneration != expectedGen || !matchesActive || st.changing || st.committing {
                return;
            }
        }
        let dataDir = self.dataDir.clone();
        if let Ok(Ok(nextText)) =
            tokio::task::spawn_blocking(move || writeJsonAtomic(&dataDir, connectionFile, &diskValue))
                .await
        {
            self.state.lock().savedText = Some(nextText);
        }
    }

    pub(super) async fn enrichDevicesWithLanProbe(&self, listed: &mut RelayDevicesResult) {
        let Some(account) = self.account.clone() else {
            return;
        };
        let Some(listedSnap) = listed.account.clone() else {
            return;
        };
        let Ok(currentSnap) = self.readCurrentAccountSnapshot().await else {
            return;
        };
        if !sameAccountSnapshot(&listedSnap, &currentSnap)
            || account.assertAccountSnapshot(&listedSnap).await.is_err()
        {
            return;
        }

        let devices = std::mem::take(&mut listed.devices);
        let mut tasks = Vec::with_capacity(devices.len());
        for mut device in devices {
            let validCert = device
                .lanCertificate
                .as_deref()
                .and_then(|c| normalizeLanCertificatePem(c, &device.deviceId));
            let Some(certPem) = validCert else {
                device.lanAddresses.clear();
                let mut st = self.state.lock();
                if matches!(&st.active, Some(RemoteConnection::Relay(r)) if r.deviceId == device.deviceId)
                {
                    st.activeLanUrl = None;
                }
                tasks.push(tokio::spawn(async move { device }));
                continue;
            };
            let isActive = matches!(
                &self.state.lock().active,
                Some(RemoteConnection::Relay(r)) if r.deviceId == device.deviceId
            );
            if isActive {
                self.persistRelayTrustIfChanged(
                    &device.deviceId,
                    &currentSnap,
                    &certPem,
                    &device.lanAddresses,
                )
                .await;
                let (knownLan, activeAddrs, inCooldown) = {
                    let st = self.state.lock();
                    let activeAddrs = match &st.active {
                        Some(RemoteConnection::Relay(r)) if r.deviceId == device.deviceId => {
                            r.lanAddresses.clone()
                        }
                        _ => Vec::new(),
                    };
                    let cooldown = st.lastLanProbeFailedAt > 0
                        && nowMillis().saturating_sub(st.lastLanProbeFailedAt) < lanProbeCooldownMs;
                    (st.activeLanUrl.clone(), activeAddrs, cooldown)
                };
                if let Some(lanUrl) = knownLan
                    && isHttpsLanAddress(&lanUrl)
                {
                    device.online = true;
                    device.enabled = true;
                    let mut merged =
                        Vec::with_capacity(1 + activeAddrs.len() + device.lanAddresses.len());
                    merged.push(lanUrl);
                    merged.extend(activeAddrs);
                    merged.extend(device.lanAddresses);
                    device.lanAddresses = filterHttpsLanAddresses(&merged);
                    device.lastSeenAt = nowMillis();
                    tasks.push(tokio::spawn(async move { device }));
                    continue;
                }
                if inCooldown {
                    tasks.push(tokio::spawn(async move { device }));
                    continue;
                }
            }
            let candidates = buildLanCandidates(Some(&device.name), &device.lanAddresses, None, false);
            if candidates.is_empty() {
                tasks.push(tokio::spawn(async move { device }));
                continue;
            }
            let acc = account.clone();
            let snap = currentSnap.clone();
            let meta = self.clientMeta();
            tasks.push(tokio::spawn(async move {
                if let Some(found) = probeLanWithAccount(
                    acc,
                    &meta,
                    &device.deviceId,
                    &candidates,
                    &certPem,
                    &snap,
                    None,
                )
                .await
                {
                    device.online = true;
                    device.enabled = true;
                    if let Some(ref v) = found.appVersion {
                        device.appVersion = v.clone();
                    }
                    if let Some(p) = found.primary {
                        device.primary = p;
                    }
                    if !found.primaryDirectory.is_empty() {
                        device.primaryDirectory = found.primaryDirectory;
                    }
                    let mut merged = Vec::with_capacity(
                        1 + found.lanAddresses.len() + device.lanAddresses.len(),
                    );
                    merged.push(found.url);
                    merged.extend(found.lanAddresses);
                    merged.extend(device.lanAddresses);
                    device.lanAddresses = filterHttpsLanAddresses(&merged);
                    device.lastSeenAt = nowMillis();
                }
                device
            }));
        }

        let mut enriched = Vec::with_capacity(tasks.len());
        for task in tasks {
            if let Ok(dev) = task.await {
                if let Some(firstLan) = dev.lanAddresses.first()
                    && dev.online
                {
                    let mut guard = self.state.lock();
                    let st = &mut *guard;
                    if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                        && r.deviceId == dev.deviceId
                        && st.activeLanUrl.is_none()
                        && isHttpsLanAddress(firstLan)
                    {
                        st.activeLanUrl = Some(firstLan.clone());
                        st.online = Some(true);
                        st.lastSuccess = nowMillis();
                        if !dev.appVersion.is_empty() {
                            st.remoteAppVersion = Some(dev.appVersion.clone());
                        }
                        r.primary = dev.primary;
                        if !dev.primaryDirectory.is_empty() {
                            r.primaryDirectory = dev.primaryDirectory.clone();
                        }
                        r.lanAddresses = dev.lanAddresses.clone();
                    }
                }
                enriched.push(dev);
            }
        }
        listed.devices = enriched;
    }

    pub(super) async fn refreshRelayConnection(
        &self,
        mut target: RelayRemoteConnection,
        cancel: &CancellationToken,
    ) {
        let Some(account) = self.account.clone() else {
            return;
        };
        let credsRes = tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            res = self.readCurrentAccountSnapshot() => res,
        };
        let Ok(creds) = credsRes else {
            let mut st = self.state.lock();
            if matches!(&st.active, Some(RemoteConnection::Relay(r)) if r.deviceId == target.deviceId)
            {
                st.activeLanUrl = None;
                if nowMillis().saturating_sub(st.lastSuccess) > onlineWindowMs {
                    st.online = Some(false);
                }
            }
            return;
        };
        let relayOriginRes = tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            res = account.relayOrigin() => res,
        };
        if let Ok(relayUrl) = relayOriginRes
            && let Ok(validRelay) = relayServerUrl(&relayUrl)
            && validRelay != target.url
        {
            target.url = validRelay.clone();
            let mut st = self.state.lock();
            if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                && r.deviceId == target.deviceId
            {
                r.url = validRelay;
            }
        }

        let mut trustedCert = target.trustedLanCertificate(&creds);
        if trustedCert.is_none() {
            let mut st = self.state.lock();
            if matches!(&st.active, Some(RemoteConnection::Relay(r)) if r.deviceId == target.deviceId)
            {
                st.activeLanUrl = None;
            }
        }
        let preferredLan = self.state.lock().activeLanUrl.clone();
        let initialCandidates = if trustedCert.is_some() {
            buildLanCandidates(
                Some(&target.name),
                &target.lanAddresses,
                preferredLan.as_deref(),
                false,
            )
        } else {
            Vec::new()
        };
        let mut lanHit = if let Some(ref cert) = trustedCert
            && !initialCandidates.is_empty()
        {
            self.runActiveLanProbe(&initialCandidates, cert, &creds, true, Some(cancel))
                .await
        } else {
            None
        };
        if cancel.is_cancelled() {
            return;
        }

        let listed = tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            res = account.listRelayDevices(None, None) => res.ok(),
        };
        let sameAccountListed = listed.as_ref().is_some_and(|l| {
            l.signedIn
                && l.account
                    .as_ref()
                    .is_some_and(|a| sameAccountSnapshot(a, &creds))
        });
        let device: Option<&RelayDeviceItem> = if sameAccountListed {
            listed
                .as_ref()
                .and_then(|l| l.devices.iter().find(|d| d.deviceId == target.deviceId))
        } else {
            None
        };

        if let Some(dev) = device {
            if let Some(cloudCert) = dev
                .lanCertificate
                .as_deref()
                .and_then(|c| normalizeLanCertificatePem(c, &target.deviceId))
            {
                let certChanged = trustedCert.as_deref() != Some(cloudCert.as_str());
                trustedCert = Some(cloudCert.clone());
                if certChanged {
                    self.state.lock().lastLanProbeFailedAt = 0;
                }
                self.persistRelayTrustIfChanged(
                    &target.deviceId,
                    &creds,
                    &cloudCert,
                    &dev.lanAddresses,
                )
                .await;
                if cancel.is_cancelled() {
                    return;
                }
            } else if !dev.lanAddresses.is_empty() && trustedCert.is_some() {
                let filtered = filterHttpsLanAddresses(&dev.lanAddresses);
                let mut st = self.state.lock();
                if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                    && r.deviceId == target.deviceId
                {
                    r.lanAddresses = filtered;
                }
            }

            {
                let mut st = self.state.lock();
                if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                    && r.deviceId == target.deviceId
                {
                    r.primary = if dev.online {
                        dev.primary
                    } else {
                        dev.primary || r.primary
                    };
                    if !dev.primaryDirectory.is_empty() || dev.online {
                        r.primaryDirectory = dev.primaryDirectory.clone();
                    }
                }
            }

            if dev.online && !dev.enabled {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return,
                    _ = account.enableRelayDevice(&target.deviceId, Some(&creds)) => {}
                }
            }

            if lanHit.is_none()
                && let Some(ref cert) = trustedCert
            {
                let extra: Vec<String> =
                    buildLanCandidates(Some(&dev.name), &dev.lanAddresses, None, true)
                        .into_iter()
                        .filter(|addr| !initialCandidates.contains(addr))
                        .collect();
                if !extra.is_empty() {
                    lanHit = self
                        .runActiveLanProbe(&extra, cert, &creds, true, Some(cancel))
                        .await;
                    if cancel.is_cancelled() {
                        return;
                    }
                }
            }
        }

        {
            let mut guard = self.state.lock();
            let st = &mut *guard;
            if let Some(RemoteConnection::Relay(ref mut r)) = st.active
                && r.deviceId == target.deviceId
            {
                if let (Some(hit), Some(_)) = (&lanHit, &trustedCert) {
                    st.activeLanUrl = Some(hit.url.clone());
                    st.online = Some(true);
                    st.lastSuccess = nowMillis();
                    if let Some(ref v) = hit.appVersion {
                        st.remoteAppVersion = Some(v.clone());
                    } else if let Some(dev) = device
                        && isValidAppVersion(&dev.appVersion)
                    {
                        st.remoteAppVersion = Some(dev.appVersion.clone());
                    }
                    if let Some(p) = hit.primary {
                        r.primary = p;
                    }
                    if !hit.primaryDirectory.is_empty() {
                        r.primaryDirectory = hit.primaryDirectory.clone();
                    }
                    if !hit.lanAddresses.is_empty() {
                        r.lanAddresses = hit.lanAddresses.clone();
                    }
                } else {
                    st.activeLanUrl = None;
                    if let Some(dev) = device
                        && dev.online
                    {
                        st.online = Some(true);
                        st.lastSuccess = nowMillis();
                        if isValidAppVersion(&dev.appVersion) {
                            st.remoteAppVersion = Some(dev.appVersion.clone());
                        }
                    } else if listed.is_some()
                        || nowMillis().saturating_sub(st.lastSuccess) > onlineWindowMs
                    {
                        st.online = Some(false);
                    }
                }
            }
        }
        self.publishClientPresence();
    }

    pub(super) async fn connectToRelayDevice(
        self: &Arc<Self>,
        deviceId: &str,
        expectedGeneration: u64,
    ) -> Result<Option<Value>, ConnectFail> {
        let Some(account) = self.account.clone() else {
            return Err(ConnectFail::new(StatusCode::UNAUTHORIZED, "尚未登录账号"));
        };
        let rawOrigin = account.relayOrigin().await.map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                if err.status() >= 500 {
                    "服务暂时不可用，请稍后再试"
                } else {
                    err.message()
                },
            )
        })?;
        let origin = relayServerUrl(&rawOrigin).map_err(ConnectFail::bad)?;
        self.validateTarget(&origin)?;
        let creds = self.readCurrentAccountSnapshot().await?;

        let (enabledRes, listedRes) = tokio::join!(
            account.enableRelayDevice(deviceId, Some(&creds)),
            account.listRelayDevices(None, Some(&creds)),
        );
        account.assertAccountSnapshot(&creds).await.map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::CONFLICT),
                err.message(),
            )
        })?;

        let enabledDevice = enabledRes.ok();
        let listed = listedRes.ok();
        let listedDevice = listed
            .as_ref()
            .filter(|l| {
                l.account
                    .as_ref()
                    .is_some_and(|a| sameAccountSnapshot(a, &creds))
            })
            .and_then(|l| l.devices.iter().find(|d| d.deviceId == deviceId))
            .cloned();
        let baseDevice = listedDevice.as_ref().or(enabledDevice.as_ref());

        let lanCertificate = listedDevice
            .as_ref()
            .and_then(|d| d.lanCertificate.as_deref())
            .or_else(|| enabledDevice.as_ref().and_then(|d| d.lanCertificate.as_deref()))
            .and_then(|pem| normalizeLanCertificatePem(pem, deviceId));

        let mut combinedLan = Vec::new();
        if let Some(ref d) = listedDevice {
            combinedLan.extend(d.lanAddresses.iter().cloned());
        }
        if let Some(ref d) = enabledDevice {
            combinedLan.extend(d.lanAddresses.iter().cloned());
        }

        let lanHit = if let Some(ref cert) = lanCertificate {
            let candidates = buildLanCandidates(
                baseDevice.map(|d| d.name.as_str()),
                &combinedLan,
                None,
                true,
            );
            if !candidates.is_empty() {
                self.probeRelayLanCandidates(deviceId, &candidates, cert, &creds, None)
                    .await
            } else {
                None
            }
        } else {
            None
        };

        if enabledDevice.is_none()
            && lanHit.is_none()
            && !listedDevice.as_ref().is_some_and(|d| d.online)
        {
            return Err(ConnectFail::unavailable(
                "这台电脑当前不在线，请确认电脑上的 Coda Bot 已打开并登录同一账号",
            ));
        }

        let name: String = lanHit
            .as_ref()
            .and_then(|h| h.name.as_deref())
            .or_else(|| baseDevice.map(|d| d.name.as_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("Coda Bot")
            .chars()
            .take(128)
            .collect();
        let resolvedAppVersion = lanHit
            .as_ref()
            .and_then(|h| h.appVersion.clone())
            .or_else(|| {
                baseDevice
                    .map(|d| d.appVersion.as_str())
                    .filter(|v| isValidAppVersion(v))
                    .map(str::to_owned)
            });
        let primary = lanHit
            .as_ref()
            .and_then(|h| h.primary)
            .or_else(|| baseDevice.map(|d| d.primary))
            .unwrap_or(false);
        let primaryDirectory = lanHit
            .as_ref()
            .map(|h| h.primaryDirectory.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| baseDevice.map(|d| d.primaryDirectory.as_str()))
            .unwrap_or("")
            .to_owned();

        let lanAddresses = if lanCertificate.is_some() {
            let mut merged = Vec::new();
            if let Some(ref hit) = lanHit {
                merged.push(hit.url.clone());
                merged.extend(hit.lanAddresses.iter().cloned());
            }
            merged.extend(combinedLan);
            filterHttpsLanAddresses(&merged)
        } else {
            Vec::new()
        };

        account.assertAccountSnapshot(&creds).await.map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::CONFLICT),
                err.message(),
            )
        })?;

        let (issuer, userId, tenant) = if lanCertificate.is_some() {
            (
                Some(creds.issuer.clone()),
                Some(creds.userId.clone()),
                Some(creds.tenant),
            )
        } else {
            (None, None, None)
        };
        let relayConn = RelayRemoteConnection {
            url: origin.clone(),
            deviceId: deviceId.to_owned(),
            issuer,
            userId,
            tenant,
            lanCertificate: lanCertificate.clone(),
            name: name.clone(),
            appVersion: resolvedAppVersion,
            primary,
            primaryDirectory: primaryDirectory.clone(),
            lanAddresses,
        };

        let committed = self
            .saveConnection(
                Some(RemoteConnection::Relay(relayConn)),
                false,
                expectedGeneration,
            )
            .await?;
        if !committed {
            return Ok(None);
        }

        let finalUrl = if let (Some(hit), Some(_)) = (&lanHit, &lanCertificate) {
            let mut st = self.state.lock();
            if matches!(&st.active, Some(RemoteConnection::Relay(r)) if r.deviceId == deviceId) {
                st.activeLanUrl = Some(hit.url.clone());
                st.online = Some(true);
                st.lastSuccess = nowMillis();
            }
            hit.url.clone()
        } else {
            origin
        };
        self.publishClientPresence();
        let me = Arc::clone(self);
        tokio::spawn(async move {
            me.refreshConnection().await;
        });

        Ok(Some(json!({
            "mode": "remote",
            "url": finalUrl,
            "name": name,
            "deviceId": deviceId,
            "primaryDirectory": primaryDirectory,
            "restart": self.restartValue(),
        })))
    }

    pub(crate) async fn connectRelayDevice(
        self: &Arc<Self>,
        rawDeviceId: &str,
    ) -> Result<Value, ConnectFail> {
        if !isValidDeviceUuid(rawDeviceId) {
            return Err(ConnectFail::bad("请选择有效的已登录设备"));
        }
        let deviceId = rawDeviceId.trim().to_ascii_lowercase();
        if deviceId == self.localDeviceId {
            return Err(ConnectFail::bad("不能连接当前设备自己"));
        }
        let (myGen, _guard) = self.beginManualChange()?;
        let device = &deviceId[..8];
        match self.connectToRelayDevice(&deviceId, myGen).await {
            Ok(Some(payload)) => {
                tracing::info!(device, "已连接其他设备（接力）");
                Ok(payload)
            }
            Ok(None) => Err(ConnectFail::conflict("正在切换连接，请稍候")),
            Err(fail) => {
                tracing::warn!(device, status = fail.status.as_u16(), "连接其他设备失败：{}", fail.message);
                Err(fail)
            }
        }
    }
}
