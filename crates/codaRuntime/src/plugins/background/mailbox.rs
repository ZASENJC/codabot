//! N2-B2：`mailbox` 原生后台实例（OAuth 回环回调、旧凭证迁移与原账号/会话绑定核对、5 分钟轮询、投递去重）。
//!
//! 明文 `refresh_token` 与 `access_token` 仅在 `coda_core::credentials::Vault` 内流转，绝不进入 Bun、
//! QuickJS、KV 文件或日志。回调监听复用 `LoopbackRouteManager`（仅绑 `127.0.0.1:0`、每代随机令牌）。
use super::ReadBots;
use crate::plugins::{
    PluginRuntime, currentAccountScope, openPluginKv,
    routes::{HostOauthCallback, LoopbackRouteManager},
    services::{
        mailbox::{DeliveryRequest, MailboxDelivery, deliverToMainCoda},
        outbound,
    },
};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use coda_contracts::{HostFailure, HostId};
use coda_core::{
    credentials::{CredentialHandle, PluginHttpMethod, Vault},
    desktopAccount::DesktopAccountAuthority,
    storage::{ScopedFiles, WriteMode},
};
use parking_lot::Mutex;
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

const pollInterval: Duration = Duration::from_secs(5 * 60);
const maxLegacyStateBytes: usize = 512 * 1024;
const maxMailResponseBytes: usize = 4 * 1024 * 1024;
const outlookAuthorizeUrl: &str =
    "https://login.microsoftonline.com/common/oauth2/v2.0/authorize";
const outlookTokenUrl: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";
const outlookTokenOrigin: &str = "https://login.microsoftonline.com";
const outlookScope: &str = "offline_access User.Read Mail.Read";
const outlookApiOrigin: &str = "https://graph.microsoft.com";
const gmailAuthorizeUrl: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const gmailTokenUrl: &str = "https://oauth2.googleapis.com/token";
const gmailTokenOrigin: &str = "https://oauth2.googleapis.com";
const gmailScope: &str = "https://www.googleapis.com/auth/gmail.readonly";
const gmailApiOrigin: &str = "https://gmail.googleapis.com";
const outlookFields: &str = "id,subject,from,receivedDateTime,isRead";
const metaFileName: &str = "nativeMailboxMeta.json";
const legacyMigratedMarker: &str = "legacyMigrated.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MailProvider {
    Outlook,
    Gmail,
}

impl MailProvider {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "outlook" => Some(Self::Outlook),
            "gmail" => Some(Self::Gmail),
            _ => None,
        }
    }

    fn tokenUrl(self) -> &'static str {
        match self {
            Self::Outlook => outlookTokenUrl,
            Self::Gmail => gmailTokenUrl,
        }
    }

    fn tokenOrigin(self) -> &'static str {
        match self {
            Self::Outlook => outlookTokenOrigin,
            Self::Gmail => gmailTokenOrigin,
        }
    }

    pub(crate) fn apiOrigin(self) -> &'static str {
        match self {
            Self::Outlook => outlookApiOrigin,
            Self::Gmail => gmailApiOrigin,
        }
    }

    fn authorizeUrl(self) -> &'static str {
        match self {
            Self::Outlook => outlookAuthorizeUrl,
            Self::Gmail => gmailAuthorizeUrl,
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::Outlook => outlookScope,
            Self::Gmail => gmailScope,
        }
    }

    fn clientConfig(self) -> (String, Option<String>) {
        match self {
            Self::Outlook => (
                mailSetting(
                    "CODA_MAIL_OUTLOOK_CLIENT_ID",
                    option_env!("CODA_MAIL_OUTLOOK_CLIENT_ID"),
                )
                .unwrap_or_default(),
                None,
            ),
            Self::Gmail => (
                mailSetting(
                    "CODA_MAIL_GMAIL_CLIENT_ID",
                    option_env!("CODA_MAIL_GMAIL_CLIENT_ID"),
                )
                .unwrap_or_default(),
                mailSetting(
                    "CODA_MAIL_GMAIL_CLIENT_SECRET",
                    option_env!("CODA_MAIL_GMAIL_CLIENT_SECRET"),
                ),
            ),
        }
    }
}

// 发行方在构建桌面前配置（对应 `CODA_MAIL_*` 构建时环境变量），启动时的非空环境变量可覆盖构建值。
fn mailSetting(name: &str, built: Option<&'static str>) -> Option<String> {
    let clean = |value: &str| Some(value.trim().to_owned()).filter(|value| !value.is_empty());
    std::env::var(name)
        .ok()
        .and_then(|value| clean(&value))
        .or_else(|| built.and_then(clean))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum MailRule {
    All,
    Off,
    Sender { value: String },
    Domain { value: String },
    Subject { value: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MailboxMeta {
    file: String,
    provider: MailProvider,
    address: String,
    bindingId: String,
    refreshHandle: String,
    #[serde(default)]
    accessHandle: Option<String>,
    #[serde(default)]
    accountScope: Option<String>,
    rule: MailRule,
    since: String,
    cursor: String,
    #[serde(default)]
    page: Option<String>,
    #[serde(default)]
    recovering: bool,
    #[serde(default)]
    expired: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyMailState {
    file: String,
    provider: MailProvider,
    address: String,
    bindingId: String,
    refresh: String,
    rule: MailRule,
    since: String,
    cursor: String,
    #[serde(default)]
    page: Option<String>,
    #[serde(default)]
    recovering: Option<bool>,
    #[serde(default)]
    expired: Option<bool>,
}

struct PendingOauth {
    file: String,
    callback: Arc<HostOauthCallback>,
    cancel: CancellationToken,
}

pub(crate) struct MailboxAccountInfo {
    pub provider: MailProvider,
    pub address: String,
}

struct MailMessage {
    id: String,
    subject: String,
    sender: String,
    at: String,
}

pub(crate) struct MailboxBackground {
    dataRoot: PathBuf,
    profile: String,
    runtime: Arc<PluginRuntime>,
    readBots: ReadBots,
    delivery: Arc<dyn MailboxDelivery>,
    routes: Arc<LoopbackRouteManager>,
    account: Option<Arc<DesktopAccountAuthority>>,
    opLock: AsyncMutex<()>,
    pending: Mutex<Option<PendingOauth>>,
    lastFailure: Mutex<String>,
    nextPollAt: Mutex<Option<Instant>>,
    polling: Mutex<bool>,
}

fn fail(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

fn randomBase64Url(len: usize) -> Result<Zeroizing<String>, HostFailure> {
    let mut bytes = vec![0u8; len];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法生成随机参数"))?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(&bytes)))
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

fn matchesRule(rule: &MailRule, mail: &MailMessage) -> bool {
    match rule {
        MailRule::All => true,
        MailRule::Off => false,
        MailRule::Sender { value } => mail.sender.eq_ignore_ascii_case(value),
        MailRule::Domain { value } => mail
            .sender
            .split_once('@')
            .is_some_and(|(_, domain)| domain.eq_ignore_ascii_case(value)),
        MailRule::Subject { value } => mail
            .subject
            .to_lowercase()
            .contains(&value.to_lowercase()),
    }
}

fn parseIsoMs(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn parseOutlookMessage(raw: &Value) -> Option<MailMessage> {
    let id = raw["id"].as_str()?.to_owned();
    let subject = raw["subject"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("（无主题）")
        .to_owned();
    let sender = raw["from"]["emailAddress"]["address"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let at = raw["receivedDateTime"].as_str()?.to_owned();
    Some(MailMessage {
        id,
        subject,
        sender,
        at,
    })
}

fn extractEmailFromHeader(from: &str) -> String {
    if let Some(start) = from.rfind('<')
        && let Some(end) = from[start + 1..].find('>')
    {
        return from[start + 1..start + 1 + end].trim().to_owned();
    }
    from.trim().to_owned()
}

impl MailboxBackground {
    pub(crate) fn new(
        dataRoot: PathBuf,
        profile: String,
        runtime: Arc<PluginRuntime>,
        readBots: ReadBots,
        delivery: Arc<dyn MailboxDelivery>,
        routes: Arc<LoopbackRouteManager>,
        account: Option<Arc<DesktopAccountAuthority>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            dataRoot,
            profile,
            runtime,
            readBots,
            delivery,
            routes,
            account,
            opLock: AsyncMutex::new(()),
            pending: Mutex::new(None),
            lastFailure: Mutex::new(String::new()),
            nextPollAt: Mutex::new(None),
            polling: Mutex::new(false),
        })
    }

    fn toolDataDir(&self) -> PathBuf {
        self.dataRoot.join("toolData").join("mailbox")
    }

    fn openVault(&self, accountScope: Option<&str>) -> Result<Vault, HostFailure> {
        let account = accountScope.unwrap_or("local");
        Vault::plugin(&self.profile, "mailbox", "mailbox", account)
            .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法打开邮箱凭据库"))
    }

    fn defaultMainCodaFile(&self) -> Option<String> {
        let reg = (self.readBots)()?;
        reg.bots
            .into_iter()
            .find(|(_, meta)| meta.isDefault == Some(true) && meta.members.is_none())
            .map(|(file, _)| file)
    }

    fn readMeta(&self) -> Option<MailboxMeta> {
        let dir = self.toolDataDir();
        let files = ScopedFiles::openUnleased(&dir).ok()?;
        let bytes = files.read(metaFileName, maxLegacyStateBytes).ok()?;
        serde_json::from_slice::<MailboxMeta>(&bytes).ok()
    }

    fn saveMeta(&self, meta: &MailboxMeta) -> Result<(), HostFailure> {
        let dir = self.toolDataDir();
        std::fs::create_dir_all(&dir)
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法创建邮箱数据目录"))?;
        let files = ScopedFiles::openUnleased(&dir)
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法访问邮箱数据目录"))?;
        let bytes = serde_json::to_vec_pretty(meta)
            .map_err(|_| fail(500, "INTERNAL", "无法序列化邮箱状态"))?;
        files
            .write(metaFileName, &bytes, WriteMode::Atomic, None)
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法保存邮箱状态"))?;
        Ok(())
    }

    fn removeMeta(&self) {
        if let Ok(files) = ScopedFiles::openUnleased(&self.toolDataDir()) {
            let _ = files.remove(metaFileName, false);
        }
    }

    fn hasLegacyMigratedMarker(&self) -> bool {
        let files = match ScopedFiles::openUnleased(&self.toolDataDir()) {
            Ok(files) => files,
            Err(err) => return err.code() != "ENOENT",
        };
        match files.stat(legacyMigratedMarker) {
            Ok(_) => true,
            Err(err) => err.code() != "ENOENT",
        }
    }

    fn markLegacyMigrated(&self) -> Result<(), HostFailure> {
        let dir = self.toolDataDir();
        std::fs::create_dir_all(&dir)
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法创建邮箱数据目录"))?;
        let files = ScopedFiles::openUnleased(&dir)
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法访问邮箱数据目录"))?;
        files
            .write(
                legacyMigratedMarker,
                br#"{"migrated":true}"#,
                WriteMode::Atomic,
                None,
            )
            .map_err(|_| fail(503, "STORAGE_UNAVAILABLE", "无法写入邮箱迁移标记"))?;
        Ok(())
    }

    /// 同步 `mailbox.account` 与 `mailbox.rule` 到插件实例 KV（复用 `coda_host::KvStore`），
    /// 使 v2 工具的 `search`/`read`/`setRule` 与后台轮询共享同一份键值。
    async fn syncPluginKv(&self, meta: Option<&MailboxMeta>, accountScope: Option<&str>) {
        let Ok(kv) = openPluginKv(
            &self.dataRoot.join("pluginKv"),
            &self.profile,
            "mailbox",
            "mailbox",
            accountScope,
        ) else {
            return;
        };
        match meta {
            Some(m) => {
                if let Some(ref handle) = m.accessHandle {
                    let payload = json!({
                        "provider": m.provider,
                        "address": m.address,
                        "accountHandle": handle,
                    });
                    let _ = kv.setValue("mailbox.account", payload).await;
                }
                if let Ok(ruleVal) = serde_json::to_value(&m.rule) {
                    let _ = kv.setValue("mailbox.rule", ruleVal).await;
                }
            }
            None => {
                let _ = kv.removeValue("mailbox.account").await;
                let _ = kv.removeValue("mailbox.rule").await;
            }
        }
    }

    /// 从插件实例 `KvStore` 读取用户通过 `mailbox` v2 工具 `setRule` 更新的最新通知规则。
    async fn readRuleOverride(&self, accountScope: Option<&str>) -> Option<MailRule> {
        let kv = openPluginKv(
            &self.dataRoot.join("pluginKv"),
            &self.profile,
            "mailbox",
            "mailbox",
            accountScope,
        )
        .ok()?;
        let val = kv.getValue("mailbox.rule").await.ok().flatten()?;
        serde_json::from_value::<MailRule>(val).ok()
    }

    /// 旧版 Bun 加密状态（`mailboxKey` + `mailboxState`）无损迁移到 OS 钥匙串：
    /// 严格核对原主 Coda 会话绑定（`legacy.file == defaultMainCodaFile`），不跨会话或跨账号迁移；
    /// 迁移后写入 `legacyMigrated.json` 标记，断开邮箱时保留该标记，避免旧备份重新复活。
    async fn migrateLegacyIfNeeded(
        &self,
        defaultFile: &str,
        accountScope: Option<&str>,
    ) -> Result<Option<MailboxMeta>, HostFailure> {
        if let Some(meta) = self.readMeta() {
            return Ok(Some(meta));
        }
        if self.hasLegacyMigratedMarker() {
            return Ok(None);
        }
        let dir = self.toolDataDir();
        let Ok(files) = ScopedFiles::openUnleased(&dir) else {
            return Ok(None);
        };
        let (Ok(keyBytes), Ok(sealed)) = (
            files.read("mailboxKey", 64),
            files.read("mailboxState", maxLegacyStateBytes),
        ) else {
            return Ok(None);
        };
        if keyBytes.len() != 32 || sealed.len() < 28 {
            return Ok(None);
        }
        let unbound = UnboundKey::new(&AES_256_GCM, &keyBytes)
            .map_err(|_| fail(500, "INTERNAL", "旧邮箱密钥格式无效"))?;
        let key = LessSafeKey::new(unbound);
        let mut nonceBytes = [0u8; 12];
        nonceBytes.copy_from_slice(&sealed[..12]);
        let mut ciphertext = Vec::with_capacity(sealed.len() - 12);
        ciphertext.extend_from_slice(&sealed[28..]);
        ciphertext.extend_from_slice(&sealed[12..28]);
        let plaintext = key
            .open_in_place(Nonce::assume_unique_for_key(nonceBytes), Aad::empty(), &mut ciphertext)
            .map_err(|_| fail(500, "INTERNAL", "旧邮箱状态解密失败"))?;
        let legacy: LegacyMailState = serde_json::from_slice(plaintext)
            .map_err(|_| fail(500, "INTERNAL", "旧邮箱状态格式无效"))?;
        // 核对原会话绑定：不是当前主 Coda 私聊时拒绝迁移凭据，返回空以保持分离状态。
        if legacy.file != defaultFile {
            return Ok(None);
        }
        let vault = self.openVault(accountScope)?;
        let tokenOrigin = legacy.provider.tokenOrigin().to_owned();
        let refresh = Zeroizing::new(legacy.refresh);
        let refreshHandle = tokio::task::spawn_blocking(move || vault.bind(&tokenOrigin, &refresh))
            .await
            .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "凭据迁移任务中断"))?
            .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法将旧邮箱凭据迁入钥匙串"))?;
        let meta = MailboxMeta {
            file: legacy.file,
            provider: legacy.provider,
            address: legacy.address,
            bindingId: legacy.bindingId,
            refreshHandle: refreshHandle.toWire(),
            accessHandle: None,
            accountScope: accountScope.map(str::to_owned),
            rule: legacy.rule,
            since: legacy.since,
            cursor: legacy.cursor,
            page: legacy.page,
            recovering: legacy.recovering.unwrap_or(false),
            expired: legacy.expired.unwrap_or(false),
        };
        self.saveMeta(&meta)?;
        self.markLegacyMigrated()?;
        self.syncPluginKv(Some(&meta), accountScope).await;
        Ok(Some(meta))
    }

    pub(crate) async fn cancelPendingOauth(&self) {
        let taken = self.pending.lock().take();
        *self.lastFailure.lock() = String::new();
        if let Some(pending) = taken {
            pending.cancel.cancel();
            pending.callback.close().await;
        }
    }

    pub(crate) async fn stop(&self) {
        self.cancelPendingOauth().await;
        *self.nextPollAt.lock() = None;
    }

    /// 供设置管理入口或 N4-H1 调用的统一 `manage` 动作：`status` / `connect` / `cancel` / `disconnect` / `sync`。
    pub(crate) async fn manage(
        self: &Arc<Self>,
        action: &str,
        input: &serde_json::Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        let Some(defaultFile) = self.defaultMainCodaFile() else {
            return Err(fail(404, "NOT_FOUND", "主 Coda 会话不存在"));
        };
        let accountScope = currentAccountScope(self.account.as_deref()).await;
        if action == "status" {
            let meta = self
                .migrateLegacyIfNeeded(&defaultFile, accountScope.as_deref())
                .await?;
            let isPending = self
                .pending
                .lock()
                .as_ref()
                .is_some_and(|p| p.file == defaultFile && !p.cancel.is_cancelled());
            let error = self.lastFailure.lock().clone();
            let sameBinding = meta
                .as_ref()
                .is_some_and(|m| m.file == defaultFile && m.accountScope == accountScope);
            let providers: Vec<&str> = [MailProvider::Outlook, MailProvider::Gmail]
                .into_iter()
                .filter(|p| !p.clientConfig().0.is_empty())
                .map(|p| match p {
                    MailProvider::Outlook => "outlook",
                    MailProvider::Gmail => "gmail",
                })
                .collect();
            return Ok(json!({
                "pending": isPending,
                "error": error,
                "address": sameBinding.then(|| meta.as_ref().map(|m| m.address.clone())).flatten(),
                "expired": meta.as_ref().map(|m| m.expired),
                "detached": meta.is_some() && !sameBinding,
                "rule": sameBinding.then(|| meta.as_ref().map(|m| &m.rule)).flatten(),
                "providers": providers,
            }));
        }

        let _guard = self.opLock.lock().await;
        match action {
            "cancel" => {
                self.cancelPendingOauth().await;
                Ok(json!({ "ok": true }))
            }
            "disconnect" => {
                self.stop().await;
                // 先落盘防复活标记并向上传播写入失败，确认成功后再删凭据句柄与 meta，避免失败时旧备份复活。
                self.markLegacyMigrated()?;
                if let Some(meta) = self.readMeta()
                    && let Ok(vault) = self.openVault(meta.accountScope.as_deref())
                {
                    if let Ok(h) = CredentialHandle::fromWire(&meta.refreshHandle) {
                        let _ = vault.remove(&h);
                    }
                    if let Some(ref ah) = meta.accessHandle
                        && let Ok(h) = CredentialHandle::fromWire(ah)
                    {
                        let _ = vault.remove(&h);
                    }
                }
                self.removeMeta();
                self.syncPluginKv(None, accountScope.as_deref()).await;
                Ok(json!({ "ok": true }))
            }
            "connect" => {
                let Some(provider) = input
                    .get("provider")
                    .and_then(Value::as_str)
                    .and_then(MailProvider::parse)
                else {
                    return Err(fail(400, "INVALID_INPUT", "无效的邮箱服务商"));
                };
                self.startOauth(provider, defaultFile, accountScope).await
            }
            "sync" => {
                self.syncNow(&defaultFile, accountScope.as_deref()).await?;
                Ok(json!({ "ok": true }))
            }
            _ => Err(fail(400, "INVALID_INPUT", "未知邮箱操作")),
        }
    }

    async fn startOauth(
        self: &Arc<Self>,
        provider: MailProvider,
        defaultFile: String,
        accountScope: Option<String>,
    ) -> Result<Value, HostFailure> {
        let (clientId, clientSecret) = provider.clientConfig();
        if clientId.is_empty() {
            return Err(fail(400, "INVALID_INPUT", "此版本尚未配置该邮箱的 OAuth 应用"));
        }
        if self.readMeta().is_some() {
            return Err(fail(409, "CONFLICT", "请先断开已有邮箱"));
        }
        self.cancelPendingOauth().await;
        let stateToken = randomBase64Url(32)?;
        let verifier = randomBase64Url(48)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let (hostName, routePath) = match provider {
            MailProvider::Gmail => ("127.0.0.1", "/"),
            MailProvider::Outlook => ("localhost", "/mailbox"),
        };
        let flowCancel = CancellationToken::new();
        let claimed = Arc::new(Mutex::new(false));
        let callbackSlot: Arc<Mutex<Option<Arc<HostOauthCallback>>>> = Arc::new(Mutex::new(None));

        let this = self.clone();
        let expectedState = stateToken.clone();
        let verifierForCb = verifier.clone();
        let clientIdForCb = clientId.clone();
        let clientSecretForCb = clientSecret.clone();
        let fileForCb = defaultFile.clone();
        let accountForCb = accountScope.clone();
        let cancelForCb = flowCancel.clone();
        let cbSlotForHandler = callbackSlot.clone();

        let onCallback = Arc::new(move |query: HashMap<String, String>| {
            let this = this.clone();
            let expectedState = expectedState.clone();
            let verifier = verifierForCb.clone();
            let clientId = clientIdForCb.clone();
            let clientSecret = clientSecretForCb.clone();
            let file = fileForCb.clone();
            let accountScope = accountForCb.clone();
            let cancel = cancelForCb.clone();
            let claimed = claimed.clone();
            let cbSlot = cbSlotForHandler.clone();
            Box::pin(async move {
                let receivedState = query.get("state").map(String::as_str).unwrap_or("");
                let stateMatch = !expectedState.is_empty()
                    && bool::from(
                        expectedState
                            .as_bytes()
                            .ct_eq(receivedState.as_bytes()),
                    );
                if cancel.is_cancelled() || !stateMatch {
                    return (StatusCode::BAD_REQUEST, "无效的邮箱授权回调".to_owned());
                }
                {
                    let mut guard = claimed.lock();
                    if *guard {
                        return (StatusCode::BAD_REQUEST, "无效的邮箱授权回调".to_owned());
                    }
                    *guard = true;
                }
                let redirectUri = cbSlot
                    .lock()
                    .as_ref()
                    .map(|c| c.callbackUrl.clone())
                    .unwrap_or_default();
                let outcome = async {
                    if query.contains_key("error") {
                        return Err(fail(400, "INVALID_INPUT", "邮箱授权未完成"));
                    }
                    let code = query
                        .get("code")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| fail(400, "INVALID_INPUT", "邮箱授权未完成"))?;
                    this.completeOauthExchange(
                        provider,
                        &file,
                        accountScope.as_deref(),
                        &clientId,
                        clientSecret.as_deref(),
                        code,
                        &redirectUri,
                        &verifier,
                    )
                    .await
                }
                .await;
                cancel.cancel();
                let cb = cbSlot.lock().take();
                if let Some(cb) = cb {
                    tokio::spawn(async move { cb.close().await });
                }
                this.pending.lock().take();
                match outcome {
                    Ok(()) => (StatusCode::OK, "邮箱已连接，可以返回 Coda。".to_owned()),
                    Err(_) => {
                        *this.lastFailure.lock() = "邮箱授权未完成，请重新连接。".to_owned();
                        (
                            StatusCode::BAD_REQUEST,
                            "邮箱授权未完成，请返回 Coda 重试。".to_owned(),
                        )
                    }
                }
            }) as coda_host::BoxFuture<'static, (StatusCode, String)>
        });

        let callback = Arc::new(
            self.routes
                .openOauthCallback("mailbox", hostName, routePath, onCallback)
                .await?,
        );
        *callbackSlot.lock() = Some(callback.clone());
        *self.pending.lock() = Some(PendingOauth {
            file: defaultFile,
            callback: callback.clone(),
            cancel: flowCancel,
        });

        let mut url = url::Url::parse(provider.authorizeUrl())
            .map_err(|_| fail(500, "INTERNAL", "邮箱授权地址无效"))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("client_id", &clientId);
            pairs.append_pair("redirect_uri", &callback.callbackUrl);
            pairs.append_pair("response_type", "code");
            pairs.append_pair("scope", provider.scope());
            pairs.append_pair("state", &stateToken);
            pairs.append_pair("code_challenge", &challenge);
            pairs.append_pair("code_challenge_method", "S256");
            match provider {
                MailProvider::Gmail => {
                    pairs.append_pair("access_type", "offline");
                    pairs.append_pair("prompt", "consent");
                }
                MailProvider::Outlook => {
                    pairs.append_pair("prompt", "select_account");
                }
            }
        }
        Ok(json!({ "url": url.as_str() }))
    }

    #[allow(clippy::too_many_arguments)]
    async fn completeOauthExchange(
        &self,
        provider: MailProvider,
        file: &str,
        accountScope: Option<&str>,
        clientId: &str,
        clientSecret: Option<&str>,
        code: &str,
        redirectUri: &str,
        verifier: &str,
    ) -> Result<(), HostFailure> {
        let _guard = self.opLock.lock().await;
        if self.readMeta().is_some() {
            return Err(fail(409, "CONFLICT", "已有邮箱连接"));
        }
        let client = outbound::trusted()?;
        let mut form: Vec<(&str, &str)> = vec![
            ("client_id", clientId),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirectUri),
            ("code_verifier", verifier),
        ];
        if let Some(secret) = clientSecret {
            form.push(("client_secret", secret));
        }
        let encoded = Zeroizing::new(
            url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(form.iter().copied())
                .finish(),
        );
        let resp = tokio::time::timeout(
            Duration::from_secs(20),
            client
                .post(provider.tokenUrl())
                .header("content-type", "application/x-www-form-urlencoded")
                .header("accept", "application/json")
                .body(encoded.as_bytes().to_vec())
                .send(),
        )
        .await
        .map_err(|_| fail(504, "TIMEOUT", "邮箱授权换取令牌超时"))?
        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "邮箱授权换取令牌失败"))?;
        if !resp.status().is_success() {
            return Err(fail(502, "UPSTREAM_ERROR", "邮箱授权换取令牌失败"));
        }
        let bytes = outbound::body(resp, 512 * 1024).await?;
        let tokenJson: Value = serde_json::from_slice(&bytes)
            .map_err(|_| fail(502, "UPSTREAM_ERROR", "邮箱令牌响应无效"))?;
        let accessToken = Zeroizing::new(
            tokenJson["access_token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| fail(502, "UPSTREAM_ERROR", "邮箱未返回访问令牌"))?
                .to_owned(),
        );
        let refreshToken = Zeroizing::new(
            tokenJson["refresh_token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| fail(400, "INVALID_INPUT", "邮箱未授予离线读取权限"))?
                .to_owned(),
        );
        let vault = self.openVault(accountScope)?;
        let tokenOrigin = provider.tokenOrigin().to_owned();
        let apiOrigin = provider.apiOrigin().to_owned();
        let vaultForBind = vault.clone();
        let (refreshHandle, accessHandle) = tokio::task::spawn_blocking(move || {
            let r = vaultForBind.bind(&tokenOrigin, &refreshToken)?;
            let a = vaultForBind.bind(&apiOrigin, &accessToken)?;
            Ok::<_, coda_core::credentials::VaultError>((r, a))
        })
        .await
        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "凭据保存任务中断"))?
        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法保存邮箱凭据到钥匙串"))?;

        let (address, cursor) = self.fetchIdentity(&vault, provider, &accessHandle).await?;
        let meta = MailboxMeta {
            file: file.to_owned(),
            provider,
            address,
            bindingId: Uuid::new_v4().to_string(),
            refreshHandle: refreshHandle.toWire(),
            accessHandle: Some(accessHandle.toWire()),
            accountScope: accountScope.map(str::to_owned),
            rule: MailRule::All,
            since: Utc::now().to_rfc3339(),
            cursor,
            page: None,
            recovering: false,
            expired: false,
        };
        self.saveMeta(&meta)?;
        self.syncPluginKv(Some(&meta), accountScope).await;
        Ok(())
    }

    async fn apiGetJson(
        &self,
        vault: &Vault,
        provider: MailProvider,
        accessHandle: &CredentialHandle,
        url: &str,
    ) -> Result<(u16, Value), HostFailure> {
        let mut headers = HashMap::new();
        headers.insert("accept".to_owned(), "application/json".to_owned());
        if provider == MailProvider::Outlook {
            headers.insert(
                "prefer".to_owned(),
                "outlook.body-content-type=\"text\", IdType=\"ImmutableId\", odata.maxpagesize=50"
                    .to_owned(),
            );
        }
        let result = vault
            .fetchPlugin(
                accessHandle,
                provider.apiOrigin(),
                url,
                PluginHttpMethod::Get,
                &headers,
                None,
                maxMailResponseBytes,
            )
            .await
            .map_err(|e| fail(i64::from(e.status()), e.code(), "邮箱上游请求失败"))?;
        let status = result.status;
        if !(200..300).contains(&status) {
            return Ok((status, Value::Null));
        }
        let parsed: Value = serde_json::from_slice(&result.body)
            .map_err(|_| fail(502, "UPSTREAM_ERROR", "邮箱上游返回无效 JSON"))?;
        Ok((status, parsed))
    }

    async fn fetchIdentity(
        &self,
        vault: &Vault,
        provider: MailProvider,
        accessHandle: &CredentialHandle,
    ) -> Result<(String, String), HostFailure> {
        match provider {
            MailProvider::Gmail => {
                let (status, profile) = self
                    .apiGetJson(
                        vault,
                        provider,
                        accessHandle,
                        "https://gmail.googleapis.com/gmail/v1/users/me/profile",
                    )
                    .await?;
                if !(200..300).contains(&status) {
                    return Err(fail(502, "UPSTREAM_ERROR", "读取 Gmail 账号信息失败"));
                }
                let email = profile["emailAddress"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| fail(502, "UPSTREAM_ERROR", "Gmail 缺少邮箱地址"))?
                    .to_owned();
                let cursor = profile["historyId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| fail(502, "UPSTREAM_ERROR", "Gmail 缺少同步游标"))?
                    .to_owned();
                Ok((email, cursor))
            }
            MailProvider::Outlook => {
                let (status, profile) = self
                    .apiGetJson(
                        vault,
                        provider,
                        accessHandle,
                        "https://graph.microsoft.com/v1.0/me?$select=mail,userPrincipalName",
                    )
                    .await?;
                if !(200..300).contains(&status) {
                    return Err(fail(502, "UPSTREAM_ERROR", "读取 Outlook 账号信息失败"));
                }
                let address = profile["mail"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        profile["userPrincipalName"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                    })
                    .ok_or_else(|| fail(502, "UPSTREAM_ERROR", "Outlook 缺少邮箱地址"))?
                    .to_owned();
                Ok((address, String::new()))
            }
        }
    }

    async fn fetchGmailHeaders(
        &self,
        vault: &Vault,
        accessHandle: &CredentialHandle,
        ids: Vec<String>,
    ) -> Result<Vec<MailMessage>, HostFailure> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for id in ids {
            if !seen.insert(id.clone()) || id.is_empty() || id == "." || id == ".." {
                continue;
            }
            let encoded = url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>();
            let url = format!(
                "https://gmail.googleapis.com/gmail/v1/users/me/messages/{encoded}?format=metadata&metadataHeaders=From&metadataHeaders=Subject"
            );
            let (status, msg) = self
                .apiGetJson(vault, MailProvider::Gmail, accessHandle, &url)
                .await?;
            if status == 404 {
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(fail(502, "UPSTREAM_ERROR", "读取 Gmail 邮件头失败"));
            }
            let labels = msg["labelIds"].as_array();
            let inInbox = labels.is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("INBOX")));
            if !inInbox {
                continue;
            }
            let headers = msg["payload"]["headers"].as_array();
            let header = |target: &str| -> String {
                headers
                    .and_then(|list| {
                        list.iter().find(|h| {
                            h["name"]
                                .as_str()
                                .is_some_and(|n| n.eq_ignore_ascii_case(target))
                        })
                    })
                    .and_then(|h| h["value"].as_str())
                    .unwrap_or_default()
                    .to_owned()
            };
            let from = header("from");
            let subject = header("subject");
            let internalMs = msg["internalDate"]
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            let at = chrono::DateTime::from_timestamp_millis(internalMs)
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| Utc::now().to_rfc3339());
            out.push(MailMessage {
                id,
                subject: if subject.is_empty() {
                    "（无主题）".to_owned()
                } else {
                    subject
                },
                sender: extractEmailFromHeader(&from),
                at,
            });
        }
        Ok(out)
    }

    /// 由 `BotScheduler` 单一时钟触发（默认每 5 分钟执行一次；`EBUSY` 时立即清空退避以尽快重试）。
    pub(crate) async fn pollIfDue(self: &Arc<Self>) {
        if !self.runtime.isPluginEnabled("mailbox") {
            return;
        }
        {
            let mut next = self.nextPollAt.lock();
            if next.is_some_and(|t| Instant::now() < t) {
                return;
            }
            let mut busy = self.polling.lock();
            if *busy {
                return;
            }
            *busy = true;
            *next = Some(Instant::now() + pollInterval);
        }
        let this = self.clone();
        tokio::spawn(async move {
            let outcome = async {
                let Some(defaultFile) = this.defaultMainCodaFile() else {
                    return Ok(());
                };
                let accountScope = currentAccountScope(this.account.as_deref()).await;
                let _guard = this.opLock.lock().await;
                this.syncNow(&defaultFile, accountScope.as_deref()).await
            }
            .await;
            if let Err(err) = outcome {
                if err.code.as_str() == "EBUSY" || err.status == 409 {
                    *this.nextPollAt.lock() = None;
                } else {
                    tracing::warn!("邮箱提醒检查失败（{}）", err.code.as_str());
                }
            }
            *this.polling.lock() = false;
        });
    }

    async fn refreshAccessTokenLocked(
        &self,
        meta: &mut MailboxMeta,
        vault: &Vault,
        accountScope: Option<&str>,
    ) -> Result<CredentialHandle, HostFailure> {
        let (clientId, clientSecret) = meta.provider.clientConfig();
        if clientId.is_empty() {
            return Err(fail(400, "INVALID_INPUT", "此版本尚未配置该邮箱的 OAuth 应用"));
        }
        let refreshHandle = CredentialHandle::fromWire(&meta.refreshHandle)
            .map_err(|_| fail(500, "INTERNAL", "邮箱刷新凭据句柄无效"))?;
        let refreshed = vault
            .exchangeOauthRefresh(
                &refreshHandle,
                meta.provider.tokenUrl(),
                &clientId,
                clientSecret.as_deref(),
                meta.provider.apiOrigin(),
            )
            .await
            .map_err(|e| fail(i64::from(e.status()), e.code(), "邮箱令牌刷新失败"))?;
        if refreshed.invalidGrant {
            meta.expired = true;
            self.saveMeta(meta)?;
            return Err(fail(401, "UNAUTHORIZED", "邮箱授权已失效，请重新连接"));
        }
        let oldRefresh = refreshed.rotatedRefreshHandle.as_ref().map(|_| refreshHandle);
        if let Some(rotated) = refreshed.rotatedRefreshHandle {
            meta.refreshHandle = rotated.toWire();
        }
        let Some(accessHandle) = refreshed.accessHandle else {
            return Err(fail(502, "UPSTREAM_ERROR", "邮箱令牌刷新失败"));
        };
        let oldAccess = meta
            .accessHandle
            .as_deref()
            .and_then(|raw| CredentialHandle::fromWire(raw).ok());
        meta.accessHandle = Some(accessHandle.toWire());
        // 先原子落盘新 meta，确认持久化成功后再删除旧钥匙串句柄，避免写盘失败丢失刷新令牌。
        self.saveMeta(meta)?;
        if let Some(old) = oldRefresh {
            let _ = vault.remove(&old);
        }
        if let Some(old) = oldAccess {
            let _ = vault.remove(&old);
        }
        self.syncPluginKv(Some(meta), accountScope).await;
        Ok(accessHandle)
    }

    async fn resolveActiveMeta(
        &self,
        accountScope: Option<&str>,
        expectedFile: Option<&str>,
    ) -> Result<(String, MailboxMeta), HostFailure> {
        let Some(defaultFile) = self.defaultMainCodaFile() else {
            return Err(fail(404, "NOT_FOUND", "主 Coda 会话不存在"));
        };
        if expectedFile.is_some_and(|file| file != defaultFile) {
            return Err(fail(403, "FORBIDDEN", "邮箱仅供本机主 Coda 私聊使用"));
        }
        let Some(meta) = self
            .migrateLegacyIfNeeded(&defaultFile, accountScope)
            .await?
        else {
            return Err(fail(
                400,
                "INVALID_INPUT",
                "邮箱尚未连接，请先在「设置 → 插件与 MCP → 插件市场 → 邮箱」中完成授权连接",
            ));
        };
        if meta.file != defaultFile || meta.accountScope.as_deref() != accountScope {
            return Err(fail(
                403,
                "FORBIDDEN",
                "邮箱绑定与当前主 Coda 会话不一致，请断开后重新连接",
            ));
        }
        if meta.expired {
            return Err(fail(
                401,
                "UNAUTHORIZED",
                "邮箱授权已失效，请先在「设置 → 插件与 MCP → 插件市场 → 邮箱」中重新授权连接",
            ));
        }
        Ok((defaultFile, meta))
    }

    pub(crate) async fn connectedAccount(
        &self,
        accountScope: Option<&str>,
        expectedFile: Option<&str>,
    ) -> Result<MailboxAccountInfo, HostFailure> {
        let _guard = self.opLock.lock().await;
        let (_, meta) = self.resolveActiveMeta(accountScope, expectedFile).await?;
        Ok(MailboxAccountInfo {
            provider: meta.provider,
            address: meta.address,
        })
    }

    pub(crate) async fn fetchApiJson(
        &self,
        accountScope: Option<&str>,
        expectedFile: Option<&str>,
        url: &str,
    ) -> Result<Value, HostFailure> {
        let _guard = self.opLock.lock().await;
        let (_, mut meta) = self.resolveActiveMeta(accountScope, expectedFile).await?;
        let vault = self.openVault(accountScope)?;
        let handle = match meta
            .accessHandle
            .as_deref()
            .and_then(|raw| CredentialHandle::fromWire(raw).ok())
        {
            Some(existing) => existing,
            None => {
                self.refreshAccessTokenLocked(&mut meta, &vault, accountScope)
                    .await?
            }
        };
        let (mut status, mut body) = self.apiGetJson(&vault, meta.provider, &handle, url).await?;
        if status == 401 {
            let refreshed = self
                .refreshAccessTokenLocked(&mut meta, &vault, accountScope)
                .await?;
            (status, body) = self
                .apiGetJson(&vault, meta.provider, &refreshed, url)
                .await?;
        }
        if !(200..300).contains(&status) {
            return Err(fail(
                502,
                "UPSTREAM_ERROR",
                format!("邮箱上游接口返回异常状态（HTTP {status}）"),
            ));
        }
        if !body.is_object() {
            return Err(fail(502, "UPSTREAM_ERROR", "邮箱上游接口返回了无效 JSON"));
        }
        Ok(body)
    }

    pub(crate) async fn updateRule(
        &self,
        accountScope: Option<&str>,
        rule: MailRule,
    ) -> Result<(), HostFailure> {
        let _guard = self.opLock.lock().await;
        if let Ok(kv) = openPluginKv(
            &self.dataRoot.join("pluginKv"),
            &self.profile,
            "mailbox",
            "mailbox",
            accountScope,
        ) && let Ok(ruleVal) = serde_json::to_value(&rule)
        {
            kv.setValue("mailbox.rule", ruleVal)
                .await
                .map_err(|e| fail(e.status, e.code.as_str(), "保存邮箱通知规则失败"))?;
        }
        if let Some(mut meta) = self.readMeta()
            && meta.accountScope.as_deref() == accountScope
        {
            meta.rule = rule;
            self.saveMeta(&meta)?;
        }
        Ok(())
    }

    async fn syncNow(
        &self,
        defaultFile: &str,
        accountScope: Option<&str>,
    ) -> Result<(), HostFailure> {
        let Some(mut meta) = self
            .migrateLegacyIfNeeded(defaultFile, accountScope)
            .await?
        else {
            return Ok(());
        };
        if meta.file != defaultFile || meta.accountScope.as_deref() != accountScope || meta.expired
        {
            return Ok(());
        }
        if let Some(updatedRule) = self.readRuleOverride(accountScope).await {
            meta.rule = updatedRule;
        }
        let (clientId, _) = meta.provider.clientConfig();
        if clientId.is_empty() {
            return Ok(());
        }
        let vault = self.openVault(accountScope)?;
        let accessHandle = self
            .refreshAccessTokenLocked(&mut meta, &vault, accountScope)
            .await?;

        for _ in 0..4 {
            let fetched = match meta.provider {
                MailProvider::Outlook => {
                    let initial = format!(
                        "https://graph.microsoft.com/v1.0/me/mailFolders/inbox/messages/delta?$select={}&$filter={}&changeType=created",
                        outlookFields,
                        url::form_urlencoded::byte_serialize(
                            format!("receivedDateTime ge {}", meta.since).as_bytes()
                        )
                        .collect::<String>()
                    );
                    let targetUrl = meta
                        .page
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .or_else(|| (!meta.cursor.is_empty()).then_some(meta.cursor.as_str()))
                        .unwrap_or(&initial);
                    let (status, data) = self
                        .apiGetJson(&vault, MailProvider::Outlook, &accessHandle, targetUrl)
                        .await?;
                    if status == 410 {
                        let (_, cursor) = self
                            .fetchIdentity(&vault, MailProvider::Outlook, &accessHandle)
                            .await?;
                        meta.cursor = cursor;
                        meta.page = None;
                        meta.recovering = false;
                        deliverToMainCoda(
                            &self.delivery,
                            Some(defaultFile),
                            DeliveryRequest {
                                dedupeKey: sha256Hex(&format!("{}:{}:reset", meta.bindingId, meta.since)),
                                label: "邮箱同步位置已失效".into(),
                                subject: "正在补查收件箱，期间已移出的邮件可能无法找回".into(),
                            },
                        )
                        .await?;
                        self.saveMeta(&meta)?;
                        continue;
                    }
                    if !(200..300).contains(&status) {
                        return Err(fail(502, "UPSTREAM_ERROR", "Outlook 邮件同步失败"));
                    }
                    let messages: Vec<MailMessage> = data["value"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|item| item.get("@removed").is_none())
                        .filter_map(parseOutlookMessage)
                        .collect();
                    let nextCursor = data["@odata.deltaLink"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| meta.cursor.clone());
                    let nextPage = data["@odata.nextLink"].as_str().map(str::to_owned);
                    (messages, nextCursor, nextPage, false)
                }
                MailProvider::Gmail => {
                    let (status, messages, nextCursor, nextPage, nextRecovering) =
                        if meta.recovering {
                            let afterSec =
                                (parseIsoMs(&meta.since).unwrap_or(0) / 1000).saturating_sub(1);
                            let mut url = format!(
                                "https://gmail.googleapis.com/gmail/v1/users/me/messages?maxResults=25&labelIds=INBOX&q=after:{afterSec}"
                            );
                            if let Some(ref p) = meta.page {
                                url.push_str("&pageToken=");
                                url.push_str(
                                    &url::form_urlencoded::byte_serialize(p.as_bytes())
                                        .collect::<String>(),
                                );
                            }
                            let (st, data) = self
                                .apiGetJson(&vault, MailProvider::Gmail, &accessHandle, &url)
                                .await?;
                            let ids: Vec<String> = data["messages"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|m| m["id"].as_str().map(str::to_owned))
                                .collect();
                            let msgs = if (200..300).contains(&st) {
                                self.fetchGmailHeaders(&vault, &accessHandle, ids).await?
                            } else {
                                vec![]
                            };
                            let nextPage = data["nextPageToken"].as_str().map(str::to_owned);
                            let stillRec = nextPage.is_some();
                            (st, msgs, meta.cursor.clone(), nextPage, stillRec)
                        } else {
                            let mut url = format!(
                                "https://gmail.googleapis.com/gmail/v1/users/me/history?maxResults=25&startHistoryId={}&historyTypes=messageAdded",
                                url::form_urlencoded::byte_serialize(meta.cursor.as_bytes())
                                    .collect::<String>()
                            );
                            if let Some(ref p) = meta.page {
                                url.push_str("&pageToken=");
                                url.push_str(
                                    &url::form_urlencoded::byte_serialize(p.as_bytes())
                                        .collect::<String>(),
                                );
                            }
                            let (st, data) = self
                                .apiGetJson(&vault, MailProvider::Gmail, &accessHandle, &url)
                                .await?;
                            if st == 404 {
                                let (_, cursor) = self
                                    .fetchIdentity(&vault, MailProvider::Gmail, &accessHandle)
                                    .await?;
                                meta.cursor = cursor;
                                meta.page = None;
                                meta.recovering = true;
                                deliverToMainCoda(
                                    &self.delivery,
                                    Some(defaultFile),
                                    DeliveryRequest {
                                        dedupeKey: sha256Hex(&format!(
                                            "{}:{}:reset",
                                            meta.bindingId, meta.since
                                        )),
                                        label: "邮箱同步位置已失效".into(),
                                        subject: "正在补查收件箱，期间已移出的邮件可能无法找回"
                                            .into(),
                                    },
                                )
                                .await?;
                                self.saveMeta(&meta)?;
                                continue;
                            }
                            let ids: Vec<String> = data["history"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .flat_map(|h| {
                                    h["messagesAdded"]
                                        .as_array()
                                        .into_iter()
                                        .flatten()
                                        .filter_map(|m| {
                                            m["message"]["id"].as_str().map(str::to_owned)
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .collect();
                            let msgs = if (200..300).contains(&st) {
                                self.fetchGmailHeaders(&vault, &accessHandle, ids).await?
                            } else {
                                vec![]
                            };
                            let nextPage = data["nextPageToken"].as_str().map(str::to_owned);
                            let nextCursor = if nextPage.is_some() {
                                meta.cursor.clone()
                            } else {
                                data["historyId"]
                                    .as_str()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| meta.cursor.clone())
                            };
                            (st, msgs, nextCursor, nextPage, false)
                        };
                    if !(200..300).contains(&status) {
                        return Err(fail(502, "UPSTREAM_ERROR", "Gmail 邮件同步失败"));
                    }
                    (messages, nextCursor, nextPage, nextRecovering)
                }
            };

            let (messages, nextCursor, nextPage, nextRecovering) = fetched;
            let mut latest = meta.since.clone();
            let sinceMs = parseIsoMs(&meta.since).unwrap_or(0);
            for mail in messages {
                if let Some(mailMs) = parseIsoMs(&mail.at) {
                    if mailMs > parseIsoMs(&latest).unwrap_or(0) {
                        latest = mail.at.clone();
                    }
                    if (meta.cursor.is_empty() || meta.recovering) && mailMs < sinceMs {
                        continue;
                    }
                }
                if !matchesRule(&meta.rule, &mail) {
                    continue;
                }
                let dedupeKey = sha256Hex(&format!("{}:{}", meta.bindingId, mail.id));
                let senderLabel = if mail.sender.is_empty() {
                    "未知发件人"
                } else {
                    &mail.sender
                };
                deliverToMainCoda(
                    &self.delivery,
                    Some(defaultFile),
                    DeliveryRequest {
                        dedupeKey,
                        label: format!("新邮件 · {senderLabel}"),
                        subject: mail.subject,
                    },
                )
                .await?;
            }
            meta.cursor = nextCursor;
            meta.page = nextPage.clone();
            meta.recovering = nextRecovering;
            if nextPage.is_none() && !nextRecovering {
                meta.since = latest;
            }
            self.saveMeta(&meta)?;
            if nextPage.is_none() {
                break;
            }
        }
        Ok(())
    }
}
