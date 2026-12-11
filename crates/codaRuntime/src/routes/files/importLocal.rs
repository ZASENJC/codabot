//! `POST /api/workspaces/files/importLocal`：把桌面外壳转发的系统拖放文件（本机绝对路径）复制进工作区。
//! 只给本机桌面客户端页面（`guard::desktopPost`），配对设备与接力在设备限权处整体拒绝；
//! 来源只收画布能导入的图片、音视频、文本及 `coda_docs::format::allDocumentExtensions` 文档扩展名，目标须同扩展名、不存在且父目录已建好。
use super::{
    super::{Fail, guard, strictObject, text},
    Out, Scope, blocking,
    fsPath::{self, badRequest, fail, ioFail},
};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

// ACT: 服务端流式复制不占页面内存，上限只防误拖整盘素材；更大的单个文件请用文件管理器放进工程。
const maxImportBytes: u64 = 4 * 1024 * 1024 * 1024;

/// 与工作台 `canvasDrop.ts` 的 `fileMimeTypes` 及 `coda_docs::format::allDocumentExtensions` 一致：画布能建节点的扩展名。
const importableExtensions: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "avif", "apng", "bmp", "svg", "ico", "mp4", "m4v", "webm",
    "mov", "mkv", "avi", "flv", "ts", "mts", "m2ts", "wmv", "mpg", "mpeg", "3gp", "ogv", "mp3",
    "wav", "ogg", "opus", "flac", "m4a", "aac", "txt", "md", "markdown", "csv", "log", "json",
    "xml", "html", "css", "js", "ndjson",
];

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|value| {
            importableExtensions.contains(&value.as_str())
                || coda_docs::format::allDocumentExtensions.contains(&value.as_str())
        })
}

/// 校验来源是本机绝对路径上的可导入普通文件，且目标扩展名与之一致；返回文件大小。
fn checkSource(source: &Path, target: &str, limit: u64) -> Result<u64, Fail> {
    if !source.is_absolute() {
        return Err(badRequest("拖入文件路径无效"));
    }
    let Some(sourceExtension) = extension(source) else {
        return Err(badRequest("该文件类型暂不支持导入工作台"));
    };
    if extension(Path::new(target)).as_deref() != Some(sourceExtension.as_str()) {
        return Err(badRequest("导入目标的扩展名必须与原文件一致"));
    }
    let info = fs::metadata(source).map_err(ioFail)?;
    if info.is_dir() {
        return Err(badRequest("暂不支持拖入文件夹，请直接拖入文件"));
    }
    if !info.is_file() {
        return Err(badRequest("只能导入普通文件"));
    }
    if coda_docs::format::allDocumentExtensions.contains(&sourceExtension.as_str()) {
        if info.len() == 0 {
            return Err(badRequest("文档文件不能为空"));
        }
        let docLimit = limit.min(coda_docs::format::maxInputBytes as u64);
        if info.len() > docLimit {
            return Err(fail(
                StatusCode::PAYLOAD_TOO_LARGE,
                "单个文档文件超过 100 MB，请用文件管理器直接放进工程目录",
            ));
        }
    } else if info.len() > limit {
        return Err(fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            "单个文件超过 4 GiB，请用文件管理器直接放进工程目录",
        ));
    }
    Ok(info.len())
}

pub(super) async fn handle(scope: Scope, input: Map<String, Value>) -> Result<Out, Fail> {
    guard::desktopPost(&scope.caller)?;
    strictObject(&input, &["directory", "source", "target"])?;
    let directory = text(&input, "directory", 1, 4096)?.to_owned();
    let source = text(&input, "source", 1, 4096)?.to_owned();
    let target = text(&input, "target", 1, 4096)?.to_owned();
    blocking(move || {
        let source = Path::new(&source);
        let size = checkSource(source, &target, maxImportBytes)?;
        let (root, path) = scope.file(&directory, &target, false)?;
        fsPath::protectRoot(&root, &path)?;
        let _guard = fsPath::writeLock(&[&path])?;
        fsPath::assertLease(&root, scope.leaseFor(&root))?;
        fsPath::copyExclusive(source, &path)?;
        Ok(Out::Data(json!({
            "path": fsPath::relative(&root, &path),
            "size": size,
        })))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(result: Result<u64, Fail>) -> String {
        result
            .err()
            .map(|failure| failure.turnError().message.clone())
            .unwrap_or_default()
    }

    #[test]
    fn checkSourceAcceptsCanvasMediaWithMatchingTarget() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Clip.MP4");
        fs::write(&file, b"0123").unwrap();
        assert_eq!(checkSource(&file, "assets/n1/a.mp4", 10).ok(), Some(4));
    }

    #[test]
    fn checkSourceRejectsUnsafeOrUnsupportedSources() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("cover.png");
        fs::write(&image, b"png").unwrap();
        let secret = dir.path().join("id_rsa");
        fs::write(&secret, b"key").unwrap();
        let folder = dir.path().join("shots.png");
        fs::create_dir(&folder).unwrap();

        assert_eq!(
            message(checkSource(Path::new("cover.png"), "assets/n1/a.png", 10)),
            "拖入文件路径无效"
        );
        assert_eq!(
            message(checkSource(&secret, "assets/n1/a.png", 10)),
            "该文件类型暂不支持导入工作台"
        );
        assert_eq!(
            message(checkSource(&image, "assets/n1/a.jpg", 10)),
            "导入目标的扩展名必须与原文件一致"
        );
        assert_eq!(
            message(checkSource(&image, "assets/n1/noext", 10)),
            "导入目标的扩展名必须与原文件一致"
        );
        assert_eq!(
            message(checkSource(&folder, "assets/n1/a.png", 10)),
            "暂不支持拖入文件夹，请直接拖入文件"
        );
        assert!(message(checkSource(&image, "assets/n1/a.png", 2)).contains("4 GiB"));
        assert!(checkSource(&dir.path().join("missing.png"), "assets/n1/a.png", 10).is_err());
    }
}
