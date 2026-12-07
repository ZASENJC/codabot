//! 本机助手包的定位与验证。
//!
//! 发布构建只接受**已签名**的助手包：助手包目录（`<data>/harnessAgent/`，与会整理 `<data>/harness/` 子目录的模块包安装互不干扰）下的签名声明 `harnessAgent.sig.json`
//! （复用 `coda_core::update` 的 Ed25519 发布签名体系，`kind` 为 `harnessAgent`，与 `cli`、模块包等隔离，
//! 签名载荷覆盖版本、协议号与每个架构的大小和 SHA-256）与各架构二进制 `harnessAgent-<架构>`。
//! 上传前总会重新核对二进制与签名声明一致。
//!
//! 仅开发构建（`debug_assertions`）额外认可环境变量 `CODA_HARNESS_AGENT_DEV_DIR` 指向的未签名本地构建产物；
//! 该分支用 `cfg(debug_assertions)` 在编译期整体移除，发布构建里不存在，无法通过任何运行时开关启用。

use super::protocolVersion;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const artifactMax: u64 = 16 * 1024 * 1024;
const signatureMax: u64 = 16 * 1024;

/// 远端 CPU 架构（助手只提供 Linux 静态构建）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arch {
    X64,
    Arm64,
}

impl Arch {
    /// 签名声明与文件名里的键。
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::X64 => "linuxX64",
            Self::Arm64 => "linuxArm64",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
        }
    }

    /// 解析 `uname -sm` 的输出（`Linux x86_64` 等）。
    pub(crate) fn fromUname(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        if words.next()? != "Linux" {
            return None;
        }
        match words.next()? {
            "x86_64" | "amd64" => Some(Self::X64),
            "aarch64" | "arm64" => Some(Self::Arm64),
            _ => None,
        }
    }
}

/// 已定位并验证的本机助手包。
#[derive(Clone, Debug)]
pub(crate) struct Artifact {
    pub version: String,
    pub sha256: String,
    pub size: u64,
    pub path: PathBuf,
    pub signed: bool,
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256Of(path: &Path) -> Result<(String, u64), String> {
    let meta = std::fs::metadata(path).map_err(|_| "助手包文件不存在".to_owned())?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > artifactMax {
        return Err("助手包文件大小异常".to_owned());
    }
    let data = std::fs::read(path).map_err(|_| "无法读取助手包".to_owned())?;
    Ok((hex(&Sha256::digest(&data)), data.len() as u64))
}

/// 版本号只允许字母、数字、点与连字符（用作远端目录名）。
pub(crate) fn validVersion(version: &str) -> bool {
    (1..=64).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// 助手包目录：与 `<data>/harness/` 同级的 `<data>/harnessAgent/`。
pub fn storeDir(harnessDir: &Path) -> PathBuf {
    harnessDir.parent().map_or_else(|| harnessDir.join("agent"), |parent| parent.join("harnessAgent"))
}

fn signedArtifact(dataDir: &Path, arch: Arch) -> Result<Artifact, String> {
    let dir = storeDir(dataDir);
    let sigPath = dir.join("harnessAgent.sig.json");
    let meta = std::fs::metadata(&sigPath).map_err(|_| "本机尚无已签名的远端助手包".to_owned())?;
    if meta.len() > signatureMax {
        return Err("助手签名文件过大".to_owned());
    }
    let signature = std::fs::read(&sigPath).map_err(|_| "无法读取助手签名".to_owned())?;
    let verified = coda_core::update::verifyHarnessAgent(&signature, protocolVersion).map_err(|e| format!("助手签名验证失败：{e}"))?;
    let (size, sha) = verified.file(arch.key()).ok_or_else(|| format!("助手包不含 {} 架构", arch.label()))?;
    let path = dir.join(format!("harnessAgent-{}", arch.key()));
    let (actualSha, actualSize) = sha256Of(&path)?;
    if actualSha != sha || actualSize != size {
        return Err("助手包与签名声明不一致".to_owned());
    }
    if !validVersion(verified.version()) {
        return Err("助手版本号无效".to_owned());
    }
    Ok(Artifact { version: verified.version().to_owned(), sha256: actualSha, size: actualSize, path, signed: true })
}

/// 仅开发构建：`CODA_HARNESS_AGENT_DEV_DIR` 下的未签名本地构建（`harnessAgent-<架构>`，版本固定为 `dev`）。
#[cfg(debug_assertions)]
fn devArtifact(arch: Arch) -> Option<Artifact> {
    let dir = std::env::var_os("CODA_HARNESS_AGENT_DEV_DIR").filter(|v| !v.is_empty())?;
    let path = PathBuf::from(dir).join(format!("harnessAgent-{}", arch.key()));
    let (sha256, size) = sha256Of(&path).ok()?;
    Some(Artifact { version: "dev".to_owned(), sha256, size, path, signed: false })
}

/// 定位某架构的助手包；失败返回面向用户的原因。
pub(crate) fn resolve(dataDir: &Path, arch: Arch) -> Result<Artifact, String> {
    #[cfg(debug_assertions)]
    if let Some(artifact) = devArtifact(arch) {
        return Ok(artifact);
    }
    signedArtifact(dataDir, arch)
}

/// 任一架构的可用助手包（连接前展示体积用）；两种架构都有时取较大者。
pub(crate) fn peek(dataDir: &Path) -> Option<Artifact> {
    [Arch::X64, Arch::Arm64].into_iter().filter_map(|arch| resolve(dataDir, arch).ok()).max_by_key(|a| a.size)
}
