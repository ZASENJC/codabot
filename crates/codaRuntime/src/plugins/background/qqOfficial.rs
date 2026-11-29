//! N2-B2：`qqOfficial` 原生后台实例（旧凭证迁移与原 `appId` 绑定核对、设置自启、
//! 官方 WebSocket 网关心跳/重连、入站消息转发至原生 `NativeDispatch::background` 回合）。
//!
//! `appSecret` 与 `QQBot <access_token>` 仅存于 `coda_core::credentials::Vault`，
//! 经 `Vault::exchangeQqAppToken`、`Vault::fetchPlugin` 与 `Vault::buildSocketAuthFrame` 使用，
//! 明文密钥与访问令牌绝不进入 Bun、QuickJS、KV 或日志。
use crate::{
    delegation::background::{BackgroundRequest, BackgroundTurn, Relay, RelayKind, Sender},
    desktop::DesktopHost,
    dispatch::NativeDispatch,
    history::HistoryDirectory,
    plugins::{PluginRuntime, currentAccountScope, openPluginKv},
    routes::SettingsStore,
};
use axum::body::to_bytes;
use coda_contracts::{HostFailure, HostId};
use coda_core::{
    credentials::{CredentialHandle, PluginHttpMethod, SocketAuthExchange, Vault},
    desktopAccount::DesktopAccountAuthority,
    lease::Leases,
    storage::{ScopedFiles, WriteMode},
};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use rustls_platform_verifier::BuilderVerifierExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

const maxQqResponseBytes: usize = 2 * 1024 * 1024;
const maxStoredMessages: usize = 200;
const metaFileName: &str = "nativeQqMeta.json";
const legacySecretBackupFile: &str = "legacyAppSecret.backup.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QqMeta {
    appId: String,
    sandbox: bool,
    secretHandle: String,
    #[serde(default)]
    secretSha256: Option<String>,
    #[serde(default)]
    accessHandle: Option<String>,
    #[serde(default)]
    accountScope: Option<String>,
    #[serde(default)]
    ownerOpenid: String,
    #[serde(default)]
    explicitlyStopped: bool,
    #[serde(default)]
    sessionId: Option<String>,
    #[serde(default)]
    lastSeq: Option<u64>,
}

#[derive(Clone, Debug, Default)]
struct QqRuntimeConfig {
    appId: String,
    sandbox: bool,
    ownerOpenid: String,
    modelId: String,
    autoReplyProbability: u32,
    proactiveReplyProbability: u32,
    proactiveGroupWhitelist: Vec<String>,
    redactSecrets: bool,
    readOnly: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyQqCredentials {
    appId: String,
    appSecret: String,
    #[serde(default)]
    ownerOpenid: Option<String>,
    #[serde(default)]
    updatedAt: u64,
}

#[derive(Clone, Debug)]
struct ConnectionStatus {
    connected: bool,
    phase: String,
    appId: String,
    sandbox: bool,
    lastError: Option<String>,
}

struct RunningGateway {
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

pub(crate) struct QqOfficialBackground {
    dataRoot: PathBuf,
    profile: String,
    runtime: Arc<PluginRuntime>,
    desktopHost: Arc<DesktopHost>,
    dispatch: Arc<NativeDispatch>,
    settings: Arc<SettingsStore>,
    account: Option<Arc<DesktopAccountAuthority>>,
    cachedAccountScope: parking_lot::RwLock<Option<String>>,
    isLocal: Arc<dyn Fn() -> bool + Send + Sync>,
    status: Mutex<ConnectionStatus>,
    gateway: tokio::sync::Mutex<Option<RunningGateway>>,
}

fn sha256Hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn isAllowedQqGatewayHost(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower.ends_with(".qq.com")
        && lower.len() > ".qq.com".len()
        && !lower.starts_with('.')
        && !lower.contains("..")
}

fn fail(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

fn apiOriginFor(sandbox: bool) -> &'static str {
    if sandbox {
        "https://sandbox.api.sgroup.qq.com"
    } else {
        "https://api.sgroup.qq.com"
    }
}

fn nowMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn deterministicUuid(parts: &[&str]) -> Uuid {
    let mut hasher = Sha256::new();
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            hasher.update(b"\0");
        }
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

fn shortHash16(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn stripThinking(raw: &str) -> String {
    let mut out = raw.to_owned();
    while let Some(start) = out.find("<think>") {
        if let Some(endRel) = out[start + 7..].find("</think>") {
            let end = start + 7 + endRel + 8;
            out.replace_range(start..end, "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out.trim().to_owned()
}

fn redactOutbound(text: &str) -> String {
    // 对齐 qqOfficial v2 脱敏规则：不向外发送私钥块或常见明文 Bearer 凭据。
    if text.contains("-----BEGIN ") && text.contains(" PRIVATE KEY-----") {
        return "[REDACTED_PRIVATE_KEY]".to_owned();
    }
    text.split_whitespace()
        .map(|tok| {
            if tok.starts_with("sk-") && tok.len() >= 19
                || tok.starts_with("ghp_") && tok.len() >= 24
                || tok.starts_with("eyJ") && tok.matches('.').count() == 2 && tok.len() >= 30
            {
                "[REDACTED]"
            } else {
                tok
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn readLegacyCredentialsFile(dir: &Path) -> Option<LegacyQqCredentials> {
    let files = ScopedFiles::openUnleased(dir).ok()?;
    let bytes = files.read("credentials.json", 64 * 1024).ok()?;
    let parsed: LegacyQqCredentials = serde_json::from_slice(&bytes).ok()?;
    if parsed.appId.trim().is_empty() || parsed.appSecret.trim().is_empty() {
        return None;
    }
    Some(parsed)
}

impl QqOfficialBackground {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        dataRoot: PathBuf,
        profile: String,
        runtime: Arc<PluginRuntime>,
        desktopHost: Arc<DesktopHost>,
        dispatch: Arc<NativeDispatch>,
        settings: Arc<SettingsStore>,
        account: Option<Arc<DesktopAccountAuthority>>,
        isLocal: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(Self {
            dataRoot,
            profile,
            runtime,
            desktopHost,
            dispatch,
            settings,
            account,
            cachedAccountScope: parking_lot::RwLock::new(None),
            isLocal,
            status: Mutex::new(ConnectionStatus {
                connected: false,
                phase: "disconnected".into(),
                appId: String::new(),
                sandbox: false,
                lastError: None,
            }),
            gateway: tokio::sync::Mutex::new(None),
        })
    }

    fn toolDataDir(&self) -> PathBuf {
        self.dataRoot.join("toolData").join("qqOfficial")
    }

    fn openVault(&self, accountScope: Option<&str>) -> Result<Vault, HostFailure> {
        let account = accountScope.unwrap_or("local");
        Vault::plugin(&self.profile, "qqOfficial", "qqOfficial", account)
            .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法打开 QQ 凭据库"))
    }

    fn readConfig(&self) -> QqRuntimeConfig {
        let Ok(root) = self.settings.read() else {
            return QqRuntimeConfig::default();
        };
        let Some(cfg) = root
            .get("toolConfigs")
            .and_then(Value::as_object)
            .and_then(|c| c.get("qqOfficial"))
            .and_then(Value::as_object)
        else {
            return QqRuntimeConfig::default();
        };
        let getStr = |k: &str| {
            cfg.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned()
        };
        QqRuntimeConfig {
            appId: getStr("appId"),
            sandbox: cfg.get("sandbox").and_then(Value::as_bool).unwrap_or(false),
            ownerOpenid: getStr("ownerOpenid"),
            modelId: getStr("modelId"),
            autoReplyProbability: cfg
                .get("autoReplyProbability")
                .and_then(Value::as_u64)
                .map(|v| v.min(100) as u32)
                .unwrap_or(100),
            proactiveReplyProbability: cfg
                .get("proactiveReplyProbability")
                .and_then(Value::as_u64)
                .map(|v| v.min(100) as u32)
                .unwrap_or(0),
            proactiveGroupWhitelist: cfg
                .get("proactiveGroupWhitelist")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            redactSecrets: cfg
                .get("redactSecrets")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            readOnly: cfg
                .get("readOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    fn readMeta(&self) -> Option<QqMeta> {
        let files = ScopedFiles::openUnleased(&self.toolDataDir()).ok()?;
        let bytes = files.read(metaFileName, 64 * 1024).ok()?;
        serde_json::from_slice::<QqMeta>(&bytes).ok()
    }

    fn saveMeta(&self, meta: &QqMeta) -> Result<(), HostFailure> {
        let dir = self.toolDataDir();
        std::fs::create_dir_all(&dir)
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法创建 QQ 数据目录"))?;
        let files = ScopedFiles::openUnleased(&dir)
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法访问 QQ 数据目录"))?;
        let bytes = serde_json::to_vec_pretty(meta)
            .map_err(|_| fail(500, "INTERNAL", "无法序列化 QQ 状态"))?;
        files
            .write(metaFileName, &bytes, WriteMode::Atomic, None)
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法保存 QQ 状态"))?;
        Ok(())
    }

    /// 同步 `qqOfficial.state` 到插件实例 KV（复用 `coda_host::KvStore`，仅非机密元数据与不透明凭据句柄）。
    async fn syncKvState(
        &self,
        meta: &QqMeta,
        connected: bool,
        phase: &str,
        accountScope: Option<&str>,
    ) {
        let Ok(kv) = openPluginKv(
            &self.dataRoot.join("pluginKv"),
            &self.profile,
            "qqOfficial",
            "qqOfficial",
            accountScope,
        ) else {
            return;
        };
        let payload = json!({
            "appId": meta.appId,
            "sandbox": meta.sandbox,
            "accountHandle": meta.accessHandle.as_deref().unwrap_or(""),
            "connected": connected,
            "phase": phase,
            "updatedAt": nowMs(),
        });
        let _ = kv.setValue("qqOfficial.state", payload).await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn recordInboundMessage(
        &self,
        accountScope: Option<&str>,
        chatType: &str,
        targetId: &str,
        senderId: &str,
        senderName: &str,
        messageId: &str,
        text: &str,
    ) {
        let Ok(kv) = openPluginKv(
            &self.dataRoot.join("pluginKv"),
            &self.profile,
            "qqOfficial",
            "qqOfficial",
            accountScope,
        ) else {
            return;
        };
        let mut store = kv
            .getValue("qqOfficial.messages")
            .await
            .ok()
            .flatten()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({ "items": [] }));
        let mut items = store["items"].as_array().cloned().unwrap_or_default();
        items.push(json!({
            "id": messageId,
            "chatType": chatType,
            "targetId": targetId,
            "senderId": senderId,
            "senderName": senderName,
            "text": text,
            "timestamp": nowMs(),
            "read": false,
        }));
        if items.len() > maxStoredMessages {
            let drainCount = items.len() - maxStoredMessages;
            items.drain(0..drainCount);
        }
        store["items"] = Value::Array(items);
        let _ = kv.setValue("qqOfficial.messages", store).await;

        let mut contacts = kv
            .getValue("qqOfficial.contacts")
            .await
            .ok()
            .flatten()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        contacts[format!("{chatType}:{targetId}")] = json!({
            "chatType": chatType,
            "targetId": targetId,
            "lastSender": senderName,
            "updatedAt": nowMs(),
        });
        let _ = kv.setValue("qqOfficial.contacts", contacts).await;
    }

    fn backupLegacySecret(&self, appId: &str, secret: &str) {
        let dir = self.toolDataDir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let Ok(files) = ScopedFiles::openUnleased(&dir) else {
            return;
        };
        let payload = json!({
            "appId": appId,
            "appSecret": secret,
            "backedUpAt": nowMs(),
        });
        if let Ok(bytes) = serde_json::to_vec_pretty(&payload) {
            let _ = files.write(legacySecretBackupFile, &bytes, WriteMode::Atomic, None);
        }
    }

    /// 同步将配置中的明文 `appSecret` 备份、迁入 OS 钥匙串，并在 `settings.json` 落盘前置空明文。
    /// 若 `appId` 不变但 `appSecret` 发生轮换，重新绑定钥匙串句柄（先落盘新 meta 再删旧句柄）。
    pub(crate) fn interceptSettingsWrite(&self, root: &mut serde_json::Map<String, Value>) {
        let Some(qqCfg) = root
            .get_mut("toolConfigs")
            .and_then(Value::as_object_mut)
            .and_then(|configs| configs.get_mut("qqOfficial"))
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        let rawSecret = qqCfg
            .get("appSecret")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        if rawSecret.is_empty() {
            return;
        }
        let appId = qqCfg
            .get("appId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        let sandbox = qqCfg
            .get("sandbox")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ownerOpenid = qqCfg
            .get("ownerOpenid")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        let accountScope = self.cachedAccountScope.read().clone();
        if self
            .bindSecretSync(
                &appId,
                &rawSecret,
                sandbox,
                &ownerOpenid,
                accountScope.as_deref(),
            )
            .is_ok()
        {
            // 仅在迁入钥匙串并写好备份与新 meta 后置空 settings.json 明文，确保 Bun 不可见明文密钥。
            qqCfg.insert("appSecret".into(), Value::String(String::new()));
        }
    }

    fn bindSecretSync(
        &self,
        appId: &str,
        appSecret: &str,
        sandbox: bool,
        ownerOpenid: &str,
        accountScope: Option<&str>,
    ) -> Result<QqMeta, HostFailure> {
        let cleanSecret = Zeroizing::new(appSecret.trim().to_owned());
        if cleanSecret.is_empty() {
            return Err(fail(400, "INVALID_INPUT", "缺少 QQ AppSecret"));
        }
        let existing = self.readMeta();
        let effectiveAppId = if !appId.trim().is_empty() {
            appId.trim().to_owned()
        } else {
            existing
                .as_ref()
                .map(|m| m.appId.clone())
                .unwrap_or_default()
        };
        if effectiveAppId.is_empty() {
            return Err(fail(400, "INVALID_INPUT", "缺少 QQ AppID"));
        }
        let secretHash = sha256Hex(&cleanSecret);
        // 旧值按项目惯例另存受保护备份（0600），用户明确同意前不删备份。
        self.backupLegacySecret(&effectiveAppId, &cleanSecret);
        if let Some(mut meta) = existing.clone()
            && meta.appId == effectiveAppId
            && meta.accountScope.as_deref() == accountScope
            && meta.secretSha256.as_deref() == Some(secretHash.as_str())
            && !meta.secretHandle.is_empty()
        {
            meta.sandbox = sandbox;
            if !ownerOpenid.is_empty() {
                meta.ownerOpenid = ownerOpenid.to_owned();
            }
            self.saveMeta(&meta)?;
            return Ok(meta);
        }
        let vault = self.openVault(accountScope)?;
        let newHandle = vault
            .bind("https://bots.qq.com", &cleanSecret)
            .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法将 QQ 密钥写入钥匙串"))?;
        let oldSecretHandle = existing
            .as_ref()
            .filter(|m| m.accountScope.as_deref() == accountScope)
            .and_then(|m| CredentialHandle::fromWire(&m.secretHandle).ok());
        let oldAccessHandle = existing
            .as_ref()
            .filter(|m| m.accountScope.as_deref() == accountScope)
            .and_then(|m| m.accessHandle.as_deref())
            .and_then(|h| CredentialHandle::fromWire(h).ok());
        let meta = QqMeta {
            appId: effectiveAppId,
            sandbox,
            secretHandle: newHandle.toWire(),
            secretSha256: Some(secretHash),
            accessHandle: None,
            accountScope: accountScope.map(str::to_owned),
            ownerOpenid: if !ownerOpenid.is_empty() {
                ownerOpenid.to_owned()
            } else {
                existing.map(|m| m.ownerOpenid).unwrap_or_default()
            },
            explicitlyStopped: false,
            sessionId: None,
            lastSeq: None,
        };
        // 先保存新 meta，再删旧钥匙串句柄，避免写盘失败丢失凭据。
        self.saveMeta(&meta)?;
        if let Some(old) = oldSecretHandle {
            let _ = vault.remove(&old);
        }
        if let Some(old) = oldAccessHandle {
            let _ = vault.remove(&old);
        }
        Ok(meta)
    }

    /// 扫描现有 `settings.json`：若 `toolConfigs.qqOfficial.appSecret` 残留明文，立即备份、迁入钥匙串并置空。
    pub(crate) async fn scrubConfigSecretIfPresent(self: &Arc<Self>, accountScope: Option<&str>) {
        *self.cachedAccountScope.write() = accountScope.map(str::to_owned);
        let hasPlaintext = self
            .settings
            .read()
            .ok()
            .and_then(|root| {
                root.get("toolConfigs")
                    .and_then(Value::as_object)
                    .and_then(|c| c.get("qqOfficial"))
                    .and_then(Value::as_object)
                    .and_then(|q| q.get("appSecret"))
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty())
            })
            .unwrap_or(false);
        if !hasPlaintext {
            return;
        }
        let settings = self.settings.clone();
        let _ = tokio::task::spawn_blocking(move || {
            // 触发 update 即可执行已注册的 beforeWrite 钩子（备份 + 入钥匙串 + 置空明文）。
            let _ = settings.update(|_| Ok(()));
        })
        .await;
    }

    /// 旧版 `credentials.json` 与 `settings.json` 迁移到 OS 钥匙串，严格核对原 `appId` 绑定。
    /// 迁移后运行中只从钥匙串读密钥，`settings.json` 不保留明文 `appSecret`。
    async fn migrateCredentialsIfNeeded(
        self: &Arc<Self>,
        cfg: &QqRuntimeConfig,
        explicitSecret: Option<&str>,
        accountScope: Option<&str>,
    ) -> Result<Option<QqMeta>, HostFailure> {
        self.scrubConfigSecretIfPresent(accountScope).await;

        if let Some(secret) = explicitSecret.map(str::trim).filter(|s| !s.is_empty()) {
            let this = self.clone();
            let appId = cfg.appId.clone();
            let secretOwned = Zeroizing::new(secret.to_owned());
            let sandbox = cfg.sandbox;
            let ownerOpenid = cfg.ownerOpenid.clone();
            let scopeOwned = accountScope.map(str::to_owned);
            let meta = tokio::task::spawn_blocking(move || {
                this.bindSecretSync(
                    &appId,
                    &secretOwned,
                    sandbox,
                    &ownerOpenid,
                    scopeOwned.as_deref(),
                )
            })
            .await
            .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "QQ 凭据保存任务中断"))??;
            self.syncKvState(&meta, false, "disconnected", accountScope)
                .await;
            return Ok(Some(meta));
        }

        if let Some(meta) = self.readMeta()
            && meta.accountScope.as_deref() == accountScope
            && !meta.appId.is_empty()
            && !meta.secretHandle.is_empty()
            && (cfg.appId.is_empty() || cfg.appId == meta.appId)
        {
            return Ok(Some(meta));
        }

        let primary = readLegacyCredentialsFile(&self.toolDataDir());
        let fallback = self
            .desktopHost
            .ensureBotHome()
            .ok()
            .and_then(|home| readLegacyCredentialsFile(&home.join(".agent").join("qqOfficial")));
        let legacy = match (primary, fallback) {
            (Some(a), Some(b)) => Some(if b.updatedAt > a.updatedAt { b } else { a }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some(cred) = legacy else {
            return Ok(None);
        };
        // 核对原绑定：配置中已填写不同 appId 时，拒绝跨账号复用旧凭证。
        if !cfg.appId.is_empty() && cfg.appId != cred.appId.trim() {
            return Ok(None);
        }
        let appId = cred.appId.trim().to_owned();
        let appSecret = Zeroizing::new(cred.appSecret.trim().to_owned());
        let ownerOpenid = if cfg.ownerOpenid.is_empty() {
            cred.ownerOpenid.unwrap_or_default().trim().to_owned()
        } else {
            cfg.ownerOpenid.clone()
        };
        let sandbox = cfg.sandbox;
        let this = self.clone();
        let scopeOwned = accountScope.map(str::to_owned);
        let meta = tokio::task::spawn_blocking(move || {
            this.bindSecretSync(
                &appId,
                &appSecret,
                sandbox,
                &ownerOpenid,
                scopeOwned.as_deref(),
            )
        })
        .await
        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "QQ 凭据迁移任务中断"))??;
        self.syncKvState(&meta, false, "disconnected", accountScope)
            .await;
        Ok(Some(meta))
    }

    /// 桌面启动时自动连接已绑定的 QQ 官方机器人（单 owner：由 Rust 执行，Bun 不再重复自启）。
    pub(crate) async fn autoStart(self: &Arc<Self>) {
        let accountScope = currentAccountScope(self.account.as_deref()).await;
        self.scrubConfigSecretIfPresent(accountScope.as_deref())
            .await;
        if !(self.isLocal)() || !self.runtime.isPluginEnabled("qqOfficial") {
            return;
        }
        let cfg = self.readConfig();
        let Ok(Some(meta)) = self
            .migrateCredentialsIfNeeded(&cfg, None, accountScope.as_deref())
            .await
        else {
            return;
        };
        if meta.explicitlyStopped {
            return;
        }
        let _ = self.startGateway(meta, accountScope).await;
    }

    pub(crate) async fn stop(&self) {
        let running = self.gateway.lock().await.take();
        if let Some(gw) = running {
            gw.cancel.cancel();
            let _ = gw.task.await;
        }
        let mut st = self.status.lock();
        st.connected = false;
        st.phase = "disconnected".into();
    }

    pub(crate) async fn manage(
        self: &Arc<Self>,
        action: &str,
        input: &serde_json::Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        let cfg = self.readConfig();
        let accountScope = currentAccountScope(self.account.as_deref()).await;
        match action {
            "status" => {
                let st = self.status.lock().clone();
                Ok(json!({
                    "connected": st.connected,
                    "phase": st.phase,
                    "appId": st.appId,
                    "sandbox": st.sandbox,
                    "lastError": st.lastError,
                }))
            }
            "disconnect" => {
                self.stop().await;
                if let Some(mut meta) = self.readMeta() {
                    meta.explicitlyStopped = true;
                    let _ = self.saveMeta(&meta);
                    self.syncKvState(&meta, false, "disconnected", accountScope.as_deref())
                        .await;
                }
                Ok(json!({ "connected": false, "phase": "disconnected" }))
            }
            "autoStart" => {
                self.autoStart().await;
                let st = self.status.lock().clone();
                Ok(json!({ "connected": st.connected, "phase": st.phase }))
            }
            "connect" => {
                let mut effectiveCfg = cfg;
                if let Some(appId) = input.get("appId").and_then(Value::as_str)
                    && !appId.trim().is_empty()
                {
                    effectiveCfg.appId = appId.trim().to_owned();
                }
                let explicitSecret = input
                    .get("appSecret")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(sandbox) = input.get("sandbox").and_then(Value::as_bool) {
                    effectiveCfg.sandbox = sandbox;
                }
                let Some(mut meta) = self
                    .migrateCredentialsIfNeeded(
                        &effectiveCfg,
                        explicitSecret,
                        accountScope.as_deref(),
                    )
                    .await?
                else {
                    return Err(fail(400, "INVALID_INPUT", "缺少已绑定的 QQ 机器人凭据"));
                };
                meta.sandbox = effectiveCfg.sandbox;
                meta.explicitlyStopped = false;
                self.saveMeta(&meta)?;
                self.startGateway(meta, accountScope).await?;
                let st = self.status.lock().clone();
                Ok(json!({
                    "connected": st.connected,
                    "phase": st.phase,
                    "appId": st.appId,
                    "sandbox": st.sandbox,
                }))
            }
            _ => Err(fail(400, "INVALID_INPUT", "未知 QQ 管理动作")),
        }
    }

    async fn startGateway(
        self: &Arc<Self>,
        meta: QqMeta,
        accountScope: Option<String>,
    ) -> Result<(), HostFailure> {
        self.stop().await;
        let cancel = CancellationToken::new();
        {
            let mut st = self.status.lock();
            st.appId = meta.appId.clone();
            st.sandbox = meta.sandbox;
            st.phase = "connecting".into();
            st.lastError = None;
        }
        let this = self.clone();
        let loopCancel = cancel.clone();
        let task = tokio::spawn(async move {
            this.gatewayLoop(meta, accountScope, loopCancel).await;
        });
        *self.gateway.lock().await = Some(RunningGateway { cancel, task });
        Ok(())
    }

    async fn gatewayLoop(
        self: &Arc<Self>,
        mut meta: QqMeta,
        accountScope: Option<String>,
        cancel: CancellationToken,
    ) {
        let mut backoffSecs = 2u64;
        while !cancel.is_cancelled() {
            if !(self.isLocal)() || !self.runtime.isPluginEnabled("qqOfficial") {
                break;
            }
            match self
                .runOneGatewaySession(&mut meta, accountScope.as_deref(), &cancel)
                .await
            {
                Ok(()) => {
                    backoffSecs = 2;
                }
                Err(err) => {
                    {
                        let mut st = self.status.lock();
                        st.connected = false;
                        st.phase = "reconnecting".into();
                        st.lastError = Some(err.message.clone());
                    }
                    self.syncKvState(&meta, false, "reconnecting", accountScope.as_deref())
                        .await;
                }
            }
            if cancel.is_cancelled() {
                break;
            }
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(backoffSecs)) => {}
            }
            backoffSecs = (backoffSecs * 2).min(60);
        }
        {
            let mut st = self.status.lock();
            st.connected = false;
            st.phase = "disconnected".into();
        }
        self.syncKvState(&meta, false, "disconnected", accountScope.as_deref())
            .await;
    }

    async fn runOneGatewaySession(
        self: &Arc<Self>,
        meta: &mut QqMeta,
        accountScope: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<(), HostFailure> {
        let apiOrigin = apiOriginFor(meta.sandbox);
        let vault = self.openVault(accountScope)?;
        let secretHandle = CredentialHandle::fromWire(&meta.secretHandle)
            .map_err(|_| fail(500, "INTERNAL", "QQ 密钥句柄无效"))?;
        let (accessHandle, _expiresIn) = vault
            .exchangeQqAppToken(&secretHandle, &meta.appId, apiOrigin)
            .await
            .map_err(|e| fail(i64::from(e.status()), e.code(), "获取 QQ 访问令牌失败"))?;
        let oldAccess = meta
            .accessHandle
            .as_deref()
            .and_then(|old| CredentialHandle::fromWire(old).ok());
        meta.accessHandle = Some(accessHandle.toWire());
        if self.saveMeta(meta).is_ok()
            && let Some(oldHandle) = oldAccess
        {
            let _ = vault.remove(&oldHandle);
        }

        let mut headers = HashMap::new();
        headers.insert("accept".to_owned(), "application/json".to_owned());
        let gwRes = vault
            .fetchPlugin(
                &accessHandle,
                apiOrigin,
                &format!("{apiOrigin}/gateway"),
                PluginHttpMethod::Get,
                &headers,
                None,
                64 * 1024,
            )
            .await
            .map_err(|e| fail(i64::from(e.status()), e.code(), "获取 QQ 网关地址失败"))?;
        if !(200..300).contains(&gwRes.status) {
            return Err(fail(502, "UPSTREAM_ERROR", "获取 QQ 网关地址失败"));
        }
        let gwJson: Value = serde_json::from_slice(&gwRes.body)
            .map_err(|_| fail(502, "UPSTREAM_ERROR", "QQ 网关响应无效"))?;
        let wssUrlStr = gwJson["url"]
            .as_str()
            .filter(|s| s.starts_with("wss://"))
            .ok_or_else(|| fail(502, "UPSTREAM_ERROR", "QQ 网关未返回有效 WSS 地址"))?;
        let parsedWss = url::Url::parse(wssUrlStr)
            .map_err(|_| fail(502, "UPSTREAM_ERROR", "QQ 网关 WSS 地址格式无效"))?;
        if parsedWss.scheme() != "wss"
            || parsedWss.host_str().is_none_or(|h| !isAllowedQqGatewayHost(h))
        {
            return Err(fail(403, "FORBIDDEN", "QQ 网关地址不在 *.qq.com 白名单内"));
        }
        let tlsConfig = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .and_then(|b| b.with_platform_verifier())
        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法初始化 WSS TLS"))?
        .with_no_client_auth();
        let mut ws =
            coda_host::connectTlsWss(wssUrlStr, Arc::new(tlsConfig), 2 * 1024 * 1024).await?;

        let mut heartbeatMs = 30_000u64;
        let mut lastSeq = meta.lastSeq;
        let mut nextBeat = tokio::time::interval(Duration::from_millis(heartbeatMs));
        nextBeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut identified = false;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = ws.close(None).await;
                    return Ok(());
                }
                _ = nextBeat.tick(), if identified => {
                    let beat = json!({ "op": 1, "d": lastSeq });
                    ws.send(Message::Text(beat.to_string().into()))
                        .await
                        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "QQ 心跳发送失败"))?;
                }
                incoming = ws.next() => {
                    let Some(frame) = incoming else {
                        return Err(fail(503, "SERVICE_UNAVAILABLE", "QQ 网关连接已断开"));
                    };
                    let msg = frame.map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "读取 QQ 网关帧失败"))?;
                    let text = match msg {
                        Message::Text(t) => t.to_string(),
                        Message::Close(_) => return Err(fail(503, "SERVICE_UNAVAILABLE", "QQ 网关主动关闭")),
                        Message::Ping(p) => {
                            let _ = ws.send(Message::Pong(p)).await;
                            continue;
                        }
                        _ => continue,
                    };
                    let Ok(packet) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    if let Some(s) = packet["s"].as_u64() {
                        lastSeq = Some(s);
                        meta.lastSeq = Some(s);
                    }
                    let op = packet["op"].as_u64().unwrap_or(99);
                    match op {
                        10 => {
                            heartbeatMs = packet["d"]["heartbeat_interval"]
                                .as_u64()
                                .unwrap_or(30_000)
                                .clamp(5_000, 120_000);
                            nextBeat = tokio::time::interval(Duration::from_millis(heartbeatMs));
                            nextBeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                            let mut params = HashMap::new();
                            let authFrame = if let (Some(sid), Some(seq)) =
                                (meta.sessionId.as_ref(), lastSeq)
                            {
                                params.insert("session_id".to_owned(), json!(sid));
                                params.insert("seq".to_owned(), json!(seq));
                                vault
                                    .buildSocketAuthFrame(
                                        &accessHandle,
                                        apiOrigin,
                                        SocketAuthExchange::Resume,
                                        &params,
                                    )
                                    .await
                            } else {
                                params.insert("intents".to_owned(), json!((1u64 << 25) | (1u64 << 30)));
                                params.insert("shard".to_owned(), json!([0, 1]));
                                vault
                                    .buildSocketAuthFrame(
                                        &accessHandle,
                                        apiOrigin,
                                        SocketAuthExchange::Identify,
                                        &params,
                                    )
                                    .await
                            }
                            .map_err(|e| fail(i64::from(e.status()), e.code(), "QQ 网关鉴权帧构造失败"))?;
                            let wire = authFrame.intoWireText();
                            ws.send(Message::Text((*wire).clone().into()))
                                .await
                                .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "QQ 网关鉴权发送失败"))?;
                            identified = true;
                        }
                        7 => return Err(fail(503, "SERVICE_UNAVAILABLE", "QQ 网关要求重连")),
                        9 => {
                            meta.sessionId = None;
                            meta.lastSeq = None;
                            return Err(fail(401, "UNAUTHORIZED", "QQ 网关会话失效"));
                        }
                        0 => {
                            let eventType = packet["t"].as_str().unwrap_or_default();
                            if eventType == "READY" {
                                if let Some(sid) = packet["d"]["session_id"].as_str() {
                                    meta.sessionId = Some(sid.to_owned());
                                    let _ = self.saveMeta(meta);
                                }
                                {
                                    let mut st = self.status.lock();
                                    st.connected = true;
                                    st.phase = "connected".into();
                                    st.lastError = None;
                                }
                                self.syncKvState(meta, true, "connected", accountScope)
                                    .await;
                            } else if eventType == "RESUMED" {
                                {
                                    let mut st = self.status.lock();
                                    st.connected = true;
                                    st.phase = "connected".into();
                                    st.lastError = None;
                                }
                                self.syncKvState(meta, true, "connected", accountScope)
                                    .await;
                            } else {
                                let this = self.clone();
                                let evName = eventType.to_owned();
                                let data = packet["d"].clone();
                                let vaultClone = vault.clone();
                                let accessClone = accessHandle.clone();
                                let originOwned = apiOrigin.to_owned();
                                let scopeOwned = accountScope.map(str::to_owned);
                                let metaOwner = meta.ownerOpenid.clone();
                                tokio::spawn(async move {
                                    this.handleDispatchEvent(
                                        &evName,
                                        &data,
                                        &vaultClone,
                                        &accessClone,
                                        &originOwned,
                                        scopeOwned.as_deref(),
                                        &metaOwner,
                                    )
                                    .await;
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handleDispatchEvent(
        &self,
        eventType: &str,
        d: &Value,
        vault: &Vault,
        accessHandle: &CredentialHandle,
        apiOrigin: &str,
        accountScope: Option<&str>,
        fallbackOwnerOpenid: &str,
    ) {
        let (chatType, targetId, senderId, senderName, trigger) = match eventType {
            "GROUP_AT_MESSAGE_CREATE" => (
                "group",
                d["group_openid"].as_str().unwrap_or_default(),
                d["author"]["member_openid"]
                    .as_str()
                    .or_else(|| d["author"]["id"].as_str())
                    .unwrap_or_default(),
                d["author"]["username"].as_str().unwrap_or("QQ 用户"),
                "mention",
            ),
            "C2C_MESSAGE_CREATE" => (
                "c2c",
                d["author"]["user_openid"]
                    .as_str()
                    .or_else(|| d["author"]["id"].as_str())
                    .unwrap_or_default(),
                d["author"]["user_openid"]
                    .as_str()
                    .or_else(|| d["author"]["id"].as_str())
                    .unwrap_or_default(),
                d["author"]["username"].as_str().unwrap_or("QQ 用户"),
                "mention",
            ),
            "AT_MESSAGE_CREATE" => (
                "channel",
                d["channel_id"].as_str().unwrap_or_default(),
                d["author"]["id"].as_str().unwrap_or_default(),
                d["author"]["username"].as_str().unwrap_or("QQ 用户"),
                "mention",
            ),
            "DIRECT_MESSAGE_CREATE" => (
                "dms",
                d["guild_id"].as_str().unwrap_or_default(),
                d["author"]["id"].as_str().unwrap_or_default(),
                d["author"]["username"].as_str().unwrap_or("QQ 用户"),
                "mention",
            ),
            "GROUP_MESSAGE_CREATE" => (
                "group",
                d["group_openid"].as_str().unwrap_or_default(),
                d["author"]["member_openid"]
                    .as_str()
                    .or_else(|| d["author"]["id"].as_str())
                    .unwrap_or_default(),
                d["author"]["username"].as_str().unwrap_or("QQ 用户"),
                "proactive",
            ),
            _ => return,
        };
        let messageId = d["id"].as_str().unwrap_or_default();
        let text = d["content"].as_str().unwrap_or_default().trim();
        if targetId.is_empty() || messageId.is_empty() || text.is_empty() {
            return;
        }
        self.recordInboundMessage(
            accountScope,
            chatType,
            targetId,
            senderId,
            senderName,
            messageId,
            text,
        )
        .await;

        let cfg = self.readConfig();
        let effectiveOwner = if !cfg.ownerOpenid.is_empty() {
            cfg.ownerOpenid.as_str()
        } else {
            fallbackOwnerOpenid
        };
        // 是否为主人只看已绑定的 ownerOpenid，绝不信任消息文本或昵称。
        let isOwner = !effectiveOwner.is_empty() && senderId == effectiveOwner;

        if trigger == "proactive" {
            if cfg.proactiveReplyProbability == 0
                || !cfg.proactiveGroupWhitelist.iter().any(|g| g == targetId)
            {
                return;
            }
            let roll = (nowMs() % 100) as u32;
            if roll >= cfg.proactiveReplyProbability {
                return;
            }
        } else if cfg.autoReplyProbability == 0 {
            return;
        } else if cfg.autoReplyProbability < 100 {
            let roll = (nowMs() % 100) as u32;
            if roll >= cfg.autoReplyProbability {
                return;
            }
        }

        let Some((botFile, threadFile, modelId)) =
            self.prepareInboundTarget(&cfg, chatType, targetId, !isOwner).await
        else {
            return;
        };

        let chatLabel = match chatType {
            "c2c" => "QQ私聊",
            "group" => "QQ群聊",
            _ => "QQ频道",
        };
        let safeSenderName: String = senderName.chars().take(64).collect();
        let senderObj = Sender {
            id: format!("qqOfficial:{senderId}"),
            name: if safeSenderName.is_empty() {
                "QQ 用户".to_owned()
            } else {
                safeSenderName.clone()
            },
            owner: isOwner,
        };
        let replyInstruction = if trigger == "proactive" {
            "这是白名单群里未 @ 你的发言，本次已命中主动回复概率。请像在群里自然插一句嘴那样简短接话（你的最终文本回复会由系统自动发送到该 QQ 会话，无需手动调用 sendMessage 工具）。"
        } else {
            "请直接用你自己的语气写出要回复给对方的消息正文（简短自然，你的最终文本回复会由系统自动发送到该 QQ 会话，无需手动调用 sendMessage 工具）。"
        };
        let prompt = format!(
            "【收到来自{chatLabel}（QQ 官方机器人）的消息（chatType={chatType}, targetId={targetId}, messageId={messageId}, trigger={trigger}）】\n发送者：{}{}\n内容：{text}\n\n{replyInstruction}",
            serde_json::to_string(&senderObj.name).unwrap_or_else(|_| "\"QQ 用户\"".into()),
            if isOwner { "（主人）" } else { "（不是主人）" },
        );
        let requestId = deterministicUuid(&["connector", &botFile, &threadFile, messageId]);
        let bgTurn = BackgroundTurn {
            requestId,
            file: botFile.clone(),
            thread: threadFile.clone(),
            relay: Relay {
                kind: RelayKind::Bot,
                name: format!("{chatLabel} · {}", senderObj.name),
                content: prompt.clone(),
                file: None,
                direct: false,
                monitor: false,
            },
            prompt,
            modelId,
            thinkingLevel: None,
            contextWindow: None,
            maxOutputTokens: None,
            localClient: false,
            restricted: false,
            externalConnector: true,
            sender: Some(senderObj),
            cloudRelay: None,
            qqGroup: (chatType == "group").then(|| {
                json!({
                    "pluginName": "qqOfficial",
                    "groupId": targetId,
                })
            }),
            depth: None,
            intent: isOwner.then(|| text.to_owned()),
            queryText: Some(text.to_owned()),
        };

        let mut finalText = String::new();
        for attempt in 0..6 {
            let response = self
                .dispatch
                .background(BackgroundRequest::Run(Box::new(bgTurn.clone())))
                .await;
            let status = response.status();
            let Ok(bytes) = to_bytes(response.into_body(), 16 * 1024 * 1024).await else {
                return;
            };
            if !status.is_success() {
                let busy = status == axum::http::StatusCode::CONFLICT;
                if busy && attempt < 5 {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
                return;
            }
            let bodyText = String::from_utf8_lossy(&bytes);
            let mut sawBusy = false;
            let mut assembled = String::new();
            for line in bodyText.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(ev) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                match ev["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(delta) = ev["delta"].as_str() {
                            assembled.push_str(delta);
                        }
                    }
                    Some("done") => {
                        if let Some(t) = ev["text"].as_str()
                            && !t.is_empty()
                        {
                            assembled = t.to_owned();
                        }
                    }
                    Some("error") if ev["code"].as_str() == Some("EBUSY") => {
                        sawBusy = true;
                    }
                    _ => {}
                }
            }
            if sawBusy && attempt < 5 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            finalText = stripThinking(&assembled);
            break;
        }
        if finalText.is_empty() || cfg.readOnly {
            return;
        }
        let outboundText = if cfg.redactSecrets {
            redactOutbound(&finalText)
        } else {
            finalText
        };
        let _ = self
            .sendQqReply(
                vault,
                accessHandle,
                apiOrigin,
                chatType,
                targetId,
                messageId,
                &outboundText,
            )
            .await;
    }

    async fn prepareInboundTarget(
        &self,
        cfg: &QqRuntimeConfig,
        chatType: &str,
        targetId: &str,
        guest: bool,
    ) -> Option<(String, String, String)> {
        let host = self.desktopHost.clone();
        let settings = self.settings.clone();
        let chatTypeOwned = chatType.to_owned();
        let targetOwned = targetId.to_owned();
        let configuredModel = cfg.modelId.clone();
        tokio::task::spawn_blocking(move || {
            let home = host.ensureBotHome().ok()?;
            let reg = host.botRegistry().read().ok()?;
            let singles: Vec<_> = reg
                .bots
                .iter()
                .filter(|(_, m)| m.members.is_none())
                .collect();
            let target = singles
                .iter()
                .find(|(_, m)| {
                    m.plugins
                        .as_ref()
                        .is_some_and(|p| p.tools.iter().any(|t| t == "qqOfficial"))
                })
                .or_else(|| singles.iter().find(|(_, m)| m.preset.as_deref() == Some("fish")))
                .or_else(|| singles.iter().find(|(_, m)| m.isDefault == Some(true)))
                .or_else(|| singles.first())?;
            let botFile = target.0.clone();
            let stem = botFile.strip_suffix(".jsonl")?;
            let hash = shortHash16(&format!(
                "qqOfficial:{chatTypeOwned}:{targetOwned}:{}",
                if guest { "guest" } else { "owner" }
            ));
            let fileName = format!("qqOfficial-{hash}.jsonl");
            let threadPath = format!("qq/{stem}/{fileName}");
            let sessionSubdir = format!(".agent/sessions/qq/{stem}");
            let client = format!("qq-bg-{}", Uuid::new_v4().simple());
            if Leases::open(&home, &client).and_then(|l| l.claim()).is_ok()
                && let Ok(dir) = HistoryDirectory::open(home.to_str()?, &sessionSubdir, &client)
                && !home.join(&sessionSubdir).join(&fileName).exists()
            {
                let _ = dir.create(&fileName, None, &[]);
            }
            let modelId = if !configuredModel.is_empty() {
                configuredModel
            } else {
                settings
                    .read()
                    .ok()
                    .and_then(|root| {
                        root.get("botLastModel")
                            .and_then(|v| v.get("modelId"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    })
                    .unwrap_or_default()
            };
            if modelId.is_empty() {
                return None;
            }
            Some((botFile, threadPath, modelId))
        })
        .await
        .ok()
        .flatten()
    }

    #[allow(clippy::too_many_arguments)]
    async fn sendQqReply(
        &self,
        vault: &Vault,
        accessHandle: &CredentialHandle,
        apiOrigin: &str,
        chatType: &str,
        targetId: &str,
        replyToMessageId: &str,
        text: &str,
    ) -> Result<(), HostFailure> {
        let encoded =
            url::form_urlencoded::byte_serialize(targetId.as_bytes()).collect::<String>();
        let endpoint = match chatType {
            "group" => format!("{apiOrigin}/v2/groups/{encoded}/messages"),
            "c2c" => format!("{apiOrigin}/v2/users/{encoded}/messages"),
            "dms" => format!("{apiOrigin}/dms/{encoded}/messages"),
            _ => format!("{apiOrigin}/channels/{encoded}/messages"),
        };
        let body = serde_json::to_vec(&json!({
            "msg_type": 0,
            "content": text,
            "msg_id": replyToMessageId,
        }))
        .map_err(|_| fail(400, "INVALID_INPUT", "无法构造 QQ 回复正文"))?;
        let mut headers = HashMap::new();
        headers.insert("content-type".to_owned(), "application/json".to_owned());
        headers.insert("accept".to_owned(), "application/json".to_owned());
        let res = vault
            .fetchPlugin(
                accessHandle,
                apiOrigin,
                &endpoint,
                PluginHttpMethod::Post,
                &headers,
                Some(&body),
                maxQqResponseBytes,
            )
            .await
            .map_err(|e| fail(i64::from(e.status()), e.code(), "发送 QQ 回复失败"))?;
        if !(200..300).contains(&res.status) {
            return Err(fail(502, "UPSTREAM_ERROR", "发送 QQ 回复失败"));
        }
        Ok(())
    }
}
