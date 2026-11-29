//! 媒体素材编解码、受控公网 HTTPS 下载、工作区参考媒体读取与生成产物原子落盘/回滚。
//! 对照 `packages/media/src/assets.ts`、`apps/desktop/server/src/utils/media/storage.ts`
//! 与 `apps/desktop/server/src/utils/desktop/media.ts` 的 `createDesktopWorkspaceStorage`。
#![allow(non_snake_case, non_upper_case_globals)]
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_core::storage::{LockKind, PathKey, WriteQueue, renameExclusivePath};
use coda_host::{publicIp, publicName};
use reqwest::{Client, header, redirect};
use rustls_platform_verifier::BuilderVerifierExt;
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    future::Future,
    io::{self, Write},
    net::{IpAddr, SocketAddr},
    path::{Component, Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};
use uuid::Uuid;

pub const maxMediaSize: usize = 100 * 1024 * 1024;

/// 媒体模块统一结构化错误：保留状态码、机器可读码以及计费前/后不确定状态语义。
#[derive(Clone, Debug)]
pub struct MediaFailure {
    pub status: u16,
    pub message: String,
    pub code: Option<String>,
    pub upstreamTerminal: bool,
    pub upstreamRejected: bool,
    pub upstreamAuth: bool,
    pub submissionOutcome: Option<&'static str>,
    pub noCharge: bool,
    pub taskNotCreated: Option<String>,
}

impl MediaFailure {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: None,
            upstreamTerminal: false,
            upstreamRejected: false,
            upstreamAuth: false,
            submissionOutcome: None,
            noCharge: false,
            taskNotCreated: None,
        }
    }

    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(409, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, message)
    }

    pub fn badGateway(message: impl Into<String>) -> Self {
        Self::new(502, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(503, message)
    }

    pub fn withCode(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    pub fn terminal(mut self) -> Self {
        self.upstreamTerminal = true;
        self
    }

    pub fn rejected(mut self) -> Self {
        self.upstreamRejected = true;
        self
    }

    pub fn isRejected(&self) -> bool {
        self.upstreamTerminal
            || self.upstreamRejected
            || self.submissionOutcome == Some("rejected")
    }

    pub fn clientMessage(&self) -> &str {
        if self.status >= 500 && self.message.is_empty() {
            "服务暂时不可用，请稍后再试"
        } else {
            &self.message
        }
    }
}

pub fn normalizeMediaMime(mimeType: &str) -> String {
    let base = mimeType
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "image/jpg" | "image/pjpeg" => "image/jpeg".to_owned(),
        "audio/mp3" => "audio/mpeg".to_owned(),
        "audio/x-wav" | "audio/wave" => "audio/wav".to_owned(),
        "audio/x-flac" => "audio/flac".to_owned(),
        _ => base,
    }
}

pub fn mediaExtension(mimeType: &str) -> Option<&'static str> {
    Some(match mimeType {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "video/ogg" => "ogv",
        "audio/mpeg" => "mp3",
        "audio/wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/webm" => "webm",
        "audio/flac" => "flac",
        "audio/aac" => "aac",
        "audio/mp4" => "m4a",
        "audio/opus" => "opus",
        "audio/pcm" => "pcm",
        _ => return None,
    })
}

pub fn isSupportedMediaMime(mimeType: &str, mediaType: &str) -> bool {
    let normalized = normalizeMediaMime(mimeType);
    normalized.starts_with(&format!("{mediaType}/")) && mediaExtension(&normalized).is_some()
}

/// 对照 `packages/media/src/assets.ts` 的 `detectMimeType`。
pub fn detectMimeType(bytes: &[u8], fallback: &str) -> String {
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

#[derive(Clone, Debug)]
pub enum RawMediaAsset {
    Url {
        mediaType: String,
        url: String,
        mimeType: Option<String>,
        artifactId: Option<String>,
        music: Option<Value>,
    },
    Base64 {
        mediaType: String,
        data: String,
        mimeType: Option<String>,
        artifactId: Option<String>,
        music: Option<Value>,
    },
    Binary {
        mediaType: String,
        data: Vec<u8>,
        mimeType: String,
        artifactId: Option<String>,
        music: Option<Value>,
    },
}

impl RawMediaAsset {
    pub fn mediaType(&self) -> &str {
        match self {
            Self::Url { mediaType, .. }
            | Self::Base64 { mediaType, .. }
            | Self::Binary { mediaType, .. } => mediaType,
        }
    }

    pub fn musicMeta(&self) -> Option<&Value> {
        match self {
            Self::Url { music, .. }
            | Self::Base64 { music, .. }
            | Self::Binary { music, .. } => music.as_ref(),
        }
    }
}

pub struct DecodedMediaAsset {
    pub bytes: Vec<u8>,
    pub mimeType: String,
    pub mediaType: String,
    pub extension: &'static str,
}

fn sizeLabel(maxBytes: usize) -> String {
    if maxBytes.is_multiple_of(1024 * 1024) {
        format!("{} MB", maxBytes / (1024 * 1024))
    } else {
        format!("{maxBytes} 字节")
    }
}

fn canonicalIp(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

fn fakeIp(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if matches!(v4.octets(), [198, 18..=19, _, _]))
}

fn publicClient(resolved: Option<(&str, &[SocketAddr])>) -> Result<Client, MediaFailure> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| MediaFailure::unavailable("网络初始化失败"))?
    .with_platform_verifier()
    .map_err(|_| MediaFailure::unavailable("网络初始化失败"))?
    .with_no_client_auth();
    let mut builder = Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .pool_max_idle_per_host(0);
    if let Some((host, addrs)) = resolved {
        builder = builder.resolve_to_addrs(host, addrs);
    }
    builder
        .build()
        .map_err(|_| MediaFailure::unavailable("网络初始化失败"))
}

async fn resolveOverHttps(host: &str) -> Result<Vec<IpAddr>, MediaFailure> {
    let mut url =
        Url::parse("https://dns.alidns.com/resolve").map_err(|_| MediaFailure::badGateway("无法解析下载文件的真实公网地址"))?;
    url.query_pairs_mut()
        .append_pair("name", host)
        .append_pair("type", "A");
    let resp = publicClient(None)?
        .get(url)
        .send()
        .await
        .map_err(|_| MediaFailure::unavailable("无法解析下载文件的真实公网地址"))?;
    if !resp.status().is_success() {
        return Err(MediaFailure::badGateway("无法解析下载文件的真实公网地址"));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|_| MediaFailure::unavailable("无法解析下载文件的真实公网地址"))?;
    let answer: Value = serde_json::from_slice(&bytes)
        .map_err(|_| MediaFailure::badGateway("无法解析下载文件的真实公网地址"))?;
    Ok(answer["Answer"]
        .as_array()
        .filter(|_| answer["Status"] == 0)
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == 1)
        .filter_map(|item| item["data"].as_str()?.parse().ok())
        .collect())
}

async fn resolvePublicAddresses(host: &str, port: u16) -> Result<Vec<SocketAddr>, MediaFailure> {
    let mut found: Vec<IpAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| MediaFailure::unavailable("无法解析下载域名"))?
        .map(|addr| canonicalIp(addr.ip()))
        .collect();
    if found.iter().any(|&ip| !publicIp(ip) && !fakeIp(ip)) {
        return Err(MediaFailure::forbidden("不能下载解析到本机、内网或特殊网络地址的文件"));
    }
    if found.iter().any(|&ip| fakeIp(ip)) {
        found = resolveOverHttps(host).await?;
    }
    if found.is_empty() || !found.iter().all(|&ip| publicIp(ip)) {
        return Err(MediaFailure::forbidden("不能下载解析到本机、内网或特殊网络地址的文件"));
    }
    Ok(found.into_iter().map(|ip| SocketAddr::new(ip, port)).collect())
}

/// 受控公网 HTTPS 产物下载：仅 HTTPS、无账密、阻断私网与 loopback、固定解析 IP、禁止任何重定向。
pub async fn fetchPublicHttpsAsset(
    rawUrl: &str,
    maxBytes: usize,
    cancel: &CancellationToken,
) -> Result<(Vec<u8>, String), MediaFailure> {
    let mut parsed =
        Url::parse(rawUrl).map_err(|_| MediaFailure::bad("生成结果必须使用 HTTPS 地址"))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(MediaFailure::bad("生成结果必须使用不含账号密码的 HTTPS 地址"));
    }
    parsed.set_fragment(None);
    let pinned = match parsed.host().ok_or_else(|| MediaFailure::bad("生成结果必须使用 HTTPS 地址"))? {
        Host::Ipv4(ip) if !publicIp(ip.into()) => {
            return Err(MediaFailure::forbidden("不能下载本机、内网或特殊网络地址的文件"));
        }
        Host::Ipv6(ip) if !publicIp(canonicalIp(ip.into())) => {
            return Err(MediaFailure::forbidden("不能下载本机、内网或特殊网络地址的文件"));
        }
        Host::Domain(domain) => {
            let name = domain.trim_end_matches('.').to_ascii_lowercase();
            if !publicName(&name) {
                return Err(MediaFailure::forbidden("不能下载本机、内网或特殊网络地址的文件"));
            }
            let port = parsed.port_or_known_default().unwrap_or(443);
            let addrs = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                res = resolvePublicAddresses(&name, port) => res?,
            };
            Some((name, addrs))
        }
        _ => None,
    };
    let client = publicClient(pinned.as_ref().map(|(h, a)| (h.as_str(), a.as_slice())))?;
    let mut resp = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
        res = client.get(parsed).send() => res.map_err(|_| MediaFailure::unavailable("下载生成结果失败"))?,
    };
    let status = resp.status();
    if status.is_redirection() {
        return Err(MediaFailure::unavailable("生成结果下载禁止重定向"));
    }
    if !status.is_success() {
        return Err(MediaFailure::unavailable(format!(
            "下载生成结果失败（HTTP {}）",
            status.as_u16()
        )));
    }
    if resp.content_length().is_some_and(|n| n > maxBytes as u64) {
        return Err(MediaFailure::bad(format!(
            "生成文件不能超过 {}",
            sizeLabel(maxBytes)
        )));
    }
    let contentType = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut out = Vec::new();
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
            chunk = resp.chunk() => chunk.map_err(|_| MediaFailure::unavailable("下载生成结果中断"))?,
        };
        let Some(chunk) = next else {
            break;
        };
        if out.len() + chunk.len() > maxBytes {
            return Err(MediaFailure::bad(format!(
                "生成文件不能超过 {}",
                sizeLabel(maxBytes)
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok((out, contentType))
}

pub type AssetFetcher<'a> = Box<
    dyn Fn(&str, usize) -> Pin<Box<dyn Future<Output = Result<(Vec<u8>, String), MediaFailure>> + Send + 'a>>
        + Send
        + Sync
        + 'a,
>;

pub async fn decodeMediaAsset(
    asset: &RawMediaAsset,
    expectedMediaType: &str,
    maxBytes: usize,
    fetcher: &AssetFetcher<'_>,
) -> Result<DecodedMediaAsset, MediaFailure> {
    if asset.mediaType() != expectedMediaType {
        return Err(MediaFailure::bad("模型服务返回的媒体类型不正确"));
    }
    let (bytes, mut mimeType) = match asset {
        RawMediaAsset::Url { url, mimeType, .. } => {
            let (downloaded, respMime) = fetcher(url, maxBytes).await?;
            let baseResp = respMime
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let chosen = if !baseResp.is_empty() && baseResp != "application/octet-stream" {
                respMime
            } else {
                mimeType.clone().unwrap_or_default()
            };
            (downloaded, chosen)
        }
        RawMediaAsset::Base64 { data, mimeType, .. } => {
            let (uriMime, content) = if let Some(rest) = data.strip_prefix("data:")
                && let Some((head, payload)) = rest.split_once(";base64,")
            {
                (Some(head.to_owned()), payload)
            } else {
                (None, data.as_str())
            };
            let compact: String = content.chars().filter(|c| !c.is_whitespace()).collect();
            let maxB64 = maxBytes.div_ceil(3) * 4;
            if compact.is_empty() || compact.len() > maxB64 || compact.len() % 4 == 1 {
                return Err(MediaFailure::bad(format!(
                    "生成结果的 base64 内容无效或超过 {}",
                    sizeLabel(maxBytes)
                )));
            }
            let decoded = STANDARD.decode(&compact).map_err(|_| {
                MediaFailure::bad(format!(
                    "生成结果的 base64 内容无效或超过 {}",
                    sizeLabel(maxBytes)
                ))
            })?;
            (decoded, uriMime.or_else(|| mimeType.clone()).unwrap_or_default())
        }
        RawMediaAsset::Binary { data, mimeType, .. } => (data.clone(), mimeType.clone()),
    };
    if bytes.is_empty() || bytes.len() > maxBytes {
        return Err(MediaFailure::bad(format!(
            "生成文件为空或超过 {}",
            sizeLabel(maxBytes)
        )));
    }
    mimeType = detectMimeType(&bytes, &mimeType);
    if !isSupportedMediaMime(&mimeType, expectedMediaType) {
        return Err(MediaFailure::bad("生成结果不是支持的图片、视频或音频格式"));
    }
    let ext = mediaExtension(&mimeType)
        .ok_or_else(|| MediaFailure::bad("生成结果不是支持的图片、视频或音频格式"))?;
    Ok(DecodedMediaAsset {
        bytes,
        mimeType,
        mediaType: expectedMediaType.to_owned(),
        extension: ext,
    })
}

/// 解析工作区内安全路径（拒绝越界与软链接逃逸）。
pub fn resolveSafePath(root: &Path, relative: &str, allowMissing: bool) -> Result<PathBuf, MediaFailure> {
    let canonicalRoot = dunce::canonicalize(root)
        .map_err(|_| MediaFailure::new(404, "工作目录不存在，请重新选择文件夹"))?;
    if relative.starts_with(['/', '\\']) || Path::new(relative).is_absolute() {
        return Err(MediaFailure::bad("文件路径无效"));
    }
    let mut parts = Vec::new();
    for part in relative.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.chars().any(|c| c < ' ' || "<>:\"|?*".contains(c)) {
            return Err(MediaFailure::bad("文件路径无效"));
        }
        parts.push(part);
    }
    let mut current = canonicalRoot.clone();
    for (idx, part) in parts.iter().enumerate() {
        let next = current.join(part);
        match fs::symlink_metadata(&next) {
            Ok(_) => {
                let real = dunce::canonicalize(&next).map_err(|_| MediaFailure::bad("文件路径无效"))?;
                if !isWithin(&canonicalRoot, &real) {
                    return Err(MediaFailure::forbidden("路径越出工作区边界"));
                }
                current = real;
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if !allowMissing {
                    return Err(MediaFailure::new(
                        404,
                        "找不到这个文件或文件夹，可能已被移动、删除，或者位置选错了。",
                    ));
                }
                let mut joined = current;
                for rest in &parts[idx..] {
                    joined = joined.join(rest);
                }
                return Ok(joined);
            }
            Err(_) => return Err(MediaFailure::new(500, "文件操作失败")),
        }
    }
    Ok(current)
}

fn isWithin(root: &Path, path: &Path) -> bool {
    if cfg!(windows) {
        let fold = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        fold(path).starts_with(fold(root))
    } else {
        path.starts_with(root)
    }
}

pub fn writeAtomicFile(path: &Path, data: &[u8], exclusive: bool, mode: u32) -> Result<(), MediaFailure> {
    let parent = path
        .parent()
        .ok_or_else(|| MediaFailure::new(500, "文件路径缺少父目录"))?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let temp = parent.join(format!(".{name}.{}.tmp", Uuid::new_v4().simple()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = opts
        .open(&temp)
        .map_err(|_| MediaFailure::new(500, "创建临时文件失败"))?;
    if let Err(err) = file.write_all(data).and_then(|_| file.flush()) {
        let _ = fs::remove_file(&temp);
        return Err(MediaFailure::new(500, format!("写入文件失败：{err}")));
    }
    drop(file);
    let published = if exclusive {
        renameExclusivePath(&temp, path)
    } else {
        fs::rename(&temp, path)
    };
    if let Err(err) = published {
        let _ = fs::remove_file(&temp);
        return Err(if err.kind() == io::ErrorKind::AlreadyExists {
            MediaFailure::conflict("目标文件已存在")
        } else {
            MediaFailure::new(500, "保存文件失败")
        });
    }
    Ok(())
}

/// 读取工作区内参考媒体（对照 `apps/desktop/server/src/utils/media/storage.ts`）。
pub fn readWorkspaceReference(
    directory: &Path,
    refPath: &str,
    refMime: &str,
    expectedMediaType: &str,
) -> Result<(String, String), MediaFailure> {
    let normalized = refPath.replace('\\', "/");
    let (targetPath, targetMime) = readManifestAssetAlias(directory, &normalized)
        .unwrap_or_else(|| (refPath.to_owned(), refMime.to_owned()));
    let full = resolveSafePath(directory, &targetPath, false)?;
    let _guard = WriteQueue::global()
        .acquireLocal(
            &[PathKey::resolve(&full).map_err(|_| MediaFailure::unavailable("文件队列不可用"))?],
            LockKind::Read,
            true,
            None,
            None,
        )
        .map_err(|_| MediaFailure::conflict("文件正在被占用"))?;
    let meta = fs::metadata(&full)
        .map_err(|_| MediaFailure::bad("参考媒体须为不超过 100 MB 的文件"))?;
    if !meta.is_file() || meta.len() > maxMediaSize as u64 {
        return Err(MediaFailure::bad("参考媒体须为不超过 100 MB 的文件"));
    }
    let bytes = fs::read(&full).map_err(|_| MediaFailure::bad("读取参考媒体失败"))?;
    if bytes.is_empty() || bytes.len() > maxMediaSize {
        return Err(MediaFailure::bad("参考媒体为空或超过 100 MB"));
    }
    let mime = detectMimeType(&bytes, &targetMime);
    if !mime.starts_with(&format!("{expectedMediaType}/")) {
        return Err(MediaFailure::bad(format!("参考媒体类型须为 {expectedMediaType}")));
    }
    Ok((STANDARD.encode(&bytes), mime))
}

fn readManifestAssetAlias(directory: &Path, idOrPath: &str) -> Option<(String, String)> {
    let manifestPath = resolveSafePath(directory, ".coda.json", false).ok()?;
    let raw = fs::read_to_string(manifestPath).ok()?;
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    let assets = parsed.get("assets")?.as_array()?;
    for item in assets {
        let id = item.get("id").and_then(Value::as_str);
        let path = item.get("path").and_then(Value::as_str);
        if id == Some(idOrPath) || path == Some(idOrPath) {
            let p = path?.to_owned();
            let m = item.get("mimeType").and_then(Value::as_str)?.to_owned();
            return Some((p, m));
        }
    }
    None
}

#[derive(Clone, Debug)]
pub struct SavedGeneratedAsset {
    pub id: String,
    pub filePath: PathBuf,
    pub relativePath: String,
    pub mimeType: String,
    pub mediaType: String,
}

/// 跟踪单次媒体生成写入工作区的文件与清单条目，失败时精确回滚本次新增文件。
pub struct WorkspaceOutput {
    directory: PathBuf,
    projectId: String,
    cloudOrigin: bool,
    boundSiteId: Option<String>,
    saved: Vec<SavedGeneratedAsset>,
}

impl WorkspaceOutput {
    pub fn prepare(
        directory: PathBuf,
        projectId: String,
        cloudOrigin: bool,
        boundSiteId: Option<String>,
    ) -> Result<Self, MediaFailure> {
        let generatedDir = resolveSafePath(&directory, "assets/generated", true)?;
        fs::create_dir_all(&generatedDir)
            .map_err(|_| MediaFailure::new(500, "创建生成素材目录失败"))?;
        let _ = resolveSafePath(&directory, "assets/generated", false)?;
        Ok(Self {
            directory,
            projectId,
            cloudOrigin,
            boundSiteId,
            saved: Vec::new(),
        })
    }

    pub fn save(&mut self, decoded: &DecodedMediaAsset) -> Result<SavedGeneratedAsset, MediaFailure> {
        let assetId = Uuid::new_v4().to_string();
        let relativePath = format!("assets/generated/{assetId}.{}", decoded.extension);
        let target = resolveSafePath(&self.directory, &relativePath, true)?;
        let manifestTarget = resolveSafePath(&self.directory, ".coda.json", false)?;
        let keys = vec![
            PathKey::resolve(&target).map_err(|_| MediaFailure::unavailable("文件队列不可用"))?,
            PathKey::resolve(&manifestTarget)
                .map_err(|_| MediaFailure::unavailable("文件队列不可用"))?,
        ];
        let _guard = WriteQueue::global()
            .acquireLocal(&keys, LockKind::Write, true, None, None)
            .map_err(|_| MediaFailure::conflict("工作区文件正在被占用"))?;

        let rawManifest = fs::read_to_string(&manifestTarget)
            .map_err(|_| MediaFailure::conflict("项目清单缺失，不能进行生产"))?;
        let mut manifest: Value = serde_json::from_str(&rawManifest)
            .map_err(|_| MediaFailure::conflict("项目清单无效，不能进行生产"))?;
        if manifest.get("projectId").and_then(Value::as_str) != Some(self.projectId.as_str()) {
            return Err(MediaFailure::conflict("生成期间工程清单发生变化"));
        }
        if self.cloudOrigin
            && manifest.get("siteId").and_then(Value::as_str) != self.boundSiteId.as_deref()
        {
            return Err(MediaFailure::conflict("生成期间工程站点绑定发生变化"));
        }

        writeAtomicFile(&target, &decoded.bytes, true, 0o644)?;
        let record = SavedGeneratedAsset {
            id: assetId.clone(),
            filePath: target,
            relativePath: relativePath.clone(),
            mimeType: decoded.mimeType.clone(),
            mediaType: decoded.mediaType.clone(),
        };
        self.saved.push(record.clone());

        let entry = json!({
            "id": assetId,
            "path": relativePath,
            "name": format!("{assetId}.{}", decoded.extension),
            "mimeType": decoded.mimeType,
            "size": decoded.bytes.len(),
            "kind": "generated",
            "state": "ready",
            "complete": true,
        });
        let assets = manifest
            .get_mut("assets")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| MediaFailure::conflict("项目清单无效，不能进行生产"))?;
        assets.retain(|item| item.get("id").and_then(Value::as_str) != Some(assetId.as_str()));
        assets.push(entry);
        let serialized = serde_json::to_vec_pretty(&manifest)
            .map_err(|_| MediaFailure::new(500, "序列化项目清单失败"))?;
        writeAtomicFile(&manifestTarget, &serialized, false, 0o600)?;
        Ok(record)
    }

    pub fn rollback(&mut self) {
        if self.saved.is_empty() {
            return;
        }
        let manifestTarget = resolveSafePath(&self.directory, ".coda.json", false).ok();
        let mut keys = Vec::new();
        for item in &self.saved {
            if let Ok(k) = PathKey::resolve(&item.filePath) {
                keys.push(k);
            }
        }
        if let Some(ref m) = manifestTarget
            && let Ok(k) = PathKey::resolve(m)
        {
            keys.push(k);
        }
        let _guard = WriteQueue::global().acquireLocal(&keys, LockKind::Write, true, None, None);
        for item in &self.saved {
            let _ = fs::remove_file(&item.filePath);
        }
        if let Some(mPath) = manifestTarget
            && let Ok(raw) = fs::read_to_string(&mPath)
            && let Ok(mut manifest) = serde_json::from_str::<Value>(&raw)
            && manifest.get("projectId").and_then(Value::as_str) == Some(self.projectId.as_str())
            && let Some(assets) = manifest.get_mut("assets").and_then(Value::as_array_mut)
        {
            let ids: Vec<&str> = self.saved.iter().map(|s| s.id.as_str()).collect();
            assets.retain(|item| {
                item.get("id")
                    .and_then(Value::as_str)
                    .is_none_or(|id| !ids.contains(&id))
            });
            if let Ok(bytes) = serde_json::to_vec_pretty(&manifest) {
                let _ = writeAtomicFile(&mPath, &bytes, false, 0o600);
            }
        }
        self.saved.clear();
    }
}

/// 校验路径规范中不含控制字符与路径穿越（供任务文件读写复用）。
pub fn isNormalRelative(path: &Path) -> bool {
    !path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}
