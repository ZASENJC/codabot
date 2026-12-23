//! Offline custom provider metadata store, atomic migration from legacy AES-256-GCM
//! state files into OS keychain via `Vault`. Credentialed requests go through `modelProxy`.
//! No public API returns a plaintext API key.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::credentials::{CredentialHandle, Vault, VaultError};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    digest::{self, SHA256},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fmt, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
use tokio::sync::Mutex;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

const legacyAad: &[u8] = b"desktopOfflineProviders:v1";
const legacyStateVersion: u32 = 1;
const vaultStateVersion: u32 = 1;
const maxProviders: usize = 128;
const maxModelsPerProvider: usize = 512;
const maxApiKeyBytes: usize = 4096;
const maxNameChars: usize = 64;
const maxBaseUrlChars: usize = 2048;
const maxModelIdChars: usize = 256;
const maxModelLabelChars: usize = 128;
const maxContextWindow: u64 = 10_485_760;
const maxOutputTokensLimit: u64 = 1_048_576;
const maxReasoningLevels: usize = 16;
const magpieProviderId: &str = "magpie";

#[derive(Debug, Clone)]
pub struct OfflineProviderError {
    status: u16,
    code: &'static str,
    message: String,
}

impl OfflineProviderError {
    pub fn badRequest(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: "INVALID_INPUT",
            message: message.into(),
        }
    }

    pub fn notFound(message: impl Into<String>) -> Self {
        Self {
            status: 404,
            code: "PROVIDER_NOT_FOUND",
            message: message.into(),
        }
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self {
            status: 403,
            code: "FORBIDDEN",
            message: message.into(),
        }
    }

    pub fn unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 503,
            code,
            message: message.into(),
        }
    }

    pub fn badGateway(message: impl Into<String>) -> Self {
        Self {
            status: 502,
            code: "UPSTREAM_ERROR",
            message: message.into(),
        }
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: 409,
            code: "CONFLICT",
            message: message.into(),
        }
    }

    fn upstreamStatus(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            code: "UPSTREAM_ERROR",
            message: message.into(),
        }
    }

    pub fn fromVault(err: VaultError) -> Self {
        let message = match err {
            VaultError::Invalid => "供应商凭据参数无效",
            VaultError::TooLarge => "API Key 超过长度限制",
            VaultError::Forbidden => "供应商凭据校验失败",
            VaultError::Missing => "供应商凭据缺失，请重新保存 API Key",
            VaultError::Busy => "服务暂时不可用，请稍后再试",
            VaultError::Timeout => "服务暂时不可用，请稍后再试",
            VaultError::Unavailable => "服务暂时不可用，请稍后再试",
        };
        Self {
            status: err.status(),
            code: match err {
                VaultError::Unavailable => "PROVIDER_VAULT_UNAVAILABLE",
                _ => err.code(),
            },
            message: message.to_owned(),
        }
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for OfflineProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}): {}", self.code, self.status, self.message)
    }
}

impl std::error::Error for OfflineProviderError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OfflineProviderProtocol {
    #[default]
    Openai,
    OpenaiCompletions,
    OpenaiResponses,
    Anthropic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OfflineModelType {
    #[default]
    Text,
    Image,
    Video,
    Audio,
    Embedding,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfflineProviderModel {
    pub id: String,
    pub label: String,
    #[serde(rename = "type", default)]
    pub modelType: OfflineModelType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolCalls: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contextWindow: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maxOutputTokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoningLevels: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveOfflineProviderModelInput {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(rename = "type", default)]
    pub modelType: Option<OfflineModelType>,
    #[serde(default)]
    pub streaming: Option<bool>,
    #[serde(default)]
    pub toolCalls: Option<bool>,
    #[serde(default)]
    pub contextWindow: Option<u64>,
    #[serde(default)]
    pub maxOutputTokens: Option<u64>,
    #[serde(default)]
    pub reasoningLevels: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveOfflineProviderInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub protocol: Option<OfflineProviderProtocol>,
    #[serde(default)]
    pub baseUrl: Option<String>,
    #[serde(default)]
    pub apiKey: Option<String>,
    #[serde(default)]
    pub clearApiKey: Option<bool>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub models: Option<Vec<SaveOfflineProviderModelInput>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OfflineProviderView {
    pub id: String,
    pub name: String,
    pub protocol: OfflineProviderProtocol,
    pub baseUrl: String,
    pub hasApiKey: bool,
    pub apiKeyMasked: String,
    pub enabled: bool,
    pub models: Vec<OfflineProviderModel>,
    pub createdAt: u64,
    pub updatedAt: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultProviderRecord {
    id: String,
    name: String,
    #[serde(default)]
    protocol: OfflineProviderProtocol,
    baseUrl: String,
    #[serde(default)]
    apiKeyHandle: Option<String>,
    #[serde(default)]
    apiKeyMasked: String,
    enabled: bool,
    #[serde(default)]
    models: Vec<OfflineProviderModel>,
    createdAt: u64,
    updatedAt: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyBackupRecord {
    timestamp: u64,
    keySha256: String,
    stateSha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultStateFile {
    version: u32,
    profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    migratedAt: Option<u64>,
    #[serde(default)]
    legacyRetained: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacyBackup: Option<LegacyBackupRecord>,
    #[serde(default)]
    providers: Vec<VaultProviderRecord>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyEncryptedEnvelope {
    version: u32,
    iv: String,
    tag: String,
    data: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyStoredProvider {
    id: String,
    name: String,
    #[serde(default)]
    protocol: OfflineProviderProtocol,
    baseUrl: String,
    apiKey: String,
    enabled: bool,
    #[serde(default)]
    models: Vec<OfflineProviderModel>,
    createdAt: u64,
    updatedAt: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyStoredState {
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    providers: Vec<LegacyStoredProvider>,
}

#[derive(Debug, Serialize, Deserialize)]
struct MigrationBackupManifest {
    version: u32,
    timestamp: u64,
    keyFile: String,
    stateFile: String,
    keySha256: String,
    stateSha256: String,
}

/// 由 Rust 嵌入内核通过进程内请求扩展传入。对同一份供应商快照校验后才读取其钥匙串句柄。
#[derive(Clone)]
pub struct EmbeddedTextModel {
    pub id: String,
    pub protocol: crate::model::ModelProtocol,
    pub tools: bool,
    pub thinking: Option<String>,
    pub contextWindow: Option<usize>,
    pub maxOutputTokens: Option<usize>,
}

impl EmbeddedTextModel {
    fn authorize(&self, record: &VaultProviderRecord) -> Result<(), OfflineProviderError> {
        use crate::model::ModelProtocol::{AnthropicMessages, OpenAiCompletions};
        if !record.enabled
            || !matches!(
                (record.protocol, self.protocol),
                (OfflineProviderProtocol::Anthropic, AnthropicMessages)
                    | (
                        OfflineProviderProtocol::Openai
                            | OfflineProviderProtocol::OpenaiCompletions,
                        OpenAiCompletions
                    )
            )
        {
            return Err(OfflineProviderError::forbidden(
                "供应商已停用或不支持所选协议",
            ));
        }
        let model = record
            .models
            .iter()
            .find(|m| m.id == self.id && m.modelType == OfflineModelType::Text)
            .ok_or_else(|| OfflineProviderError::forbidden("供应商未开放所选文本模型"))?;
        if model.streaming == Some(false)
            || (self.tools && model.toolCalls == Some(false))
            || self
                .thinking
                .as_ref()
                .zip(model.reasoningLevels.as_ref())
                .is_some_and(|(level, levels)| !levels.is_empty() && !levels.contains(level))
            || self
                .maxOutputTokens
                .zip(model.maxOutputTokens)
                .is_some_and(|(n, max)| n as u64 > max)
            || self
                .contextWindow
                .zip(model.contextWindow)
                .is_some_and(|(n, max)| n as u64 > max)
        {
            return Err(OfflineProviderError::forbidden(
                "模型能力或预算已变化，请重新选择",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ProxyProviderRecord {
    pub id: String,
    pub protocol: OfflineProviderProtocol,
    pub baseUrl: String,
    pub apiKeyHandle: Option<String>,
    pub enabled: bool,
}

fn nowMillis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn hexLower(bytes: &[u8]) -> String {
    const table: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(table[(b >> 4) as usize] as char);
        out.push(table[(b & 0x0f) as usize] as char);
    }
    out
}

fn sha256Hex(bytes: &[u8]) -> String {
    hexLower(digest::digest(&SHA256, bytes).as_ref())
}

/// Derive a keychain namespace profile from the resolved data directory.
/// Production default directory uses `"desktop"`; custom `CODA_DATA_DIR` or debug builds
/// derive a deterministic isolated `desktop-dir:<16hex>` namespace so tests and dev runs
/// never touch production user keychain entries.
pub fn deriveVaultProfile(dataDir: &Path, isolated: bool) -> Result<String, OfflineProviderError> {
    if !isolated {
        return Ok("desktop".to_owned());
    }
    fs::create_dir_all(dataDir).map_err(|_| {
        OfflineProviderError::unavailable("DATA_DIR_UNAVAILABLE", "服务暂时不可用，请稍后再试")
    })?;
    let canonical = fs::canonicalize(dataDir).map_err(|_| {
        OfflineProviderError::unavailable("DATA_DIR_UNAVAILABLE", "服务暂时不可用，请稍后再试")
    })?;
    let mut normalized = canonical.to_string_lossy().into_owned();
    #[cfg(target_os = "windows")]
    {
        if let Some(rest) = normalized.strip_prefix(r"\\?\UNC\") {
            normalized = format!(r"\\{rest}");
        } else if let Some(rest) = normalized.strip_prefix(r"\\?\") {
            normalized = rest.to_owned();
        }
        normalized = normalized.to_lowercase();
    }
    #[cfg(target_os = "macos")]
    {
        normalized = normalized.to_lowercase();
    }
    let hash = sha256Hex(normalized.as_bytes());
    Ok(format!("desktop-dir:{}", &hash[..16]))
}

pub fn normalizeProviderBaseUrl(raw: &str) -> Result<String, OfflineProviderError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > maxBaseUrlChars {
        return Err(OfflineProviderError::badRequest(
            "供应商 Base URL 必须是合法的 http 或 https 地址",
        ));
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        OfflineProviderError::badRequest("供应商 Base URL 必须是合法的 http 或 https 地址")
    })?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(OfflineProviderError::badRequest(
            "供应商 Base URL 仅支持 http 或 https 协议",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(OfflineProviderError::badRequest(
            "供应商 Base URL 不得包含认证凭据",
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(OfflineProviderError::badRequest(
            "供应商 Base URL 不得包含查询参数或锚点",
        ));
    }
    if parsed.host_str().is_none() {
        return Err(OfflineProviderError::badRequest(
            "供应商 Base URL 必须是合法的 http 或 https 地址",
        ));
    }
    let origin = parsed.origin().ascii_serialization();
    let trimmedPath = parsed.path().trim_end_matches('/');
    let normalized = if trimmedPath.is_empty() {
        origin
    } else {
        format!("{origin}{trimmedPath}")
    };
    if normalized.chars().count() > maxBaseUrlChars {
        return Err(OfflineProviderError::badRequest(
            "供应商 Base URL 必须是合法的 http 或 https 地址",
        ));
    }
    Ok(normalized)
}

/// Matches `providers.ts#toOpenAiV1BaseUrl`.
pub fn toOpenAiV1BaseUrl(normalizedBaseUrl: &str) -> Result<String, OfflineProviderError> {
    let parsed = Url::parse(normalizedBaseUrl).map_err(|_| {
        OfflineProviderError::badRequest("供应商 Base URL 必须是合法的 http 或 https 地址")
    })?;
    let path = parsed.path();
    if path == "/v1" || path.ends_with("/v1") || path.contains("/v1/") {
        Ok(normalizedBaseUrl.to_owned())
    } else {
        Ok(format!("{normalizedBaseUrl}/v1"))
    }
}

/// Matches `providers.ts#toAnthropicBaseUrl` and `resolveCompatBaseUrl` trailing `/v1` strip.
pub fn stripTrailingV1(normalizedBaseUrl: &str) -> String {
    normalizedBaseUrl
        .strip_suffix("/v1")
        .unwrap_or(normalizedBaseUrl)
        .to_owned()
}

/// Matches `providers.ts#maskApiKey`.
pub fn maskApiKey(apiKey: &str) -> String {
    let trimmed = apiKey.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_owned();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}••••{tail}")
}

fn validateApiKeyForStorage(key: &str) -> Result<(), OfflineProviderError> {
    if key.len() > maxApiKeyBytes {
        return Err(OfflineProviderError::badRequest("API Key 超过长度限制"));
    }
    if key.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err(OfflineProviderError::badRequest("API Key 包含非法控制字符"));
    }
    Ok(())
}

fn validateModel(
    model: OfflineProviderModel,
    forceText: bool,
) -> Result<OfflineProviderModel, OfflineProviderError> {
    let id = model.id.trim().to_owned();
    if id.is_empty()
        || id.chars().count() > maxModelIdChars
        || id.chars().any(|c| c == ',' || c.is_whitespace())
    {
        return Err(OfflineProviderError::badRequest("自定义模型 ID 格式无效"));
    }
    let label = model.label.trim().to_owned();
    if label.is_empty() || label.chars().count() > maxModelLabelChars {
        return Err(OfflineProviderError::badRequest("自定义模型名称长度无效"));
    }
    if let Some(cw) = model.contextWindow
        && (cw == 0 || cw > maxContextWindow)
    {
        return Err(OfflineProviderError::badRequest("模型上下文窗口配置无效"));
    }
    if let Some(mo) = model.maxOutputTokens
        && (mo == 0 || mo > maxOutputTokensLimit)
    {
        return Err(OfflineProviderError::badRequest("模型最大输出长度配置无效"));
    }
    let reasoningLevels = match model.reasoningLevels {
        Some(levels) if !levels.is_empty() => {
            if levels.len() > maxReasoningLevels {
                return Err(OfflineProviderError::badRequest("模型思考强度配置无效"));
            }
            for lv in &levels {
                if !matches!(
                    lv.as_str(),
                    "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
                ) {
                    return Err(OfflineProviderError::badRequest("模型思考强度配置无效"));
                }
            }
            Some(levels)
        }
        _ => None,
    };
    Ok(OfflineProviderModel {
        id,
        label,
        modelType: if forceText {
            OfflineModelType::Text
        } else {
            model.modelType
        },
        streaming: model.streaming,
        toolCalls: model.toolCalls,
        contextWindow: model.contextWindow,
        maxOutputTokens: model.maxOutputTokens,
        reasoningLevels,
    })
}

fn sanitizeModelsInput(
    models: Vec<SaveOfflineProviderModelInput>,
    forceText: bool,
) -> Result<Vec<OfflineProviderModel>, OfflineProviderError> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in models {
        let id = item.id.trim().to_owned();
        if id.is_empty() {
            continue;
        }
        let rawLabel = item
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&id);
        let label: String = rawLabel.chars().take(maxModelLabelChars).collect();
        let validated = validateModel(
            OfflineProviderModel {
                id,
                label,
                modelType: item.modelType.unwrap_or(OfflineModelType::Text),
                streaming: item.streaming,
                toolCalls: item.toolCalls,
                contextWindow: item.contextWindow,
                maxOutputTokens: item.maxOutputTokens,
                reasoningLevels: item.reasoningLevels,
            },
            forceText,
        )?;
        if !seen.insert(validated.id.clone()) {
            continue;
        }
        if out.len() >= maxModelsPerProvider {
            return Err(OfflineProviderError::badRequest(
                "单个供应商模型数量超过上限",
            ));
        }
        out.push(validated);
    }
    Ok(out)
}

fn rejectSymlink(path: &Path) -> Result<bool, OfflineProviderError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(OfflineProviderError::unavailable(
                    "SYMLINK_REJECTED",
                    "服务暂时不可用，请稍后再试",
                ));
            }
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(OfflineProviderError::unavailable(
            "IO_ERROR",
            "服务暂时不可用，请稍后再试",
        )),
    }
}

fn ensurePrivateDir(dir: &Path) -> Result<(), OfflineProviderError> {
    if rejectSymlink(dir)? {
        let meta = fs::symlink_metadata(dir).map_err(|_| {
            OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试")
        })?;
        if !meta.is_dir() {
            return Err(OfflineProviderError::unavailable(
                "IO_ERROR",
                "服务暂时不可用，请稍后再试",
            ));
        }
    } else {
        fs::create_dir_all(dir).map_err(|_| {
            OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试")
        })?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn writePrivateAtomic(path: &Path, bytes: &[u8]) -> Result<(), OfflineProviderError> {
    let dir = path.parent().ok_or_else(|| {
        OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试")
    })?;
    ensurePrivateDir(dir)?;
    rejectSymlink(path)?;
    let mut temp = NamedTempFile::new_in(dir)
        .map_err(|_| OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| {
                OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试")
            })?;
    }
    temp.write_all(bytes)
        .map_err(|_| OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试"))?;
    temp.as_file()
        .sync_all()
        .map_err(|_| OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试"))?;
    temp.persist(path)
        .map_err(|_| OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试"))?;
    #[cfg(unix)]
    {
        if let Ok(dirFile) = fs::File::open(dir) {
            let _ = dirFile.sync_all();
        }
    }
    Ok(())
}

fn readRegularBytes(path: &Path) -> Result<Option<Vec<u8>>, OfflineProviderError> {
    if !rejectSymlink(path)? {
        return Ok(None);
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|_| OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试"))?;
    if !meta.is_file() {
        return Err(OfflineProviderError::unavailable(
            "IO_ERROR",
            "服务暂时不可用，请稍后再试",
        ));
    }
    fs::read(path)
        .map(Some)
        .map_err(|_| OfflineProviderError::unavailable("IO_ERROR", "服务暂时不可用，请稍后再试"))
}

fn decryptLegacyState(
    keyBytes: &[u8],
    rawStateBytes: &[u8],
) -> Result<LegacyStoredState, OfflineProviderError> {
    if keyBytes.len() != 32 {
        return Err(OfflineProviderError::unavailable(
            "LEGACY_KEY_INVALID",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let envelope: LegacyEncryptedEnvelope =
        serde_json::from_slice(rawStateBytes).map_err(|_| {
            OfflineProviderError::unavailable("LEGACY_STATE_INVALID", "服务暂时不可用，请稍后再试")
        })?;
    if envelope.version != 1 {
        return Err(OfflineProviderError::unavailable(
            "LEGACY_VERSION_UNSUPPORTED",
            "自定义供应商配置来自更新版本的应用，请升级应用后再使用；记录未改动",
        ));
    }
    let iv = URL_SAFE_NO_PAD
        .decode(envelope.iv.as_bytes())
        .map_err(|_| {
            OfflineProviderError::unavailable("LEGACY_STATE_INVALID", "服务暂时不可用，请稍后再试")
        })?;
    let tag = URL_SAFE_NO_PAD
        .decode(envelope.tag.as_bytes())
        .map_err(|_| {
            OfflineProviderError::unavailable("LEGACY_STATE_INVALID", "服务暂时不可用，请稍后再试")
        })?;
    let mut ciphertextAndTag = URL_SAFE_NO_PAD
        .decode(envelope.data.as_bytes())
        .map_err(|_| {
            OfflineProviderError::unavailable("LEGACY_STATE_INVALID", "服务暂时不可用，请稍后再试")
        })?;
    if iv.len() != 12 || tag.len() != 16 {
        return Err(OfflineProviderError::unavailable(
            "LEGACY_STATE_INVALID",
            "服务暂时不可用，请稍后再试",
        ));
    }
    ciphertextAndTag.extend_from_slice(&tag);
    let unbound = UnboundKey::new(&AES_256_GCM, keyBytes).map_err(|_| {
        OfflineProviderError::unavailable("LEGACY_KEY_INVALID", "服务暂时不可用，请稍后再试")
    })?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::try_assume_unique_for_key(&iv).map_err(|_| {
        OfflineProviderError::unavailable("LEGACY_STATE_INVALID", "服务暂时不可用，请稍后再试")
    })?;
    let plainSlice = key
        .open_in_place(nonce, Aad::from(legacyAad), &mut ciphertextAndTag)
        .map_err(|_| {
            OfflineProviderError::unavailable("LEGACY_DECRYPT_FAILED", "服务暂时不可用，请稍后再试")
        })?;
    let plaintext = Zeroizing::new(plainSlice.to_vec());
    // Clear decrypted buffer in place as well.
    let _ = Zeroizing::new(ciphertextAndTag);
    let state: LegacyStoredState = serde_json::from_slice(&plaintext).map_err(|_| {
        OfflineProviderError::unavailable("LEGACY_SCHEMA_INVALID", "服务暂时不可用，请稍后再试")
    })?;
    if let Some(found) = state.version
        && found > legacyStateVersion
    {
        return Err(OfflineProviderError::unavailable(
            "LEGACY_VERSION_UNSUPPORTED",
            "自定义供应商配置来自更新版本的应用，请升级应用后再使用；记录未改动",
        ));
    }
    if state.providers.len() > maxProviders {
        return Err(OfflineProviderError::unavailable(
            "LEGACY_SCHEMA_INVALID",
            "服务暂时不可用，请稍后再试",
        ));
    }
    Ok(state)
}

fn toProviderView(record: &VaultProviderRecord) -> OfflineProviderView {
    OfflineProviderView {
        id: record.id.clone(),
        name: record.name.clone(),
        protocol: record.protocol,
        baseUrl: record.baseUrl.clone(),
        hasApiKey: record.apiKeyHandle.is_some(),
        apiKeyMasked: record.apiKeyMasked.clone(),
        enabled: record.enabled,
        models: record.models.clone(),
        createdAt: record.createdAt,
        updatedAt: record.updatedAt,
    }
}

pub struct OfflineProviderStore {
    dir: PathBuf,
    profile: String,
    lock: Mutex<Option<VaultStateFile>>,
}

impl OfflineProviderStore {
    pub fn open(dataDir: &Path, isolated: bool) -> Result<Arc<Self>, OfflineProviderError> {
        Ok(Self::withProfile(dataDir, deriveVaultProfile(dataDir, isolated)?))
    }

    /// 原生移动端覆盖安装会更换容器路径，凭据按已核对的独立空间隔离。
    pub fn openMobileSpace(dataDir: &Path, key: &str) -> Result<Arc<Self>, OfflineProviderError> {
        if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit())
            || !dataDir.ends_with(Path::new("botSpaces").join(key).join("data"))
        {
            return Err(OfflineProviderError::badRequest("本机空间目录无效"));
        }
        Ok(Self::withProfile(dataDir, format!("mobile-space:{key}")))
    }

    fn withProfile(dataDir: &Path, profile: String) -> Arc<Self> {
        Arc::new(Self {
            dir: dataDir.join("offlineProviders"),
            profile,
            lock: Mutex::new(None),
        })
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    fn vaultStatePath(&self) -> PathBuf {
        self.dir.join("vaultState.json")
    }

    fn legacyKeyPath(&self) -> PathBuf {
        self.dir.join("key")
    }

    fn legacyStatePath(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    fn validateLoadedVaultState(
        &self,
        state: VaultStateFile,
    ) -> Result<VaultStateFile, OfflineProviderError> {
        if state.version > vaultStateVersion {
            return Err(OfflineProviderError::unavailable(
                "VAULT_STATE_VERSION_UNSUPPORTED",
                "自定义供应商配置来自更新版本的应用，请升级应用后再使用；记录未改动",
            ));
        }
        if state.version != vaultStateVersion || state.profile != self.profile {
            return Err(OfflineProviderError::unavailable(
                "VAULT_STATE_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        }
        if state.providers.len() > maxProviders {
            return Err(OfflineProviderError::unavailable(
                "VAULT_STATE_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        }
        for provider in &state.providers {
            let _ = normalizeProviderBaseUrl(&provider.baseUrl)?;
            if let Some(ref wire) = provider.apiKeyHandle {
                CredentialHandle::fromWire(wire).map_err(OfflineProviderError::fromVault)?;
            }
        }
        Ok(state)
    }

    fn isSafeBackupFileName(name: &str) -> bool {
        !name.is_empty()
            && name != "."
            && name != ".."
            && !name.contains('/')
            && !name.contains('\\')
            && !name.contains('\0')
    }

    fn findReusableMigrationBackup(&self, keySha256: &str, stateSha256: &str) -> Option<u64> {
        let entries = fs::read_dir(&self.dir).ok()?;
        for entry in entries.flatten() {
            let fileName = entry.file_name();
            let Some(name) = fileName.to_str() else {
                continue;
            };
            if !name.starts_with("migrationBackup.") || !name.ends_with(".sha256.json") {
                continue;
            }
            let Ok(Some(manifestBytes)) = readRegularBytes(&entry.path()) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_slice::<MigrationBackupManifest>(&manifestBytes)
            else {
                continue;
            };
            if manifest.version != 1
                || manifest.keySha256 != keySha256
                || manifest.stateSha256 != stateSha256
                || !Self::isSafeBackupFileName(&manifest.keyFile)
                || !Self::isSafeBackupFileName(&manifest.stateFile)
            {
                continue;
            }
            let Ok(Some(backupKeyBytes)) = readRegularBytes(&self.dir.join(&manifest.keyFile))
            else {
                continue;
            };
            let Ok(Some(backupStateBytes)) = readRegularBytes(&self.dir.join(&manifest.stateFile))
            else {
                continue;
            };
            if sha256Hex(&backupKeyBytes) == keySha256
                && sha256Hex(&backupStateBytes) == stateSha256
            {
                return Some(manifest.timestamp);
            }
        }
        None
    }

    async fn rollbackJournal(journal: Vec<(Vault, CredentialHandle)>) {
        for (vault, handle) in journal.into_iter().rev() {
            let _ = vault.removeChunkedAsync(&handle).await;
        }
    }

    async fn ensureLoadedUnlocked(
        &self,
        slot: &mut Option<VaultStateFile>,
    ) -> Result<(), OfflineProviderError> {
        if slot.is_some() {
            return Ok(());
        }
        let vaultPath = self.vaultStatePath();
        if let Some(raw) = readRegularBytes(&vaultPath)? {
            let parsed: VaultStateFile = serde_json::from_slice(&raw).map_err(|_| {
                OfflineProviderError::unavailable(
                    "VAULT_STATE_INVALID",
                    "服务暂时不可用，请稍后再试",
                )
            })?;
            *slot = Some(self.validateLoadedVaultState(parsed)?);
            return Ok(());
        }

        // No vaultState.json yet: check for legacy AES-256-GCM state.json to migrate.
        let legacyStatePath = self.legacyStatePath();
        let Some(rawLegacyState) = readRegularBytes(&legacyStatePath)? else {
            let empty = VaultStateFile {
                version: vaultStateVersion,
                profile: self.profile.clone(),
                migratedAt: None,
                legacyRetained: false,
                legacyBackup: None,
                providers: Vec::new(),
            };
            let bytes = serde_json::to_vec_pretty(&empty).map_err(|_| {
                OfflineProviderError::unavailable("SERIALIZE_ERROR", "服务暂时不可用，请稍后再试")
            })?;
            writePrivateAtomic(&vaultPath, &bytes)?;
            *slot = Some(empty);
            return Ok(());
        };

        let legacyKeyPath = self.legacyKeyPath();
        let rawLegacyKey = readRegularBytes(&legacyKeyPath)?.ok_or_else(|| {
            OfflineProviderError::unavailable("LEGACY_KEY_MISSING", "服务暂时不可用，请稍后再试")
        })?;
        let keySha256 = sha256Hex(&rawLegacyKey);
        let stateSha256 = sha256Hex(&rawLegacyState);

        // Step 1: Backup original encrypted files and their SHA-256 hashes before touching keychain.
        // Reuse an existing verified backup with identical SHA-256 digests so retries do not accumulate files.
        let backupTs = match self.findReusableMigrationBackup(&keySha256, &stateSha256) {
            Some(existingTs) => existingTs,
            None => {
                let ts = nowMillis();
                let backupKeyName = format!("key.preVaultBackup.{ts}");
                let backupStateName = format!("state.json.preVaultBackup.{ts}");
                let backupManifestName = format!("migrationBackup.{ts}.sha256.json");
                writePrivateAtomic(&self.dir.join(&backupKeyName), &rawLegacyKey)?;
                writePrivateAtomic(&self.dir.join(&backupStateName), &rawLegacyState)?;
                let manifest = MigrationBackupManifest {
                    version: 1,
                    timestamp: ts,
                    keyFile: backupKeyName,
                    stateFile: backupStateName,
                    keySha256: keySha256.clone(),
                    stateSha256: stateSha256.clone(),
                };
                let manifestBytes = serde_json::to_vec_pretty(&manifest).map_err(|_| {
                    OfflineProviderError::unavailable(
                        "SERIALIZE_ERROR",
                        "服务暂时不可用，请稍后再试",
                    )
                })?;
                writePrivateAtomic(&self.dir.join(&backupManifestName), &manifestBytes)?;
                ts
            }
        };

        // Step 2: Decrypt and validate legacy state without modifying original files.
        let legacyState = decryptLegacyState(&rawLegacyKey, &rawLegacyState)?;
        let _ = Zeroizing::new(rawLegacyKey);

        // Step 3: Bind + authorize every non-empty API key into OS keychain with full rollback journal.
        let mut journal: Vec<(Vault, CredentialHandle)> = Vec::new();
        let mut migratedProviders = Vec::with_capacity(legacyState.providers.len());

        for legacy in legacyState.providers {
            let id = legacy.id.trim().to_owned();
            let name = legacy.name.trim().to_owned();
            if id.is_empty()
                || id.chars().count() > 64
                || name.is_empty()
                || name.chars().count() > maxNameChars
            {
                Self::rollbackJournal(journal).await;
                return Err(OfflineProviderError::unavailable(
                    "LEGACY_SCHEMA_INVALID",
                    "服务暂时不可用，请稍后再试",
                ));
            }
            let normalizedBaseUrl = match normalizeProviderBaseUrl(&legacy.baseUrl) {
                Ok(url) => url,
                Err(err) => {
                    Self::rollbackJournal(journal).await;
                    return Err(err);
                }
            };
            let forceText = legacy.protocol == OfflineProviderProtocol::Anthropic;
            let mut validatedModels = Vec::with_capacity(legacy.models.len());
            for model in legacy.models {
                match validateModel(model, forceText) {
                    Ok(m) => validatedModels.push(m),
                    Err(err) => {
                        Self::rollbackJournal(journal).await;
                        return Err(err);
                    }
                }
            }
            if validatedModels.len() > maxModelsPerProvider {
                Self::rollbackJournal(journal).await;
                return Err(OfflineProviderError::unavailable(
                    "LEGACY_SCHEMA_INVALID",
                    "服务暂时不可用，请稍后再试",
                ));
            }

            let trimmedKey = Zeroizing::new(legacy.apiKey.trim().to_owned());
            let (apiKeyHandle, apiKeyMasked) = if trimmedKey.is_empty() {
                (None, String::new())
            } else {
                if let Err(err) = validateApiKeyForStorage(&trimmedKey) {
                    Self::rollbackJournal(journal).await;
                    return Err(err);
                }
                let masked = maskApiKey(&trimmedKey);
                let vault = match Vault::offlineProvider(&self.profile, &id) {
                    Ok(v) => v,
                    Err(err) => {
                        Self::rollbackJournal(journal).await;
                        return Err(OfflineProviderError::fromVault(err));
                    }
                };
                let handle = match vault
                    .bindRecordChunkedAsync(&normalizedBaseUrl, trimmedKey)
                    .await
                {
                    Ok(h) => h,
                    Err(err) => {
                        Self::rollbackJournal(journal).await;
                        return Err(OfflineProviderError::fromVault(err));
                    }
                };
                journal.push((vault.clone(), handle.clone()));
                if let Err(err) = vault
                    .authorizeRecordChunkedAsync(&handle, &normalizedBaseUrl)
                    .await
                {
                    Self::rollbackJournal(journal).await;
                    return Err(OfflineProviderError::fromVault(err));
                }
                (Some(handle.toWire()), masked)
            };

            migratedProviders.push(VaultProviderRecord {
                id,
                name,
                protocol: legacy.protocol,
                baseUrl: normalizedBaseUrl,
                apiKeyHandle,
                apiKeyMasked,
                enabled: legacy.enabled,
                models: validatedModels,
                createdAt: legacy.createdAt,
                updatedAt: legacy.updatedAt,
            });
        }

        // Verify original legacy files are untouched before committing pointer.
        let verifyKey = readRegularBytes(&legacyKeyPath)?.unwrap_or_default();
        let verifyState = readRegularBytes(&legacyStatePath)?.unwrap_or_default();
        if sha256Hex(&verifyKey) != keySha256 || sha256Hex(&verifyState) != stateSha256 {
            Self::rollbackJournal(journal).await;
            return Err(OfflineProviderError::unavailable(
                "LEGACY_MODIFIED_DURING_MIGRATION",
                "服务暂时不可用，请稍后再试",
            ));
        }

        // Step 4: Atomically commit independent vaultState.json; retain legacy encrypted files untouched.
        let migrated = VaultStateFile {
            version: vaultStateVersion,
            profile: self.profile.clone(),
            migratedAt: Some(nowMillis()),
            legacyRetained: true,
            legacyBackup: Some(LegacyBackupRecord {
                timestamp: backupTs,
                keySha256,
                stateSha256,
            }),
            providers: migratedProviders,
        };
        let bytes = match serde_json::to_vec_pretty(&migrated) {
            Ok(b) => b,
            Err(_) => {
                Self::rollbackJournal(journal).await;
                return Err(OfflineProviderError::unavailable(
                    "SERIALIZE_ERROR",
                    "服务暂时不可用，请稍后再试",
                ));
            }
        };
        if let Err(err) = writePrivateAtomic(&vaultPath, &bytes) {
            Self::rollbackJournal(journal).await;
            return Err(err);
        }
        *slot = Some(migrated);
        Ok(())
    }

    /// Run initial migration eagerly if legacy files exist (safe to call multiple times).
    pub async fn ensureReady(&self) -> Result<(), OfflineProviderError> {
        let mut guard = self.lock.lock().await;
        self.ensureLoadedUnlocked(&mut guard).await
    }

    pub async fn list(&self) -> Result<Vec<OfflineProviderView>, OfflineProviderError> {
        let mut guard = self.lock.lock().await;
        self.ensureLoadedUnlocked(&mut guard).await?;
        let state = guard.as_ref().expect("loaded");
        Ok(state.providers.iter().map(toProviderView).collect())
    }

    pub async fn save(
        &self,
        input: SaveOfflineProviderInput,
    ) -> Result<OfflineProviderView, OfflineProviderError> {
        let mut guard = self.lock.lock().await;
        self.ensureLoadedUnlocked(&mut guard).await?;
        let state = guard.as_mut().expect("loaded");

        let trimmedId = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if trimmedId == Some(magpieProviderId) {
            return Err(OfflineProviderError::badRequest(
                "供应商 ID magpie 为系统保留标识",
            ));
        }
        let existingIndex = match trimmedId {
            Some(id) => {
                let idx = state.providers.iter().position(|item| item.id == id);
                if idx.is_none() {
                    return Err(OfflineProviderError::notFound("目标供应商不存在或已被删除"));
                }
                idx
            }
            None => None,
        };
        if existingIndex.is_none() && state.providers.len() >= maxProviders {
            return Err(OfflineProviderError::badRequest("自定义供应商数量已达上限"));
        }

        let existing = existingIndex.map(|idx| &state.providers[idx]);
        let rawName = match input.name.as_deref() {
            Some(v) => v.trim().to_owned(),
            None => existing.map(|e| e.name.clone()).unwrap_or_default(),
        };
        if rawName.is_empty() || rawName.chars().count() > maxNameChars {
            return Err(OfflineProviderError::badRequest(
                "供应商名称长度需在 1 到 64 个字符之间",
            ));
        }

        let rawBaseUrl = match input.baseUrl.as_deref() {
            Some(v) => v,
            None => existing.map(|e| e.baseUrl.as_str()).unwrap_or(""),
        };
        let baseUrl = normalizeProviderBaseUrl(rawBaseUrl)?;

        let trimmedKey = Zeroizing::new(input.apiKey.as_deref().unwrap_or("").trim().to_owned());
        let clearKey = input.clearApiKey == Some(true);
        let existingHasKey = existing.and_then(|e| e.apiKeyHandle.as_ref()).is_some();
        let existingBaseUrl = existing
            .map(|e| normalizeProviderBaseUrl(&e.baseUrl))
            .transpose()?;
        let baseUrlChanged = existingBaseUrl
            .as_deref()
            .is_some_and(|old| old != baseUrl.as_str());

        if !clearKey && trimmedKey.is_empty() && existingHasKey && baseUrlChanged {
            return Err(OfflineProviderError::badRequest(
                "已修改供应商 Base URL，请重新输入对应的 API Key 或选择清空后再保存",
            ));
        }

        let protocol = input
            .protocol
            .or_else(|| existing.map(|e| e.protocol))
            .unwrap_or(OfflineProviderProtocol::Openai);
        let forceText = protocol == OfflineProviderProtocol::Anthropic;
        let models = match input.models {
            Some(list) => sanitizeModelsInput(list, forceText)?,
            None => existing
                .map(|e| {
                    e.models
                        .iter()
                        .cloned()
                        .map(|mut m| {
                            if forceText {
                                m.modelType = OfflineModelType::Text;
                            }
                            m
                        })
                        .collect()
                })
                .unwrap_or_default(),
        };

        let providerId = existing
            .map(|e| e.id.clone())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let oldHandleWire = existing.and_then(|e| e.apiKeyHandle.clone());
        let vault = Vault::offlineProvider(&self.profile, &providerId)
            .map_err(OfflineProviderError::fromVault)?;

        let mut newlyBoundHandle: Option<CredentialHandle> = None;
        let (nextHandleWire, nextMasked) = if clearKey {
            (None, String::new())
        } else if !trimmedKey.is_empty() {
            validateApiKeyForStorage(&trimmedKey)?;
            let masked = maskApiKey(&trimmedKey);
            let handle = vault
                .bindRecordChunkedAsync(&baseUrl, trimmedKey)
                .await
                .map_err(OfflineProviderError::fromVault)?;
            if let Err(err) = vault.authorizeRecordChunkedAsync(&handle, &baseUrl).await {
                let _ = vault.removeChunkedAsync(&handle).await;
                return Err(OfflineProviderError::fromVault(err));
            }
            let wire = handle.toWire();
            newlyBoundHandle = Some(handle);
            (Some(wire), masked)
        } else {
            (
                oldHandleWire.clone(),
                existing.map(|e| e.apiKeyMasked.clone()).unwrap_or_default(),
            )
        };

        let now = nowMillis();
        let nextRecord = VaultProviderRecord {
            id: providerId.clone(),
            name: rawName,
            protocol,
            baseUrl,
            apiKeyHandle: nextHandleWire.clone(),
            apiKeyMasked: nextMasked,
            enabled: input
                .enabled
                .or_else(|| existing.map(|e| e.enabled))
                .unwrap_or(true),
            models,
            createdAt: existing.map(|e| e.createdAt).unwrap_or(now),
            updatedAt: now,
        };

        let mut nextState = state.clone();
        if let Some(idx) = existingIndex {
            nextState.providers[idx] = nextRecord.clone();
        } else {
            nextState.providers.push(nextRecord.clone());
        }
        let bytes = match serde_json::to_vec_pretty(&nextState) {
            Ok(b) => b,
            Err(_) => {
                if let Some(h) = newlyBoundHandle {
                    let _ = vault.removeChunkedAsync(&h).await;
                }
                return Err(OfflineProviderError::unavailable(
                    "SERIALIZE_ERROR",
                    "服务暂时不可用，请稍后再试",
                ));
            }
        };
        if let Err(err) = writePrivateAtomic(&self.vaultStatePath(), &bytes) {
            if let Some(h) = newlyBoundHandle {
                let _ = vault.removeChunkedAsync(&h).await;
            }
            return Err(err);
        }

        // State persisted successfully: delete superseded old keychain handle best-effort.
        if let Some(oldWire) = oldHandleWire
            && nextHandleWire.as_deref() != Some(oldWire.as_str())
            && let Ok(oldHandle) = CredentialHandle::fromWire(&oldWire)
        {
            let _ = vault.removeChunkedAsync(&oldHandle).await;
        }

        *state = nextState;
        Ok(toProviderView(&nextRecord))
    }

    pub async fn remove(&self, id: &str) -> Result<bool, OfflineProviderError> {
        let targetId = id.trim();
        if targetId.is_empty() {
            return Ok(false);
        }
        let mut guard = self.lock.lock().await;
        self.ensureLoadedUnlocked(&mut guard).await?;
        let state = guard.as_mut().expect("loaded");

        let Some(idx) = state.providers.iter().position(|item| item.id == targetId) else {
            return Ok(false);
        };
        let removed = state.providers[idx].clone();

        let mut nextState = state.clone();
        nextState.providers.remove(idx);
        let bytes = serde_json::to_vec_pretty(&nextState).map_err(|_| {
            OfflineProviderError::unavailable("SERIALIZE_ERROR", "服务暂时不可用，请稍后再试")
        })?;
        writePrivateAtomic(&self.vaultStatePath(), &bytes)?;
        *state = nextState;

        // State persisted successfully: delete removed keychain handle best-effort.
        if let Some(ref handleWire) = removed.apiKeyHandle
            && let Ok(vault) = Vault::offlineProvider(&self.profile, &removed.id)
            && let Ok(handle) = CredentialHandle::fromWire(handleWire)
        {
            let _ = vault.removeChunkedAsync(&handle).await;
        }

        Ok(true)
    }

    /// Pure local metadata lookup for preflight checks. Never reads the OS keychain or opens network.
    pub(crate) async fn inspectForPreflight(
        &self,
        id: &str,
        embedded: Option<&EmbeddedTextModel>,
    ) -> Result<ProxyProviderRecord, OfflineProviderError> {
        let mut guard = self.lock.lock().await;
        self.ensureLoadedUnlocked(&mut guard).await?;
        let item = guard
            .as_ref()
            .expect("loaded")
            .providers
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| OfflineProviderError::notFound("目标供应商不存在或已被删除"))?;
        if let Some(request) = embedded {
            request.authorize(item)?;
        }
        Ok(ProxyProviderRecord {
            id: item.id.clone(),
            protocol: item.protocol,
            baseUrl: item.baseUrl.clone(),
            apiKeyHandle: item.apiKeyHandle.clone(),
            enabled: item.enabled,
        })
    }

    async fn loadSecretForRecord(
        &self,
        record: &ProxyProviderRecord,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, OfflineProviderError> {
        let Some(wire) = record.apiKeyHandle.as_deref() else {
            return Ok(None);
        };
        let vault = Vault::offlineProvider(&self.profile, &record.id)
            .map_err(OfflineProviderError::fromVault)?;
        let handle = CredentialHandle::fromWire(wire).map_err(OfflineProviderError::fromVault)?;
        let loaded = vault
            .loadChunkedAsync(&handle, &record.baseUrl)
            .await
            .map_err(OfflineProviderError::fromVault)?;
        Ok(Some(loaded))
    }

    pub(crate) async fn resolveForProxy(
        &self,
        id: &str,
        embedded: Option<&EmbeddedTextModel>,
    ) -> Result<(ProxyProviderRecord, Option<Zeroizing<Vec<u8>>>), OfflineProviderError> {
        let record = self.inspectForPreflight(id, embedded).await?;
        let secret = self.loadSecretForRecord(&record).await?;
        Ok((record, secret))
    }
}

#[derive(Debug, Clone, Default)]
pub struct FetchModelsRequest {
    pub id: Option<String>,
    pub protocol: Option<OfflineProviderProtocol>,
    pub baseUrl: Option<String>,
    pub apiKey: Option<String>,
    pub clearApiKey: bool,
}

/// 上游模型列表原文与实际生效的协议；原文不含任何凭据。
pub struct FetchedModels {
    pub body: String,
    pub protocol: Option<OfflineProviderProtocol>,
}

#[derive(Debug, Clone)]
pub struct TestModelRequest {
    pub id: Option<String>,
    pub protocol: Option<OfflineProviderProtocol>,
    pub baseUrl: Option<String>,
    pub apiKey: Option<String>,
    pub clearApiKey: bool,
    pub modelId: String,
    pub modelType: OfflineModelType,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestModelOutcome {
    pub ok: bool,
    pub latencyMs: u64,
    pub mode: String,
    pub detail: String,
}

struct ResolvedEndpoint {
    normalizedBase: String,
    v1Base: String,
    explicitProtocol: Option<OfflineProviderProtocol>,
    key: Option<Zeroizing<String>>,
}

const maxModelsBodyBytes: usize = 2 * 1024 * 1024;
const maxTestBodyBytes: usize = 64 * 1024;
const maxEmbeddingTestBodyBytes: usize = 512 * 1024;
const modelsTimeout: std::time::Duration = std::time::Duration::from_secs(15);
const testModelTimeout: std::time::Duration = std::time::Duration::from_secs(25);
const probeDnsTimeout: std::time::Duration = std::time::Duration::from_secs(5);
const maxProbeDnsCandidates: usize = 64;

pub(crate) fn providerAuthHeader(
    anthropic: bool,
    key: &str,
) -> Result<(reqwest::header::HeaderName, reqwest::header::HeaderValue), OfflineProviderError> {
    let useBearer = !anthropic || key.starts_with("sk-ant-oat");
    if useBearer {
        let text = Zeroizing::new(format!("Bearer {key}"));
        let mut value = reqwest::header::HeaderValue::from_str(text.as_str())
            .map_err(|_| OfflineProviderError::badRequest("API Key 包含非法控制字符"))?;
        value.set_sensitive(true);
        Ok((reqwest::header::AUTHORIZATION, value))
    } else {
        let text = Zeroizing::new(key.to_owned());
        let mut value = reqwest::header::HeaderValue::from_str(text.as_str())
            .map_err(|_| OfflineProviderError::badRequest("API Key 包含非法控制字符"))?;
        value.set_sensitive(true);
        Ok((reqwest::header::HeaderName::from_static("x-api-key"), value))
    }
}

fn isAllowedPrivateIp(ip: std::net::IpAddr, allowLoopback: bool) -> bool {
    match crate::origin::canonicalIp(ip) {
        std::net::IpAddr::V4(v4) => {
            if v4.is_loopback() {
                return allowLoopback;
            }
            let [a, b, ..] = v4.octets();
            matches!((a, b), (10, _) | (172, 16..=31) | (192, 168))
        }
        std::net::IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return allowLoopback;
            }
            (v6.segments()[0] & 0xfe00) == 0xfc00
        }
    }
}

fn isCloudMetadataDomain(lower: &str) -> bool {
    ["metadata.goog", "metadata.google.internal", "metadata.tencentyun.com"]
        .iter()
        .any(|d| lower == *d || lower.strip_suffix(d).is_some_and(|p| p.ends_with('.')))
}

struct PinnedProbeClient {
    client: reqwest::Client,
    addresses: Vec<std::net::SocketAddr>,
}

fn matchesPinnedAddr(
    actual: Option<std::net::SocketAddr>,
    pinned: &[std::net::SocketAddr],
) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    let actualIp = crate::origin::canonicalIp(actual.ip());
    pinned.iter().any(|candidate| {
        candidate.port() == actual.port()
            && crate::origin::canonicalIp(candidate.ip()) == actualIp
    })
}

/// 探测请求会携带 API Key：公网目标必须走 TLS，本机与内网服务保留 http。
fn requireHttpsForPublic(parsed: &Url) -> Result<(), OfflineProviderError> {
    if parsed.scheme() == "https" {
        return Ok(());
    }
    Err(OfflineProviderError::badRequest(
        "公网供应商必须使用 https 地址，避免 API Key 明文传输；本机或内网服务可继续使用 http",
    ))
}

async fn buildPinnedProbeClient(
    baseUrl: &str,
    timeout: std::time::Duration,
) -> Result<PinnedProbeClient, OfflineProviderError> {
    let parsed = Url::parse(baseUrl).map_err(|_| {
        OfflineProviderError::badRequest("供应商 Base URL 必须是合法的 http 或 https 地址")
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(OfflineProviderError::badRequest(
            "供应商 Base URL 必须是合法的 http 或 https 地址",
        ));
    }
    let port = parsed
        .port_or_known_default()
        .filter(|&p| p != 0)
        .ok_or_else(|| {
            OfflineProviderError::badRequest("供应商 Base URL 必须是合法的 http 或 https 地址")
        })?;

    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(timeout);

    let addresses = match parsed.host() {
        Some(url::Host::Ipv4(v4)) => {
            let ip = std::net::IpAddr::V4(v4);
            if !crate::origin::publicIp(ip) && !isAllowedPrivateIp(ip, true) {
                return Err(OfflineProviderError::forbidden(
                    "禁止连接保留或链路本地地址",
                ));
            }
            if crate::origin::publicIp(ip) {
                requireHttpsForPublic(&parsed)?;
            }
            vec![std::net::SocketAddr::new(ip, port)]
        }
        Some(url::Host::Ipv6(v6)) => {
            let ip = std::net::IpAddr::V6(v6);
            if !crate::origin::publicIp(ip) && !isAllowedPrivateIp(ip, true) {
                return Err(OfflineProviderError::forbidden(
                    "禁止连接保留或链路本地地址",
                ));
            }
            if crate::origin::publicIp(ip) {
                requireHttpsForPublic(&parsed)?;
            }
            vec![std::net::SocketAddr::new(ip, port)]
        }
        Some(url::Host::Domain(rawHost)) => {
            let lower = rawHost.trim().trim_end_matches('.').to_ascii_lowercase();
            let resolved = if lower == "localhost" {
                vec![
                    std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port)),
                    std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port)),
                ]
            } else if isCloudMetadataDomain(&lower) {
                return Err(OfflineProviderError::forbidden(
                    "禁止连接云元数据服务地址",
                ));
            } else if crate::origin::publicName(&lower) {
                requireHttpsForPublic(&parsed)?;
                crate::origin::resolvePublicAddresses(&lower, port)
                    .await
                    .map_err(|err| match err {
                        crate::origin::ResolvePublicError::Forbidden => {
                            OfflineProviderError::forbidden(
                                "公网供应商域名解析到了本机、内网或保留地址，已拒绝连接",
                            )
                        }
                        crate::origin::ResolvePublicError::Unavailable(_)
                        | crate::origin::ResolvePublicError::DohUnavailable(_) => {
                            OfflineProviderError::unavailable(
                                "UPSTREAM_UNREACHABLE",
                                "无法解析供应商域名，请检查 Base URL 与网络状态",
                            )
                        }
                    })?
            } else {
                let iter = tokio::time::timeout(
                    probeDnsTimeout,
                    tokio::net::lookup_host((rawHost, port)),
                )
                .await
                .map_err(|_| {
                    OfflineProviderError::unavailable(
                        "UPSTREAM_UNREACHABLE",
                        "无法解析供应商域名，请检查 Base URL 与网络状态",
                    )
                })?
                .map_err(|_| {
                    OfflineProviderError::unavailable(
                        "UPSTREAM_UNREACHABLE",
                        "无法解析供应商域名，请检查 Base URL 与网络状态",
                    )
                })?;
                let addrs: Vec<std::net::SocketAddr> =
                    iter.take(maxProbeDnsCandidates + 1).collect();
                if addrs.is_empty()
                    || addrs.len() > maxProbeDnsCandidates
                    || !addrs.iter().all(|addr| isAllowedPrivateIp(addr.ip(), false))
                {
                    return Err(OfflineProviderError::forbidden(
                        "内网供应商域名解析结果无效或落入禁止地址段",
                    ));
                }
                addrs
            };
            builder = builder.resolve_to_addrs(rawHost, &resolved);
            resolved
        }
        None => {
            return Err(OfflineProviderError::badRequest(
                "供应商 Base URL 必须是合法的 http 或 https 地址",
            ));
        }
    };

    let client = builder.build().map_err(|_| {
        OfflineProviderError::unavailable("HTTP_CLIENT_INIT", "服务暂时不可用，请稍后再试")
    })?;
    Ok(PinnedProbeClient { client, addresses })
}

enum BoundedBody {
    Complete(String),
    TooLarge,
}

impl BoundedBody {
    fn asStr(&self) -> Option<&str> {
        match self {
            Self::Complete(s) => Some(s.as_str()),
            Self::TooLarge => None,
        }
    }
}

fn hasJsonErrorText(rawBody: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(rawBody)
        .map(|val| hasJsonError(&val))
        .unwrap_or(false)
}

fn formatProbeFailure(status: u16, body: &BoundedBody, limitBytes: usize, label: &str) -> String {
    if (200..300).contains(&status) {
        return match body {
            BoundedBody::TooLarge => format!(
                "上游{label}响应体超过大小上限（>{} KiB），无法完成校验",
                limitBytes / 1024
            ),
            BoundedBody::Complete(raw) if hasJsonErrorText(raw) => {
                "上游返回错误响应，请检查模型 ID、额度或协议设置".into()
            }
            BoundedBody::Complete(_) => {
                format!("上游返回非有效的{label}响应，请检查 Base URL 与协议设置")
            }
        };
    }
    match status {
        401 => "鉴权失败（HTTP 401），请检查 API Key 或协议类型".into(),
        403 => "无访问权限（HTTP 403），请检查账号权限或模型配额".into(),
        404 => "接口或模型不存在（HTTP 404），请检查 Base URL 与模型 ID".into(),
        405 | 501 => format!("供应商不支持该协议接口（HTTP {status}），请检查协议设置"),
        408 | 504 => format!("上游请求超时（HTTP {status}），请稍后重试"),
        429 => "上游请求频率或额度受限（HTTP 429），请稍后重试".into(),
        400 | 422 => format!("请求参数或模型不受支持（HTTP {status}），请检查模型 ID 与类型"),
        500..=599 => format!("上游服务异常（HTTP {status}），请稍后重试"),
        _ => format!("上游返回 HTTP {status}"),
    }
}

fn shouldRetryMaxCompletionTokens(status: u16, body: &str) -> bool {
    if status != 400 {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("max_completion_tokens")
        || (lower.contains("max_tokens")
            && (lower.contains("unsupported")
                || lower.contains("not supported")
                || lower.contains("instead")))
}

fn shouldFallbackToResponses(status: u16, body: &str) -> bool {
    if matches!(status, 404 | 405 | 501) {
        return true;
    }
    if status != 400 {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("/v1/responses")
        || lower.contains("responses api")
        || lower.contains("not a chat model")
        || lower.contains("v1/chat/completions")
}

fn hasJsonError(val: &serde_json::Value) -> bool {
    if val.get("type").and_then(serde_json::Value::as_str) == Some("error") {
        return true;
    }
    match val.get("error") {
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => false,
        Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    }
}

fn matchesModelId(rawId: &str, targetId: &str) -> bool {
    let trimmed = rawId.trim();
    trimmed == targetId || trimmed.strip_prefix("models/") == Some(targetId)
}

fn isValidModelMetadataBody(rawBody: &str, targetId: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(rawBody) else {
        return false;
    };
    let Some(obj) = parsed.as_object() else {
        return false;
    };
    if hasJsonError(&parsed) {
        return false;
    }
    let rawId = obj
        .get("id")
        .and_then(serde_json::Value::as_str)
        .or_else(|| obj.get("name").and_then(serde_json::Value::as_str))
        .or_else(|| {
            obj.get("data").and_then(serde_json::Value::as_object).and_then(|d| {
                d.get("id")
                    .and_then(serde_json::Value::as_str)
                    .or_else(|| d.get("name").and_then(serde_json::Value::as_str))
            })
        })
        .unwrap_or("");
    matchesModelId(rawId, targetId)
}

enum ModelsListCheck {
    Found,
    NotFound,
    Invalid,
}

fn checkModelsBody(rawBody: &str, targetId: &str) -> ModelsListCheck {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(rawBody) else {
        return ModelsListCheck::Invalid;
    };
    if hasJsonError(&parsed) {
        return ModelsListCheck::Invalid;
    }
    let items: Option<&[serde_json::Value]> = match &parsed {
        serde_json::Value::Array(list) => Some(list.as_slice()),
        serde_json::Value::Object(o) => ["data", "models"]
            .iter()
            .find_map(|k| o.get(*k).and_then(serde_json::Value::as_array))
            .map(|v| v.as_slice()),
        _ => None,
    };
    let Some(items) = items else {
        return ModelsListCheck::Invalid;
    };
    let found = items.iter().any(|entry| {
        let rawId = match entry {
            serde_json::Value::String(s) => s.as_str(),
            serde_json::Value::Object(o) => o
                .get("id")
                .and_then(serde_json::Value::as_str)
                .or_else(|| o.get("name").and_then(serde_json::Value::as_str))
                .unwrap_or(""),
            _ => "",
        };
        matchesModelId(rawId, targetId)
    });
    if found {
        ModelsListCheck::Found
    } else {
        ModelsListCheck::NotFound
    }
}

fn hasNonEmptyTextField(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> bool {
    obj.get(key)
        .and_then(serde_json::Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

fn isValidEmbeddingResponse(rawBody: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(rawBody) else {
        return false;
    };
    let Some(obj) = parsed.as_object() else {
        return false;
    };
    if hasJsonError(&parsed) {
        return false;
    }
    obj.get("data")
        .and_then(serde_json::Value::as_array)
        .and_then(|list| list.first())
        .and_then(serde_json::Value::as_object)
        .and_then(|first| first.get("embedding"))
        .is_some_and(|emb| match emb {
            serde_json::Value::Array(arr) => {
                !arr.is_empty() && arr.iter().all(|v| v.as_f64().is_some_and(f64::is_finite))
            }
            serde_json::Value::String(s) => !s.trim().is_empty(),
            _ => false,
        })
}

fn isValidAnthropicResponse(rawBody: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(rawBody) else {
        return false;
    };
    let Some(obj) = parsed.as_object() else {
        return false;
    };
    if hasJsonError(&parsed) {
        return false;
    }
    let hasIdentity = obj.get("type").and_then(serde_json::Value::as_str) == Some("message")
        || obj.get("role").and_then(serde_json::Value::as_str) == Some("assistant")
        || obj
            .get("id")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
    let hasValidBlock = obj
        .get("content")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|blocks| {
            blocks.iter().filter_map(serde_json::Value::as_object).any(|block| {
                hasNonEmptyTextField(block, "text")
                    || hasNonEmptyTextField(block, "thinking")
                    || (block.get("type").and_then(serde_json::Value::as_str) == Some("tool_use")
                        && block
                            .get("name")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty()))
            })
        });
    hasIdentity && hasValidBlock
}

fn isValidResponsesResponse(rawBody: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(rawBody) else {
        return false;
    };
    let Some(obj) = parsed.as_object() else {
        return false;
    };
    if hasJsonError(&parsed) {
        return false;
    }
    if matches!(
        obj.get("status").and_then(serde_json::Value::as_str),
        Some("failed" | "cancelled")
    ) {
        return false;
    }
    if hasNonEmptyTextField(obj, "output_text") {
        return true;
    }
    obj.get("output")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|items| {
            items.iter().filter_map(serde_json::Value::as_object).any(|item| {
                hasNonEmptyTextField(item, "text")
                    || (item.get("type").and_then(serde_json::Value::as_str)
                        == Some("function_call")
                        && item
                            .get("name")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty()))
                    || item
                        .get("content")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|parts| {
                            parts.iter().filter_map(serde_json::Value::as_object).any(|part| {
                                hasNonEmptyTextField(part, "text")
                                    || hasNonEmptyTextField(part, "refusal")
                            })
                        })
                    || item
                        .get("summary")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|parts| {
                            parts
                                .iter()
                                .filter_map(serde_json::Value::as_object)
                                .any(|part| hasNonEmptyTextField(part, "text"))
                        })
            })
        })
}

fn isValidChatMessagePart(container: &serde_json::Map<String, serde_json::Value>) -> bool {
    if hasNonEmptyTextField(container, "content")
        || hasNonEmptyTextField(container, "reasoning_content")
        || hasNonEmptyTextField(container, "reasoning")
        || hasNonEmptyTextField(container, "refusal")
    {
        return true;
    }
    if container
        .get("content")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|parts| {
            parts.iter().filter_map(serde_json::Value::as_object).any(|part| {
                hasNonEmptyTextField(part, "text") || hasNonEmptyTextField(part, "refusal")
            })
        })
    {
        return true;
    }
    container
        .get("tool_calls")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|calls| !calls.is_empty())
}

fn isValidChatCompletionsResponse(rawBody: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(rawBody) else {
        return false;
    };
    let Some(obj) = parsed.as_object() else {
        return false;
    };
    if hasJsonError(&parsed) {
        return false;
    }
    obj.get("choices")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|list| {
            list.iter().filter_map(serde_json::Value::as_object).any(|choice| {
                hasNonEmptyTextField(choice, "text")
                    || choice
                        .get("message")
                        .and_then(serde_json::Value::as_object)
                        .is_some_and(isValidChatMessagePart)
                    || choice
                        .get("delta")
                        .and_then(serde_json::Value::as_object)
                        .is_some_and(isValidChatMessagePart)
            })
        })
}

async fn readBoundedBody(
    response: &mut reqwest::Response,
    limit: usize,
) -> Result<BoundedBody, OfflineProviderError> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| OfflineProviderError::badGateway("读取上游测试响应失败"))?
    {
        if body.len() + chunk.len() > limit {
            return Ok(BoundedBody::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(BoundedBody::Complete(
        String::from_utf8_lossy(&body).into_owned(),
    ))
}

async fn sendJsonProbe(
    pinned: &PinnedProbeClient,
    url: &str,
    anthropic: bool,
    key: Option<&Zeroizing<String>>,
    payload: &serde_json::Value,
    maxBytes: usize,
) -> Result<(u16, BoundedBody), OfflineProviderError> {
    let mut call = pinned
        .client
        .post(url)
        .header("accept", "application/json")
        .header("content-type", "application/json");
    if anthropic {
        call = call.header("anthropic-version", "2023-06-01");
    }
    if let Some(key) = key {
        let (name, value) = providerAuthHeader(anthropic, key.as_str())?;
        call = call.header(name, value);
    }
    let bodyBytes = serde_json::to_vec(payload).map_err(|_| {
        OfflineProviderError::unavailable("SERIALIZE_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    let mut response = call.body(bodyBytes).send().await.map_err(|err| {
        if err.is_timeout() {
            OfflineProviderError::unavailable("UPSTREAM_UNREACHABLE", "请求超时，请检查模型或网络状态")
        } else {
            OfflineProviderError::unavailable(
                "UPSTREAM_UNREACHABLE",
                "无法连接供应商地址，请检查 Base URL 与网络状态",
            )
        }
    })?;
    if !matchesPinnedAddr(response.remote_addr(), &pinned.addresses) {
        return Err(OfflineProviderError::forbidden("上游连接地址校验失败"));
    }
    let status = response.status();
    if status.is_redirection() {
        return Err(OfflineProviderError::unavailable(
            "UPSTREAM_UNREACHABLE",
            "无法连接供应商地址，请检查 Base URL 与网络状态",
        ));
    }
    let body = readBoundedBody(&mut response, maxBytes).await?;
    Ok((status.as_u16(), body))
}

impl OfflineProviderStore {
    async fn resolveEndpoint(
        &self,
        id: Option<&str>,
        protocol: Option<OfflineProviderProtocol>,
        baseUrl: Option<&str>,
        apiKey: Option<&str>,
        clearApiKey: bool,
        baseChangedAction: &str,
    ) -> Result<ResolvedEndpoint, OfflineProviderError> {
        let requestedBase = baseUrl
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalizeProviderBaseUrl)
            .transpose()?;
        let explicit = Zeroizing::new(apiKey.unwrap_or("").trim().to_owned());

        let (normalizedBase, explicitProtocol, key) = match id
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(providerId) => {
                let stored = match self.inspectForPreflight(providerId, None).await {
                    Ok(record) => Some(record),
                    Err(err) if err.status == 404 => None,
                    Err(err) => return Err(err),
                };
                if clearApiKey {
                    let normalized = match requestedBase {
                        Some(base) => base,
                        None => match stored.as_ref() {
                            Some(record) => normalizeProviderBaseUrl(&record.baseUrl)?,
                            None => {
                                return Err(OfflineProviderError::badRequest(
                                    "请先填写供应商 Base URL",
                                ));
                            }
                        },
                    };
                    (
                        normalized,
                        protocol.or_else(|| stored.as_ref().map(|r| r.protocol)),
                        None,
                    )
                } else if !explicit.is_empty() {
                    let normalized = match requestedBase {
                        Some(base) => base,
                        None => match stored.as_ref() {
                            Some(record) => normalizeProviderBaseUrl(&record.baseUrl)?,
                            None => {
                                return Err(OfflineProviderError::badRequest(
                                    "请先填写供应商 Base URL",
                                ));
                            }
                        },
                    };
                    (
                        normalized,
                        protocol.or_else(|| stored.as_ref().map(|r| r.protocol)),
                        Some(explicit),
                    )
                } else if let Some(record) = stored {
                    let recordBase = normalizeProviderBaseUrl(&record.baseUrl)?;
                    let explicitProtocol = protocol.or(Some(record.protocol));
                    if let Some(reqBase) = requestedBase
                        && reqBase != recordBase
                    {
                        if record.apiKeyHandle.is_some() {
                            return Err(OfflineProviderError::badRequest(format!(
                                "已修改供应商 Base URL，请重新输入对应的 API Key 后再{baseChangedAction}"
                            )));
                        }
                        (reqBase, explicitProtocol, None)
                    } else {
                        let secret = self.loadSecretForRecord(&record).await?;
                        let loadedKey = match secret {
                            Some(bytes) => {
                                let raw = String::from_utf8(bytes.to_vec()).map_err(|_| {
                                    OfflineProviderError::unavailable(
                                        "KEY_ENCODING",
                                        "服务暂时不可用，请稍后再试",
                                    )
                                })?;
                                let trimmed = raw.trim().to_owned();
                                (!trimmed.is_empty()).then_some(Zeroizing::new(trimmed))
                            }
                            None => None,
                        };
                        (recordBase, explicitProtocol, loadedKey)
                    }
                } else {
                    let normalized = requestedBase.ok_or_else(|| {
                        OfflineProviderError::badRequest("请先填写供应商 Base URL")
                    })?;
                    (normalized, protocol, None)
                }
            }
            None => {
                let normalized = requestedBase.ok_or_else(|| {
                    OfflineProviderError::badRequest("请先填写供应商 Base URL")
                })?;
                let key = (!clearApiKey && !explicit.is_empty()).then_some(explicit);
                (normalized, protocol, key)
            }
        };

        let v1Base = toOpenAiV1BaseUrl(&normalizedBase)?;
        Ok(ResolvedEndpoint {
            normalizedBase,
            v1Base,
            explicitProtocol,
            key,
        })
    }

    async fn fetchModelsWithResolved(
        &self,
        resolved: &ResolvedEndpoint,
        pinned: &PinnedProbeClient,
        protocolOverride: Option<OfflineProviderProtocol>,
        allowBareFallback: bool,
    ) -> Result<FetchedModels, OfflineProviderError> {
        let protocol = protocolOverride.or(resolved.explicitProtocol);
        let normalized = &resolved.normalizedBase;
        let v1Base = &resolved.v1Base;
        let key = &resolved.key;
        let anthropic = protocol == Some(OfflineProviderProtocol::Anthropic);
        let mut candidates = Vec::new();
        if anthropic {
            candidates.push(format!("{}/v1/models", stripTrailingV1(normalized)));
        } else {
            candidates.push(format!("{v1Base}/models"));
            if allowBareFallback && v1Base != normalized {
                candidates.push(format!("{normalized}/models"));
            }
        }
        let mut lastStatus = 0;
        for (index, url) in candidates.iter().enumerate() {
            let mut call = pinned
                .client
                .get(url)
                .header("accept", "application/json");
            if anthropic {
                call = call.header("anthropic-version", "2023-06-01");
            }
            if let Some(key) = key {
                let (name, value) = providerAuthHeader(anthropic, key.as_str())?;
                call = call.header(name, value);
            }
            let mut response = call.send().await.map_err(|_| {
                OfflineProviderError::unavailable(
                    "UPSTREAM_UNREACHABLE",
                    "无法连接供应商地址，请检查 Base URL 与网络状态",
                )
            })?;
            if !matchesPinnedAddr(response.remote_addr(), &pinned.addresses) {
                return Err(OfflineProviderError::forbidden("上游连接地址校验失败"));
            }
            let status = response.status();
            lastStatus = status.as_u16();
            if status.is_redirection() {
                return Err(OfflineProviderError::unavailable(
                    "UPSTREAM_UNREACHABLE",
                    "无法连接供应商地址，请检查 Base URL 与网络状态",
                ));
            }
            if status.as_u16() == 404 && index + 1 < candidates.len() {
                continue;
            }
            if !status.is_success() {
                return Err(OfflineProviderError::badGateway(format!(
                    "获取上游模型列表失败（HTTP {}）",
                    status.as_u16()
                )));
            }
            let body = match readBoundedBody(&mut response, maxModelsBodyBytes).await? {
                BoundedBody::Complete(text) => text,
                BoundedBody::TooLarge => {
                    return Err(OfflineProviderError::badGateway("上游模型列表响应过大"));
                }
            };
            return Ok(FetchedModels { body, protocol });
        }
        Err(OfflineProviderError::badGateway(format!(
            "获取上游模型列表失败（HTTP {lastStatus}）"
        )))
    }

    /// 用已保存的 Key（同一 Base URL 时）或本次明文 Key 请求 `/models`。钥匙串解封与出站都在本函数内，
    /// 明文 Key 不返回给调用方。
    pub async fn fetchModelsPayload(
        &self,
        request: FetchModelsRequest,
    ) -> Result<FetchedModels, OfflineProviderError> {
        let resolved = self
            .resolveEndpoint(
                request.id.as_deref(),
                request.protocol,
                request.baseUrl.as_deref(),
                request.apiKey.as_deref(),
                request.clearApiKey,
                "获取模型",
            )
            .await?;
        let pinned = buildPinnedProbeClient(&resolved.normalizedBase, modelsTimeout).await?;
        self.fetchModelsWithResolved(&resolved, &pinned, None, true)
            .await
    }

    /// 对单个模型执行连通性与可用性测试；钥匙串解封与出站都在本函数内，明文 Key 不返回，且不透出上游控制文本。
    pub async fn testModel(
        &self,
        request: TestModelRequest,
    ) -> Result<TestModelOutcome, OfflineProviderError> {
        let modelId = request.modelId.trim();
        if modelId.is_empty()
            || modelId.chars().any(|c| c == ',' || c.is_whitespace())
            || modelId.encode_utf16().count() > maxModelIdChars
        {
            return Err(OfflineProviderError::badRequest("模型 ID 无效"));
        }
        let resolved = self
            .resolveEndpoint(
                request.id.as_deref(),
                request.protocol,
                request.baseUrl.as_deref(),
                request.apiKey.as_deref(),
                request.clearApiKey,
                "测试模型",
            )
            .await?;
        let protocol = resolved
            .explicitProtocol
            .unwrap_or(OfflineProviderProtocol::Openai);
        let effectiveType = match protocol {
            OfflineProviderProtocol::Anthropic | OfflineProviderProtocol::OpenaiResponses => {
                OfflineModelType::Text
            }
            _ => request.modelType,
        };
        let pinned = buildPinnedProbeClient(&resolved.normalizedBase, testModelTimeout).await?;
        let started = std::time::Instant::now();
        let latencyMs = || started.elapsed().as_millis().min(u64::MAX as u128) as u64;

        // 图片 / 视频 / 音频模型只做元数据校验，避免触发付费或长耗时生成任务。
        if matches!(
            effectiveType,
            OfflineModelType::Image | OfflineModelType::Video | OfflineModelType::Audio
        ) {
            if let Ok(mut directUrl) = Url::parse(&format!("{}/models", resolved.v1Base)) {
                let appended = if let Ok(mut segs) = directUrl.path_segments_mut() {
                    segs.push(modelId);
                    true
                } else {
                    false
                };
                if appended {
                    let mut call = pinned
                        .client
                        .get(directUrl)
                        .header("accept", "application/json");
                    if let Some(key) = &resolved.key {
                        let (name, value) = providerAuthHeader(false, key.as_str())?;
                        call = call.header(name, value);
                    }
                    if let Ok(mut resp) = call.send().await {
                        if !matchesPinnedAddr(resp.remote_addr(), &pinned.addresses) {
                            return Err(OfflineProviderError::forbidden("上游连接地址校验失败"));
                        }
                        if resp.status().is_success()
                            && let Ok(BoundedBody::Complete(body)) =
                                readBoundedBody(&mut resp, maxTestBodyBytes).await
                            && isValidModelMetadataBody(&body, modelId)
                        {
                            return Ok(TestModelOutcome {
                                ok: true,
                                latencyMs: latencyMs(),
                                mode: "metadata".into(),
                                detail: "模型可访问（元数据校验，未消耗生成额度）".into(),
                            });
                        }
                    }
                }
            }
            let fetched = self
                .fetchModelsWithResolved(&resolved, &pinned, Some(protocol), false)
                .await?;
            return Ok(match checkModelsBody(&fetched.body, modelId) {
                ModelsListCheck::Found => TestModelOutcome {
                    ok: true,
                    latencyMs: latencyMs(),
                    mode: "metadata".into(),
                    detail: "模型在可用列表中（元数据校验，未消耗生成额度）".into(),
                },
                ModelsListCheck::NotFound => TestModelOutcome {
                    ok: false,
                    latencyMs: latencyMs(),
                    mode: "metadata".into(),
                    detail: "接口可连通，但模型列表中未找到该模型 ID".into(),
                },
                ModelsListCheck::Invalid => {
                    let invalidBody = BoundedBody::Complete(fetched.body);
                    TestModelOutcome {
                        ok: false,
                        latencyMs: latencyMs(),
                        mode: "metadata".into(),
                        detail: formatProbeFailure(200, &invalidBody, maxModelsBodyBytes, "模型列表"),
                    }
                }
            });
        }

        if effectiveType == OfflineModelType::Embedding {
            let url = format!("{}/embeddings", resolved.v1Base);
            let payload = serde_json::json!({ "model": modelId, "input": "ping" });
            let (status, body) = sendJsonProbe(
                &pinned,
                &url,
                false,
                resolved.key.as_ref(),
                &payload,
                maxEmbeddingTestBodyBytes,
            )
            .await?;
            if (200..300).contains(&status)
                && body.asStr().is_some_and(isValidEmbeddingResponse)
            {
                return Ok(TestModelOutcome {
                    ok: true,
                    latencyMs: latencyMs(),
                    mode: "embedding".into(),
                    detail: "向量接口可用".into(),
                });
            }
            return Ok(TestModelOutcome {
                ok: false,
                latencyMs: latencyMs(),
                mode: "embedding".into(),
                detail: formatProbeFailure(status, &body, maxEmbeddingTestBodyBytes, "向量接口"),
            });
        }

        if protocol == OfflineProviderProtocol::Anthropic {
            let url = format!("{}/v1/messages", stripTrailingV1(&resolved.normalizedBase));
            let payload = serde_json::json!({
                "model": modelId,
                "max_tokens": 16,
                "messages": [{ "role": "user", "content": "hi" }],
            });
            let (status, body) = sendJsonProbe(
                &pinned,
                &url,
                true,
                resolved.key.as_ref(),
                &payload,
                maxTestBodyBytes,
            )
            .await?;
            return Ok(
                if (200..300).contains(&status)
                    && body.asStr().is_some_and(isValidAnthropicResponse)
                {
                    TestModelOutcome {
                        ok: true,
                        latencyMs: latencyMs(),
                        mode: "anthropic".into(),
                        detail: "Anthropic 对话接口可用".into(),
                    }
                } else {
                    TestModelOutcome {
                        ok: false,
                        latencyMs: latencyMs(),
                        mode: "anthropic".into(),
                        detail: formatProbeFailure(
                            status,
                            &body,
                            maxTestBodyBytes,
                            "Anthropic 对话接口",
                        ),
                    }
                },
            );
        }

        let probeResponses = || async {
            let url = format!("{}/responses", resolved.v1Base);
            let payload = serde_json::json!({
                "model": modelId,
                "input": "hi",
                "max_output_tokens": 16,
            });
            let (status, body) = sendJsonProbe(
                &pinned,
                &url,
                false,
                resolved.key.as_ref(),
                &payload,
                maxTestBodyBytes,
            )
            .await?;
            let ok = (200..300).contains(&status)
                && body.asStr().is_some_and(isValidResponsesResponse);
            Ok::<_, OfflineProviderError>((ok, status, body))
        };

        if protocol == OfflineProviderProtocol::OpenaiResponses {
            let (ok, status, body) = probeResponses().await?;
            return Ok(if ok {
                TestModelOutcome {
                    ok: true,
                    latencyMs: latencyMs(),
                    mode: "responses".into(),
                    detail: "Responses 接口可用".into(),
                }
            } else {
                TestModelOutcome {
                    ok: false,
                    latencyMs: latencyMs(),
                    mode: "responses".into(),
                    detail: formatProbeFailure(status, &body, maxTestBodyBytes, "Responses 接口"),
                }
            });
        }

        // OpenAI Chat Completions（仅按 v1Base 请求，adaptive 模式在不支持 chat 时回退探测 v1Base/responses）。
        let chatUrl = format!("{}/chat/completions", resolved.v1Base);
        let chatPayload = serde_json::json!({
            "model": modelId,
            "messages": [{ "role": "user", "content": "hi" }],
            "max_tokens": 16,
        });
        let (mut status, mut body) = sendJsonProbe(
            &pinned,
            &chatUrl,
            false,
            resolved.key.as_ref(),
            &chatPayload,
            maxTestBodyBytes,
        )
        .await?;
        if body
            .asStr()
            .is_some_and(|raw| shouldRetryMaxCompletionTokens(status, raw))
        {
            let retryPayload = serde_json::json!({
                "model": modelId,
                "messages": [{ "role": "user", "content": "hi" }],
                "max_completion_tokens": 16,
            });
            (status, body) = sendJsonProbe(
                &pinned,
                &chatUrl,
                false,
                resolved.key.as_ref(),
                &retryPayload,
                maxTestBodyBytes,
            )
            .await?;
        }
        if (200..300).contains(&status) && body.asStr().is_some_and(isValidChatCompletionsResponse)
        {
            return Ok(TestModelOutcome {
                ok: true,
                latencyMs: latencyMs(),
                mode: "chat".into(),
                detail: "对话接口可用".into(),
            });
        }
        if protocol == OfflineProviderProtocol::Openai
            && shouldFallbackToResponses(status, body.asStr().unwrap_or(""))
            && let Ok((true, _, _)) = probeResponses().await
        {
            return Ok(TestModelOutcome {
                ok: true,
                latencyMs: latencyMs(),
                mode: "responses".into(),
                detail: "Responses 接口可用".into(),
            });
        }
        Ok(TestModelOutcome {
            ok: false,
            latencyMs: latencyMs(),
            mode: "chat".into(),
            detail: formatProbeFailure(status, &body, maxTestBodyBytes, "对话接口"),
        })
    }

    /// 经显式绑定的已启用自定义供应商代发媒体接口请求；钥匙串解封与出站都在本函数内，
    /// 明文 API Key 绝不暴露给调用方，非 2xx 响应体自动剔除明文 Key 回显。
    #[allow(clippy::too_many_arguments)]
    pub async fn mediaRequest(
        &self,
        providerId: &str,
        method: &str,
        pathAndQuery: &str,
        contentType: Option<&str>,
        payload: Option<Vec<u8>>,
        idempotencyKey: Option<&str>,
        queryOnly: bool,
        maxBodyBytes: usize,
    ) -> Result<CustomMediaResponse, OfflineProviderError> {
        let httpMethod = match method {
            "GET" => reqwest::Method::GET,
            "POST" => reqwest::Method::POST,
            "DELETE" => reqwest::Method::DELETE,
            _ => return Err(OfflineProviderError::badRequest("不支持的媒体请求方法")),
        };
        if !allowedCustomMediaPath(pathAndQuery) {
            return Err(OfflineProviderError::badRequest("自定义供应商媒体路径无效"));
        }
        let (view, secret) = self.resolveForProxy(providerId, None).await?;
        if !view.enabled {
            return Err(OfflineProviderError::forbidden("原自定义供应商已停用"));
        }
        if view.protocol == OfflineProviderProtocol::Anthropic {
            return Err(OfflineProviderError::badRequest(
                "Anthropic 协议供应商不支持媒体接口",
            ));
        }
        let normalizedBase = normalizeProviderBaseUrl(&view.baseUrl)?;
        let rootBase = stripTrailingV1(&normalizedBase);
        let targetUrl = Url::parse(&format!("{rootBase}{pathAndQuery}"))
            .map_err(|_| OfflineProviderError::badRequest("自定义媒体供应商地址无效"))?;
        let baseOrigin = Url::parse(&rootBase)
            .map_err(|_| OfflineProviderError::badRequest("自定义媒体供应商地址无效"))?;
        if targetUrl.origin() != baseOrigin.origin() {
            return Err(OfflineProviderError::badRequest("自定义媒体供应商地址无效"));
        }
        let key: Option<Zeroizing<String>> = match secret {
            Some(bytes) => {
                let raw = String::from_utf8(bytes.to_vec()).map_err(|_| {
                    OfflineProviderError::unavailable("KEY_ENCODING", "服务暂时不可用，请稍后再试")
                })?;
                let trimmed = raw.trim().to_owned();
                (!trimmed.is_empty()).then_some(Zeroizing::new(trimmed))
            }
            None => None,
        };
        let requestTimeout = if queryOnly {
            std::time::Duration::from_secs(30)
        } else {
            std::time::Duration::from_secs(120)
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(std::time::Duration::from_secs(30))
            .timeout(requestTimeout)
            .build()
            .map_err(|_| {
                OfflineProviderError::unavailable("HTTP_CLIENT_INIT", "服务暂时不可用，请稍后再试")
            })?;
        let accept = if payload.is_none() && pathAndQuery.starts_with("/v1/videos/") {
            "application/json"
        } else {
            "*/*"
        };
        let mut req = client
            .request(httpMethod, targetUrl)
            .header(reqwest::header::ACCEPT, accept);
        if let Some(ref k) = key {
            let bearer = Zeroizing::new(format!("Bearer {}", k.as_str()));
            let mut val = reqwest::header::HeaderValue::from_str(bearer.as_str())
                .map_err(|_| OfflineProviderError::badRequest("API Key 包含非法控制字符"))?;
            val.set_sensitive(true);
            req = req.header(reqwest::header::AUTHORIZATION, val);
        }
        if let Some(idemp) = idempotencyKey.filter(|s| !s.is_empty()) {
            req = req.header("idempotency-key", idemp);
        }
        if let Some(bytes) = payload {
            if let Some(ct) = contentType {
                req = req.header(reqwest::header::CONTENT_TYPE, ct);
            }
            req = req.body(bytes);
        }
        let mut resp = req.send().await.map_err(|_| {
            OfflineProviderError::unavailable("UPSTREAM_UNREACHABLE", "站点媒体服务暂时不可用")
        })?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            return Err(OfflineProviderError::unavailable(
                "UPSTREAM_REDIRECT_REJECTED",
                "站点媒体服务暂时不可用",
            ));
        }
        let respContentType = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let xPartnerNoCharge = resp
            .headers()
            .get("x-partner-no-charge")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let limit = if (200..300).contains(&status) {
            maxBodyBytes.clamp(64 * 1024, 100 * 1024 * 1024)
        } else {
            64 * 1024
        };
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| {
            OfflineProviderError::unavailable("UPSTREAM_STREAM_FAILED", "站点媒体服务暂时不可用")
        })? {
            if body.len() + chunk.len() > limit {
                if (200..300).contains(&status) {
                    return Err(OfflineProviderError::badGateway("媒体响应超过大小限制"));
                }
                break;
            }
            body.extend_from_slice(&chunk);
        }
        if !(200..300).contains(&status)
            && let Some(ref k) = key
            && !k.is_empty()
        {
            let sanitized = String::from_utf8_lossy(&body).replace(k.as_str(), "");
            body = sanitized.into_bytes();
        }
        Ok(CustomMediaResponse {
            status,
            contentType: respContentType,
            xPartnerNoCharge,
            body,
        })
    }

    /// 经由已绑定的离线自定义供应商发起 OpenAI 兼容 `/v1/embeddings` 请求；
    /// 凭据不出本模块，禁止重定向，并复用 `buildPinnedProbeClient` 的 SSRF/HTTPS 校验。
    pub async fn requestEmbeddings(
        &self,
        providerId: &str,
        expectedBaseUrl: &str,
        upstreamModelId: &str,
        texts: &[String],
        maxBytes: usize,
    ) -> Result<Vec<u8>, OfflineProviderError> {
        let (view, secret) = self.resolveForProxy(providerId, None).await?;
        if !view.enabled {
            return Err(OfflineProviderError::forbidden("目标供应商已停用"));
        }
        if view.protocol == OfflineProviderProtocol::Anthropic {
            return Err(OfflineProviderError::badRequest(
                "Anthropic 协议供应商不支持向量模型",
            ));
        }
        let normalizedBase = normalizeProviderBaseUrl(&view.baseUrl)?;
        if normalizedBase != normalizeProviderBaseUrl(expectedBaseUrl)? {
            return Err(OfflineProviderError::conflict("自定义供应商地址已变更"));
        }
        let key: Option<Zeroizing<String>> = match secret {
            Some(bytes) if !bytes.is_empty() => {
                let raw = String::from_utf8(bytes.to_vec()).map_err(|_| {
                    OfflineProviderError::unavailable(
                        "KEY_ENCODING",
                        "服务暂时不可用，请稍后再试",
                    )
                })?;
                let trimmed = raw.trim().to_owned();
                (!trimmed.is_empty()).then_some(Zeroizing::new(trimmed))
            }
            _ => None,
        };
        let v1Base = toOpenAiV1BaseUrl(&normalizedBase)?;
        let url = format!("{v1Base}/embeddings");
        let pinned =
            buildPinnedProbeClient(&normalizedBase, std::time::Duration::from_secs(30)).await?;
        let payload = serde_json::json!({
            "model": upstreamModelId,
            "input": texts,
            "encoding_format": "float",
        });
        let (status, body) =
            sendJsonProbe(&pinned, &url, false, key.as_ref(), &payload, maxBytes).await?;
        if !(200..300).contains(&status) {
            return Err(OfflineProviderError::upstreamStatus(
                status,
                formatProbeFailure(status, &body, maxBytes, "向量接口"),
            ));
        }
        match body {
            BoundedBody::Complete(text) => Ok(text.into_bytes()),
            BoundedBody::TooLarge => {
                Err(OfflineProviderError::badGateway("向量响应体积超出限制"))
            }
        }
    }
}

fn allowedCustomMediaPath(pathAndQuery: &str) -> bool {
    if !pathAndQuery.starts_with('/')
        || pathAndQuery.len() > 4096
        || pathAndQuery
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'#')
    {
        return false;
    }
    let pathOnly = pathAndQuery.split('?').next().unwrap_or(pathAndQuery);
    !pathOnly.split('/').any(|seg| seg == ".." || seg == ".")
}

/// 自定义供应商媒体请求的原始 HTTP 响应；不含明文 API Key。
#[derive(Debug, Clone)]
pub struct CustomMediaResponse {
    pub status: u16,
    pub contentType: String,
    pub xPartnerNoCharge: bool,
    pub body: Vec<u8>,
}
