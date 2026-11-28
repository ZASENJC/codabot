use coda_core::storage::{ScopedFiles, StorageError, WriteMode};
use coda_kernel::{
    embedded::media_blocks::validate_media_path,
    mediaEngine::{MediaArtifactRef, MediaArtifactStore, MediaError, MediaErrorCode},
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const generatedDir: &str = "assets/generated";
// ACT: 单个产物上限 512 MiB，与媒体引擎一次读入内存的方式一致；大文件改为流式写入时再放宽。
const maxArtifactBytes: usize = 512 * 1024 * 1024;

/// 媒体产物只写进当前工作区：`ScopedFiles` 由宿主按当前工作区与租约打开，越界与符号链接由它拒绝。
/// ACT: 只落盘，不登记 `.coda.json` 清单；N4-E 接入时随任务结果一并登记。
#[derive(Clone)]
pub struct WorkspaceArtifacts {
    files: ScopedFiles,
}
impl WorkspaceArtifacts {
    pub fn new(files: ScopedFiles) -> Self {
        Self { files }
    }
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn storageError(error: StorageError, code: MediaErrorCode) -> MediaError {
    let code = if error.code() == "ENOENT" {
        MediaErrorCode::NotFound
    } else {
        code
    };
    MediaError::new(code, error.code())
}

fn extension(suggested: &str) -> Result<String, MediaError> {
    let ext = suggested
        .strip_prefix('.')
        .unwrap_or(suggested)
        .to_ascii_lowercase();
    if ext.is_empty() || ext.len() > 10 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(MediaError::invalid_request("媒体产物扩展名无效"));
    }
    Ok(ext)
}

impl MediaArtifactStore for WorkspaceArtifacts {
    async fn write_artifact<'a>(
        &'a self,
        _owner_id: &'a str,
        suggested_ext: &'a str,
        mime_type: &'a str,
        bytes: &'a [u8],
    ) -> Result<MediaArtifactRef, MediaError> {
        let ext = extension(suggested_ext)?;
        if mime_type.is_empty()
            || mime_type.len() > 128
            || !mime_type.contains('/')
            || mime_type
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        {
            return Err(MediaError::invalid_request("媒体产物类型无效"));
        }
        if bytes.is_empty() || bytes.len() > maxArtifactBytes {
            return Err(MediaError::invalid_request("媒体产物为空或超过大小上限"));
        }
        let path = format!("{generatedDir}/{}.{ext}", Uuid::new_v4());
        let sha256 = hex(bytes);
        let (files, target, data) = (self.files.clone(), path.clone(), bytes.to_vec());
        tokio::task::spawn_blocking(move || {
            files.mkdir(generatedDir, true)?;
            files.write(&target, &data, WriteMode::Exclusive, None)
        })
        .await
        .map_err(|_| MediaError::new(MediaErrorCode::ArtifactWriteFailed, "媒体产物写入中断"))?
        .map_err(|e| storageError(e, MediaErrorCode::ArtifactWriteFailed))?;
        Ok(MediaArtifactRef {
            path,
            mime_type: mime_type.to_owned(),
            size_bytes: bytes.len() as u64,
            sha256,
        })
    }

    async fn read_artifact<'a>(
        &'a self,
        artifact: &'a MediaArtifactRef,
    ) -> Result<bytes::Bytes, MediaError> {
        validate_media_path(&artifact.path)
            .map_err(|_| MediaError::invalid_request("媒体产物路径无效"))?;
        let size = usize::try_from(artifact.size_bytes)
            .ok()
            .filter(|n| *n > 0 && *n <= maxArtifactBytes)
            .ok_or_else(|| MediaError::invalid_request("媒体产物大小无效"))?;
        let (files, target) = (self.files.clone(), artifact.path.clone());
        let data = tokio::task::spawn_blocking(move || files.read(&target, size))
            .await
            .map_err(|_| MediaError::new(MediaErrorCode::PersistenceFailed, "媒体产物读取中断"))?
            .map_err(|e| storageError(e, MediaErrorCode::PersistenceFailed))?;
        // 记录与磁盘内容不一致时拒绝，不把被替换的文件当作原产物。
        if data.len() != size || !hex(&data).eq_ignore_ascii_case(&artifact.sha256) {
            return Err(MediaError::new(
                MediaErrorCode::Conflict,
                "媒体产物与记录不一致",
            ));
        }
        Ok(data.into())
    }
}
