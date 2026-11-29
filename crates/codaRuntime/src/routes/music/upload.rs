//! 音乐来源上传创建（`/api/ai/music/uploads/create`），对照 `utils/desktop/music.ts` 与 `utils/desktop/upload.ts`。
//! 复用工作区边界、配对来源内部文件保护、WriteQueue 独占写锁与账号工作台受信上传，支持按 `requestId` 幂等重入。
use super::{
    super::{
        Caller, Control, Fail, invalidField,
        files::fsPath::{self, coded, fail, forbidden, ioFail},
        text,
    },
    manifest::{
        ProjectOrigin, accountFail, conflict, isValidUuid, parseTenant, readManifestAllowOffline,
    },
};
use axum::http::StatusCode;
use coda_core::{
    desktopAccount::WorkbenchCloudAction,
    oidc::Tenant,
    storage::{LockKind, PathKey, WriteQueue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

const maxUploadBytes: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UploadReceipt {
    directory: String,
    projectId: String,
    siteId: Tenant,
    userId: String,
    requestId: String,
    path: String,
    sha256: String,
    state: ReceiptState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ReceiptState {
    Uploading,
    Creating,
    Created,
}

fn validReceipt(receipt: &UploadReceipt) -> bool {
    isValidUuid(&receipt.projectId)
        && isValidUuid(&receipt.requestId)
        && receipt.sha256.len() == 64
        && receipt
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn extensionMime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "ogv" => "video/ogg",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "m4a" => "audio/mp4",
        "opus" => "audio/opus",
        "pcm" => "audio/pcm",
        _ => "application/octet-stream",
    }
}

fn normalizeMediaMime(raw: &str) -> String {
    let base = raw.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    match base.as_str() {
        "image/jpg" | "image/pjpeg" => "image/jpeg".to_owned(),
        "audio/mp3" => "audio/mpeg".to_owned(),
        "audio/x-wav" | "audio/wave" => "audio/wav".to_owned(),
        "audio/x-flac" => "audio/flac".to_owned(),
        _ => base,
    }
}

fn isSupportedMediaMime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png"
            | "image/jpeg"
            | "image/webp"
            | "image/gif"
            | "image/avif"
            | "image/bmp"
            | "image/tiff"
            | "video/mp4"
            | "video/webm"
            | "video/quicktime"
            | "video/ogg"
            | "audio/mpeg"
            | "audio/wav"
            | "audio/ogg"
            | "audio/webm"
            | "audio/flac"
            | "audio/aac"
            | "audio/mp4"
            | "audio/opus"
            | "audio/pcm"
    )
}

/// 对照 `packages/media/src/assets.ts` 的 `detectMimeType`。
fn detectMimeType(bytes: &[u8], fallback: &str) -> String {
    let header = &bytes[..bytes.len().min(16)];
    let mime = normalizeMediaMime(fallback);
    if header.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        return "image/png".to_owned();
    }
    if header.len() >= 3 && header[0] == 255 && header[1] == 216 && header[2] == 255 {
        return "image/jpeg".to_owned();
    }
    if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        return "image/gif".to_owned();
    }
    if header.len() >= 12 && header.starts_with(b"RIFF") && &header[8..12] == b"WEBP" {
        return "image/webp".to_owned();
    }
    if header.len() >= 10
        && header.starts_with(b"BM")
        && header[6] == 0
        && header[7] == 0
        && header[8] == 0
        && header[9] == 0
    {
        return "image/bmp".to_owned();
    }
    if header.starts_with(&[73, 73, 42, 0]) || header.starts_with(&[77, 77, 0, 42]) {
        return "image/tiff".to_owned();
    }
    if header.len() >= 12 && header.starts_with(b"RIFF") && &header[8..12] == b"WAVE" {
        return "audio/wav".to_owned();
    }
    if header.starts_with(b"fLaC") {
        return "audio/flac".to_owned();
    }
    if header.starts_with(b"OggS") {
        return if mime.starts_with("video/") {
            "video/ogg"
        } else if mime == "audio/opus" {
            "audio/opus"
        } else {
            "audio/ogg"
        }
        .to_owned();
    }
    if header.len() >= 2 && header[0] == 0xff && (header[1] & 0xf6) == 0xf0 {
        return "audio/aac".to_owned();
    }
    if header.starts_with(b"ID3")
        || (header.len() >= 2
            && header[0] == 0xff
            && (header[1] & 0xe0) == 0xe0
            && (header[1] & 0x06) != 0)
    {
        return "audio/mpeg".to_owned();
    }
    if header.len() >= 8 && &header[4..8] == b"ftyp" {
        let rest = &header[8..];
        if rest.windows(4).any(|w| w == b"avif" || w == b"avis") {
            return "image/avif".to_owned();
        }
        let brand = rest.get(..4);
        if matches!(brand, Some(b"M4A " | b"M4B ")) || mime.starts_with("audio/") {
            return "audio/mp4".to_owned();
        }
        return if brand == Some(b"qt  ") {
            "video/quicktime"
        } else {
            "video/mp4"
        }
        .to_owned();
    }
    if header.starts_with(&[26, 69, 223, 163]) {
        return if mime.starts_with("audio/") {
            "audio/webm"
        } else {
            "video/webm"
        }
        .to_owned();
    }
    mime
}

fn hexLower(bytes: &[u8]) -> String {
    const digits: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(digits[(byte >> 4) as usize] as char);
        out.push(digits[(byte & 0x0f) as usize] as char);
    }
    out
}

fn contentUuid(projectId: &str, normalizedPath: &str, kind: &str, digestHex: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("coda-desktop-upload\0{projectId}\0{normalizedPath}\0{kind}\0{digestHex}"));
    let sum = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&sum[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let h = hexLower(&bytes);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn digestFile(path: &Path) -> Result<String, Fail> {
    let before = fs::symlink_metadata(path).map_err(ioFail)?;
    if !before.is_file() || before.is_symlink() {
        return Err(forbidden("只能上传工作区内的普通文件"));
    }
    let mut file = File::open(path).map_err(ioFail)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(ioFail)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let after = fs::symlink_metadata(path).map_err(ioFail)?;
    if !after.is_file()
        || after.is_symlink()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err(conflict("来源文件发生变化"));
    }
    Ok(hexLower(&hasher.finalize()))
}

struct PreparedUpload {
    fileName: String,
    mimeType: String,
    clientRef: String,
    bytes: Vec<u8>,
}

fn prepareUpload(
    target: &Path,
    projectId: &str,
    normalizedPath: &str,
) -> Result<PreparedUpload, Fail> {
    let before = fs::symlink_metadata(target).map_err(ioFail)?;
    if !before.is_file() || before.is_symlink() {
        return Err(forbidden("只能上传工作区内的普通文件"));
    }
    if before.len() == 0 {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "不能上传空文件"));
    }
    if before.len() > maxUploadBytes {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "文件大小超出上传限制"));
    }
    let mut file = File::open(target).map_err(ioFail)?;
    let headerLen = before.len().min(64) as usize;
    let mut header = vec![0u8; headerLen];
    file.read_exact(&mut header).map_err(ioFail)?;
    let mimeType = normalizeMediaMime(&detectMimeType(&header, extensionMime(target)));
    if !isSupportedMediaMime(&mimeType) {
        return Err(fail(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "只支持可识别的图片、视频和音频文件",
        ));
    }
    let mut bytes = Vec::with_capacity(before.len() as usize);
    bytes.extend_from_slice(&header);
    file.read_to_end(&mut bytes).map_err(ioFail)?;
    if bytes.len() as u64 > maxUploadBytes {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "文件大小超出上传限制"));
    }
    let after = fs::symlink_metadata(target).map_err(ioFail)?;
    if !after.is_file()
        || after.is_symlink()
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
    {
        return Err(conflict("文件在上传准备期间发生变化，请重试"));
    }
    let digest = hexLower(&Sha256::digest(&bytes));
    let clientRef = contentUuid(projectId, normalizedPath, "input", &digest);
    let fileName = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "upload".to_owned());
    Ok(PreparedUpload {
        fileName,
        mimeType,
        clientRef,
        bytes,
    })
}

/// 逐段确保 `.coda/musicUploads` 存在，仅对尚不存在的目录加写锁并拒绝软链接。
fn ensureUploadDir(root: &Path) -> Result<(), Fail> {
    let mut current = root.to_path_buf();
    for segment in [".coda", "musicUploads"] {
        let next = current.join(segment);
        match fsPath::lstat(&next)? {
            Some(info) => {
                if info.is_symlink() {
                    return Err(coded(
                        StatusCode::FORBIDDEN,
                        "不能通过符号链接操作文件",
                        "ELOOP",
                    ));
                }
                if !info.is_dir() {
                    return Err(ioFail(io::ErrorKind::NotADirectory.into()));
                }
            }
            None => {
                let key = PathKey::resolve(&next).map_err(|_| super::super::unavailable())?;
                let _guard = WriteQueue::global()
                    .acquireLocal(&[key], LockKind::Write, false, None, None)
                    .map_err(|_| {
                        coded(
                            StatusCode::CONFLICT,
                            "文件正在使用，请等待操作完成",
                            "EBUSY",
                        )
                    })?;
                if let Err(error) = fs::create_dir(&next)
                    && error.kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(ioFail(error));
                }
            }
        }
        current = fsPath::canonical(&next)?;
        if !fsPath::isWithin(root, &current) {
            return Err(forbidden("只能操作当前工作区内的文件"));
        }
    }
    fsPath::resolve(root, ".coda/musicUploads", false)?;
    Ok(())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Fail> + Send + 'static,
) -> Result<T, Fail> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| super::super::unavailable())?
}

pub(super) async fn create(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let directory = text(input, "directory", 1, 4096)?;
    let requestedSite = match input.get("siteId") {
        None => None,
        Some(value) => Some(parseTenant(value).ok_or_else(|| invalidField("siteId"))?),
    };
    let requestId = input
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|s| isValidUuid(s))
        .ok_or_else(|| invalidField("requestId"))?
        .to_owned();
    let sourcePath = text(input, "path", 1, 4096)?.to_owned();

    let dir = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    createInDirectory(
        dir,
        requestId,
        sourcePath,
        requestedSite,
        control.account.as_ref(),
    )
    .await
}

pub(crate) async fn createInDirectory(
    dir: PathBuf,
    requestId: String,
    sourcePath: String,
    requestedSite: Option<Tenant>,
    accountOpt: Option<&std::sync::Arc<coda_core::desktopAccount::DesktopAccountAuthority>>,
) -> Result<Value, Fail> {
    let dirForCanon = dir.clone();
    let directory = blocking(move || fsPath::canonical(&dirForCanon)).await?;
    let project = readManifestAllowOffline(&directory).await?;
    if project.origin == ProjectOrigin::Cloud
        && (project.boundSiteId.is_none() || project.userId.is_none())
    {
        return Err(conflict("工程尚未完成站点绑定，不能进行联网生产"));
    }
    if project.origin == ProjectOrigin::Cloud
        && requestedSite.is_some()
        && requestedSite != Some(project.siteId)
    {
        return Err(conflict("工程已绑定其他站点"));
    }

    let account = accountOpt.ok_or_else(|| {
        fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "客户端 SSO 服务地址不能为空",
        )
    })?;
    let current = account.currentAccount().await.map_err(accountFail)?;
    let (effectiveSiteId, userId) = if project.origin == ProjectOrigin::Cloud {
        let Some(user) = current.user.filter(|_| current.signedIn) else {
            return Err(fail(StatusCode::UNAUTHORIZED, "尚未登录账号"));
        };
        if current.tenant != Some(project.siteId) {
            return Err(forbidden("当前登录账号不属于所选租户，请切换租户重新登录"));
        }
        if project.userId.as_deref() != Some(user.id.as_str()) {
            return Err(conflict("工程绑定的账号已切换，请切回原账号"));
        }
        (project.siteId, user.id)
    } else {
        let Some(user) = current.user.filter(|_| current.signedIn) else {
            return Err(fail(StatusCode::UNAUTHORIZED, "尚未登录账号"));
        };
        let activeTenant = current
            .tenant
            .ok_or_else(|| fail(StatusCode::UNAUTHORIZED, "尚未登录账号"))?;
        let effective = requestedSite.unwrap_or(activeTenant);
        if activeTenant != effective {
            return Err(forbidden("当前登录账号不属于所选租户，请切换租户重新登录"));
        }
        (effective, user.id)
    };

    let normalized = sourcePath.replace('\\', "/");
    let dirClone = directory.clone();
    let sourceClone = sourcePath.clone();
    let reqIdClone = requestId.clone();
    let (target, receiptPath, _lock) = blocking(move || -> Result<(PathBuf, PathBuf, _), Fail> {
        let target = fsPath::resolve(&dirClone, &sourceClone, false)?;
        ensureUploadDir(&dirClone)?;
        let receiptPath = fsPath::resolve(
            &dirClone,
            &format!(".coda/musicUploads/{reqIdClone}.json"),
            true,
        )?;
        let guard = fsPath::writeLock(&[&receiptPath, &target])?;
        Ok((target, receiptPath, guard))
    })
    .await?;

    let targetClone = target.clone();
    let sha256 = blocking(move || digestFile(&targetClone)).await?;
    let expected = UploadReceipt {
        directory: directory.to_string_lossy().into_owned(),
        projectId: project.projectId.clone(),
        siteId: effectiveSiteId,
        userId,
        requestId: requestId.clone(),
        path: normalized.clone(),
        sha256: sha256.clone(),
        state: ReceiptState::Uploading,
    };

    let receiptClone = receiptPath.clone();
    let expectedClone = expected.clone();
    let alreadyExists = blocking(move || -> Result<bool, Fail> {
        let Some(info) = fsPath::lstat(&receiptClone)? else {
            let encoded = serde_json::to_vec(&expectedClone)
                .map_err(|_| super::super::unavailable())?;
            fsPath::writeAtomic(&receiptClone, &encoded, true)?;
            let raw = fs::read_to_string(&receiptClone)
                .map_err(|_| conflict("音乐来源收据回读不一致"))?;
            let saved: UploadReceipt =
                serde_json::from_str(&raw).map_err(|_| conflict("音乐来源收据回读不一致"))?;
            if !validReceipt(&saved) || saved != expectedClone {
                return Err(conflict("音乐来源收据回读不一致"));
            }
            return Ok(false);
        };
        if !info.is_file() || info.is_symlink() {
            return Err(conflict("音乐来源收据不是普通文件"));
        }
        let raw = fs::read_to_string(&receiptClone)
            .map_err(|_| conflict("音乐来源收据无效，已保留原文件"))?;
        let previous: UploadReceipt = serde_json::from_str(&raw)
            .map_err(|_| conflict("音乐来源收据无效，已保留原文件"))?;
        if !validReceipt(&previous) {
            return Err(conflict("音乐来源收据无效，已保留原文件"));
        }
        let sameBase = previous.directory == expectedClone.directory
            && previous.projectId == expectedClone.projectId
            && previous.siteId == expectedClone.siteId
            && previous.userId == expectedClone.userId
            && previous.requestId == expectedClone.requestId
            && previous.path == expectedClone.path
            && previous.sha256 == expectedClone.sha256;
        if !sameBase {
            return Err(conflict("该请求标识已绑定其他文件或工程"));
        }
        Ok(true)
    })
    .await?;

    if alreadyExists {
        return account
            .workbenchCloudJson(
                effectiveSiteId,
                WorkbenchCloudAction::MusicUploadStatus,
                json!({
                    "projectId": project.projectId,
                    "requestId": requestId,
                }),
            )
            .await
            .map_err(accountFail);
    }

    let targetClone = target.clone();
    let projectIdClone = project.projectId.clone();
    let normalizedClone = normalized.clone();
    let prepared =
        blocking(move || prepareUpload(&targetClone, &projectIdClone, &normalizedClone)).await?;
    let asset = account
        .workbenchCloudUpload(
            effectiveSiteId,
            &[
                ("projectId", project.projectId.as_str()),
                ("name", prepared.fileName.as_str()),
                ("mimeType", prepared.mimeType.as_str()),
                ("kind", "input"),
                ("clientRef", prepared.clientRef.as_str()),
            ],
            prepared.bytes,
        )
        .await
        .map_err(accountFail)?;
    let assetId = asset
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "服务暂时不可用，请稍后再试"))?
        .to_owned();

    let targetClone = target.clone();
    let currentSha = blocking(move || digestFile(&targetClone)).await?;
    if currentSha != sha256 {
        return Err(conflict("上传期间来源文件发生变化，请使用新请求标识"));
    }

    let creatingReceipt = UploadReceipt {
        state: ReceiptState::Creating,
        ..expected.clone()
    };
    let receiptClone = receiptPath.clone();
    blocking(move || -> Result<(), Fail> {
        let encoded =
            serde_json::to_vec(&creatingReceipt).map_err(|_| super::super::unavailable())?;
        fsPath::writeAtomic(&receiptClone, &encoded, false)
    })
    .await?;

    let result = account
        .workbenchCloudJson(
            effectiveSiteId,
            WorkbenchCloudAction::MusicUploadCreate,
            json!({
                "projectId": project.projectId,
                "requestId": requestId,
                "assetId": assetId,
            }),
        )
        .await
        .map_err(accountFail)?;

    let createdReceipt = UploadReceipt {
        state: ReceiptState::Created,
        ..expected
    };
    let receiptClone = receiptPath.clone();
    blocking(move || -> Result<(), Fail> {
        let encoded =
            serde_json::to_vec(&createdReceipt).map_err(|_| super::super::unavailable())?;
        fsPath::writeAtomic(&receiptClone, &encoded, false)
    })
    .await?;

    Ok(result)
}
