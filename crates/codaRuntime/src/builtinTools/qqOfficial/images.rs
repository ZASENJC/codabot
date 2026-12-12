//! QQ 附件的工作区边界、上传编码与下载。
use super::{BuiltinCallContext, Fields, HostFailure, fail, invalid};
use crate::files::{WorkspaceFiles, WorkspaceMode};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_core::origin::ResolvePublicError;
use reqwest::{Client, Response, redirect::Policy};
use rustls_platform_verifier::BuilderVerifierExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{net::IpAddr, sync::Arc, time::Duration};
use url::Url;

const maxImageBytes: usize = 20 * 1024 * 1024;

fn normalizeWorkspacePath(raw: &str) -> Result<String, HostFailure> {
    let value = raw.trim().trim_start_matches("./");
    let valid = !value.is_empty()
        && value != "."
        && !value.starts_with('/')
        && !value.ends_with('/')
        && value.chars().count() <= 4096
        && !value.chars().any(|c| c == '\\' || c == ':' || c == '\0')
        && !value.split('/').any(|seg| seg == "..");
    if !valid {
        return Err(fail(400, "INVALID_INPUT", format!("工作区路径无效：{raw}")));
    }
    Ok(value.to_owned())
}

fn detectImageMime(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("image/png", "png"));
    }
    if bytes.len() >= 3 && bytes[0] == 0xff && bytes[1] == 0xd8 && bytes[2] == 0xff {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some(("image/gif", "gif"));
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    if bytes.len() >= 2 && bytes[0] == b'B' && bytes[1] == b'M' {
        return Some(("image/bmp", "bmp"));
    }
    None
}

pub(super) fn paths(args: &Fields) -> Result<Vec<String>, HostFailure> {
    match args.get("imageWorkspacePaths") {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) if items.len() <= 9 => items
            .iter()
            .map(|item| {
                let raw = item
                    .as_str()
                    .ok_or_else(|| invalid("imageWorkspacePaths 必须是字符串数组"))?;
                normalizeWorkspacePath(raw)
            })
            .collect(),
        _ => Err(invalid("imageWorkspacePaths 最多包含 9 个工作区文件路径")),
    }
}

pub(super) async fn uploadBody(
    files: Arc<WorkspaceFiles>,
    path: &str,
) -> Result<Vec<u8>, HostFailure> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let bytes = files
            .readWorkspaceFile(&path, maxImageBytes)
            .map_err(invalid)?;
        let mut payload = json!({"file_type":1,"file_data":null,"srv_send_msg":false});
        payload["file_data"] = Value::String(STANDARD.encode(bytes));
        serde_json::to_vec(&payload).map_err(|_| fail(500, "INTERNAL", "构造图片上传请求失败"))
    })
    .await
    .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "读取图片文件任务中断"))?
}

fn validatePublicHttpsImageUrl(raw: &str) -> Result<(String, String, u16), HostFailure> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 8192 {
        return Err(fail(
            400,
            "INVALID_INPUT",
            "imageUrl 须为公开 HTTPS 图片地址",
        ));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|_| fail(400, "INVALID_INPUT", "imageUrl 须为公开 HTTPS 图片地址"))?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(fail(
            400,
            "INVALID_INPUT",
            "imageUrl 须为不含凭据与锚点的公开 HTTPS 图片地址",
        ));
    }
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return Err(fail(400, "INVALID_INPUT", "imageUrl 缺少主机名"));
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if !bare.contains('.')
        || bare.ends_with('.')
        || bare == "localhost"
        || bare.ends_with(".localhost")
        || bare.ends_with(".local")
        || bare.ends_with(".internal")
        || bare.parse::<IpAddr>().is_ok()
        || bare.starts_with("0x")
    {
        return Err(fail(403, "FORBIDDEN", "禁止访问本机或内网地址"));
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    Ok((parsed.to_string(), bare.to_owned(), port))
}

async fn checkedHttpClient(host: &str, port: u16) -> Result<Client, HostFailure> {
    let addrs = coda_core::origin::resolvePublicAddresses(host, port)
        .await
        .map_err(|err| match err {
            ResolvePublicError::Forbidden => fail(403, "FORBIDDEN", "目标地址不是公开地址"),
            ResolvePublicError::DohUnavailable(msg) | ResolvePublicError::Unavailable(msg) => {
                fail(503, "SERVICE_UNAVAILABLE", msg)
            }
        })?;
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .and_then(|builder| builder.with_platform_verifier())
    .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法初始化出站 TLS"))?
    .with_no_client_auth();
    Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(Duration::from_secs(15))
        .pool_max_idle_per_host(0)
        .redirect(Policy::none())
        .no_proxy()
        .resolve_to_addrs(host, &addrs)
        .build()
        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法创建出站客户端"))
}

async fn readResponseLimited(mut response: Response, limit: usize) -> Result<Vec<u8>, HostFailure> {
    let mut out = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| fail(502, "UPSTREAM_ERROR", format!("读取响应失败：{err}")))?
    {
        if out.len() + chunk.len() > limit {
            return Err(fail(502, "UPSTREAM_ERROR", "响应体超过上限"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn fetch(ctx: &BuiltinCallContext<'_>, rawUrl: &str) -> Result<Vec<u8>, HostFailure> {
    let (urlStr, host, port) = validatePublicHttpsImageUrl(rawUrl)?;
    let client = checkedHttpClient(&host, port).await?;
    let resp = tokio::select! {
        _ = ctx.cancel.cancelled() => return Err(fail(499, "CANCELLED", "操作已取消")),
        res = tokio::time::timeout(
            Duration::from_secs(20),
            client
                .get(&urlStr)
                .header("accept", "image/png, image/jpeg, image/webp, image/gif, image/bmp, */*;q=0.1")
                .send(),
        ) => match res {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => return Err(fail(502, "UPSTREAM_ERROR", "下载 QQ 图片连接失败")),
            Err(_) => return Err(fail(504, "TIMEOUT", "下载 QQ 图片超时")),
        }
    };
    if !resp.status().is_success() {
        return Err(fail(
            502,
            "UPSTREAM_ERROR",
            format!("下载 QQ 图片失败（HTTP {}）", resp.status().as_u16()),
        ));
    }
    let bytes = tokio::select! {
        _ = ctx.cancel.cancelled() => return Err(fail(499, "CANCELLED", "操作已取消")),
        res = tokio::time::timeout(
            Duration::from_secs(20),
            readResponseLimited(resp, maxImageBytes),
        ) => res.map_err(|_| fail(504, "TIMEOUT", "下载 QQ 图片超时"))??,
    };
    Ok(bytes)
}

pub(super) async fn download(
    ctx: &BuiltinCallContext<'_>,
    args: &Fields,
) -> Result<Value, HostFailure> {
    if ctx.trusted.restricted {
        return Err(fail(403, "FORBIDDEN", "受限回合禁止向工作区下载文件"));
    }
    let Some(access) = ctx.workspaceAccess else {
        return Err(fail(
            403,
            "FORBIDDEN",
            "此对话未提供工作区目录，无法保存图片",
        ));
    };
    let rawUrl = args
        .get("imageUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| fail(400, "INVALID_INPUT", "imageUrl 须为公开 HTTPS 图片地址"))?;
    let bytes = fetch(ctx, rawUrl).await?;
    if bytes.is_empty() {
        return Err(fail(400, "INVALID_INPUT", "图片为空或超过 20 MB 上限"));
    }
    let Some((mimeType, ext)) = detectImageMime(&bytes) else {
        return Err(fail(
            400,
            "INVALID_INPUT",
            "仅支持 PNG/JPEG/WebP/GIF/BMP 图片格式",
        ));
    };
    let saveRel = match args.get("savePath").and_then(Value::as_str) {
        Some(s) if !s.trim().is_empty() => normalizeWorkspacePath(s)?,
        _ => {
            let digest = Sha256::digest(&bytes);
            let mut hashHex = String::with_capacity(16);
            for b in &digest[..8] {
                use std::fmt::Write as _;
                let _ = write!(hashHex, "{b:02x}");
            }
            format!("tmp/qq-{hashHex}.{ext}")
        }
    };
    let files = access.files.clone();
    let policyFn = access.policy.clone();
    let cancel = ctx.cancel.clone();
    let bytesLen = bytes.len();
    let saved = tokio::task::spawn_blocking(move || {
        let current = (policyFn)().map_err(|e| fail(403, "FORBIDDEN", e.to_string()))?;
        if current.mode != WorkspaceMode::ReadWrite {
            return Err(fail(403, "FORBIDDEN", "当前工作区文件工具为只读模式"));
        }
        let policy = current.asPolicy();
        match files.createExclusive(&saveRel, &bytes, &policy, &cancel) {
            Ok(rel) => Ok(rel),
            Err(err) if err.contains("EEXIST") => Ok(saveRel),
            Err(err) => Err(fail(500, "STORAGE_UNAVAILABLE", err)),
        }
    })
    .await
    .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "保存图片任务中断"))??;
    Ok(json!({
        "path": saved,
        "savedPath": saved,
        "mimeType": mimeType,
        "bytes": bytesLen,
    }))
}
