//! Coda 的既有更新協定。網路來源不受信任；只驗證封套中的原始 UTF-8 位元組。
#![allow(non_snake_case, non_upper_case_globals)] // Coda 自有名稱統一使用小駝峰。
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::{digest, signature};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    io::{self, Read},
};
#[path = "download.rs"]
mod download;
pub use download::{Feed, Prepared, archiveLimit, writePatch};
#[path = "updateLayout.rs"]
mod layout;
pub use layout::{
    Archive, Layout, Required, bunLayout, checkTree, deserializeOptionalLayout, infoPath,
    inspectArchive, inspectArchiveAnyApp, inspectArchiveForApp, nativeLayout, required, topDir,
};

const officialUrl: &str = "https://dl.codabot.app/desktop";
const officialKeys: &str = include_str!("../../../apps/desktop/shell/updateKeys.json");
const compiledAppProduct: Option<&str> = option_env!("CODA_APP_PRODUCT");
const compiledAppIdentifier: Option<&str> = option_env!("CODA_APP_IDENTIFIER");

#[derive(Debug)]
pub enum Error {
    Configuration(&'static str),
    InvalidDocument(&'static str),
    Conflict(&'static str),
    Unavailable(&'static str),
    Io(io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Configuration(s)
            | Self::InvalidDocument(s)
            | Self::Conflict(s)
            | Self::Unavailable(s) => f.write_str(s),
            Self::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppTarget {
    product: &'static str,
    identifier: String,
}

fn defaultProductParts(product: &str) -> Result<(&'static str, &'static str)> {
    match product {
        "bot" => Ok(("bot", "local.coda.desktop")),
        "work" => Ok(("work", "local.coda.work")),
        "harness" => Ok(("harness", "local.coda.harness")),
        "science" => Ok(("science", "local.coda.science")),
        _ => Err(Error::Configuration("不支援的應用產品識別")),
    }
}

fn validIdentifier(identifier: &str) -> bool {
    !identifier.is_empty()
        && identifier.len() <= 128
        && identifier
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && identifier
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
        && !identifier.contains("..")
        && identifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

impl AppTarget {
    pub fn current() -> Result<Self> {
        let product = compiledAppProduct
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("bot");
        let (product, defaultIdentifier) = defaultProductParts(product)?;
        let identifier = match compiledAppIdentifier {
            Some(raw) => {
                let trimmed = raw.trim();
                if !validIdentifier(trimmed) {
                    return Err(Error::Configuration("應用識別碼無效"));
                }
                trimmed
            }
            None => defaultIdentifier,
        };
        Ok(Self {
            product,
            identifier: identifier.to_owned(),
        })
    }

    pub fn forProduct(product: &str) -> Result<Self> {
        let (product, identifier) = defaultProductParts(product)?;
        Ok(Self {
            product,
            identifier: identifier.to_owned(),
        })
    }

    pub fn withIdentifier(product: &str, identifier: &str) -> Result<Self> {
        let (product, _) = defaultProductParts(product)?;
        let trimmed = identifier.trim();
        if !validIdentifier(trimmed) {
            return Err(Error::Configuration("應用識別碼無效"));
        }
        Ok(Self {
            product,
            identifier: trimmed.to_owned(),
        })
    }

    pub fn fromIdentifier(identifier: &str) -> Result<Self> {
        match identifier {
            "local.coda.desktop" => Self::forProduct("bot"),
            "local.coda.work" => Self::forProduct("work"),
            "local.coda.harness" => Self::forProduct("harness"),
            "local.coda.science" => Self::forProduct("science"),
            _ => Err(Error::Configuration("未知的應用識別碼")),
        }
    }

    pub fn product(&self) -> &'static str {
        self.product
    }

    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn updatePrefix(&self, channel: &str, platform: &str, arch: &str) -> String {
        if self.product == "bot" {
            format!("{channel}-{platform}-{arch}-tauri-")
        } else {
            format!("{channel}-{}-{platform}-{arch}-tauri-", self.product)
        }
    }

    pub fn topDir(&self, os: &str) -> &'static str {
        match (self.product, os == "macos") {
            ("bot", true) => "Coda Bot.app",
            ("bot", false) => "CodaBot",
            ("work", true) => "Coda for Work.app",
            ("work", false) => "CodaForWork",
            ("harness", true) => "Coda Harness.app",
            ("harness", false) => "CodaHarness",
            ("science", true) => "Coda for Science.app",
            ("science", false) => "CodaForScience",
            (_, true) => "Coda Bot.app",
            (_, false) => "CodaBot",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    schemaVersion: u32,
    payload: String,
    signature: String,
}

fn json<T: DeserializeOwned>(document: &[u8], limit: usize) -> Result<T> {
    if document.len() > limit {
        return Err(Error::InvalidDocument("更新文件過大"));
    }
    serde_json::from_slice(document).map_err(|_| Error::InvalidDocument("更新文件格式無效"))
}

fn signed<T: DeserializeOwned>(document: &[u8]) -> Result<T> {
    let envelope: Envelope = json(document, 16 * 1024)?;
    if envelope.schemaVersion != 1 {
        return Err(Error::InvalidDocument("更新簽名版本無效"));
    }
    let signature = STANDARD
        .decode(envelope.signature)
        .map_err(|_| Error::InvalidDocument("更新簽名編碼無效"))?;
    let keys = match option_env!("CODA_DESKTOP_UPDATE_PUBLIC_KEYS") {
        Some(keys) => keys,
        None if option_env!("CODA_DESKTOP_UPDATE_URL").unwrap_or(officialUrl) == officialUrl => {
            serde_json::from_str::<&str>(officialKeys)
                .map_err(|_| Error::Configuration("官方公鑰格式無效"))?
        }
        None => "",
    };
    let mut verified = false;
    let mut configured = false;
    for key in keys.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        configured = true;
        let raw = URL_SAFE_NO_PAD
            .decode(key)
            .ok()
            .filter(|bytes| bytes.len() == 32)
            .ok_or(Error::Configuration("更新公鑰格式無效"))?;
        verified |= signature::UnparsedPublicKey::new(&signature::ED25519, raw)
            .verify(envelope.payload.as_bytes(), &signature)
            .is_ok();
    }
    if !configured {
        return Err(Error::Configuration("客戶端沒有更新公鑰"));
    }
    if !verified {
        return Err(Error::Conflict("更新簽名不符"));
    }
    json(envelope.payload.as_bytes(), 16 * 1024)
}

// 與 releaseShared.compareVersions 一致：dev < alpha < beta < rc < 正式版。
pub fn compareVersions(left: &str, right: &str) -> Option<std::cmp::Ordering> {
    Some(version(left)?.cmp(&version(right)?))
}

/// 是否为发布脚本认可的版本号（`X.Y.Z` 或 `X.Y.Z-<渠道>.N`）。
pub fn validVersion(value: &str) -> bool {
    version(value).is_some()
}

fn version(value: &str) -> Option<(u64, u64, u64, u8, u64)> {
    fn number(s: &str) -> Option<u64> {
        if s.is_empty()
            || !s.bytes().all(|b| b.is_ascii_digit())
            || (s.len() > 1 && s.starts_with('0'))
        {
            return None;
        }
        s.parse().ok()
    }
    let (core, suffix) = value
        .split_once('-')
        .map_or((value, None), |(v, s)| (v, Some(s)));
    let mut parts = core.split('.');
    let numbers = (
        number(parts.next()?)?,
        number(parts.next()?)?,
        number(parts.next()?)?,
    );
    if parts.next().is_some() {
        return None;
    }
    let (rank, build) = if let Some(suffix) = suffix {
        let (channel, build) = suffix.split_once('.')?;
        let build = number(build)?;
        if build == 0 {
            return None;
        }
        (
            match channel {
                "dev" => 0,
                "alpha" => 1,
                "beta" => 2,
                "rc" => 3,
                _ => return None,
            },
            build,
        )
    } else {
        (4, 0)
    };
    Some((numbers.0, numbers.1, numbers.2, rank, build))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schemaVersion: u32,
    identifier: String,
    channel: String,
    platform: String,
    arch: String,
    version: String,
    hash: String,
    #[serde(default, deserialize_with = "deserializeOptionalLayout")]
    layoutVersion: Option<u32>,
    artifact: Artifact,
}

#[derive(Deserialize)]
struct Artifact {
    file: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Release {
    identifier: String,
    channel: String,
    platform: String,
    arch: String,
    version: String,
    hash: String,
    #[serde(default, deserialize_with = "deserializeOptionalLayout")]
    layoutVersion: Option<u32>,
    tarSha256: String,
}

pub struct VerifiedRelease {
    release: Release,
    layout: Layout,
    archive: String,
}

impl VerifiedRelease {
    pub fn identifier(&self) -> &str {
        &self.release.identifier
    }
    pub fn version(&self) -> &str {
        &self.release.version
    }
    pub fn hash(&self) -> &str {
        &self.release.hash
    }
    pub fn layout(&self) -> Layout {
        self.layout
    }
    pub fn archive(&self) -> &str {
        &self.archive
    }
    pub fn tarSha256(&self) -> &str {
        &self.release.tarSha256
    }
    /// 完整包解壓或套用補丁後皆檢查同一個 tar；實際換包前需再次呼叫。
    pub fn verifyTar(&self, tar: impl Read) -> Result<()> {
        verifyBytes(tar, self.tarSha256(), None)
    }
}

fn validSha(sha: &str) -> bool {
    sha.len() == 64
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// channel 與 installedVersion 由宿主讀自自己的安裝資訊，非由清單提供。
fn platformArch() -> Result<(&'static str, &'static str)> {
    let platform = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "win",
        "linux" => "linux",
        _ => return Err(Error::Configuration("不支援的更新平台")),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return Err(Error::Configuration("不支援的更新架構")),
    };
    Ok((platform, arch))
}

pub fn verifyRelease(
    document: &[u8],
    signature: &[u8],
    channel: &str,
    installedVersion: &str,
    localLayout: Option<Layout>,
) -> Result<VerifiedRelease> {
    let app = AppTarget::current()?;
    verifyReleaseForApp(
        document,
        signature,
        channel,
        installedVersion,
        localLayout,
        &app,
    )
}

pub fn verifyReleaseForApp(
    document: &[u8],
    signature: &[u8],
    channel: &str,
    installedVersion: &str,
    localLayout: Option<Layout>,
    app: &AppTarget,
) -> Result<VerifiedRelease> {
    let manifest: Manifest = json(document, 64 * 1024)?;
    let release: Release = signed(signature)?;
    let manifestLayout = Layout::parse(manifest.layoutVersion)?;
    let releaseLayout = Layout::parse(release.layoutVersion)?;
    let (platform, arch) = platformArch()?;
    let prefix = app.updatePrefix(channel, platform, arch);
    let archive = manifest.artifact.file;
    let current = version(installedVersion).ok_or(Error::Configuration("已安裝版本無效"))?;
    let target = version(&release.version).ok_or(Error::InvalidDocument("更新版本無效"))?;
    if !matches!(channel, "stable" | "canary")
        || manifest.schemaVersion != 1
        || release.identifier != app.identifier()
        || manifest.identifier != app.identifier()
        || release.channel != channel
        || manifest.channel != channel
        || release.platform != platform
        || manifest.platform != platform
        || release.arch != arch
        || manifest.arch != arch
        || manifestLayout != releaseLayout
        || release.version != manifest.version
        || release.hash != manifest.hash
        || release.hash.is_empty()
        || release.hash.len() > 64
        || !release.hash.bytes().all(|b| b.is_ascii_alphanumeric())
        || !validSha(&release.tarSha256)
        || !archive.starts_with(&prefix)
        || !archive.ends_with(".tar.zst")
        || !archive
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(Error::Conflict("更新清單與已簽目標或本機平台不符"));
    }
    if target < current {
        return Err(Error::Conflict("禁止降級"));
    }
    if let Some(local) = localLayout
        && releaseLayout != local
    {
        return Err(Error::Conflict(
            if local == Layout::Bun && releaseLayout == Layout::Native {
                "新版本已升級為新版應用架構，不支援應用內自動更新，請前往下載頁下載完整安裝包手動覆蓋安裝"
            } else {
                "更新歸檔的布局版本與目前安裝不相容，請下載完整安裝包手動安裝"
            },
        ));
    }
    Ok(VerifiedRelease {
        release,
        layout: releaseLayout,
        archive,
    })
}

fn verifyBytes(mut reader: impl Read, sha: &str, size: Option<u64>) -> Result<()> {
    let mut context = digest::Context::new(&digest::SHA256);
    let mut buffer = [0; 64 * 1024];
    let mut received = 0u64;
    loop {
        let count = reader.read(&mut buffer).map_err(Error::Io)?;
        if count == 0 {
            break;
        }
        received += count as u64;
        if size.is_some_and(|size| received > size) {
            return Err(Error::Conflict("檔案大小超過簽名宣告"));
        }
        context.update(&buffer[..count]);
    }
    let hash: String = context
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if size.is_some_and(|size| received != size) || hash != sha {
        return Err(Error::Conflict("檔案與簽名不符"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModuleSpec<'a> {
    pub kind: &'a str,
    pub expectedHostVersion: u32,
    pub jsName: &'a str,
    pub cssName: &'a str,
}

impl<'a> ModuleSpec<'a> {
    pub fn verify(&self, signature: &[u8], installedVersion: &str) -> Result<VerifiedModule> {
        verifyModule(
            signature,
            self.kind,
            self.expectedHostVersion,
            installedVersion,
            self.jsName,
            self.cssName,
        )
    }

    /// 应用更新前预取下一版本的模块包：只核对签名、类型、目标版本与文件规格，不核对宿主接口版本
    /// （新版本可能升级接口号）。预取的包只能由新版本按 [`Self::verify`] 完整复核后启用。
    pub fn verifyStaged(&self, signature: &[u8], targetVersion: &str) -> Result<VerifiedModule> {
        verifyModuleFor(signature, self.kind, None, targetVersion, self.jsName, self.cssName)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawModule {
    kind: String,
    version: String,
    hostVersion: u32,
    files: HashMap<String, ModuleFile>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleFile {
    size: u64,
    sha256: String,
}

pub struct VerifiedModule {
    kind: String,
    version: String,
    hostVersion: u32,
    js: ModuleFile,
    css: ModuleFile,
}

impl VerifiedModule {
    pub fn kind(&self) -> &str {
        &self.kind
    }
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn hostVersion(&self) -> u32 {
        self.hostVersion
    }
    pub fn jsSize(&self) -> u64 {
        self.js.size
    }
    pub fn cssSize(&self) -> u64 {
        self.css.size
    }
    pub fn jsSha256(&self) -> &str {
        &self.js.sha256
    }
    pub fn cssSha256(&self) -> &str {
        &self.css.sha256
    }
    /// 檢查兩個檔案都符合宣告後宿主才可切換 current.json。
    pub fn verifyFiles(&self, js: impl Read, css: impl Read) -> Result<()> {
        verifyBytes(js, &self.js.sha256, Some(self.js.size))?;
        verifyBytes(css, &self.css.sha256, Some(self.css.size))
    }
    /// 单独核对脚本：本机已有内容相同的文件时可直接沿用，不必重新下载。
    pub fn verifyJs(&self, js: impl Read) -> Result<()> {
        verifyBytes(js, &self.js.sha256, Some(self.js.size))
    }
    /// 单独核对样式，用途同 [`Self::verifyJs`]。
    pub fn verifyCss(&self, css: impl Read) -> Result<()> {
        verifyBytes(css, &self.css.sha256, Some(self.css.size))
    }
}

fn validModuleFileName(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.contains(['/', '\\'])
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

pub fn verifyModule(
    signature: &[u8],
    kind: &str,
    expectedHostVersion: u32,
    installedVersion: &str,
    jsName: &str,
    cssName: &str,
) -> Result<VerifiedModule> {
    if expectedHostVersion == 0 {
        return Err(Error::Configuration("模組宿主介面版本無效"));
    }
    verifyModuleFor(signature, kind, Some(expectedHostVersion), installedVersion, jsName, cssName)
}

/// `expectedHostVersion` 为 `None` 时不核对宿主接口版本（只用于预取，见 [`ModuleSpec::verifyStaged`]）。
fn verifyModuleFor(
    signature: &[u8],
    kind: &str,
    expectedHostVersion: Option<u32>,
    installedVersion: &str,
    jsName: &str,
    cssName: &str,
) -> Result<VerifiedModule> {
    if !matches!(kind, "workbench" | "harness" | "science") {
        return Err(Error::Configuration("不支援的模組類型"));
    }
    if !validModuleFileName(jsName) || !validModuleFileName(cssName) || jsName == cssName {
        return Err(Error::Configuration("模組檔案名稱規格無效"));
    }
    let bundle: RawModule = signed(signature)?;
    let (Some(js), Some(css)) = (bundle.files.get(jsName), bundle.files.get(cssName)) else {
        return Err(Error::Conflict("模組簽名缺少必要檔案條目"));
    };
    if bundle.kind != kind
        || bundle.hostVersion == 0
        || expectedHostVersion.is_some_and(|expected| bundle.hostVersion != expected)
        || version(&bundle.version).is_none()
        || bundle.version != installedVersion
        || bundle.files.len() != 2
        || !(1..=32 * 1024 * 1024).contains(&js.size)
        || !(1..=8 * 1024 * 1024).contains(&css.size)
        || !validSha(&js.sha256)
        || !validSha(&css.sha256)
    {
        return Err(Error::Conflict("模組簽名與版本或檔案規格不符"));
    }
    Ok(VerifiedModule {
        kind: bundle.kind,
        version: bundle.version,
        hostVersion: bundle.hostVersion,
        js: js.clone(),
        css: css.clone(),
    })
}

/// 远端助手签名允许的架构键（与发布脚本一致）。
const agentArches: [&str; 2] = ["linuxX64", "linuxArm64"];
const agentMaxSize: u64 = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawAgent {
    kind: String,
    version: String,
    protocol: u32,
    files: HashMap<String, ModuleFile>,
}

/// 已验签的远端助手声明：签名覆盖版本、协议号，以及每个架构的大小与 SHA-256。
pub struct VerifiedAgent {
    version: String,
    protocol: u32,
    files: HashMap<String, ModuleFile>,
}

impl VerifiedAgent {
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn protocol(&self) -> u32 {
        self.protocol
    }
    /// 某架构（`linuxX64` / `linuxArm64`）的（大小，SHA-256）。
    pub fn file(&self, arch: &str) -> Option<(u64, &str)> {
        self.files.get(arch).map(|f| (f.size, f.sha256.as_str()))
    }
}

/// 验证远端助手（`harnessAgent`）签名；签名 `kind` 与 `cli`、`workbench` 等现有类型严格隔离。
pub fn verifyHarnessAgent(signature: &[u8], expectedProtocol: u32) -> Result<VerifiedAgent> {
    let bundle: RawAgent = signed(signature)?;
    let valid = bundle.kind == "harnessAgent"
        && bundle.protocol == expectedProtocol
        && version(&bundle.version).is_some()
        && !bundle.files.is_empty()
        && bundle.files.iter().all(|(arch, file)| {
            agentArches.contains(&arch.as_str())
                && (1..=agentMaxSize).contains(&file.size)
                && validSha(&file.sha256)
        });
    if !valid {
        return Err(Error::Conflict("遠端助手簽名內容不符"));
    }
    Ok(VerifiedAgent {
        version: bundle.version,
        protocol: bundle.protocol,
        files: bundle.files,
    })
}
