//! 设备连接持久化（`mobileConnection.json` 与 `directConnection.json`）与 OS 钥匙串凭据管理。
//!
//! 明文配对 `deviceToken` 仅保存在 OS 钥匙串（`Vault::directConnection`）和受保护的 Rust
//! `Zeroizing<String>` 内存中，磁盘文件仅保存非机密元数据与 43 字符不透明句柄 `deviceTokenHandle`。
//! 兼容读取旧版 Bun 明文 `deviceToken` 并自动迁移进钥匙串后原子覆写磁盘文件。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::routes::mobileLink::{
    identity::isValidDeviceUuid,
    pairing::{isPublicHttpsHostname, isValidAppVersion, normalizeFingerprintHex},
};
use coda_core::{
    credentials::{CredentialHandle, Vault, VaultError},
    desktopAccount::DesktopAccountSnapshot,
    lanTls::cert::{
        formatShortFingerprint, parseAndVerifyDirectCertPem, parseAndVerifyLanCertPem,
    },
    oidc::Tenant,
    storage::{ScopedFiles, StorageError, WriteMode},
};
use serde_json::{Map, Value, json};
use std::{net::Ipv4Addr, path::Path, sync::Arc};
use url::{Host, Url};
use zeroize::Zeroizing;

pub(crate) const connectionFile: &str = "mobileConnection.json";
pub(crate) const directConnectionFile: &str = "directConnection.json";

#[derive(Clone)]
pub(crate) struct DirectRemoteConnection {
    pub deviceId: String,
    pub url: String,
    pub name: String,
    pub deviceTokenHandle: String,
    pub token: Arc<Zeroizing<String>>,
    pub certificate: Option<String>,
    pub certDer: Option<Vec<u8>>,
    pub certSha256: Option<[u8; 32]>,
    pub certServerName: Option<String>,
    pub fingerprint: Option<String>,
    pub shortFingerprint: Option<String>,
    pub appVersion: Option<String>,
}

impl DirectRemoteConnection {
    pub(crate) fn toDiskValue(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("kind".into(), json!("direct"));
        obj.insert("deviceId".into(), json!(self.deviceId));
        obj.insert("url".into(), json!(self.url));
        obj.insert("name".into(), json!(self.name));
        obj.insert("deviceTokenHandle".into(), json!(self.deviceTokenHandle));
        if let Some(ref cert) = self.certificate {
            obj.insert("certificate".into(), json!(cert));
        }
        if let Some(ref fp) = self.fingerprint {
            obj.insert("fingerprint".into(), json!(fp));
        }
        if let Some(ref shortFp) = self.shortFingerprint {
            obj.insert("shortFingerprint".into(), json!(shortFp));
        }
        if let Some(ref ver) = self.appVersion {
            obj.insert("appVersion".into(), json!(ver));
        }
        Value::Object(obj)
    }

    pub(crate) fn pairedSummary(&self) -> Value {
        let isPublic = Url::parse(&self.url)
            .ok()
            .and_then(|u| u.host_str().map(isPublicHttpsHostname))
            .unwrap_or(false);
        let mut out = json!({
            "deviceId": self.deviceId,
            "name": self.name,
            "url": self.url,
            "isPublic": isPublic,
        });
        if let Some(ref fp) = self.shortFingerprint {
            out["shortFingerprint"] = json!(fp);
        }
        out
    }
}

#[derive(Clone)]
pub(crate) struct RelayRemoteConnection {
    pub url: String,
    pub name: String,
    pub deviceId: String,
    pub issuer: Option<String>,
    pub userId: Option<String>,
    pub tenant: Option<Tenant>,
    pub lanCertificate: Option<String>,
    pub appVersion: Option<String>,
    pub primary: bool,
    pub primaryDirectory: String,
    pub lanAddresses: Vec<String>,
}

impl RelayRemoteConnection {
    pub(crate) fn toDiskValue(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("kind".into(), json!("relay"));
        obj.insert("idScheme".into(), json!(2));
        obj.insert("url".into(), json!(self.url));
        obj.insert("deviceId".into(), json!(self.deviceId));
        obj.insert("name".into(), json!(self.name));
        if let (Some(issuer), Some(userId), Some(tenant), Some(cert)) = (
            self.issuer.as_ref(),
            self.userId.as_ref(),
            self.tenant,
            self.lanCertificate.as_ref(),
        ) {
            obj.insert("issuer".into(), json!(issuer));
            obj.insert("userId".into(), json!(userId));
            obj.insert("tenant".into(), json!(tenant.asStr()));
            obj.insert("lanCertificate".into(), json!(cert));
        }
        if let Some(ref ver) = self.appVersion {
            obj.insert("appVersion".into(), json!(ver));
        }
        obj.insert("primary".into(), json!(self.primary));
        obj.insert("primaryDirectory".into(), json!(self.primaryDirectory));
        obj.insert("lanAddresses".into(), json!(self.lanAddresses));
        Value::Object(obj)
    }

    pub(crate) fn trustedLanCertificate(&self, snapshot: &DesktopAccountSnapshot) -> Option<String> {
        let issuer = self.issuer.as_deref()?;
        let userId = self.userId.as_deref()?;
        let tenant = self.tenant?;
        let certPem = self.lanCertificate.as_deref()?;
        if issuer != snapshot.issuer
            || !userId.eq_ignore_ascii_case(&snapshot.userId)
            || tenant != snapshot.tenant
        {
            return None;
        }
        normalizeLanCertificatePem(certPem, &self.deviceId)
    }
}

#[derive(Clone)]
pub(crate) enum RemoteConnection {
    Direct(DirectRemoteConnection),
    Relay(RelayRemoteConnection),
}

impl RemoteConnection {
    pub(crate) fn url(&self) -> &str {
        match self {
            Self::Direct(d) => &d.url,
            Self::Relay(r) => &r.url,
        }
    }

    pub(crate) fn appVersion(&self) -> Option<&str> {
        match self {
            Self::Direct(d) => d.appVersion.as_deref(),
            Self::Relay(r) => r.appVersion.as_deref(),
        }
    }

    pub(crate) fn toDiskValue(&self) -> Value {
        match self {
            Self::Direct(d) => d.toDiskValue(),
            Self::Relay(r) => r.toDiskValue(),
        }
    }
}

pub(crate) struct LoadedConnections {
    pub active: Option<RemoteConnection>,
    pub savedDirect: Option<DirectRemoteConnection>,
    pub savedText: Option<String>,
    pub manualDisconnect: bool,
}

pub(crate) fn isValidDeviceToken(raw: &str) -> bool {
    (32..=256).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn readAppVersion(value: Option<&Value>) -> Option<String> {
    let raw = value?.as_str()?;
    isValidAppVersion(raw).then(|| raw.to_owned())
}

pub(crate) fn readUuid(value: Option<&Value>) -> Option<String> {
    let raw = value?.as_str()?;
    isValidDeviceUuid(raw).then(|| raw.trim().to_ascii_lowercase())
}

pub(crate) fn readTenantId(value: Option<&Value>) -> Option<Tenant> {
    match value?.as_str()? {
        "coda" => Some(Tenant::Coda),
        "siteA" => Some(Tenant::SiteA),
        "siteB" => Some(Tenant::SiteB),
        _ => None,
    }
}

pub(crate) fn directTokenBinding(deviceId: &str, url: &str) -> String {
    format!("direct:{}:{url}", deviceId.to_ascii_lowercase())
}

pub(crate) fn bindDirectDeviceToken(
    vaultProfile: &str,
    deviceId: &str,
    url: &str,
    token: &str,
) -> Result<String, VaultError> {
    let vault = Vault::directConnection(vaultProfile)?;
    let handle = vault.bindDirectToken(&directTokenBinding(deviceId, url), token)?;
    Ok(handle.toWire())
}

pub(crate) fn loadDirectDeviceToken(
    vaultProfile: &str,
    deviceId: &str,
    url: &str,
    handleWire: &str,
) -> Result<Zeroizing<String>, VaultError> {
    let vault = Vault::directConnection(vaultProfile)?;
    let handle = CredentialHandle::fromWire(handleWire)?;
    vault.loadDirectToken(&handle, &directTokenBinding(deviceId, url))
}

pub(crate) fn removeDirectDeviceTokenQuietly(vaultProfile: &str, handleWire: &str) {
    if let Ok(vault) = Vault::directConnection(vaultProfile)
        && let Ok(handle) = CredentialHandle::fromWire(handleWire)
    {
        let _ = vault.removeDirectToken(&handle);
    }
}

pub(crate) fn normalizeLanCertificatePem(rawCertPem: &str, deviceId: &str) -> Option<String> {
    let normalized = deviceId.trim().to_ascii_lowercase();
    if !isValidDeviceUuid(&normalized) {
        return None;
    }
    let serverName = format!("{normalized}.coda.local");
    let parsed = parseAndVerifyLanCertPem(rawCertPem, &serverName, None).ok()?;
    Some(coda_core::lanTls::cert::encodeCertPem(&parsed.der))
}

pub(crate) fn isHttpsLanAddress(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let Ok(parsed) = Url::parse(value) else {
        return false;
    };
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return false;
    }
    let Some(port) = parsed.port() else {
        return false;
    };
    if port == 0 {
        return false;
    }
    match parsed.host() {
        Some(Host::Ipv4(_)) => true,
        Some(Host::Domain(host)) => {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        }
        _ => false,
    }
}

pub(crate) fn filterHttpsLanAddresses(values: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for item in values {
        let normalized = item.trim().trim_end_matches('/');
        if isHttpsLanAddress(normalized) && !result.iter().any(|existing| existing == normalized) {
            result.push(normalized.to_owned());
            if result.len() >= 16 {
                break;
            }
        }
    }
    result
}

pub(crate) fn filterHttpsLanAddressesFromJson(value: Option<&Value>) -> Vec<String> {
    let Some(arr) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    let strings: Vec<String> = arr
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    filterHttpsLanAddresses(&strings)
}

pub(crate) fn buildLanCandidates(
    name: Option<&str>,
    lanAddresses: &[String],
    preferredUrl: Option<&str>,
    includeHostnames: bool,
) -> Vec<String> {
    let mut result = Vec::new();
    let add = |list: &mut Vec<String>, candidate: &str| {
        let trimmed = candidate.trim().trim_end_matches('/');
        if !trimmed.is_empty()
            && isHttpsLanAddress(trimmed)
            && !list.iter().any(|existing| existing == trimmed)
        {
            list.push(trimmed.to_owned());
        }
    };
    if let Some(pref) = preferredUrl {
        add(&mut result, pref);
    }
    for addr in lanAddresses {
        add(&mut result, addr);
    }
    if let Some(rawName) = name.map(str::trim)
        && (includeHostnames || result.is_empty())
        && !rawName.is_empty()
        && !rawName.contains(' ')
        && rawName
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        let lower = rawName.to_ascii_lowercase();
        let baseName = if lower.ends_with(".local") {
            &rawName[..rawName.len() - 6]
        } else if lower.ends_with(".lan") {
            &rawName[..rawName.len() - 4]
        } else {
            rawName
        };
        if !baseName.is_empty() {
            add(&mut result, &format!("https://{rawName}:43124"));
            add(&mut result, &format!("https://{baseName}.lan:43124"));
            add(&mut result, &format!("https://{baseName}.local:43124"));
        }
    }
    result.truncate(20);
    result
}

fn hasUrlScheme(source: &str) -> bool {
    let Some(colon) = source.find("://") else {
        return false;
    };
    let scheme = &source[..colon];
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '.' | '-'))
}

pub(crate) fn serverUrl(raw: &str) -> Result<String, &'static str> {
    if raw.len() > 2048 {
        return Err("连接地址无效");
    }
    let source = raw.trim();
    if source.is_empty() {
        return Err("连接地址无效");
    }
    let candidate = if hasUrlScheme(source) {
        source.to_owned()
    } else {
        format!("https://{source}")
    };
    let parsed =
        Url::parse(&candidate).map_err(|_| "请使用有效的 HTTPS 连接地址，且不包含路径")?;
    if parsed.scheme() == "http" {
        return Err("设备互联已升级为 HTTPS 加密连接，请使用 https:// 地址或重新生成配对码");
    }
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.host_str().is_none()
        || parsed.port() == Some(0)
    {
        return Err("请使用局域网或公网 HTTPS 地址，且不包含路径、账号或参数");
    }
    Ok(parsed.origin().ascii_serialization())
}

pub(crate) fn relayServerUrl(raw: &str) -> Result<String, &'static str> {
    if raw.len() > 2048 {
        return Err("接力服务地址无效");
    }
    let parsed = Url::parse(raw.trim()).map_err(|_| "接力服务地址必须为 HTTPS 站点根地址")?;
    let isLoopback = match parsed.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        None => false,
    };
    let nonProd = cfg!(debug_assertions) && std::env::var("NODE_ENV").as_deref() != Ok("production");
    let allowLoopbackHttp = nonProd && isLoopback && parsed.scheme() == "http";
    if (parsed.scheme() != "https" && !allowLoopbackHttp)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.port() == Some(0)
    {
        return Err("接力服务地址必须为 HTTPS 站点根地址");
    }
    Ok(parsed.origin().ascii_serialization())
}

enum ParseDirectOutcome {
    Valid {
        conn: Box<DirectRemoteConnection>,
        migratedFromPlaintext: bool,
    },
    KeychainUnavailable,
    Invalid,
}

fn parseSavedDirectConnection(raw: &Value, vaultProfile: &str) -> ParseDirectOutcome {
    let Some(record) = raw.as_object() else {
        return ParseDirectOutcome::Invalid;
    };
    let Some(deviceId) = readUuid(record.get("deviceId")) else {
        return ParseDirectOutcome::Invalid;
    };
    let Some(rawName) = record.get("name").and_then(Value::as_str) else {
        return ParseDirectOutcome::Invalid;
    };
    let Some(rawUrl) = record.get("url").and_then(Value::as_str) else {
        return ParseDirectOutcome::Invalid;
    };
    let Ok(origin) = serverUrl(rawUrl) else {
        return ParseDirectOutcome::Invalid;
    };
    let Ok(parsedUrl) = Url::parse(&origin) else {
        return ParseDirectOutcome::Invalid;
    };
    let host = parsedUrl.host_str().unwrap_or_default();
    let name: String = rawName.chars().take(128).collect();
    let appVersion = readAppVersion(record.get("appVersion"));

    // Resolve certificate / public-CA TLS trust.
    let (certificate, certDer, certSha256, certServerName, fingerprint, shortFingerprint) =
        if let Some(rawCert) = record.get("certificate").and_then(Value::as_str) {
            let expectedFp = record.get("fingerprint").and_then(Value::as_str);
            let Ok(parsedCert) = parseAndVerifyDirectCertPem(rawCert, expectedFp) else {
                return ParseDirectOutcome::Invalid;
            };
            let canonicalPem = coda_core::lanTls::cert::encodeCertPem(&parsedCert.der);
            (
                Some(canonicalPem),
                Some(parsedCert.der),
                Some(parsedCert.sha256),
                Some(parsedCert.serverName),
                Some(parsedCert.fingerprint),
                Some(parsedCert.shortFingerprint),
            )
        } else if record.get("certificate").is_none() && isPublicHttpsHostname(host) {
            let fp = record
                .get("fingerprint")
                .and_then(Value::as_str)
                .and_then(normalizeFingerprintHex);
            let shortFp = fp.as_deref().map(formatShortFingerprint);
            (None, None, None, None, fp, shortFp)
        } else {
            return ParseDirectOutcome::Invalid;
        };

    // Resolve device token from keychain handle, or migrate legacy plaintext token into keychain.
    let (deviceTokenHandle, token, migrated) = if let Some(handleWire) = record
        .get("deviceTokenHandle")
        .and_then(Value::as_str)
        .filter(|s| s.len() == 43)
    {
        match loadDirectDeviceToken(vaultProfile, &deviceId, &origin, handleWire) {
            Ok(loaded) if isValidDeviceToken(loaded.as_str()) => {
                (handleWire.to_owned(), Arc::new(loaded), false)
            }
            Ok(_) | Err(VaultError::Missing | VaultError::Forbidden | VaultError::Invalid) => {
                return ParseDirectOutcome::Invalid;
            }
            Err(_) => return ParseDirectOutcome::KeychainUnavailable,
        }
    } else if let Some(rawToken) = record.get("deviceToken").and_then(Value::as_str) {
        if !isValidDeviceToken(rawToken) {
            return ParseDirectOutcome::Invalid;
        }
        let secret = Zeroizing::new(rawToken.to_owned());
        match bindDirectDeviceToken(vaultProfile, &deviceId, &origin, secret.as_str()) {
            Ok(handleWire) => (handleWire, Arc::new(secret), true),
            Err(_) => return ParseDirectOutcome::KeychainUnavailable,
        }
    } else {
        return ParseDirectOutcome::Invalid;
    };

    ParseDirectOutcome::Valid {
        conn: Box::new(DirectRemoteConnection {
            deviceId,
            url: origin,
            name,
            deviceTokenHandle,
            token,
            certificate,
            certDer,
            certSha256,
            certServerName,
            fingerprint,
            shortFingerprint,
            appVersion,
        }),
        migratedFromPlaintext: migrated,
    }
}

pub(crate) fn writeJsonAtomic(dataDir: &Path, fileName: &str, value: &Value) -> Result<String, StorageError> {
    let text = serde_json::to_string(value).map_err(|_| StorageError::Invalid)?;
    let files = ScopedFiles::openUnleased(dataDir)?;
    files.write(fileName, text.as_bytes(), WriteMode::Atomic, None)?;
    Ok(text)
}

pub(crate) fn writeRawTextAtomic(
    dataDir: &Path,
    fileName: &str,
    text: &str,
) -> Result<(), StorageError> {
    let files = ScopedFiles::openUnleased(dataDir)?;
    files.write(fileName, text.as_bytes(), WriteMode::Atomic, None)?;
    Ok(())
}

pub(crate) fn removeFileQuietly(dataDir: &Path, fileName: &str) {
    if let Ok(files) = ScopedFiles::openUnleased(dataDir) {
        let _ = files.remove(fileName, false);
    }
}

/// 启动时加载并校验 `directConnection.json` 与 `mobileConnection.json`，自动迁移旧明文令牌并清理遗留无效文件。
pub(crate) fn loadStoredConnections(
    dataDir: &Path,
    vaultProfile: &str,
    localUniqueDeviceId: &str,
) -> LoadedConnections {
    let mut savedDirect: Option<DirectRemoteConnection> = None;
    let mut directReadFailed = false;

    if let Ok(files) = ScopedFiles::openUnleased(dataDir) {
        match files.read(directConnectionFile, 256 * 1024) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(parsedJson) => match parseSavedDirectConnection(&parsedJson, vaultProfile) {
                    ParseDirectOutcome::Valid {
                        conn,
                        migratedFromPlaintext,
                    } => {
                        let conn = *conn;
                        if conn.deviceId == localUniqueDeviceId {
                            removeDirectDeviceTokenQuietly(vaultProfile, &conn.deviceTokenHandle);
                            removeFileQuietly(dataDir, directConnectionFile);
                        } else if migratedFromPlaintext {
                            match writeJsonAtomic(
                                dataDir,
                                directConnectionFile,
                                &conn.toDiskValue(),
                            ) {
                                Ok(_) => savedDirect = Some(conn),
                                Err(err) => {
                                    tracing::warn!(
                                        "迁移旧配对连接明文令牌覆写失败，放弃该连接：{}",
                                        err.code()
                                    );
                                    removeDirectDeviceTokenQuietly(
                                        vaultProfile,
                                        &conn.deviceTokenHandle,
                                    );
                                    directReadFailed = true;
                                }
                            }
                        } else {
                            savedDirect = Some(conn);
                        }
                    }
                    ParseDirectOutcome::KeychainUnavailable => {
                        tracing::warn!("读取已保存配对连接的钥匙串凭据失败，保留原文件");
                        directReadFailed = true;
                    }
                    ParseDirectOutcome::Invalid => {
                        removeFileQuietly(dataDir, directConnectionFile);
                    }
                },
                Err(_) => {
                    removeFileQuietly(dataDir, directConnectionFile);
                }
            },
            Err(StorageError::NotFound) => {}
            Err(StorageError::Io(ref e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!("读取已保存的配对连接失败，保留原文件：{}", err.code());
                directReadFailed = true;
            }
        }
    } else {
        directReadFailed = true;
    }

    let mut active: Option<RemoteConnection> = None;
    let mut savedText: Option<String> = None;
    let mut manualDisconnect = false;

    let rawConnBytes = match ScopedFiles::openUnleased(dataDir)
        .and_then(|files| files.read(connectionFile, 256 * 1024))
    {
        Ok(bytes) => Some(bytes),
        Err(StorageError::NotFound) => None,
        Err(StorageError::Io(ref e)) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::warn!(
                "读取设备连接状态失败，保持本机独立模式并保留原文件：{}",
                err.code()
            );
            manualDisconnect = true;
            None
        }
    };

    if let Some(bytes) = rawConnBytes {
        let mut shouldPruneLegacy = false;
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(saved) if saved.is_object() => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if saved.get("mode").and_then(Value::as_str) == Some("local") {
                    manualDisconnect = saved
                        .get("manualDisconnect")
                        .and_then(Value::as_bool)
                        == Some(true);
                    savedText = Some(text);
                } else if saved.get("kind").and_then(Value::as_str) == Some("relay") {
                    let deviceId = readUuid(saved.get("deviceId"));
                    let idScheme = saved.get("idScheme").and_then(Value::as_u64);
                    let rawName = saved.get("name").and_then(Value::as_str);
                    let relayUrl = saved
                        .get("url")
                        .and_then(Value::as_str)
                        .and_then(|u| relayServerUrl(u).ok());
                    match (deviceId, idScheme, rawName, relayUrl) {
                        (Some(devId), Some(2), Some(name), Some(url))
                            if devId != localUniqueDeviceId =>
                        {
                            let savedUserId = readUuid(saved.get("userId"));
                            let savedTenant = readTenantId(saved.get("tenant"));
                            let savedIssuer = saved
                                .get("issuer")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            let savedCert = match (
                                savedIssuer.as_deref(),
                                savedUserId.as_deref(),
                                savedTenant,
                                saved.get("lanCertificate").and_then(Value::as_str),
                            ) {
                                (Some(_), Some(_), Some(_), Some(certPem)) => {
                                    normalizeLanCertificatePem(certPem, &devId)
                                }
                                _ => None,
                            };
                            let (issuer, userId, tenant, lanCertificate, lanAddresses) =
                                if let Some(certPem) = savedCert {
                                    (
                                        savedIssuer,
                                        savedUserId,
                                        savedTenant,
                                        Some(certPem),
                                        filterHttpsLanAddressesFromJson(saved.get("lanAddresses")),
                                    )
                                } else {
                                    (None, None, None, None, Vec::new())
                                };
                            let relayConn = RelayRemoteConnection {
                                url,
                                deviceId: devId,
                                issuer,
                                userId,
                                tenant,
                                lanCertificate,
                                name: name.chars().take(128).collect(),
                                appVersion: readAppVersion(saved.get("appVersion")),
                                primary: saved.get("primary").and_then(Value::as_bool)
                                    == Some(true),
                                primaryDirectory: saved
                                    .get("primaryDirectory")
                                    .and_then(Value::as_str)
                                    .map(|s| s.chars().take(4096).collect())
                                    .unwrap_or_default(),
                                lanAddresses,
                            };
                            active = Some(RemoteConnection::Relay(relayConn));
                            savedText = Some(text);
                        }
                        _ => {
                            shouldPruneLegacy = true;
                        }
                    }
                } else {
                    match parseSavedDirectConnection(&saved, vaultProfile) {
                        ParseDirectOutcome::Valid {
                            conn,
                            migratedFromPlaintext,
                        } => {
                            let conn = *conn;
                            if conn.deviceId == localUniqueDeviceId {
                                removeDirectDeviceTokenQuietly(
                                    vaultProfile,
                                    &conn.deviceTokenHandle,
                                );
                                shouldPruneLegacy = true;
                            } else {
                                let diskVal = conn.toDiskValue();
                                let migratedText = if migratedFromPlaintext {
                                    match writeJsonAtomic(dataDir, connectionFile, &diskVal) {
                                        Ok(rewritten) => Some(rewritten),
                                        Err(err) => {
                                            tracing::warn!(
                                                "迁移旧设备连接明文令牌覆写失败，保持本机独立模式：{}",
                                                err.code()
                                            );
                                            removeDirectDeviceTokenQuietly(
                                                vaultProfile,
                                                &conn.deviceTokenHandle,
                                            );
                                            manualDisconnect = true;
                                            None
                                        }
                                    }
                                } else {
                                    Some(text)
                                };
                                if let Some(finalText) = migratedText {
                                    if savedDirect.is_none() && !directReadFailed {
                                        let _ = writeJsonAtomic(
                                            dataDir,
                                            directConnectionFile,
                                            &diskVal,
                                        );
                                        savedDirect = Some(conn.clone());
                                    }
                                    active = Some(RemoteConnection::Direct(conn));
                                    savedText = Some(finalText);
                                }
                            }
                        }
                        ParseDirectOutcome::KeychainUnavailable => {
                            tracing::warn!("读取已保存连接的钥匙串凭据失败，保持本机独立模式并保留原文件");
                            manualDisconnect = true;
                        }
                        ParseDirectOutcome::Invalid => {
                            shouldPruneLegacy = true;
                        }
                    }
                }
            }
            _ => {
                tracing::warn!("设备连接状态文件语法损坏，保持本机独立模式并保留原文件");
                manualDisconnect = true;
            }
        }
        if shouldPruneLegacy {
            removeFileQuietly(dataDir, connectionFile);
        }
    }

    LoadedConnections {
        active,
        savedDirect,
        savedText,
        manualDisconnect,
    }
}

pub(crate) fn isSameOriginAddress(candidateOrigin: &str, targetOrigin: &str) -> bool {
    candidateOrigin.eq_ignore_ascii_case(targetOrigin)
}
