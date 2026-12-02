//! 插件导出与桌面统一远端安装原生路由（2 条）：
//! - `GET /api/plugins/export`
//! - `POST /api/desktop/plugins/install`
#[cfg(feature = "work")]
use super::{
    badRequest, ext,
    manifest::{mapInstallerError, validCamelName, validExtName},
    nodes, notFound, requireLocal, tools,
};
#[cfg(not(feature = "work"))]
use super::{
    badRequest,
    manifest::{mapInstallerError, validCamelName},
    notFound, requireLocal, tools,
};
#[cfg(feature = "work")]
use crate::registry::teams::{exportTeamFiles, installTeam, validTeamName};
use crate::{
    plugins::{
        installer::{installGlobalSkill, maxArchiveEntries, maxArtifactBytes, packZip},
        services::skills::{Scope, SkillService},
    },
    routes::{
        Caller, Control, Fail, Out,
        files::{fsPath::fail, sendFile},
        guard, invalidField, strictObject, text,
    },
};
#[cfg(feature = "work")]
use crate::turn::TurnError;
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_core::storage::ScopedFiles;
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
};

fn validExportName(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 96
        && raw.as_bytes()[0].is_ascii_alphanumeric()
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn isWithin(root: &Path, target: &Path) -> bool {
    target == root || target.starts_with(root)
}

fn readBoundedRegularFile(
    baseReal: &Path,
    path: &Path,
    totalBytes: &mut usize,
) -> Result<Vec<u8>, Fail> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(notFound("插件不存在或尚未安装"));
        }
        Err(err) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())),
    };
    if !meta.is_file() {
        return Err(badRequest("插件不能包含链接或特殊文件"));
    }
    let real = dunce::canonicalize(path).map_err(|_| badRequest("插件资源超出目录范围"))?;
    if !isWithin(baseReal, &real) {
        return Err(badRequest("插件资源超出目录范围"));
    }
    let size = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    if totalBytes.saturating_add(size) > maxArtifactBytes {
        return Err(fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            "插件文件总大小不能超过 20 MB",
        ));
    }
    let bytes = fs::read(&real).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    *totalBytes = totalBytes.saturating_add(bytes.len());
    if *totalBytes > maxArtifactBytes {
        return Err(fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            "插件文件总大小不能超过 20 MB",
        ));
    }
    Ok(bytes)
}

fn collectSkillFiles(
    baseReal: &Path,
    dir: &Path,
    prefix: &str,
    entries: &mut usize,
    totalBytes: &mut usize,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), Fail> {
    let children =
        fs::read_dir(dir).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    for entry in children {
        let entry = entry.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        *entries += 1;
        if *entries > maxArchiveEntries {
            return Err(fail(
                StatusCode::PAYLOAD_TOO_LARGE,
                "技能最多包含 2000 个文件和目录",
            ));
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
            return Err(badRequest("技能包包含不安全的文件路径"));
        }
        let childPath = entry.path();
        let meta = fs::symlink_metadata(&childPath)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let archivePath = format!("{prefix}/{name}");
        if meta.is_dir() {
            let real = dunce::canonicalize(&childPath)
                .map_err(|_| badRequest("插件资源超出目录范围"))?;
            if !isWithin(baseReal, &real) {
                return Err(badRequest("插件资源超出目录范围"));
            }
            collectSkillFiles(baseReal, &real, &archivePath, entries, totalBytes, out)?;
        } else if meta.is_file() {
            let bytes = readBoundedRegularFile(baseReal, &childPath, totalBytes)?;
            out.insert(archivePath, bytes);
        } else {
            return Err(badRequest("插件不能包含链接或特殊文件"));
        }
    }
    Ok(())
}

fn attachmentResponse(fileName: &str, contentType: &'static str, bytes: Vec<u8>) -> Response {
    let mut response = Response::new(Body::from(bytes));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(contentType));
    if let Some(disposition) = sendFile::attachment(fileName) {
        response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, disposition);
    }
    response
}

pub(super) async fn handleExport(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    strictObject(input, &["type", "name"])?;
    let pluginType = text(input, "type", 1, 16)?;
    #[cfg(feature = "work")]
    let allowedType = matches!(pluginType, "node" | "tool" | "skill" | "agent" | "ext");
    #[cfg(not(feature = "work"))]
    let allowedType = matches!(pluginType, "tool" | "skill");
    if !allowedType {
        return Err(invalidField("type"));
    }
    let name = text(input, "name", 1, 96)?;
    if !validExportName(name) {
        return Err(invalidField("name"));
    }
    requireLocal(caller, "请在桌面端或服务器本机导出插件")?;

    let dataRoot = control.data.clone();
    let bundleTools = control.bundleTools().map(Path::to_path_buf);
    let pluginTypeOwned = pluginType.to_owned();
    let nameOwned = name.to_owned();

    let response = tokio::task::spawn_blocking(move || -> Result<Response, Fail> {
        #[cfg(feature = "work")]
        if pluginTypeOwned == "agent" {
            let files = exportTeamFiles(&dataRoot, &nameOwned).map_err(|e| {
                TurnError::new(
                    StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    e.message,
                )
            })?;
            let entries: BTreeMap<String, Vec<u8>> = files
                .into_iter()
                .map(|(rel, bytes)| (format!("{nameOwned}/{rel}"), bytes))
                .collect();
            let zipBytes = packZip(&entries).map_err(mapInstallerError)?;
            if zipBytes.len() > maxArtifactBytes {
                return Err(fail(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "团队 ZIP 文件不能超过 20 MB",
                ));
            }
            return Ok(attachmentResponse(
                &format!("{nameOwned}.agent.zip"),
                "application/zip",
                zipBytes,
            ));
        }

        let rootReal = dunce::canonicalize(&dataRoot)
            .map_err(|_| badRequest("插件目录无效"))?;

        if pluginTypeOwned != "skill" {
            #[cfg(feature = "work")]
            let valid = if pluginTypeOwned == "ext" {
                validExtName(&nameOwned)
            } else {
                validCamelName(&nameOwned)
            };
            #[cfg(not(feature = "work"))]
            let valid = validCamelName(&nameOwned);
            if !valid {
                return Err(badRequest("插件名称无效"));
            }
            let (dir, filePath, fileName) = if pluginTypeOwned == "tool" {
                let Some((dir, file)) = tools::resolveExportToolPath(&dataRoot, &nameOwned) else {
                    return Err(notFound("插件不存在或尚未安装"));
                };
                (dir, file, format!("{nameOwned}.tool.js"))
            } else {
                let folder = if pluginTypeOwned == "ext" {
                    "ext"
                } else {
                    "nodes"
                };
                let dir = dataRoot.join(folder);
                let fileName = format!("{nameOwned}.umd.js");
                let file = dir.join(&fileName);
                (dir, file, fileName)
            };
            let dirMeta = fs::symlink_metadata(&dir)
                .map_err(|_| badRequest("插件目录无效"))?;
            let dirReal = dunce::canonicalize(&dir).map_err(|_| badRequest("插件目录无效"))?;
            if !dirMeta.is_dir() || !isWithin(&rootReal, &dirReal) {
                return Err(badRequest("插件目录无效"));
            }
            let mut totalBytes = 0usize;
            let bytes = readBoundedRegularFile(&dirReal, &filePath, &mut totalBytes)?;
            return Ok(attachmentResponse(
                &fileName,
                "text/javascript; charset=utf-8",
                bytes,
            ));
        }

        // skill 导出
        let skillsDir = dataRoot.join("skills");
        let dirMeta = fs::symlink_metadata(&skillsDir).map_err(|_| badRequest("插件目录无效"))?;
        let dirReal = dunce::canonicalize(&skillsDir).map_err(|_| badRequest("插件目录无效"))?;
        if !dirMeta.is_dir() || !isWithin(&rootReal, &dirReal) {
            return Err(badRequest("插件目录无效"));
        }
        let service = SkillService::new(dataRoot.clone(), bundleTools.as_deref());
        let dataScoped = ScopedFiles::openUnleased(&dataRoot)
            .map_err(|_| badRequest("插件目录无效"))?;
        let found = service
            .scan(&dataScoped, Scope::Global)
            .into_iter()
            .find(|item| item.name == nameOwned)
            .ok_or_else(|| notFound("技能不存在"))?;

        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut entries = 0usize;
        let mut totalBytes = 0usize;
        let filePath = dataRoot.join(&found.fileRel);
        let baseDir = dataRoot.join(&found.baseRel);
        let isFolderSkill = filePath.file_name().and_then(|s| s.to_str()) == Some("SKILL.md")
            && baseDir
                .parent()
                .and_then(|p| dunce::canonicalize(p).ok())
                .is_some_and(|p| p == dirReal);

        if isFolderSkill {
            let baseMeta =
                fs::symlink_metadata(&baseDir).map_err(|_| badRequest("技能目录无效"))?;
            let baseReal =
                dunce::canonicalize(&baseDir).map_err(|_| badRequest("技能目录无效"))?;
            if !baseMeta.is_dir() || !isWithin(&dirReal, &baseReal) {
                return Err(badRequest("技能目录无效"));
            }
            collectSkillFiles(
                &dirReal,
                &baseReal,
                &nameOwned,
                &mut entries,
                &mut totalBytes,
                &mut files,
            )?;
        } else {
            let bytes = readBoundedRegularFile(&dirReal, &filePath, &mut totalBytes)?;
            files.insert(format!("{nameOwned}/SKILL.md"), bytes);
        }

        let zipBytes = packZip(&files).map_err(mapInstallerError)?;
        if zipBytes.len() > maxArtifactBytes {
            return Err(fail(
                StatusCode::PAYLOAD_TOO_LARGE,
                "技能 ZIP 文件不能超过 20 MB",
            ));
        }
        Ok(attachmentResponse(
            &format!("{nameOwned}.zip"),
            "application/zip",
            zipBytes,
        ))
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "导出任务中断"))??;

    Ok(Out::Raw(response))
}

pub(super) async fn handleDesktopInstall(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::desktopPost(caller)?;
    strictObject(input, &["type", "url"])?;
    let pluginType = text(input, "type", 1, 16)?;
    if !matches!(
        pluginType,
        "node" | "tool" | "skill" | "provider" | "agent" | "ext"
    ) {
        return Err(invalidField("type"));
    }
    let url = text(input, "url", 1, 4096)?;
    if url::Url::parse(url).is_err() {
        return Err(invalidField("url"));
    }

    let guardBuiltin = caller.agentOperation;
    let result: Value = match pluginType {
        "provider" => {
            return Err(badRequest(
                "不支持此插件类型，可选值为 node、ext、tool、skill、agent",
            ));
        }
        "tool" => tools::installRemote(control, url, None, false, guardBuiltin).await?,
        #[cfg(feature = "work")]
        "node" => nodes::installRemote(control, url, None, false, guardBuiltin).await?,
        #[cfg(feature = "work")]
        "ext" => ext::installRemote(control, url, None, false, guardBuiltin).await?,
        #[cfg(not(feature = "work"))]
        "node" | "ext" | "agent" => {
            return Err(badRequest("当前应用不支持此插件类型"));
        }
        "skill" => {
            let fileName = tools::extractUrlFileName(url)?;
            if fileName.is_empty() {
                return Err(badRequest(
                    "下载地址缺少文件名，请使用指向文件的地址，例如 example.zip、SKILL.md、example.tar、example.tar.gz 或 example.tgz",
                ));
            }
            if fileName.len() > 128 || fileName.contains(['/', '\\']) {
                return Err(badRequest("插件文件名无效，不能包含目录路径或超过 128 字符"));
            }
            let lower = fileName.to_ascii_lowercase();
            let validExt = [".md", ".zip", ".tar", ".tar.gz", ".tgz"]
                .iter()
                .any(|suffix| lower.ends_with(suffix));
            if !validExt {
                return Err(badRequest(format!(
                    "下载文件名“{fileName}”不符合 skill 类型规范，文件名示例：example.zip、SKILL.md、example.tar、example.tar.gz 或 example.tgz；改名后请重新生成下载链接"
                )));
            }
            let bytes = tools::downloadRemoteBytes(url, "技能").await?;
            let dataRoot = control.data.clone();
            let productBundle = control.pluginProductBundle().map(Path::to_path_buf);
            let builtinDir = control.pluginV2BuiltinDir().map(Path::to_path_buf);
            let cancel = CancellationToken::new();
            let outcome = tokio::task::spawn_blocking(move || {
                installGlobalSkill(
                    &dataRoot,
                    productBundle.as_deref(),
                    builtinDir.as_deref(),
                    &fileName,
                    &bytes,
                    false,
                    guardBuiltin,
                    &cancel,
                )
            })
            .await
            .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "技能安装任务中断"))?
            .map_err(mapInstallerError)?;
            json!({ "name": outcome.name })
        }
        #[cfg(feature = "work")]
        "agent" => {
            let fileName = tools::extractUrlFileName(url)?;
            if fileName.is_empty() {
                return Err(badRequest(
                    "下载地址缺少文件名，请使用指向文件的地址，例如 exampleTeam.agent.zip",
                ));
            }
            if fileName.len() > 128 || fileName.contains(['/', '\\']) {
                return Err(badRequest("插件文件名无效，不能包含目录路径或超过 128 字符"));
            }
            let valid = fileName
                .strip_suffix(".agent.zip")
                .is_some_and(validTeamName);
            if !valid {
                return Err(badRequest(format!(
                    "下载文件名“{fileName}”不符合 agent 类型规范，文件名示例：exampleTeam.agent.zip；改名后请重新生成下载链接"
                )));
            }
            let bytes = tools::downloadRemoteBytes(url, "团队").await?;
            let dataRoot = control.data.clone();
            let settings = control.settings.clone();
            let bundleTools = control.bundleTools().map(Path::to_path_buf);
            let protectedRoots = control.protectedRoots().to_vec();
            tokio::task::spawn_blocking(move || {
                installTeam(
                    &dataRoot,
                    &settings,
                    bundleTools.as_deref(),
                    &protectedRoots,
                    &fileName,
                    &bytes,
                    false,
                    guardBuiltin,
                )
            })
            .await
            .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "团队安装任务中断"))?
            .map_err(|e| {
                TurnError::new(
                    StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    e.message,
                )
            })?
        }
        _ => return Err(invalidField("type")),
    };

    Ok(Out::Raw(
        axum::Json(json!({
            "code": 200,
            "data": result,
            "message": "插件已安装",
        }))
        .into_response(),
    ))
}
