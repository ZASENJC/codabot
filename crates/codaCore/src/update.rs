//! Coda 的既有更新協定。網路來源不受信任；只驗證封套中的原始 UTF-8 位元組。
#![allow(non_snake_case, non_upper_case_globals)] // Coda 自有名稱統一使用小駝峰。
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::{digest, signature};
use serde::{Deserialize, de::DeserializeOwned};
use std::io::{self, Read};
#[path = "download.rs"]
mod download;
pub use download::{Feed, Prepared, archiveLimit, writePatch};
#[path = "updateLayout.rs"]
mod layout;
pub use layout::{
    Archive, Layout, Required, bunLayout, checkTree, deserializeOptionalLayout, infoPath,
    inspectArchive, nativeLayout, required, topDir,
};

const identifier: &str = "local.coda.desktop";
const officialUrl: &str = "https://dl.codabot.app/desktop";
const officialKeys: &str = include_str!("../../../apps/desktop/shell/updateKeys.json");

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
    let manifest: Manifest = json(document, 64 * 1024)?;
    let release: Release = signed(signature)?;
    let manifestLayout = Layout::parse(manifest.layoutVersion)?;
    let releaseLayout = Layout::parse(release.layoutVersion)?;
    let (platform, arch) = platformArch()?;
    let prefix = format!("{channel}-{platform}-{arch}-tauri-");
    let archive = manifest.artifact.file;
    let current = version(installedVersion).ok_or(Error::Configuration("已安裝版本無效"))?;
    let target = version(&release.version).ok_or(Error::InvalidDocument("更新版本無效"))?;
    if !matches!(channel, "stable" | "canary")
        || manifest.schemaVersion != 1
        || release.identifier != identifier
        || manifest.identifier != identifier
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
            return Err(Error::Conflict("工作台檔案過大"));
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Workbench {
    kind: String,
    version: String,
    hostVersion: u32,
    files: WorkbenchFiles,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkbenchFiles {
    #[serde(rename = "workbench.js")]
    js: WorkbenchFile,
    #[serde(rename = "workbench.css")]
    css: WorkbenchFile,
}
#[derive(Deserialize)]
struct WorkbenchFile {
    size: u64,
    sha256: String,
}

pub struct VerifiedWorkbench {
    version: String,
    hostVersion: u32,
    files: WorkbenchFiles,
}

impl VerifiedWorkbench {
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn hostVersion(&self) -> u32 {
        self.hostVersion
    }
    pub fn jsSize(&self) -> u64 {
        self.files.js.size
    }
    pub fn cssSize(&self) -> u64 {
        self.files.css.size
    }
    pub fn jsSha256(&self) -> &str {
        &self.files.js.sha256
    }
    pub fn cssSha256(&self) -> &str {
        &self.files.css.sha256
    }
    /// 檢查兩個檔案都符合宣告後宿主才可切換 current.json。
    pub fn verifyFiles(&self, js: impl Read, css: impl Read) -> Result<()> {
        verifyBytes(js, &self.files.js.sha256, Some(self.files.js.size))?;
        verifyBytes(css, &self.files.css.sha256, Some(self.files.css.size))
    }
}

pub fn verifyWorkbench(signature: &[u8], installedVersion: &str) -> Result<VerifiedWorkbench> {
    let bundle: Workbench = signed(signature)?;
    let files = bundle.files;
    // 与 @coda/contracts/desktop 的 workbenchHostVersion 同步，v4 移除了旧节点的 AI 接口。
    if bundle.kind != "workbench"
        || bundle.hostVersion != 4
        || version(&bundle.version).is_none()
        || bundle.version != installedVersion
        || !(1..=32 * 1024 * 1024).contains(&files.js.size)
        || !(1..=8 * 1024 * 1024).contains(&files.css.size)
        || !validSha(&files.js.sha256)
        || !validSha(&files.css.sha256)
    {
        return Err(Error::Conflict("工作台簽名與版本或檔案規格不符"));
    }
    Ok(VerifiedWorkbench {
        version: bundle.version,
        hostVersion: bundle.hostVersion,
        files,
    })
}
