//! `assets` 服务（8 个动作：`list`、`read`、`create`、`update`、`mkdir`、`move`、`delete`、`import`）。
//! 直接复用 `routes::files::assets` 的素材库业务方法（锁、路径校验、原子写、SHA-256 修订与分页游标）；
//! 插件调用时的工作区边界只来自本回合授予的 `WorkspaceFiles` 与 `FilePolicy`（不借用 HTTP 路由的来源判定），
//! 受限回合在 `coda_host` 层已被 403 拒绝。
//!
//! ACT: `read` 对 Office/PDF/EPUB/RTF 等二进制文档格式暂不经 `anydoc` 转 Markdown，仍返回文件元数据与 `revision`
//! 并提示使用 `import` 复制到工作区；CSV 直接按 UTF-8 文本分页展示。
use super::{
    common::{badRequest, byStatus, failure, forbidden, upstream},
    schema::{int, optional, parse, text},
};
use crate::{
    driver::DriverFilePolicy,
    files::{FilePolicy, ImageOptions, WorkspaceFiles, pageTextSnapshot, readImageSnapshot},
    routes::{
        Fail,
        files::assets::{self as store, documentMimeType, maxAssetBytes, mentionAssetType},
    },
};
use coda_contracts::HostFailure;
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use std::{path::Path, sync::Arc};
use uuid::Uuid;

pub type PolicyProvider = Arc<dyn Fn() -> anyhow::Result<DriverFilePolicy> + Send + Sync>;

/// 当前回合授予的工作区文件与保护策略，由宿主按已验证入口构造，不来自路由或插件参数。
#[derive(Clone)]
pub struct WorkspaceAccess {
    pub files: Arc<WorkspaceFiles>,
    pub policy: PolicyProvider,
    pub vision: bool,
}

fn routeFailure(fail: Fail) -> HostFailure {
    let err = fail.turnError();
    let status = i64::from(err.status.as_u16());
    match err.code.as_deref() {
        Some(code) => failure(status, code, err.message.clone()),
        None => byStatus(status, err.message.clone()),
    }
}

fn isHex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn allowedFields(action: &str) -> Option<&'static [&'static str]> {
    Some(match action {
        "list" => &["path", "query", "cursor", "limit"],
        "read" => &["path", "offset", "limit"],
        "create" => &["path", "content", "sourcePath"],
        "update" => &["path", "content", "sourcePath", "revision"],
        "mkdir" | "delete" => &["path"],
        "move" | "import" => &["path", "target"],
        _ => return None,
    })
}

fn encodeUrlSegment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn encodeWorkspaceUrl(workspacePath: &str) -> String {
    workspacePath
        .split('/')
        .map(encodeUrlSegment)
        .collect::<Vec<_>>()
        .join("/")
}

fn wrapResult(details: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": details.to_string() }],
        "details": details,
    })
}

fn supportedImage(mimeType: &str) -> bool {
    matches!(
        mimeType,
        "image/jpeg" | "image/png" | "image/gif" | "image/webp" | "image/bmp"
    )
}

pub(super) fn execute(
    dataRoot: &Path,
    workspace: &WorkspaceAccess,
    action: &str,
    args: Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<Value, HostFailure> {
    if cancel.is_cancelled() {
        return Err(failure(409, "CANCELLED", "服务调用已取消"));
    }
    let Some(allowed) = allowedFields(action) else {
        return Err(forbidden("未知的全局资产操作"));
    };
    for key in args.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(badRequest(format!("{action} 不接受 {key}")));
        }
    }
    let parsed = parse(
        vec![
            optional("path", text(0, 4096)),
            optional("query", text(0, 500)),
            optional("cursor", text(0, 1024)),
            optional("offset", int(1, i64::MAX)),
            optional("limit", int(1, 2000)),
            optional("content", text(0, 200_000)),
            optional("sourcePath", text(1, 4096)),
            optional("revision", text(64, 64)),
            optional("target", text(1, 4096)),
        ],
        args,
    )
    .map_err(badRequest)?;
    let strField = |key: &str| parsed.get(key).and_then(Value::as_str);
    let path = strField("path");
    let query = strField("query");
    let cursor = strField("cursor");
    let offset = parsed
        .get("offset")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let limit = parsed
        .get("limit")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let content = strField("content");
    let sourcePath = strField("sourcePath");
    let revision = strField("revision");
    let target = strField("target");

    if let Some(rev) = revision
        && !isHex64(rev)
    {
        return Err(badRequest("revision 必须是 64 位十六进制摘要"));
    }
    if action != "list" && path.is_none_or(|p| p.trim().is_empty()) {
        return Err(badRequest(format!("{action} 必须提供素材路径 path")));
    }
    if action == "list" && limit.is_some_and(|l| l > 50) {
        return Err(badRequest("list 每页最多 50 项"));
    }
    if matches!(action, "create" | "update") && content.is_some() == sourcePath.is_some() {
        return Err(badRequest("content 和 sourcePath 必须且只能提供一个"));
    }
    if action == "update" && revision.is_none() {
        return Err(badRequest("修改前必须先 read，并提供返回的 revision"));
    }
    if action == "move" && target.is_none_or(|t| t.trim().is_empty()) {
        return Err(badRequest("move 必须提供目标路径 target"));
    }

    match action {
        "list" => {
            let page =
                store::queryAssets(dataRoot, path, query, cursor, limit).map_err(routeFailure)?;
            let mut details = json!({ "items": page.items });
            if let Some(next) = page.nextCursor {
                details["nextCursor"] = json!(next);
            }
            Ok(wrapResult(details))
        }
        "read" => {
            let file = store::readFile(dataRoot, path.unwrap_or_default()).map_err(routeFailure)?;
            let (mimeType, dataType) = mentionAssetType(&file.path);
            let isDocument = documentMimeType(&file.path).is_some();
            let mut details = json!({
                "path": file.path,
                "revision": file.revision,
                "mimeType": mimeType,
                "size": file.bytes.len(),
            });
            if isDocument {
                details["contentType"] = json!("text/markdown");
            }
            let isImage = supportedImage(mimeType);
            let isCsv = mimeType == "text/csv";
            if isImage {
                let options = ImageOptions {
                    vision: workspace.vision,
                    ..Default::default()
                };
                if let Some(read) = readImageSnapshot(&file.bytes, options).map_err(upstream)? {
                    let mut parts = vec![json!({ "type": "text", "text": details.to_string() })];
                    if let Some(items) = read["content"].as_array() {
                        parts.extend(items.iter().cloned());
                    }
                    return Ok(json!({ "content": parts, "details": details }));
                }
            }
            if dataType == "STRING" || isCsv {
                let paged = pageTextSnapshot(
                    &file.bytes,
                    &file.path,
                    offset.unwrap_or(1),
                    limit.unwrap_or(2000),
                )
                .map_err(upstream)?;
                let mut parts = vec![json!({ "type": "text", "text": details.to_string() })];
                if let Some(items) = paged["content"].as_array() {
                    parts.extend(items.iter().cloned());
                }
                let mut merged = paged
                    .get("details")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                if let Some(extra) = details.as_object() {
                    for (k, v) in extra {
                        merged.insert(k.clone(), v.clone());
                    }
                }
                return Ok(json!({ "content": parts, "details": Value::Object(merged) }));
            }
            let notice = if isDocument {
                "此文档格式暂不支持原生解析；使用 import 复制到工作区后查看或交给相应工具。"
            } else {
                "此格式不直接展示内容；使用 import 复制到工作区后预览或交给相应节点。"
            };
            Ok(json!({
                "content": [{ "type": "text", "text": format!("{details}\n{notice}") }],
                "details": details,
            }))
        }
        "create" | "update" => {
            let bytes = match (content, sourcePath) {
                (Some(text), None) => text.as_bytes().to_vec(),
                (None, Some(src)) => workspace
                    .files
                    .readWorkspaceFile(src, maxAssetBytes)
                    .map_err(upstream)?,
                _ => return Err(badRequest("content 和 sourcePath 必须且只能提供一个")),
            };
            if cancel.is_cancelled() {
                return Err(failure(409, "CANCELLED", "服务调用已取消"));
            }
            let written = store::writeFile(
                dataRoot,
                path.unwrap_or_default(),
                &bytes,
                if action == "update" { revision } else { None },
            )
            .map_err(routeFailure)?;
            Ok(wrapResult(json!({
                "path": written.path,
                "revision": written.revision,
            })))
        }
        "mkdir" => {
            let p = path.unwrap_or_default();
            store::createDirectory(dataRoot, p).map_err(routeFailure)?;
            Ok(wrapResult(json!({ "action": "mkdir", "path": p })))
        }
        "move" => {
            let p = path.unwrap_or_default();
            let t = target.unwrap_or_default();
            store::moveAsset(dataRoot, p, t).map_err(routeFailure)?;
            Ok(wrapResult(
                json!({ "action": "move", "path": p, "target": t }),
            ))
        }
        "delete" => {
            let p = path.unwrap_or_default();
            store::removeAsset(dataRoot, p).map_err(routeFailure)?;
            Ok(wrapResult(json!({ "action": "delete", "path": p })))
        }
        "import" => {
            let file = store::readFile(dataRoot, path.unwrap_or_default()).map_err(routeFailure)?;
            let ext = Path::new(&file.path)
                .extension()
                .and_then(|s| s.to_str())
                .map(|e| format!(".{e}"))
                .unwrap_or_default();
            let destination = target
                .map(str::to_owned)
                .unwrap_or_else(|| format!("assets/imported/{}{ext}", Uuid::new_v4()));
            let current = (workspace.policy)().map_err(|err| upstream(err.to_string()))?;
            let policy = FilePolicy {
                mode: current.mode,
                protectedPaths: &current.protectedPaths,
                openDocuments: &current.openDocuments,
                builtinSkills: &current.builtinSkills,
            };
            let workspacePath = workspace
                .files
                .writeWorkspaceExclusive(
                    &destination,
                    &file.bytes,
                    target.is_none(),
                    &policy,
                    cancel,
                )
                .map_err(upstream)?;
            let (mimeType, dataType) = mentionAssetType(&file.path);
            let details = json!({
                "path": file.path,
                "workspacePath": workspacePath,
                "revision": file.revision,
                "mimeType": mimeType,
            });
            let preview = if dataType == "IMAGE" {
                format!("\n![导入素材](<{}>)", encodeWorkspaceUrl(&workspacePath))
            } else {
                String::new()
            };
            Ok(json!({
                "content": [{ "type": "text", "text": format!("{details}{preview}") }],
                "details": details,
            }))
        }
        _ => Err(forbidden("未知的全局资产操作")),
    }
}
