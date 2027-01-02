//! 媒体兼容层（图片、视频、语音、音乐）的预校验、请求拼装、上游提交与轮询恢复。
//! 对照 `packages/providers/src/media/newApi.ts` 与
//! `packages/providers/src/compat/{imageAdapters,videoAdapters,audioAdapters,endpoints}.ts`。
#![allow(non_snake_case, non_upper_case_globals)]
use super::{
    imagePresets::{imagePixels, imageTier},
    musicCatalog::{matchStemName, resolveMusicVariant, validateMusicInputForModel},
    storage::{MediaFailure, RawMediaAsset, maxMediaSize},
    validation::{isValidVideoRatio, resolveModelVendor},
    videoChannels::{
        CompatVideoRequest, VideoInputKind, VideoMediaInput, findVideoChannelAdapter,
        resolveAdapterModelId, videoContentItems, videoDurationJson, videoSecondsText,
    },
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountError, GatewayPayer},
    offlineProviders::OfflineProviderStore,
};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

static skPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bsk-[A-Za-z0-9_-]+\b").expect("static regex"));
static bearerPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Bearer\s+\S+").expect("static regex"));
static urlPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)https?://\S+").expect("static regex"));
static longTokenPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[A-Za-z0-9]{32,}\b").expect("static regex"));
static refLimitPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(image|video|audio)Reference:([1-9]\d*)$").expect("static regex"));
static dataImgPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^data:(image/[a-z0-9.+-]+);base64,([\s\S]+)$").expect("static regex"));
static dataAudPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^data:(audio/[a-z0-9.+-]+);base64,([a-z0-9+/]+={0,2})$").expect("static regex"));

pub fn safeReason(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if (c as u32) <= 0x1f || (0x7f..=0x9f).contains(&(c as u32)) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let s = skPattern.replace_all(&cleaned, "");
    let s = bearerPattern.replace_all(&s, "");
    let s = urlPattern.replace_all(&s, "");
    let s = longTokenPattern.replace_all(&s, "");
    s.trim().chars().take(200).collect()
}

pub fn validTaskId(id: &str) -> bool {
    let len = id.encode_utf16().count();
    (1..=256).contains(&len)
        && id == id.trim()
        && !id.bytes().any(|b| b <= 0x1f || b == 0x7f)
}

pub fn isAllowedRelativeMediaPath(raw: &str) -> bool {
    if !raw.starts_with('/')
        || raw.starts_with("//")
        || raw.len() > 4096
        || raw
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'#')
    {
        return false;
    }
    let pathOnly = raw.split('?').next().unwrap_or(raw);
    if pathOnly.split('/').any(|seg| seg == "." || seg == "..") {
        return false;
    }
    let Ok(base) = url::Url::parse("https://relative.invalid") else {
        return false;
    };
    let Ok(resolved) = url::Url::parse(&format!("https://relative.invalid{raw}")) else {
        return false;
    };
    resolved.origin() == base.origin() && resolved.fragment().is_none()
}

pub fn resultUrl(raw: &str) -> Result<String, MediaFailure> {
    let parsed =
        url::Url::parse(raw).map_err(|_| MediaFailure::badGateway("生成结果下载地址无效"))?;
    if !matches!(parsed.scheme(), "https" | "http")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(MediaFailure::badGateway("生成结果下载地址无效"));
    }
    Ok(parsed.to_string())
}

pub fn resultUrlFor(raw: &str, allowRelative: bool) -> Result<String, MediaFailure> {
    let trimmed = raw.trim();
    if allowRelative && isAllowedRelativeMediaPath(trimmed) {
        return Ok(trimmed.to_owned());
    }
    resultUrl(trimmed)
}

pub fn audioFormatMime(format: &str) -> Option<&'static str> {
    Some(match format {
        "mp3" => "audio/mpeg",
        "opus" => "audio/opus",
        "ogg_opus" => "audio/ogg",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "pcm" => "audio/pcm",
        _ => return None,
    })
}

pub enum CompatBackend {
    Online {
        account: Arc<DesktopAccountAuthority>,
        payer: GatewayPayer,
    },
    Custom {
        providers: Arc<OfflineProviderStore>,
        providerId: String,
    },
}

pub type ReportTaskFn = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<(), MediaFailure>> + Send>> + Send + Sync,
>;

pub struct CompatTransport {
    pub backend: CompatBackend,
    pub requestId: String,
    pub cancel: CancellationToken,
    pub reportTask: Option<ReportTaskFn>,
    pub outputSizeLimit: usize,
}

pub struct RawHttpReply {
    pub contentType: String,
    pub body: Vec<u8>,
}

/// 账号层的失败转成任务失败。关联来源用不了要照原话告诉主人，其他服务端错误不透露细节。
pub(super) fn accountFailure(err: DesktopAccountError) -> MediaFailure {
    let message = if err.status() >= 500 && !sourceAway(&err) {
        "服务暂时不可用，请稍后再试"
    } else {
        err.message()
    };
    let mut failure = MediaFailure::new(err.status(), message);
    failure.upstreamTerminal = err.upstreamTerminal();
    failure
}

fn sourceAway(err: &DesktopAccountError) -> bool {
    err.code() == "SOURCE_UNAVAILABLE"
}

fn percentEncodeSegment(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect::<String>().replace('+', "%20")
}

impl CompatTransport {
    pub fn isGateway(&self) -> bool {
        matches!(self.backend, CompatBackend::Online { .. })
    }

    pub async fn send(
        &self,
        path: &str,
        queryOnly: bool,
        body: Option<(String, Vec<u8>)>,
        requestId: Option<&str>,
        methodOverride: Option<&str>,
    ) -> Result<RawHttpReply, MediaFailure> {
        if self.cancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        let idempotencyKey = if !queryOnly {
            requestId.or(Some(self.requestId.as_str()))
        } else {
            requestId
        };
        let useGatewayMusic = self.isGateway();
        let mut targetPath = path.to_owned();
        if useGatewayMusic {
            if path == "/music/v1/tasks" || path.starts_with("/music/v1/tasks/") {
                targetPath = path.replacen("/music/v1/tasks", "/v1/music/tasks", 1);
            } else if let Some(query) = path.strip_prefix("/api/partner/coda/v1/tasks?") {
                let key = url::form_urlencoded::parse(query.as_bytes())
                    .find(|(k, _)| k == "idempotency_key")
                    .map(|(_, v)| v.into_owned())
                    .unwrap_or_default();
                targetPath = format!("/v1/music/requests/{}", percentEncodeSegment(&key));
            }
        }
        let method = methodOverride.unwrap_or(if body.is_none() { "GET" } else { "POST" });
        let (ct, payload) = match body {
            Some((c, b)) => (Some(c), Some(b)),
            None => (None, None),
        };

        let (status, respCt, xCodaRequestId, xPartnerNoCharge, respBody) = match &self.backend {
            CompatBackend::Online { account, payer } => {
                let fut = account.gatewayMediaRequest(
                    payer,
                    method,
                    &targetPath,
                    ct.as_deref(),
                    payload,
                    idempotencyKey,
                    queryOnly,
                    self.outputSizeLimit,
                );
                let resp = tokio::select! {
                    biased;
                    _ = self.cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    res = fut => res.map_err(|err| {
                        let code = err.code();
                        // 关联来源的凭据没拿到时请求还没有发出，任务确定没有创建。
                        let unsent = !queryOnly && sourceAway(&err);
                        let mut f = accountFailure(err);
                        if matches!(code, "upstream_redirect_rejected" | "upstream_response_too_large") {
                            f.code = Some(code.to_owned());
                        }
                        f.upstreamRejected = unsent;
                        f
                    })?,
                };
                (
                    resp.status,
                    resp.contentType,
                    resp.xCodaRequestId,
                    resp.xPartnerNoCharge,
                    resp.body,
                )
            }
            CompatBackend::Custom {
                providers,
                providerId,
            } => {
                let fut = providers.mediaRequest(
                    providerId,
                    method,
                    &targetPath,
                    ct.as_deref(),
                    payload,
                    idempotencyKey,
                    queryOnly,
                    self.outputSizeLimit,
                );
                let resp = tokio::select! {
                    biased;
                    _ = self.cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    res = fut => res.map_err(|err| {
                        let status = err.status();
                        let msg = if status >= 500 { "站点媒体服务暂时不可用" } else { err.message() };
                        MediaFailure::new(status, msg)
                    })?,
                };
                (resp.status, resp.contentType, None, resp.xPartnerNoCharge, resp.body)
            }
        };

        if (200..300).contains(&status) {
            return Ok(RawHttpReply {
                contentType: respCt,
                body: respBody,
            });
        }

        let (reason, code, reportedNoCharge) = parseErrorBody(&respBody, xPartnerNoCharge);
        let noCharge = reportedNoCharge
            && (!useGatewayMusic
                || xCodaRequestId.is_none()
                || xCodaRequestId.as_deref() == idempotencyKey);
        let taskChanged = self.isGateway() && queryOnly && status == 409 && code == "task_changed";
        let rejected = (400..500).contains(&status) && status != 429 && !taskChanged;
        let mappedStatus = if taskChanged {
            503
        } else if rejected {
            if matches!(status, 401..=404) {
                status
            } else {
                400
            }
        } else if status == 429 {
            429
        } else if status == 501 {
            501
        } else if status >= 500 {
            503
        } else {
            502
        };
        let musicSubmission = !queryOnly && path == "/music/v1/tasks";
        let byRequest = useGatewayMusic && path.starts_with("/api/partner/coda/v1/tasks?");
        let voided = byRequest && status == 404 && noCharge;
        // 站点没有受理，任务不会再出现。站点扣没扣费网关不知道，不能写成未扣费。
        let refused = byRequest && status == 409 && code == "submission_rejected";
        let elsewhere = byRequest && status == 409 && code == "source_changed";
        let missingDirectSource = musicSubmission && status == 404 && code == "source_not_found";
        let suffix = if reason.is_empty() {
            String::new()
        } else {
            format!("：{reason}")
        };
        let message = if missingDirectSource {
            "来源音频不存在或已失效，请重新上传后再提交".to_owned()
        } else if refused {
            "站点没有受理这次提交，音乐任务未创建。是否扣费以站点账单为准".to_owned()
        } else if elsewhere {
            "这个请求由另一个账号提交，可能已经扣费，请勿重复提交".to_owned()
        } else {
            format!("站点媒体请求被拒绝（HTTP {status}）{suffix}")
        };
        let mut fail = MediaFailure::new(mappedStatus, message);
        fail.upstreamAuth = status == 401;
        if voided {
            fail.code = Some("E_NO_TASK".into());
            fail.noCharge = true;
            fail.upstreamTerminal = true;
        } else if refused {
            fail.code = Some(code);
            fail.upstreamTerminal = true;
        } else if musicSubmission {
            if missingDirectSource {
                fail.code = Some("source_not_found".into());
            }
            fail.noCharge = noCharge;
            fail.submissionOutcome = Some(if noCharge { "rejected" } else { "unknown" });
            if noCharge {
                fail.upstreamRejected = true;
            }
        } else if rejected && !queryOnly {
            fail.upstreamRejected = true;
        }
        Err(fail)
    }

    pub async fn json(
        &self,
        path: &str,
        queryOnly: bool,
        body: Option<Value>,
        requestId: Option<&str>,
    ) -> Result<Value, MediaFailure> {
        let encoded = match body {
            Some(v) => Some((
                "application/json".to_owned(),
                serde_json::to_vec(&v).map_err(|_| MediaFailure::bad("请求序列化失败"))?,
            )),
            None => None,
        };
        let reply = self.send(path, queryOnly, encoded, requestId, None).await?;
        serde_json::from_slice(&reply.body)
            .map_err(|_| MediaFailure::badGateway("站点媒体服务响应不是有效 JSON"))
    }

    pub async fn multipartJson(
        &self,
        path: &str,
        contentType: String,
        bytes: Vec<u8>,
    ) -> Result<Value, MediaFailure> {
        let reply = self
            .send(path, false, Some((contentType, bytes)), None, None)
            .await?;
        serde_json::from_slice(&reply.body)
            .map_err(|_| MediaFailure::badGateway("站点媒体服务响应不是有效 JSON"))
    }

    pub fn isTransientPollError(&self, err: &MediaFailure) -> bool {
        if self.cancel.is_cancelled() || err.upstreamTerminal || err.upstreamAuth {
            return false;
        }
        matches!(err.status, 429 | 502 | 503)
    }

    pub async fn waitPoll(&self) -> Result<(), MediaFailure> {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(MediaFailure::new(499, "任务已取消")),
            _ = tokio::time::sleep(Duration::from_secs(3)) => Ok(()),
        }
    }

    pub async fn report(&self, taskId: &str) -> Result<(), MediaFailure> {
        if let Some(cb) = &self.reportTask {
            cb(taskId.to_owned()).await?;
        }
        Ok(())
    }
}

fn parseErrorBody(bytes: &[u8], headerNoCharge: bool) -> (String, String, bool) {
    let slice = &bytes[..bytes.len().min(8192)];
    let text = String::from_utf8_lossy(slice);
    let mut message = text.to_string();
    let mut noCharge = headerNoCharge;
    let mut code = String::new();
    if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
        message = parsed["error"]["message"]
            .as_str()
            .or_else(|| parsed["message"].as_str())
            .unwrap_or_default()
            .to_owned();
        if parsed["error"]["no_charge"].as_bool() == Some(true) {
            noCharge = true;
        }
        if let Some(c) = parsed["error"]["code"].as_str() {
            code = c.to_owned();
        }
    } else if text.trim_start().starts_with(['<', '{']) {
        message.clear();
    }
    (safeReason(&message), code.clone(), noCharge && code != "idempotency_key_reused")
}

// ============================================================================
// 预校验：Image / Video / Audio / Music
// ============================================================================

pub fn assertCompatImageRequest(model: &Value, req: &Map<String, Value>) -> Result<(), MediaFailure> {
    if model["type"].as_str() != Some("image")
        || model["protocol"].as_str() != Some("openaiImages")
        || req.get("modelId").and_then(Value::as_str) != model["modelId"].as_str()
    {
        return Err(MediaFailure::bad("所选媒体模型或协议不匹配"));
    }
    if req
        .get("prompt")
        .and_then(Value::as_str)
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err(MediaFailure::bad("请输入图片提示词"));
    }
    let imagesLen = req
        .get("images")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if imagesLen == 0 && model["requiresImage"] == true {
        return Err(MediaFailure::bad("该图片模型需要参考图"));
    }
    if imagesLen > 0 {
        let modes = model["mode"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let allowsRef = modes.is_empty()
            || modes.iter().any(|item| {
                item.as_str()
                    .is_some_and(|s| matches!(s, "singleImage" | "multiReference"))
                    || item.as_array().is_some_and(|arr| {
                        arr.iter()
                            .any(|e| e.as_str().is_some_and(|s| s.starts_with("imageReference:")))
                    })
            });
        if !allowsRef {
            return Err(MediaFailure::bad("当前图片模型未声明参考图能力"));
        }
        let allowsMulti = modes.is_empty()
            || modes.iter().any(|item| {
                item.as_str() == Some("multiReference") || item.is_array()
            });
        if !allowsMulti && imagesLen > 1 {
            return Err(MediaFailure::bad("当前图片模型仅支持单张参考图"));
        }
        if let Some(maxRefs) = model["maxReferences"].as_u64()
            && imagesLen > maxRefs as usize
        {
            return Err(MediaFailure::bad("参考图片数量超出模型声明"));
        }
    }
    if req.contains_key("mask") {
        if model["supportsMask"].as_bool() == Some(false) {
            return Err(MediaFailure::bad("当前图片模型不支持蒙版"));
        }
        if imagesLen == 0 {
            return Err(MediaFailure::bad("局部重绘蒙版需要搭配参考原图"));
        }
    }
    if let Some(n) = req.get("n")
        && n.as_i64().is_none_or(|v| v < 1)
    {
        return Err(MediaFailure::bad("图片生成数量无效"));
    }
    if let Some(size) = req.get("size").and_then(Value::as_str) {
        let listed = imageTier(model, size);
        if let Some(sizes) = model["imageSizes"].as_array().filter(|a| !a.is_empty())
            && !sizes.iter().filter_map(Value::as_str).any(|item| {
                item == size || listed.is_some_and(|(tier, _)| item == tier)
            })
        {
            return Err(MediaFailure::bad("所选图片尺寸未在模型目录中声明"));
        }
        if let Some(ratio) = req.get("ratio").and_then(Value::as_str)
            // 官方推荐的个别像素尺寸与比例差一点点，成对登记过的直接认可。
            && listed.is_none_or(|(_, value)| value != ratio)
            && let Some((ws, hs)) = size.split_once('x')
            && let (Ok(w), Ok(h)) = (ws.parse::<u64>(), hs.parse::<u64>())
            && let Some((rws, rhs)) = ratio.split_once(':')
            && let (Ok(rw), Ok(rh)) = (rws.parse::<u64>(), rhs.parse::<u64>())
            && (w == 0 || h == 0 || rw == 0 || rh == 0 || w * rh != h * rw)
        {
            return Err(MediaFailure::bad("图片像素尺寸与比例不一致，请重新选择"));
        }
    }
    if let Some(ratio) = req.get("ratio").and_then(Value::as_str)
        && let Some(ratios) = model["imageRatios"].as_array().filter(|a| !a.is_empty())
        && !ratios.iter().any(|v| v.as_str() == Some(ratio))
    {
        return Err(MediaFailure::bad("所选图片比例未在模型目录中声明"));
    }
    if let Some(quality) = req.get("quality").and_then(Value::as_str)
        && let Some(qualities) = model["qualities"].as_array().filter(|a| !a.is_empty())
        && !qualities.iter().any(|v| v.as_str() == Some(quality))
    {
        return Err(MediaFailure::bad("所选图片画质未在模型目录中声明"));
    }
    if let Some(fmt) = req.get("outputFormat").and_then(Value::as_str)
        && let Some(fmts) = model["outputFormats"].as_array().filter(|a| !a.is_empty())
        && !fmts.iter().any(|v| v.as_str() == Some(fmt))
    {
        return Err(MediaFailure::bad("所选图片格式未在模型目录中声明"));
    }
    Ok(())
}

fn parseRefLimits(entries: &[Value]) -> Option<HashMap<String, usize>> {
    if entries.is_empty() {
        return None;
    }
    let mut map = HashMap::new();
    for item in entries {
        let s = item.as_str()?;
        let cap = refLimitPattern.captures(s)?;
        let kind = cap.get(1)?.as_str().to_owned();
        let limit: usize = cap.get(2)?.as_str().parse().ok()?;
        if map.contains_key(&kind) {
            return None;
        }
        map.insert(kind, limit);
    }
    Some(map)
}

enum RefMatch {
    Matched(HashMap<String, usize>),
    Invalid,
    Unsupported,
    Exceeded,
}

fn matchDeclaredRefLimits(modes: &[Value], requested: &[Value]) -> RefMatch {
    let Some(reqMap) = parseRefLimits(requested) else {
        return RefMatch::Invalid;
    };
    let declMaps: Vec<HashMap<String, usize>> = modes
        .iter()
        .filter_map(|e| e.as_array().and_then(|arr| parseRefLimits(arr)))
        .collect();
    for decl in &declMaps {
        if reqMap
            .iter()
            .all(|(k, &limit)| limit <= decl.get(k).copied().unwrap_or(0))
        {
            return RefMatch::Matched(reqMap);
        }
    }
    if reqMap
        .keys()
        .all(|k| declMaps.iter().any(|d| d.contains_key(k)))
    {
        RefMatch::Exceeded
    } else {
        RefMatch::Unsupported
    }
}

fn dummyVideoInput(kind: &str) -> VideoMediaInput {
    VideoMediaInput {
        kind: VideoInputKind::Url,
        mimeType: format!("{kind}/png"),
        dataOrUrl: "https://example.invalid/ref".into(),
    }
}

pub fn assertCompatVideoRequest(model: &Value, req: &Map<String, Value>) -> Result<(), MediaFailure> {
    let modelId = model["modelId"].as_str().unwrap_or_default();
    let adapterModelId =
        resolveAdapterModelId(modelId, model["upstreamModelId"].as_str());
    let adapter = findVideoChannelAdapter(&adapterModelId);
    assertDeclaredVideoRequest(model, req, adapter.is_some())?;
    if let Some(adp) = adapter {
        let compatReq = CompatVideoRequest {
            model: adapterModelId,
            prompt: req["prompt"].as_str().unwrap_or_default().to_owned(),
            firstFrame: req.contains_key("firstFrame").then(|| dummyVideoInput("image")),
            lastFrame: req.contains_key("lastFrame").then(|| dummyVideoInput("image")),
            images: vec![
                dummyVideoInput("image");
                req.get("images").and_then(Value::as_array).map_or(0, Vec::len)
            ],
            videos: vec![
                dummyVideoInput("video");
                req.get("videos").and_then(Value::as_array).map_or(0, Vec::len)
            ],
            audios: vec![
                dummyVideoInput("audio");
                req.get("audios").and_then(Value::as_array).map_or(0, Vec::len)
            ],
            ratio: req.get("ratio").and_then(Value::as_str).map(str::to_owned),
            resolution: req
                .get("resolution")
                .and_then(Value::as_str)
                .map(str::to_owned),
            duration: req.get("duration").and_then(Value::as_f64),
            generateAudio: req.get("generateAudio").and_then(Value::as_bool),
            watermark: None,
            mode: req.get("mode").cloned(),
        };
        adp.assertRequest(&compatReq, true)
            .map_err(MediaFailure::bad)?;
    }
    Ok(())
}

fn assertDeclaredVideoRequest(
    model: &Value,
    req: &Map<String, Value>,
    hasChannelAdapter: bool,
) -> Result<(), MediaFailure> {
    if model["type"].as_str() != Some("video")
        || model["protocol"].as_str() != Some("newApiVideoAsync")
        || req.get("modelId").and_then(Value::as_str) != model["modelId"].as_str()
    {
        return Err(MediaFailure::bad("所选媒体模型或协议不匹配"));
    }
    if req
        .get("prompt")
        .and_then(Value::as_str)
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err(MediaFailure::bad("请输入视频提示词"));
    }
    let modes = model["mode"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let imgLen = req.get("images").and_then(Value::as_array).map_or(0, Vec::len);
    let vidLen = req.get("videos").and_then(Value::as_array).map_or(0, Vec::len);
    let audLen = req.get("audios").and_then(Value::as_array).map_or(0, Vec::len);
    let hasRefs = imgLen > 0 || vidLen > 0 || audLen > 0;
    let first = req.contains_key("firstFrame");
    let last = req.contains_key("lastFrame");
    if model["maxReferences"].as_u64().is_some_and(|limit| {
        (imgLen + usize::from(first) + usize::from(last)) as u64 > limit
    }) {
        return Err(MediaFailure::bad("参考图片数量超出模型声明"));
    }
    let declaredRefTuples: Vec<&Vec<Value>> = modes.iter().filter_map(Value::as_array).collect();
    let defaultRefMode = declaredRefTuples
        .iter()
        .find(|entry| {
            parseRefLimits(entry).is_some_and(|limits| {
                imgLen <= limits.get("image").copied().unwrap_or(0)
                    && vidLen <= limits.get("video").copied().unwrap_or(0)
                    && audLen <= limits.get("audio").copied().unwrap_or(0)
            })
        })
        .or_else(|| declaredRefTuples.first())
        .map(|v| Value::Array((*v).clone()));
    let mode = req.get("mode").cloned().unwrap_or_else(|| {
        if last {
            json!("endFrameOptional")
        } else if first {
            json!("singleImage")
        } else if hasRefs
            && let Some(refMode) = defaultRefMode
        {
            refMode
        } else {
            json!("text")
        }
    });
    let refMatch = mode
        .as_array()
        .map(|arr| matchDeclaredRefLimits(modes, arr));
    if hasRefs {
        if declaredRefTuples.is_empty() {
            return Err(MediaFailure::bad("当前视频模型未声明通用参考素材能力"));
        }
        let Some(m) = refMatch else {
            return Err(MediaFailure::bad("所选视频生成方式不支持通用参考素材"));
        };
        let limits = match m {
            RefMatch::Matched(l) => l,
            RefMatch::Invalid => return Err(MediaFailure::bad("所选视频生成方式未在模型目录中声明")),
            RefMatch::Unsupported => {
                return Err(MediaFailure::bad("当前视频模型未声明通用参考素材能力"));
            }
            RefMatch::Exceeded => return Err(MediaFailure::bad("参考素材数量超出模型声明")),
        };
        if imgLen > limits.get("image").copied().unwrap_or(0)
            || vidLen > limits.get("video").copied().unwrap_or(0)
            || audLen > limits.get("audio").copied().unwrap_or(0)
        {
            return Err(MediaFailure::bad("参考素材数量超出模型声明"));
        }
    } else if let Some(m) = refMatch {
        if declaredRefTuples.is_empty() || matches!(m, RefMatch::Unsupported) {
            return Err(MediaFailure::bad("当前视频模型未声明通用参考素材能力"));
        }
        if matches!(m, RefMatch::Invalid) {
            return Err(MediaFailure::bad("所选视频生成方式未在模型目录中声明"));
        }
        if matches!(m, RefMatch::Exceeded) {
            return Err(MediaFailure::bad("参考素材数量超出模型声明"));
        }
        return Err(MediaFailure::bad("参考生视频需要至少提供一个参考素材"));
    }
    let strictDurations = hasChannelAdapter
        || model.get("strictDurations").and_then(Value::as_bool) != Some(false);
    let strictResolutions = hasChannelAdapter
        || model.get("strictResolutions").and_then(Value::as_bool) != Some(false);
    let strictRatios = hasChannelAdapter
        || model.get("strictRatios").and_then(Value::as_bool) != Some(false);
    let ratios = model
        .get("ratio")
        .or_else(|| model.get("imageRatios"))
        .and_then(Value::as_array);
    if let Some(ratio) = req.get("ratio").and_then(Value::as_str) {
        if ratio == "adaptive" && model["adaptiveRequiresInput"] == true && !hasRefs && !first && !last {
            return Err(MediaFailure::bad("自适应比例需要参考素材"));
        }
        let ok = if strictRatios {
            match ratios {
                Some(list) => list.iter().any(|v| v.as_str() == Some(ratio)),
                None => hasChannelAdapter,
            }
        } else {
            isValidVideoRatio(ratio)
        };
        if !ok {
            return Err(MediaFailure::bad("当前视频模型未声明该比例参数"));
        }
    }
    if let Some(modeStr) = mode.as_str() {
        if !modes.iter().any(|m| m.as_str() == Some(modeStr)) {
            if !req.contains_key("mode") && modeStr == "text" && !declaredRefTuples.is_empty() {
                return Err(MediaFailure::bad("当前视频模型不支持纯文生视频，请提供参考素材"));
            }
            return Err(MediaFailure::bad("所选视频生成方式未在模型目录中声明"));
        }
        match modeStr {
            "text" if first || last => return Err(MediaFailure::bad("文生视频不能携带首尾帧")),
            "singleImage" if !first || last => {
                return Err(MediaFailure::bad("单图生成需要一张首帧且不能使用尾帧"));
            }
            "startEndRequired" if !first || !last => {
                return Err(MediaFailure::bad("首尾帧生成需要同时提供首帧和尾帧"));
            }
            "endFrameOptional" if !first => {
                return Err(MediaFailure::bad("该生成方式需要提供首帧"));
            }
            "startFrameOptional" if !first && !last => {
                return Err(MediaFailure::bad("该生成方式至少需要一帧图片"));
            }
            _ => {}
        }
    }
    let reqDur = req.get("duration").and_then(Value::as_f64);
    let reqRes = req.get("resolution").and_then(Value::as_str);
    if reqDur.is_some() || reqRes.is_some() {
        if let Some(d) = reqDur
            && !strictDurations
            && !(d.is_finite() && d.fract() == 0.0 && (1.0..=3600.0).contains(&d))
        {
            return Err(MediaFailure::bad("视频时长须为 1 至 3600 秒之间的正整数"));
        }
        if let Some(r) = reqRes
            && !strictResolutions
        {
            let trimmed = r.trim();
            if trimmed.is_empty() || trimmed.chars().count() > 64 {
                return Err(MediaFailure::bad("视频分辨率参数无效"));
            }
        }
        if strictDurations || strictResolutions {
            let Some(map) = model["durationResolutionMap"]
                .as_array()
                .filter(|a| !a.is_empty())
            else {
                return Err(MediaFailure::bad("当前视频模型未声明时长或分辨率能力"));
            };
            let matched = map.iter().any(|entry| {
                let modeOk = match entry.get("modes").and_then(Value::as_array) {
                    None => true,
                    Some(entryModes) => mode
                        .as_str()
                        .is_some_and(|m| entryModes.iter().any(|v| v.as_str() == Some(m))),
                };
                if !modeOk {
                    return false;
                }
                let durOk = !strictDurations
                    || reqDur.is_none_or(|d| {
                        entry["duration"]
                            .as_array()
                            .is_some_and(|arr| arr.iter().any(|v| v.as_f64() == Some(d)))
                    });
                let resOk = !strictResolutions
                    || reqRes.is_none_or(|r| {
                        entry["resolution"]
                            .as_array()
                            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(r)))
                    });
                durOk && resOk
            });
            if !matched {
                return Err(MediaFailure::bad("所选视频时长与分辨率组合未在模型目录中声明"));
            }
        }
    }
    if let Some(genAudio) = req.get("generateAudio").and_then(Value::as_bool) {
        let opt = model["audio"].as_str() == Some("optional");
        let fixedTrue = model["audio"].as_bool() == Some(true);
        if !opt && !(fixedTrue && genAudio) {
            return Err(MediaFailure::bad("当前视频模型未声明可选音频能力"));
        }
    }
    Ok(())
}

pub fn assertCompatAudioRequest(model: &Value, req: &Map<String, Value>) -> Result<(), MediaFailure> {
    let proto = model["protocol"].as_str().unwrap_or_default();
    if model["type"].as_str() != Some("audio")
        || !matches!(proto, "openaiSpeech" | "newApiMusicAsync")
        || req.get("modelId").and_then(Value::as_str) != model["modelId"].as_str()
    {
        return Err(MediaFailure::bad("所选媒体模型或协议不匹配"));
    }
    if model.get("music").is_some_and(|v| !v.is_null()) {
        return Err(MediaFailure::bad("音乐模型必须使用音乐请求"));
    }
    if req
        .get("prompt")
        .and_then(Value::as_str)
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err(MediaFailure::bad("请输入语音文本"));
    }
    if let Some(d) = req.get("duration").and_then(Value::as_f64)
        && (!d.is_finite() || d <= 0.0 || d > 3600.0)
    {
        return Err(MediaFailure::bad("语音时长须大于 0 且不超过 3600 秒"));
    }
    if let Some(fmt) = req.get("format").and_then(Value::as_str)
        && (audioFormatMime(fmt).is_none()
            || model["formats"]
                .as_array()
                .filter(|a| !a.is_empty())
                .is_some_and(|arr| !arr.iter().any(|v| v.as_str() == Some(fmt))))
    {
        return Err(MediaFailure::bad("语音格式无效"));
    }
    let vendor = resolveModelVendor(
        model["modelId"].as_str().unwrap_or_default(),
        "audio",
        Some(proto),
        model["vendor"].as_str(),
    );
    let imgLen = req.get("images").and_then(Value::as_array).map_or(0, Vec::len);
    let audLen = req.get("audios").and_then(Value::as_array).map_or(0, Vec::len);
    if vendor == "seedAudio" {
        let maxRefs = model["maxReferences"].as_u64().unwrap_or(1) as usize;
        if imgLen + audLen > maxRefs {
            return Err(MediaFailure::bad("语音参考图片和参考音频数量超出模型限制"));
        }
        let defaultRates = [8000i64, 16000, 22050, 24000, 32000, 44100, 48000];
        if let Some(sr) = req.get("sampleRate").and_then(Value::as_i64) {
            let ok = match model["sampleRates"].as_array().filter(|a| !a.is_empty()) {
                Some(arr) => arr.iter().any(|v| v.as_i64() == Some(sr)),
                None => defaultRates.contains(&sr),
            };
            if !ok {
                return Err(MediaFailure::bad("语音采样率无效"));
            }
        }
        if let Some(s) = req.get("speed").and_then(Value::as_f64)
            && (!s.is_finite() || !(0.5..=2.0).contains(&s))
        {
            return Err(MediaFailure::bad("语音速度须在 0.5 到 2 倍之间"));
        }
        if let Some(v) = req.get("volume").and_then(Value::as_f64)
            && (!v.is_finite() || v.abs() > 20.0 * 2.0_f64.log10())
        {
            return Err(MediaFailure::bad("语音音量无效"));
        }
        if let Some(p) = req.get("pitch").and_then(Value::as_f64)
            && (!p.is_finite() || !(-12.0..=12.0).contains(&p))
        {
            return Err(MediaFailure::bad("语音音调无效"));
        }
        if let Some(voice) = req.get("voice").and_then(Value::as_str)
            && let Some(voices) = model["voices"].as_array().filter(|a| !a.is_empty())
            && !voices.iter().any(|v| v["voice"].as_str() == Some(voice))
        {
            return Err(MediaFailure::bad("所选音色未在模型目录中声明"));
        }
        return Ok(());
    }
    if imgLen > 0 || audLen > 0 {
        return Err(MediaFailure::bad("语音协议不支持参考图片或参考音频"));
    }
    if req.contains_key("volume")
        || req.contains_key("pitch")
        || req.contains_key("language")
        || req.contains_key("sampleRate")
    {
        return Err(MediaFailure::bad("语音协议不支持这些高级音频参数"));
    }
    if proto == "newApiMusicAsync" && (req.contains_key("voice") || req.contains_key("speed")) {
        return Err(MediaFailure::bad("当前音乐协议不支持音色或语速参数"));
    }
    if let Some(voice) = req.get("voice").and_then(Value::as_str)
        && let Some(voices) = model["voices"].as_array().filter(|a| !a.is_empty())
        && !voices.iter().any(|v| v["voice"].as_str() == Some(voice))
    {
        return Err(MediaFailure::bad("所选音色未在模型目录中声明"));
    }
    if let Some(s) = req.get("speed").and_then(Value::as_f64)
        && (!s.is_finite() || !(0.25..=4.0).contains(&s))
    {
        return Err(MediaFailure::bad("语音速度须在 0.25 到 4 倍之间"));
    }
    Ok(())
}

pub fn assertCompatMusicRequest(
    model: &Value,
    requestId: &str,
    input: &Value,
) -> Result<(), MediaFailure> {
    if model["type"].as_str() != Some("audio")
        || model["protocol"].as_str() != Some("newApiMusicAsync")
        || !model["music"].is_object()
        || model["modelId"].as_str() != model["music"]["modelId"].as_str()
    {
        return Err(MediaFailure::bad("所选模型未声明音乐能力"));
    }
    if !validTaskId(requestId) {
        return Err(MediaFailure::bad("音乐请求不符合模型能力"));
    }
    validateMusicInputForModel(&model["music"], input).map_err(MediaFailure::bad)?;
    Ok(())
}

// ============================================================================
// 图片执行
// ============================================================================

fn detectUploadImage(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        return Some(("image/png", "png"));
    }
    if bytes.len() >= 3 && bytes[0] == 255 && bytes[1] == 216 && bytes[2] == 255 {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    None
}

fn encodeMultipart(
    fields: &[(&str, String)],
    files: &[(&str, String, &'static str, Vec<u8>)],
) -> (String, Vec<u8>) {
    let boundary = format!("----codaFormBoundary{}", Uuid::new_v4().simple());
    let mut body = Vec::new();
    let esc = |s: &str| s.replace(['\r', '\n', '"'], "");
    for (name, val) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{val}\r\n",
                esc(name)
            )
            .as_bytes(),
        );
    }
    for (name, filename, ct, bytes) in files {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {ct}\r\n\r\n",
                esc(name),
                esc(filename)
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

fn optionalString(val: Option<&Value>) -> Result<String, MediaFailure> {
    match val {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.trim().to_owned()),
        Some(_) => Err(MediaFailure::badGateway("站点媒体服务响应无效")),
    }
}

pub fn parseCompatImageResponse(raw: &Value, limit: usize) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    parseCompatImageResponseWith(raw, limit, false)
}

fn parseCompatImageResponseWith(
    raw: &Value,
    limit: usize,
    allowRelative: bool,
) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    let obj = raw
        .as_object()
        .ok_or_else(|| MediaFailure::badGateway("站点媒体服务响应无效"))?;
    let data = obj.get("data");
    let entries: Vec<&Value> = match data {
        Some(Value::Array(arr)) => arr.iter().collect(),
        Some(v @ Value::Object(_)) => vec![v],
        _ => return Err(MediaFailure::badGateway("站点媒体服务响应无效")),
    };
    if entries.is_empty() {
        return Err(MediaFailure::badGateway("站点媒体服务响应无效"));
    }
    let mut assets = Vec::new();
    for item in entries.into_iter().take(limit.max(1)) {
        let rec = item
            .as_object()
            .ok_or_else(|| MediaFailure::badGateway("站点媒体服务响应无效"))?;
        let rawB64 = {
            let a = optionalString(rec.get("b64_json"))?;
            if !a.is_empty() {
                a
            } else {
                let b = optionalString(rec.get("b64"))?;
                if !b.is_empty() {
                    b
                } else {
                    optionalString(rec.get("base64"))?
                }
            }
        };
        let rawUrl = {
            let a = optionalString(rec.get("url"))?;
            if !a.is_empty() {
                a
            } else {
                let b = optionalString(rec.get("image_url"))?;
                if !b.is_empty() {
                    b
                } else {
                    optionalString(rec.get("content_url"))?
                }
            }
        };
        let declared = {
            let a = optionalString(rec.get("mime_type"))?;
            if !a.is_empty() {
                a
            } else {
                optionalString(rec.get("mimeType"))?
            }
        };
        let fallbackMime = if declared.to_ascii_lowercase().starts_with("image/") {
            declared.to_ascii_lowercase()
        } else {
            "image/png".to_owned()
        };
        if !rawB64.is_empty() {
            if let Some(cap) = dataImgPattern.captures(&rawB64) {
                let content = cap.get(2).map(|m| m.as_str().trim()).unwrap_or_default();
                if !content.is_empty() {
                    assets.push(RawMediaAsset::Base64 {
                        mediaType: "image".into(),
                        data: content.to_owned(),
                        mimeType: Some(cap[1].to_ascii_lowercase()),
                        artifactId: None,
                        music: None,
                    });
                    continue;
                }
            } else {
                assets.push(RawMediaAsset::Base64 {
                    mediaType: "image".into(),
                    data: rawB64,
                    mimeType: Some(fallbackMime),
                    artifactId: None,
                    music: None,
                });
                continue;
            }
        }
        if rawUrl.is_empty() {
            continue;
        }
        if let Some(cap) = dataImgPattern.captures(&rawUrl) {
            let content = cap.get(2).map(|m| m.as_str().trim()).unwrap_or_default();
            if !content.is_empty() {
                assets.push(RawMediaAsset::Base64 {
                    mediaType: "image".into(),
                    data: content.to_owned(),
                    mimeType: Some(cap[1].to_ascii_lowercase()),
                    artifactId: None,
                    music: None,
                });
            }
            continue;
        }
        if rawUrl.len() > 16384 {
            return Err(MediaFailure::badGateway("站点媒体服务响应无效"));
        }
        assets.push(RawMediaAsset::Url {
            mediaType: "image".into(),
            url: resultUrlFor(&rawUrl, allowRelative)?,
            mimeType: None,
            artifactId: None,
            music: None,
        });
    }
    if assets.is_empty() {
        return Err(MediaFailure::badGateway(
            "上游图片响应缺少图片内容，结果待确认，请勿重复提交",
        ));
    }
    Ok(assets)
}

pub async fn executeCompatImage(
    transport: &CompatTransport,
    model: &Value,
    req: &Map<String, Value>,
    images: &[(String, String)],
    mask: Option<&(String, String)>,
) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    assertCompatImageRequest(model, req)?;
    let n = req.get("n").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
    let modelId = req["modelId"].as_str().unwrap_or_default();
    let prompt = req["prompt"].as_str().unwrap_or_default();
    // 档位与比例换算成像素尺寸。表里没有的尺寸来自目录，原样提交。
    let declared = req.get("size").and_then(Value::as_str);
    let ratio = req.get("ratio").and_then(Value::as_str);
    let size = imagePixels(model, declared, ratio).or(declared);
    if !images.is_empty() || mask.is_some() {
        let imageField = if images.len() > 1 { "image[]" } else { "image" };
        let mut files = Vec::new();
        for (idx, (b64, mime)) in images.iter().enumerate() {
            if !mime.to_ascii_lowercase().starts_with("image/") {
                return Err(MediaFailure::bad("参考素材类型无效"));
            }
            let bytes = STANDARD
                .decode(b64)
                .map_err(|_| MediaFailure::bad("参考图片的 Base64 内容无效"))?;
            if bytes.is_empty() {
                return Err(MediaFailure::bad("参考图片内容为空"));
            }
            let (ct, ext) = detectUploadImage(&bytes)
                .ok_or_else(|| MediaFailure::bad("参考图片仅支持 PNG、JPG 或 WebP 格式"))?;
            files.push((imageField, format!("image{idx}.{ext}"), ct, bytes));
        }
        if let Some((b64, mime)) = mask {
            if !mime.to_ascii_lowercase().starts_with("image/") {
                return Err(MediaFailure::bad("参考素材类型无效"));
            }
            let bytes = STANDARD
                .decode(b64)
                .map_err(|_| MediaFailure::bad("参考图片的 Base64 内容无效"))?;
            let detected = detectUploadImage(&bytes);
            if detected.map(|(ct, _)| ct) != Some("image/png") {
                return Err(MediaFailure::bad("局部重绘蒙版仅支持 PNG 格式"));
            }
            files.push(("mask", "mask.png".into(), "image/png", bytes));
        }
        let mut fields = vec![
            ("model", modelId.to_owned()),
            ("prompt", prompt.to_owned()),
        ];
        if let Some(v) = req.get("n").and_then(Value::as_i64) {
            fields.push(("n", v.to_string()));
        }
        if let Some(v) = size {
            fields.push(("size", v.to_owned()));
        }
        if let Some(v) = req.get("quality").and_then(Value::as_str) {
            fields.push(("quality", v.to_owned()));
        }
        if let Some(v) = req.get("outputFormat").and_then(Value::as_str) {
            fields.push(("output_format", v.to_owned()));
        }
        let (ct, bytes) = encodeMultipart(&fields, &files);
        let raw = transport.multipartJson("/v1/images/edits", ct, bytes).await?;
        return parseCompatImageResponseWith(&raw, n, !transport.isGateway());
    }

    let mut payload = Map::new();
    payload.insert("model".into(), json!(modelId));
    payload.insert("prompt".into(), json!(prompt));
    if let Some(v) = req.get("n") {
        payload.insert("n".into(), v.clone());
    }
    if let Some(v) = size {
        payload.insert("size".into(), json!(v));
    }
    if let Some(v) = req.get("quality") {
        payload.insert("quality".into(), v.clone());
    }
    if let Some(v) = req.get("outputFormat") {
        payload.insert("output_format".into(), v.clone());
    }
    let raw = transport
        .json("/v1/images/generations", false, Some(Value::Object(payload)), None)
        .await?;
    parseCompatImageResponseWith(&raw, n, !transport.isGateway())
}

// ============================================================================
// 视频执行与恢复
// ============================================================================

fn parseVideoResponse(
    raw: &Value,
    expectedTaskId: Option<&str>,
    submission: bool,
    allowMissingStatus: bool,
) -> Result<(String, bool), MediaFailure> {
    let task = raw
        .as_object()
        .ok_or_else(|| MediaFailure::badGateway("视频任务响应或标识无效"))?;
    if let Some(code) = task
        .get("base_resp")
        .and_then(|b| b.get("status_code"))
        .and_then(Value::as_i64)
        && code != 0
    {
        let reason = safeReason(
            task.get("base_resp")
                .and_then(|b| b.get("status_msg"))
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        let suffix = if reason.is_empty() {
            String::new()
        } else {
            format!("：{reason}")
        };
        return Err(MediaFailure::bad(format!("上游视频生成未成功{suffix}")).terminal());
    }
    let dataObj = task.get("data").and_then(Value::as_object);
    let idVal = task
        .get("id")
        .or_else(|| task.get("task_id"))
        .or_else(|| task.get("taskId"))
        .or_else(|| {
            dataObj.and_then(|d| {
                d.get("id")
                    .or_else(|| d.get("task_id"))
                    .or_else(|| d.get("taskId"))
            })
        });
    let id = match idVal {
        Some(Value::String(s)) if validTaskId(s) => s.clone(),
        None if !submission => expectedTaskId.unwrap_or_default().to_owned(),
        _ => return Err(MediaFailure::badGateway("视频任务响应或标识无效")),
    };
    if let Some(exp) = expectedTaskId
        && idVal.is_some()
        && id != exp
    {
        return Err(MediaFailure::badGateway("视频任务响应或标识无效"));
    }
    let statusOf = |obj: &Map<String, Value>| {
        [obj.get("status"), obj.get("state")].into_iter().flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|s| !s.is_empty() && *s != "200")
            .map(str::to_ascii_lowercase)
    };
    let outer = statusOf(task);
    let inner = dataObj.and_then(statusOf);
    // success 也常用作接口信封，内部的任务状态才能决定是否开始取产物。
    let statusVal = match outer.as_deref() {
        None | Some("success") => inner.or(outer),
        _ => outer,
    };
    if submission && allowMissingStatus && statusVal.is_none()
        && !task.contains_key("status") && !task.contains_key("state")
        && dataObj.is_none_or(|d| !d.contains_key("status") && !d.contains_key("state"))
    {
        return Ok((id, false));
    }
    let Some(status) = statusVal.filter(|s| s.len() <= 64) else {
        return Err(MediaFailure::badGateway("视频任务返回了异常状态"));
    };
    if matches!(
        status.as_str(),
        "failed"
            | "fail"
            | "failure"
            | "error"
            | "rejected"
            | "cancelled"
            | "canceled"
            | "expired"
            | "blocked"
            | "timeout"
            | "aborted"
    ) {
        let msg = task
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                task.get("fail_reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                dataObj
                    .and_then(|d| d.get("error").and_then(|e| e.get("message")))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                dataObj
                    .and_then(|d| d.get("fail_reason"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_default();
        let reason = safeReason(msg);
        let suffix = if reason.is_empty() {
            String::new()
        } else {
            format!("：{reason}")
        };
        return Err(MediaFailure::bad(format!("上游视频生成未成功{suffix}")).terminal());
    }
    if matches!(
        status.as_str(),
        "succeeded" | "completed" | "success" | "done" | "succeed" | "finished"
    ) {
        return Ok((id, true));
    }
    if !matches!(
        status.as_str(),
        "queued"
            | "pending"
            | "processing"
            | "in_progress"
            | "running"
            | "submitted"
            | "not_start"
            | "queueing"
            | "preparing"
            | "accepted"
            | "waiting"
            | "created"
            | "not_started"
            | "in_queue"
            | "generating"
            | "started"
            | "retrieving"
            | "reconciling"
    ) {
        return Err(MediaFailure::badGateway("视频任务返回了异常状态"));
    }
    Ok((id, false))
}

async fn videoArtifacts(
    transport: &CompatTransport,
    taskId: &str,
    task: &Value,
) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    let findUrl = |keys: &[&str]| {
        let firstData = task
            .get("data")
            .and_then(Value::as_array)
            .and_then(|a| a.first());
        let containers = [
            task.get("content"),
            task.get("output"),
            task.get("data").filter(|v| v.is_object()),
            firstData,
            task.get("file"),
            Some(task),
        ];
        keys.iter().find_map(|key| {
            containers.iter().flatten()
                .filter_map(|obj| obj.get(*key).and_then(Value::as_str))
                .map(str::trim)
                .find(|s| !s.is_empty())
        })
    };
    if let Some(u) = findUrl(&["video_url", "videoUrl", "download_url", "result_url"]) {
        return Ok(vec![RawMediaAsset::Url {
            mediaType: "video".into(),
            url: resultUrlFor(u, !transport.isGateway())?,
            mimeType: Some("video/mp4".into()),
            artifactId: None,
            music: None,
        }]);
    }
    if let Some(inlineArtifacts) = task["artifacts"].as_array()
        && let Some(item) = inlineArtifacts.iter().find(|v| {
            v["type"].as_str() == Some("video")
                && v["content_url"]
                    .as_str()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty())
        })
    {
        let mime = item["mime_type"]
            .as_str()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "video/mp4".to_owned());
        return Ok(vec![RawMediaAsset::Url {
            mediaType: "video".into(),
            url: resultUrlFor(
                item["content_url"].as_str().map(str::trim).unwrap_or_default(),
                !transport.isGateway(),
            )?,
            mimeType: Some(mime),
            artifactId: None,
            music: None,
        }]);
    }
    if let Some(fileId) = task.get("file_id").filter(|v| {
        !v.is_null() && !v.as_str().is_some_and(|id| id.trim().is_empty())
    }) {
        let fid = fileId
            .as_str()
            .filter(|s| validTaskId(s))
            .ok_or_else(|| MediaFailure::badGateway("视频文件标识无效"))?;
        let raw = transport
            .json(
                &format!("/v1/files/retrieve?file_id={}", percentEncodeSegment(fid)),
                true,
                None,
                None,
            )
            .await?;
        if let Some(code) = raw["base_resp"]["status_code"].as_i64()
            && code != 0
        {
            let reason = safeReason(raw["base_resp"]["status_msg"].as_str().unwrap_or_default());
            let suffix = if reason.is_empty() {
                String::new()
            } else {
                format!("：{reason}")
            };
            return Err(MediaFailure::bad(format!("上游视频生成未成功{suffix}")).terminal());
        }
        let dl = [&raw["file"]["download_url"], &raw["download_url"]]
            .into_iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|url| !url.is_empty())
            .ok_or_else(|| MediaFailure::badGateway("生成结果缺少下载地址"))?;
        return Ok(vec![RawMediaAsset::Url {
            mediaType: "video".into(),
            url: resultUrlFor(dl, !transport.isGateway())?,
            mimeType: Some("video/mp4".into()),
            artifactId: None,
            music: None,
        }]);
    }
    if let Some(u) = findUrl(&["url"]) {
        return Ok(vec![RawMediaAsset::Url {
            mediaType: "video".into(),
            url: resultUrlFor(u, !transport.isGateway())?,
            mimeType: Some("video/mp4".into()),
            artifactId: None,
            music: None,
        }]);
    }
    let artifactsResult: Result<Vec<RawMediaAsset>, MediaFailure> = async {
        let raw = transport
            .json(
                &format!("/v1/tasks/{}/artifacts", percentEncodeSegment(taskId)),
                true,
                None,
                None,
            )
            .await?;
        let artifacts = raw["artifacts"]
            .as_array()
            .ok_or_else(|| MediaFailure::badGateway("视频结果格式无效"))?;
        let item = artifacts
            .iter()
            .find(|v| {
                v["type"].as_str() == Some("video")
                    && v["content_url"]
                        .as_str()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty())
            })
            .ok_or_else(|| MediaFailure::badGateway("视频结果缺少视频下载地址"))?;
        let mime = item["mime_type"]
            .as_str()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "video/mp4".to_owned());
        Ok(vec![RawMediaAsset::Url {
            mediaType: "video".into(),
            url: resultUrlFor(
                item["content_url"].as_str().map(str::trim).unwrap_or_default(),
                !transport.isGateway(),
            )?,
            mimeType: Some(mime),
            artifactId: None,
            music: None,
        }])
    }
    .await;
    match artifactsResult {
        Ok(assets) => Ok(assets),
        Err(err) => {
            let canFallback = !transport.isGateway()
                && !transport.cancel.is_cancelled()
                && !err.upstreamAuth
                && !matches!(err.status, 401 | 403 | 429 | 499);
            if canFallback {
                let path = format!("/v1/videos/{}/content", percentEncodeSegment(taskId));
                match transport.send(&path, true, None, None, Some("GET")).await {
                    Ok(reply) => {
                        let declared = super::storage::normalizeMediaMime(&reply.contentType);
                        let validType = declared.is_empty() || declared == "application/octet-stream"
                            || declared.starts_with("video/");
                        let atom = reply.body.get(4..8);
                        let quickTime = declared == "video/quicktime"
                            && matches!(atom, Some(b"moov" | b"mdat" | b"wide"));
                        let mime = if quickTime {
                            declared
                        } else {
                            super::storage::detectMimeType(&reply.body, "video/unknown")
                        };
                        if validType && reply.body.len() >= 12 && super::storage::isSupportedMediaMime(&mime, "video") {
                            return Ok(vec![RawMediaAsset::Binary {
                                mediaType: "video".into(),
                                data: reply.body,
                                mimeType: mime,
                                artifactId: None,
                                music: None,
                            }]);
                        }
                    }
                    Err(contentErr) if contentErr.status == 499 => {
                        return Err(contentErr);
                    }
                    Err(_) => {}
                }
            }
            Err(err)
        }
    }
}

fn videoRoutePaths(model: &Value, endpointStyle: Option<&str>) -> Result<(&'static str, &'static str), MediaFailure> {
    if endpointStyle != Some("official") {
        if model["videoEndpoint"] == "video-generation" {
            return Ok(("/v1/video/generations", "video-generation"));
        }
        return Ok(("/v1/videos", "unified"));
    }
    let adapterId = resolveAdapterModelId(
        model["modelId"].as_str().unwrap_or_default(),
        model["upstreamModelId"].as_str(),
    );
    let vendor = resolveModelVendor(
        &adapterId,
        "video",
        model["protocol"].as_str(),
        model["vendor"].as_str(),
    );
    match vendor {
        "seedance" => Ok(("/api/v3/contents/generations/tasks", "seedance")),
        "hailuo" => Ok(("/v1/video_generation", "hailuo")),
        _ => Err(MediaFailure::bad("当前视频模型不支持官方端口")),
    }
}

fn videoStatusPath(vendor: &str, taskId: &str) -> String {
    let enc = percentEncodeSegment(taskId);
    match vendor {
        "seedance" => format!("/api/v3/contents/generations/tasks/{enc}"),
        "hailuo" => format!("/v1/query/video_generation?task_id={enc}"),
        "video-generation" => format!("/v1/video/generations/{enc}"),
        _ => format!("/v1/videos/{enc}"),
    }
}

fn buildUnifiedVideoPayload(req: &CompatVideoRequest) -> Result<Value, MediaFailure> {
    let first = req
        .firstFrame
        .as_ref()
        .map(|f| f.toDataOrUrl("image"))
        .transpose()
        .map_err(MediaFailure::bad)?;
    let last = req
        .lastFrame
        .as_ref()
        .map(|f| f.toDataOrUrl("image"))
        .transpose()
        .map_err(MediaFailure::bad)?;
    let mut refImages = Vec::with_capacity(req.images.len());
    for img in &req.images {
        refImages.push(Value::String(
            img.toDataOrUrl("image").map_err(MediaFailure::bad)?,
        ));
    }
    let mediaContent = videoContentItems(req).map_err(MediaFailure::bad)?;
    let content = if mediaContent.is_empty() {
        Vec::new()
    } else {
        let mut items = Vec::with_capacity(mediaContent.len() + 1);
        let trimmedPrompt = req.prompt.trim();
        if !trimmedPrompt.is_empty() {
            items.push(json!({ "type": "text", "text": trimmedPrompt }));
        }
        items.extend(mediaContent);
        items
    };
    let mut metadata = Map::new();
    if !content.is_empty() {
        metadata.insert("content".into(), Value::Array(content.clone()));
    }
    if let Some(ref f) = first {
        metadata.insert("first_frame_image".into(), json!(f));
        metadata.insert("first_frame".into(), json!(f));
        metadata.insert("image".into(), json!(f));
        if last.is_none() {
            metadata.insert("input_reference".into(), json!(f));
        }
    }
    if let Some(ref l) = last {
        metadata.insert("last_frame_image".into(), json!(l));
        metadata.insert("last_frame".into(), json!(l));
    }
    if !refImages.is_empty() {
        metadata.insert("images".into(), Value::Array(refImages.clone()));
        metadata.insert("reference_images".into(), Value::Array(refImages.clone()));
    }
    if let Some(ref res) = req.resolution {
        metadata.insert("resolution".into(), json!(res));
    }
    if let Some(ref ratio) = req.ratio {
        metadata.insert("ratio".into(), json!(ratio));
        metadata.insert("aspect_ratio".into(), json!(ratio));
    }
    if let Some(audio) = req.generateAudio {
        metadata.insert("generate_audio".into(), json!(audio));
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    body.insert("prompt".into(), json!(req.prompt));
    if let Some(d) = req.duration {
        body.insert("duration".into(), videoDurationJson(d));
        body.insert("seconds".into(), json!(videoSecondsText(d)));
    }
    if let Some(ref res) = req.resolution {
        body.insert("resolution".into(), json!(res));
    }
    if let Some(ref ratio) = req.ratio {
        body.insert("ratio".into(), json!(ratio));
        body.insert("aspect_ratio".into(), json!(ratio));
    }
    if let Some(ref f) = first {
        body.insert("first_frame_image".into(), json!(f));
        body.insert("first_frame".into(), json!(f));
        body.insert("image".into(), json!(f));
        if last.is_none() {
            body.insert("input_reference".into(), json!(f));
        }
    }
    if let Some(ref l) = last {
        body.insert("last_frame_image".into(), json!(l));
        body.insert("last_frame".into(), json!(l));
    }
    if !refImages.is_empty() {
        body.insert("images".into(), Value::Array(refImages.clone()));
        body.insert("reference_images".into(), Value::Array(refImages));
    }
    if !content.is_empty() {
        body.insert("content".into(), Value::Array(content));
    }
    if let Some(audio) = req.generateAudio {
        body.insert("generate_audio".into(), json!(audio));
    }
    if !metadata.is_empty() {
        body.insert("metadata".into(), Value::Object(metadata));
    }
    Ok(Value::Object(body))
}

fn buildSeedanceArkPayload(req: &CompatVideoRequest) -> Result<Value, MediaFailure> {
    let mut content = vec![json!({ "type": "text", "text": req.prompt.trim() })];
    if let Some(f) = &req.firstFrame {
        content.push(json!({ "type": "image_url", "image_url": { "url": f.toDataOrUrl("image").map_err(MediaFailure::bad)? }, "role": "first_frame" }));
    }
    if let Some(l) = &req.lastFrame {
        content.push(json!({ "type": "image_url", "image_url": { "url": l.toDataOrUrl("image").map_err(MediaFailure::bad)? }, "role": "last_frame" }));
    }
    for img in &req.images {
        content.push(json!({ "type": "image_url", "image_url": { "url": img.toDataOrUrl("image").map_err(MediaFailure::bad)? }, "role": "reference_image" }));
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    body.insert("content".into(), Value::Array(content));
    if let Some(d) = req.duration {
        body.insert("duration".into(), videoDurationJson(d));
    }
    if let Some(ref r) = req.resolution {
        body.insert("resolution".into(), json!(r));
    }
    if let Some(ref ratio) = req.ratio {
        body.insert("ratio".into(), json!(ratio));
    }
    if let Some(a) = req.generateAudio {
        body.insert("generate_audio".into(), json!(a));
    }
    Ok(Value::Object(body))
}

fn buildHailuoOfficialPayload(req: &CompatVideoRequest) -> Result<Value, MediaFailure> {
    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    body.insert("prompt".into(), json!(req.prompt.trim()));
    if let Some(f) = &req.firstFrame {
        body.insert(
            "first_frame_image".into(),
            json!(f.toDataOrUrl("image").map_err(MediaFailure::bad)?),
        );
    }
    if let Some(l) = &req.lastFrame {
        body.insert(
            "last_frame_image".into(),
            json!(l.toDataOrUrl("image").map_err(MediaFailure::bad)?),
        );
    }
    if !req.images.is_empty() {
        let mut urls = Vec::with_capacity(req.images.len());
        for img in &req.images {
            urls.push(json!(img.toDataOrUrl("image").map_err(MediaFailure::bad)?));
        }
        body.insert(
            "subject_reference".into(),
            json!([{ "type": "character", "image": urls }]),
        );
    }
    if let Some(d) = req.duration {
        body.insert("duration".into(), videoDurationJson(d));
    }
    if let Some(ref r) = req.resolution {
        body.insert("resolution".into(), json!(r));
    }
    Ok(Value::Object(body))
}

pub async fn recoverCompatVideo(
    transport: &CompatTransport,
    model: &Value,
    taskId: &str,
    endpointStyle: Option<&str>,
) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    if !validTaskId(taskId) {
        return Err(MediaFailure::bad("上游视频任务标识无效"));
    }
    let (_, vendor) = videoRoutePaths(model, endpointStyle)?;
    let path = videoStatusPath(vendor, taskId);
    let deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
    let mut transient = 0u32;
    loop {
        if transport.cancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        match transport.json(&path, true, None, None).await {
            Ok(raw) => {
                let (_, complete) = parseVideoResponse(&raw, Some(taskId), false, false)?;
                if complete {
                    return videoArtifacts(transport, taskId, &raw).await;
                }
                transient = 0;
            }
            Err(err) => {
                transient += 1;
                if !transport.isTransientPollError(&err) || transient >= 5 || Instant::now() >= deadline {
                    return Err(err);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(MediaFailure::unavailable("视频任务等待结果超时"));
        }
        transport.waitPoll().await?;
    }
}

pub async fn executeCompatVideo(
    transport: &CompatTransport,
    model: &Value,
    reqMap: &Map<String, Value>,
    compatReq: &CompatVideoRequest,
    endpointStyle: Option<&str>,
) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    assertCompatVideoRequest(model, reqMap)?;
    let adapterId = resolveAdapterModelId(
        model["modelId"].as_str().unwrap_or_default(),
        model["upstreamModelId"].as_str(),
    );
    let adapter = findVideoChannelAdapter(&adapterId);
    if adapter.is_some() && endpointStyle == Some("official") {
        return Err(MediaFailure::bad("该渠道模型仅支持统一视频接口，不能使用厂商原生接口"));
    }
    let (submitPath, vendor) = videoRoutePaths(model, endpointStyle)?;
    let payload = match vendor {
        "seedance" => buildSeedanceArkPayload(compatReq)?,
        "hailuo" => buildHailuoOfficialPayload(compatReq)?,
        _ => match adapter {
            Some(adp) => adp.buildPayload(compatReq).map_err(MediaFailure::bad)?,
            None => buildUnifiedVideoPayload(compatReq)?,
        },
    };
    let raw = transport.json(submitPath, false, Some(payload), None).await?;
    let (id, complete) =
        parseVideoResponse(&raw, None, true, endpointStyle == Some("official"))?;
    transport.report(&id).await?;
    if complete {
        return videoArtifacts(transport, &id, &raw).await;
    }
    recoverCompatVideo(transport, model, &id, endpointStyle).await
}

// ============================================================================
// 语音与音乐执行与恢复
// ============================================================================

#[derive(Clone, Debug)]
pub enum MusicOutcome {
    Text {
        operation: String,
        versions: Vec<Value>,
    },
    Media {
        assets: Vec<RawMediaAsset>,
    },
}

fn parseMusicStatus(raw: &Value, expectedTaskId: Option<&str>) -> Result<(String, bool), MediaFailure> {
    let obj = raw
        .as_object()
        .ok_or_else(|| MediaFailure::badGateway("音乐任务响应或标识无效"))?;
    let taskId = obj
        .get("task_id")
        .and_then(Value::as_str)
        .filter(|s| validTaskId(s))
        .ok_or_else(|| MediaFailure::badGateway("音乐任务响应或标识无效"))?;
    if let Some(exp) = expectedTaskId
        && taskId != exp
    {
        return Err(MediaFailure::badGateway("音乐任务响应或标识无效"));
    }
    let statusRaw = obj
        .get("status")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .ok_or_else(|| MediaFailure::badGateway("音乐任务响应或标识无效"))?;
    let status = statusRaw.to_ascii_lowercase();
    if matches!(
        status.as_str(),
        "failed" | "failure" | "error" | "rejected" | "cancelled" | "canceled" | "expired" | "blocked"
    ) {
        let msg = obj
            .get("error")
            .and_then(|e| e.get("message"))
            .or_else(|| obj.get("fail_reason"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let reason = safeReason(msg);
        let suffix = if reason.is_empty() {
            String::new()
        } else {
            format!("：{reason}")
        };
        return Err(MediaFailure::bad(format!("上游音乐生成未成功{suffix}")).terminal());
    }
    if matches!(status.as_str(), "succeeded" | "completed" | "success") {
        return Ok((taskId.to_owned(), true));
    }
    if !matches!(
        status.as_str(),
        "queued"
            | "pending"
            | "waiting"
            | "processing"
            | "in_progress"
            | "running"
            | "submitted"
            | "not_start"
            | "queueing"
            | "queuing"
    ) {
        return Err(MediaFailure::badGateway("音乐任务返回了异常状态"));
    }
    Ok((taskId.to_owned(), false))
}

fn seedAudioAsset(raw: &Value, limit: usize) -> Result<RawMediaAsset, MediaFailure> {
    let value = raw
        .as_str()
        .ok_or_else(|| MediaFailure::badGateway("语音结果缺少音频地址"))?;
    if let Some(cap) = dataAudPattern.captures(value) {
        if cap[2].len() * 3 / 4 > limit {
            return Err(MediaFailure::new(413, "语音结果超过大小限制"));
        }
        return Ok(RawMediaAsset::Base64 {
            mediaType: "audio".into(),
            mimeType: Some(cap[1].to_owned()),
            data: cap[2].to_owned(),
            artifactId: None,
            music: None,
        });
    }
    Ok(RawMediaAsset::Url {
        mediaType: "audio".into(),
        url: resultUrl(value)?,
        mimeType: None,
        artifactId: None,
        music: None,
    })
}

async fn unifiedAudioArtifacts(
    transport: &CompatTransport,
    taskId: &str,
) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    let raw = transport
        .json(
            &format!("/music/v1/tasks/{}/artifacts", percentEncodeSegment(taskId)),
            true,
            None,
            None,
        )
        .await?;
    let artifacts = raw["artifacts"]
        .as_array()
        .ok_or_else(|| MediaFailure::badGateway("音乐结果格式无效"))?;
    let item = artifacts
        .iter()
        .find(|v| v["type"].as_str() == Some("audio") && v["content_url"].as_str().is_some())
        .ok_or_else(|| MediaFailure::badGateway("音乐结果缺少音频下载地址"))?;
    let mime = item["mime_type"]
        .as_str()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "audio/mpeg".to_owned());
    Ok(vec![RawMediaAsset::Url {
        mediaType: "audio".into(),
        url: resultUrl(item["content_url"].as_str().unwrap_or_default())?,
        mimeType: Some(mime),
        artifactId: None,
        music: None,
    }])
}

async fn unifiedMusicResult(
    transport: &CompatTransport,
    taskId: &str,
    raw: &Value,
) -> Result<MusicOutcome, MediaFailure> {
    let action = raw["action"].as_str().unwrap_or_default();
    if matches!(action, "lyrics" | "boost_style") {
        let mut versions = Vec::new();
        if let Some(lyrics) = raw["result"]["lyrics"].as_array() {
            for item in lyrics {
                if let Some(text) = item["text"].as_str().filter(|s| !s.trim().is_empty()) {
                    let mut entry = Map::new();
                    if let Some(title) = item["title"].as_str().filter(|s| !s.is_empty()) {
                        entry.insert("title".into(), json!(title));
                    }
                    entry.insert("text".into(), json!(text));
                    versions.push(Value::Object(entry));
                }
            }
        }
        if let Some(text) = raw["result"]["text"].as_str().filter(|s| !s.trim().is_empty()) {
            versions.push(json!({ "text": text }));
        }
        if versions.is_empty() {
            return Err(MediaFailure::bad("任务已完成，但未收到文本结果，请查询原任务，勿重复提交")
                .withCode("E_RESULT_MISSING")
                .terminal());
        }
        return Ok(MusicOutcome::Text {
            operation: action.to_owned(),
            versions,
        });
    }
    let artRaw = transport
        .json(
            &format!("/music/v1/tasks/{}/artifacts", percentEncodeSegment(taskId)),
            true,
            None,
            None,
        )
        .await?;
    let artArr = artRaw["artifacts"]
        .as_array()
        .ok_or_else(|| MediaFailure::badGateway("音乐结果格式无效"))?;
    let mut artMap: HashMap<String, &Value> = HashMap::new();
    for item in artArr {
        let kind = item["type"].as_str().unwrap_or_default();
        let key = item["key"].as_str().map(str::trim).unwrap_or_default();
        if !matches!(kind, "audio" | "image" | "video") || key.is_empty() {
            return Err(MediaFailure::badGateway("音乐结果格式无效"));
        }
        if artMap.insert(key.to_owned(), item).is_some() {
            return Err(MediaFailure::badGateway("音乐产物标识重复"));
        }
    }
    let clips = raw["result"]["clips"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let files = raw["result"]["files"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut expected: Vec<(String, Option<&str>)> = Vec::new();
    let mut indices = HashSet::new();
    let mut sourceClips: Vec<(i64, String)> = Vec::new();
    for clip in clips {
        let idx = clip["index"]
            .as_i64()
            .filter(|&i| i >= 0)
            .ok_or_else(|| MediaFailure::badGateway("音乐任务结果格式无效"))?;
        if !indices.insert(idx) {
            return Err(MediaFailure::badGateway("音乐作品索引重复"));
        }
        let Some(audioArt) = clip["audio_artifact"]
            .as_str()
            .filter(|s| !s.is_empty() && *s == s.trim())
        else {
            return Err(
                MediaFailure::bad("任务已完成，但部分音乐产物不可用，请查询原任务，勿重复提交")
                    .withCode("E_RESULT_MISSING")
                    .terminal(),
            );
        };
        expected.push((audioArt.to_owned(), Some("audio")));
        sourceClips.push((idx, audioArt.to_owned()));
        if let Some(imgArt) = clip["image_artifact"].as_str().filter(|s| !s.is_empty()) {
            expected.push((imgArt.to_owned(), Some("image")));
        }
    }
    let mut nextIdx = 0i64;
    for file in files {
        let Some(art) = file["artifact"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(MediaFailure::badGateway("音乐任务结果格式无效"));
        };
        let ftype = file["type"].as_str();
        expected.push((art.to_owned(), ftype));
        if ftype == Some("audio") {
            while indices.contains(&nextIdx) {
                nextIdx += 1;
            }
            indices.insert(nextIdx);
            sourceClips.push((nextIdx, art.to_owned()));
            nextIdx += 1;
        }
    }
    let mut seenSourceArt = HashSet::new();
    for (_, a) in &sourceClips {
        if !seenSourceArt.insert(a) {
            return Err(MediaFailure::badGateway("音乐音频产物重复"));
        }
    }
    let hasAudio = artArr
        .iter()
        .any(|i| i["type"].as_str() == Some("audio") && i["content_url"].as_str().is_some());
    let missingExpected = expected.iter().any(|(k, t)| {
        let Some(art) = artMap.get(k) else {
            return true;
        };
        art["content_url"].as_str().is_none()
            || t.is_some_and(|want| art["type"].as_str() != Some(want))
    });
    if !hasAudio || missingExpected {
        return Err(
            MediaFailure::bad("任务已完成，但部分音乐产物不可用，请查询原任务，勿重复提交")
                .withCode("E_RESULT_MISSING")
                .terminal(),
        );
    }

    let mut assets = Vec::new();
    let metaTitle = raw["result"]["metadata"]["title"].as_str();
    for item in artArr {
        let key = item["key"].as_str().unwrap_or_default().trim();
        let kind = item["type"].as_str().unwrap_or("audio");
        let defaultMime = match kind {
            "image" => "image/jpeg",
            "video" => "video/mp4",
            _ => "audio/mpeg",
        };
        let mime = item["mime_type"]
            .as_str()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| defaultMime.to_owned());
        let clip = clips.iter().find(|c| {
            c["audio_artifact"].as_str() == Some(key) || c["image_artifact"].as_str() == Some(key)
        });
        let file = files.iter().find(|f| f["artifact"].as_str() == Some(key));
        let clipIdx = clip
            .and_then(|c| c["index"].as_i64())
            .or_else(|| sourceClips.iter().find(|(_, a)| a == key).map(|(i, _)| *i));
        let mut music = Map::new();
        music.insert("upstreamTaskId".into(), json!(taskId));
        if let Some(i) = clipIdx {
            music.insert("clip".into(), json!(i));
            music.insert("songId".into(), json!(i.to_string()));
        }
        if let Some(title) = clip
            .and_then(|c| c["title"].as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| metaTitle.filter(|s| !s.is_empty()))
        {
            music.insert("title".into(), json!(title));
        }
        if let Some(lyrics) = clip
            .and_then(|c| c["lyrics"].as_str())
            .filter(|s| !s.is_empty())
        {
            music.insert("lyrics".into(), json!(lyrics));
        }
        if let Some(tags) = clip
            .and_then(|c| c["tags"].as_str())
            .filter(|s| !s.is_empty())
        {
            music.insert("tags".into(), json!(tags));
        }
        if let Some(dur) = clip
            .and_then(|c| c["duration"].as_f64())
            .filter(|d| d.is_finite() && *d >= 0.0)
        {
            music.insert("duration".into(), json!(dur));
        }
        if let Some(label) = file
            .and_then(|f| f["label"].as_str())
            .filter(|s| !s.is_empty())
        {
            music.insert("stemName".into(), json!(label));
        }
        assets.push(RawMediaAsset::Url {
            mediaType: kind.to_owned(),
            url: resultUrl(item["content_url"].as_str().unwrap_or_default())?,
            mimeType: Some(mime),
            artifactId: Some(key.to_owned()),
            music: Some(Value::Object(music)),
        });
    }
    Ok(MusicOutcome::Media { assets })
}

fn officialMusicAssets(
    vendor: &str,
    raw: &Value,
    taskId: &str,
    limit: usize,
) -> Result<Option<Vec<RawMediaAsset>>, MediaFailure> {
    if vendor == "suno" {
        let status = raw["status"]
            .as_str()
            .or_else(|| raw["data"]["status"].as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(status.as_str(), "failed" | "failure" | "error") {
            return Err(MediaFailure::bad("上游音乐生成未成功").terminal());
        }
        if !matches!(status.as_str(), "success" | "succeeded" | "completed") {
            if matches!(
                status.as_str(),
                "queued" | "pending" | "processing" | "running" | "submitted" | "not_start" | "queueing" | "in_progress"
            ) {
                return Ok(None);
            }
            return Err(MediaFailure::badGateway("音乐任务返回了异常状态"));
        }
        let Some(clips) = raw["data"]["data"].as_array().filter(|a| !a.is_empty()) else {
            return Err(
                MediaFailure::bad("任务已完成，但未收到音乐结果，请查询原任务，勿重复提交")
                    .withCode("E_RESULT_MISSING")
                    .terminal(),
            );
        };
        let mut assets = Vec::new();
        for (idx, clip) in clips.iter().enumerate() {
            let Some(audioUrl) = clip["audio_url"].as_str() else {
                return Err(
                    MediaFailure::bad("任务已完成，但部分音乐产物不可用，请查询原任务，勿重复提交")
                        .withCode("E_RESULT_MISSING")
                        .terminal(),
                );
            };
            let mut music = Map::new();
            music.insert("upstreamTaskId".into(), json!(taskId));
            music.insert("clip".into(), json!(idx));
            music.insert("songId".into(), json!(idx.to_string()));
            if let Some(t) = clip["title"].as_str() {
                music.insert("title".into(), json!(t));
            }
            if let Some(t) = clip["tags"].as_str() {
                music.insert("tags".into(), json!(t));
            }
            if let Some(p) = clip["prompt"].as_str() {
                music.insert("lyrics".into(), json!(p));
            }
            if let Some(d) = clip["duration"]
                .as_f64()
                .filter(|d| d.is_finite() && *d >= 0.0)
            {
                music.insert("duration".into(), json!(d));
            }
            let meta = Value::Object(music);
            assets.push(RawMediaAsset::Url {
                mediaType: "audio".into(),
                url: resultUrl(audioUrl)?,
                mimeType: Some("audio/mpeg".into()),
                artifactId: Some(format!("{idx}:audio")),
                music: Some(meta.clone()),
            });
            if let Some(imgUrl) = clip["image_url"].as_str().filter(|s| !s.is_empty()) {
                assets.push(RawMediaAsset::Url {
                    mediaType: "image".into(),
                    url: resultUrl(imgUrl)?,
                    mimeType: Some("image/jpeg".into()),
                    artifactId: Some(format!("{idx}:image")),
                    music: Some(meta),
                });
            }
        }
        return Ok(Some(assets));
    }
    if vendor == "minimaxMusic" {
        if raw["base_resp"]["status_code"].as_i64().is_some_and(|c| c != 0) {
            return Err(MediaFailure::bad("上游音乐生成未成功").terminal());
        }
        if let Some(audio) = raw["data"]["audio"].as_str().filter(|s| !s.is_empty()) {
            if audio.starts_with("https://") || audio.starts_with("http://") {
                return Ok(Some(vec![RawMediaAsset::Url {
                    mediaType: "audio".into(),
                    url: resultUrl(audio)?,
                    mimeType: Some("audio/mpeg".into()),
                    artifactId: Some(format!("{taskId}:audio")),
                    music: None,
                }]));
            }
            if !audio.len().is_multiple_of(2) || !audio.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(MediaFailure::badGateway("音乐音频内容无效"));
            }
            if audio.len() / 2 > limit {
                return Err(MediaFailure::new(413, "音乐结果超过大小限制"));
            }
            let mut decoded = Vec::with_capacity(audio.len() / 2);
            for pair in audio.as_bytes().as_chunks::<2>().0 {
                let s = std::str::from_utf8(pair).unwrap_or("00");
                let byte = u8::from_str_radix(s, 16)
                    .map_err(|_| MediaFailure::badGateway("音乐音频内容无效"))?;
                decoded.push(byte);
            }
            return Ok(Some(vec![RawMediaAsset::Base64 {
                mediaType: "audio".into(),
                data: STANDARD.encode(decoded),
                mimeType: Some("audio/mpeg".into()),
                artifactId: Some(format!("{taskId}:audio")),
                music: None,
            }]));
        }
        let status = raw["status"]
            .as_str()
            .or_else(|| raw["data"]["status"].as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(status.as_str(), "failed" | "failure" | "error") {
            return Err(MediaFailure::bad("上游音乐生成未成功").terminal());
        }
        if matches!(status.as_str(), "success" | "succeeded" | "completed") {
            return Err(
                MediaFailure::bad("任务已完成，但未收到音乐结果，请查询原任务，勿重复提交")
                    .withCode("E_RESULT_MISSING")
                    .terminal(),
            );
        }
        if !status.is_empty()
            && !matches!(
                status.as_str(),
                "queued" | "pending" | "processing" | "running" | "submitted" | "preparing" | "in_progress"
            )
        {
            return Err(MediaFailure::badGateway("音乐任务返回了异常状态"));
        }
        return Ok(None);
    }
    if raw.get("error").is_some_and(|v| !v.is_null()) {
        return Err(MediaFailure::bad("上游音乐生成未成功").terminal());
    }
    if raw["done"].as_bool() == Some(false) {
        return Ok(None);
    }
    let predictions = raw["predictions"]
        .as_array()
        .or_else(|| raw["response"]["predictions"].as_array());
    if let Some(preds) = predictions {
        let mut assets = Vec::new();
        for (idx, item) in preds.iter().enumerate() {
            let Some(data) = item["bytesBase64Encoded"]
                .as_str()
                .or_else(|| item["audioContent"].as_str())
                .filter(|s| !s.is_empty())
            else {
                return Err(MediaFailure::badGateway("音乐音频内容无效"));
            };
            if data.len() * 3 / 4 > limit {
                return Err(MediaFailure::new(413, "音乐结果超过大小限制"));
            }
            let mime = item["mimeType"]
                .as_str()
                .filter(|s| s.starts_with("audio/"))
                .unwrap_or("audio/wav")
                .to_owned();
            assets.push(RawMediaAsset::Base64 {
                mediaType: "audio".into(),
                data: data.to_owned(),
                mimeType: Some(mime),
                artifactId: Some(format!("{taskId}:{idx}")),
                music: None,
            });
        }
        if assets.is_empty() {
            return Err(MediaFailure::badGateway("音乐结果缺少音频内容"));
        }
        return Ok(Some(assets));
    }
    if raw["done"].as_bool() == Some(true) {
        return Err(
            MediaFailure::bad("任务已完成，但未收到音乐结果，请查询原任务，勿重复提交")
                .withCode("E_RESULT_MISSING")
                .terminal(),
        );
    }
    Ok(None)
}

async fn recoverOfficialMusic(
    transport: &CompatTransport,
    vendor: &str,
    taskId: &str,
) -> Result<MusicOutcome, MediaFailure> {
    let path = match vendor {
        "suno" => format!("/suno/fetch/{}", percentEncodeSegment(taskId)),
        "minimaxMusic" => format!("/v1/query/music_generation?task_id={}", percentEncodeSegment(taskId)),
        _ => format!(
            "/v1beta/{}",
            taskId
                .split('/')
                .map(percentEncodeSegment)
                .collect::<Vec<_>>()
                .join("/")
        ),
    };
    let deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
    let mut transient = 0u32;
    loop {
        if transport.cancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        match transport.json(&path, true, None, None).await {
            Ok(raw) => {
                if let Some(assets) =
                    officialMusicAssets(vendor, &raw, taskId, transport.outputSizeLimit)?
                {
                    return Ok(MusicOutcome::Media { assets });
                }
                transient = 0;
            }
            Err(err) => {
                transient += 1;
                if !transport.isTransientPollError(&err) || transient >= 5 || Instant::now() >= deadline {
                    return Err(err);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(MediaFailure::unavailable("音乐任务等待结果超时"));
        }
        transport.waitPoll().await?;
    }
}

pub enum MusicRecoverId<'a> {
    TaskId(&'a str),
    RequestId(&'a str),
}

pub async fn recoverCompatMusic(
    transport: &CompatTransport,
    model: &Value,
    identifier: MusicRecoverId<'_>,
    endpointStyle: Option<&str>,
) -> Result<MusicOutcome, MediaFailure> {
    let taskId = match identifier {
        MusicRecoverId::RequestId(requestId) => {
            if !transport.isGateway() {
                return Err(MediaFailure::new(
                    501,
                    "按请求标识恢复需要伙伴会话认证，当前媒体凭据不支持",
                ));
            }
            if !validTaskId(requestId) {
                return Err(MediaFailure::bad("无效的请求标识"));
            }
            let queryPath = format!(
                "/api/partner/coda/v1/tasks?idempotency_key={}",
                percentEncodeSegment(requestId)
            );
            let deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
            let mut transient = 0u32;
            let resolvedTaskId = loop {
                if transport.cancel.is_cancelled() {
                    return Err(MediaFailure::new(499, "任务已取消"));
                }
                match transport.json(&queryPath, true, None, None).await {
                    Ok(raw) => {
                        match raw["status"].as_str() {
                            Some("pending") if raw["task_id"].is_null() => {
                                transient = 0;
                            }
                            Some("running" | "succeeded" | "failed") => {
                                let Some(tid) = raw["task_id"].as_str().filter(|s| validTaskId(s)) else {
                                    return Err(MediaFailure::badGateway("音乐请求查询响应无效"));
                                };
                                break tid.to_owned();
                            }
                            _ => return Err(MediaFailure::badGateway("音乐请求查询响应无效")),
                        }
                    }
                    Err(err) => {
                        transient += 1;
                        if !transport.isTransientPollError(&err)
                            || transient >= 5
                            || Instant::now() >= deadline
                        {
                            return Err(err);
                        }
                    }
                }
                if Instant::now() >= deadline {
                    return Err(MediaFailure::unavailable("音乐请求等待结果超时"));
                }
                transport.waitPoll().await?;
            };
            transport.report(&resolvedTaskId).await?;
            resolvedTaskId
        }
        MusicRecoverId::TaskId(id) => {
            if !validTaskId(id) {
                return Err(MediaFailure::bad("上游音乐任务标识无效"));
            }
            id.to_owned()
        }
    };

    let vendor = resolveModelVendor(
        model["modelId"].as_str().unwrap_or_default(),
        "audio",
        model["protocol"].as_str(),
        model["vendor"].as_str(),
    );
    if endpointStyle == Some("official") && matches!(vendor, "suno" | "minimaxMusic" | "lyria") {
        return recoverOfficialMusic(transport, vendor, &taskId).await;
    }

    let path = format!("/music/v1/tasks/{}", percentEncodeSegment(&taskId));
    let deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
    let mut transient = 0u32;
    loop {
        if transport.cancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        match transport.json(&path, true, None, None).await {
            Ok(raw) => {
                let (_, complete) = parseMusicStatus(&raw, Some(&taskId))?;
                if complete {
                    return unifiedMusicResult(transport, &taskId, &raw).await;
                }
                transient = 0;
            }
            Err(err) => {
                transient += 1;
                if !transport.isTransientPollError(&err) || transient >= 5 || Instant::now() >= deadline {
                    return Err(err);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(MediaFailure::unavailable("音乐任务等待结果超时"));
        }
        transport.waitPoll().await?;
    }
}

pub async fn executeCompatMusic(
    transport: &CompatTransport,
    model: &Value,
    requestId: &str,
    input: &Value,
    endpointStyle: Option<&str>,
) -> Result<MusicOutcome, MediaFailure> {
    assertCompatMusicRequest(model, requestId, input)?;
    let vendor = resolveModelVendor(
        model["modelId"].as_str().unwrap_or_default(),
        "audio",
        model["protocol"].as_str(),
        model["vendor"].as_str(),
    );
    if endpointStyle == Some("official") && matches!(vendor, "suno" | "minimaxMusic" | "lyria") {
        return executeOfficialMusic(transport, model, vendor, input, Some(requestId)).await;
    }
    let capability = resolveMusicVariant(&model["music"], input["variantId"].as_str())
        .map_err(MediaFailure::bad)?;
    let mut params = Map::new();
    if let Some(ver) = capability["version"].as_str() {
        params.insert("version".into(), json!(ver));
    }
    if let Some(rp) = capability["routePreference"].as_str() {
        params.insert("route_preference".into(), json!(rp));
    }
    let op = input["op"].as_str().unwrap_or_default();
    let styleKey = if op == "speech" { "tags" } else { "style" };
    for (src, dst) in [
        ("title", "title"),
        ("style", styleKey),
        ("lyrics", "lyrics"),
        ("fullLyrics", "full_lyrics"),
        ("instrumental", "instrumental"),
        ("negativeTags", "negative_tags"),
        ("vocalGender", "vocal_gender"),
        ("styleWeight", "style_weight"),
        ("weirdnessConstraint", "weirdness_constraint"),
        ("audioWeight", "audio_weight"),
        ("duration", "duration"),
        ("continueAt", "continue_at"),
        ("infillStartS", "start_s"),
        ("infillEndS", "end_s"),
        ("stemName", "stem_name"),
        ("soundLoop", "sound_loop"),
        ("soundTempo", "sound_tempo"),
        ("soundKey", "sound_key"),
        ("grabLyrics", "grab_lyrics"),
        ("backgroundMusic", "background_music"),
    ] {
        if let Some(v) = input.get(src) {
            if matches!(src, "infillStartS" | "infillEndS")
                && let Some(n) = v.as_f64()
                && n.is_finite()
            {
                params.insert(dst.into(), json!((n * 100.0).round() / 100.0));
            } else if src == "stemName"
                && let Some(s) = v.as_str()
                && let Some(canonical) = matchStemName(s)
            {
                params.insert(dst.into(), json!(canonical));
            } else if src == "soundKey"
                && let Some(s) = v.as_str()
            {
                let trimmed = s.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("any") {
                    let canonical = capability["soundKeys"]
                        .as_array()
                        .and_then(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .find(|k| k.eq_ignore_ascii_case(trimmed))
                        })
                        .unwrap_or(trimmed);
                    params.insert(dst.into(), json!(canonical));
                }
            } else {
                params.insert(dst.into(), v.clone());
            }
        }
    }
    if let Some(mode) = input["mode"].as_str() {
        params.insert("custom_mode".into(), json!(mode == "custom"));
    }
    if let Some(variety) = input["variety"].as_u64()
        && let Some(&label) = ["off", "low", "normal", "high", "max"].get(variety as usize)
    {
        params.insert("variety".into(), json!(label));
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(input["modelId"].as_str().unwrap_or_default()));
    body.insert("action".into(), json!(op));
    body.insert("params".into(), Value::Object(params));
    if let Some(prompt) = input.get("prompt") {
        body.insert("prompt".into(), prompt.clone());
    }
    if let Some(sources) = input.get("sources").and_then(Value::as_array)
        && !sources.is_empty()
    {
        let mut sourceIds = Vec::with_capacity(sources.len());
        for item in sources {
            let kind = item.get("kind").and_then(Value::as_str);
            if kind != Some("upload") {
                return Err(MediaFailure::bad("当前直连通道仅支持上传音频来源，不支持历史作品引用"));
            }
            let Some(id) = item.get("uploadId").and_then(Value::as_str).map(str::trim) else {
                return Err(MediaFailure::bad("音乐来源标识无效"));
            };
            let isDirectId = id.len() == 37
                && id.starts_with("msrc_")
                && id.as_bytes()[5..]
                    .iter()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b));
            if !isDirectId {
                return Err(MediaFailure::bad("仅支持经模型网关上传的直连音频来源"));
            }
            sourceIds.push(id.to_owned());
        }
        if matches!(op, "mashup" | "inspire" | "generate") {
            let refs: Vec<Value> = sourceIds
                .into_iter()
                .map(|id| json!({ "source_id": id }))
                .collect();
            body.insert("direct_sources".into(), Value::Array(refs));
        } else {
            body.insert("direct_source".into(), json!({ "source_id": sourceIds[0] }));
        }
    }
    let (submitted, immediateRaw) = match transport
        .json("/music/v1/tasks", false, Some(Value::Object(body)), Some(requestId))
        .await
    {
        Ok(raw) => match parseMusicStatus(&raw, None) {
            Ok((tid, done)) => (tid, if done && raw.get("result").is_some_and(Value::is_object) { Some(raw) } else { None }),
            Err(err) if err.upstreamTerminal => return Err(err),
            Err(_) => {
                let mut f = MediaFailure::badGateway("音乐任务提交未返回有效的 task_id");
                f.submissionOutcome = Some("unknown");
                return Err(f);
            }
        },
        Err(err) => {
            if err.submissionOutcome.is_some() || err.upstreamRejected {
                return Err(err);
            }
            let mut f = MediaFailure::unavailable("音乐提交结果未确认");
            f.submissionOutcome = Some("unknown");
            return Err(f);
        }
    };
    transport.report(&submitted).await?;
    if let Some(raw) = immediateRaw {
        return unifiedMusicResult(transport, &submitted, &raw).await;
    }
    recoverCompatMusic(transport, model, MusicRecoverId::TaskId(&submitted), endpointStyle).await
}

async fn executeOfficialMusic(
    transport: &CompatTransport,
    model: &Value,
    vendor: &str,
    input: &Value,
    requestId: Option<&str>,
) -> Result<MusicOutcome, MediaFailure> {
    let modelId = model["modelId"].as_str().unwrap_or_default();
    let (path, body) = match vendor {
        "suno" => {
            let p = if input["op"].as_str() == Some("lyrics") {
                "/suno/submit/lyrics"
            } else {
                "/suno/submit/music"
            };
            let mut b = Map::new();
            b.insert("model".into(), json!(modelId));
            b.insert(
                "prompt".into(),
                json!(
                    input["prompt"]
                        .as_str()
                        .or_else(|| input["lyrics"].as_str())
                        .unwrap_or_default()
                ),
            );
            if let Some(v) = input.get("title") {
                b.insert("title".into(), v.clone());
            }
            if let Some(v) = input.get("style") {
                b.insert("tags".into(), v.clone());
            }
            if let Some(m) = input["mode"].as_str() {
                b.insert("custom_mode".into(), json!(m == "custom"));
            }
            if let Some(v) = input.get("instrumental") {
                b.insert("instrumental".into(), v.clone());
            }
            (p.to_owned(), Value::Object(b))
        }
        "minimaxMusic" => (
            "/v1/music_generation".to_owned(),
            json!({
                "model": modelId,
                "prompt": input["prompt"].as_str().or_else(|| input["style"].as_str()).unwrap_or_default(),
                "lyrics": input["lyrics"].as_str().unwrap_or_default(),
                "audio_setting": { "sample_rate": 44100, "bitrate": 128000, "format": "mp3" },
                "output_format": "url",
            }),
        ),
        _ => {
            let mut inst = Map::new();
            inst.insert(
                "prompt".into(),
                json!(
                    input["prompt"]
                        .as_str()
                        .or_else(|| input["style"].as_str())
                        .unwrap_or_default()
                ),
            );
            if let Some(neg) = input["negativeTags"].as_str().filter(|s| !s.is_empty()) {
                inst.insert("negative_prompt".into(), json!(neg));
            }
            (
                format!("/v1beta/models/{}:predict", percentEncodeSegment(modelId)),
                json!({ "instances": [Value::Object(inst)], "parameters": { "sample_count": 1 } }),
            )
        }
    };
    let raw = transport.json(&path, false, Some(body), requestId).await?;
    if vendor != "suno"
        && let Some(assets) = officialMusicAssets(
            vendor,
            &raw,
            requestId.unwrap_or(modelId),
            transport.outputSizeLimit,
        )?
    {
        return Ok(MusicOutcome::Media { assets });
    }
    let tid = match vendor {
        "suno" => raw["data"].as_str(),
        "minimaxMusic" => raw["task_id"].as_str().or_else(|| raw["data"]["task_id"].as_str()),
        _ => raw["name"].as_str(),
    };
    let Some(taskId) = tid.filter(|s| validTaskId(s)) else {
        return Err(MediaFailure::badGateway("音乐任务提交未返回有效的任务标识"));
    };
    transport.report(taskId).await?;
    recoverOfficialMusic(transport, vendor, taskId).await
}

pub async fn recoverCompatAudio(
    transport: &CompatTransport,
    model: &Value,
    taskId: &str,
    endpointStyle: Option<&str>,
) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    let vendor = resolveModelVendor(
        model["modelId"].as_str().unwrap_or_default(),
        "audio",
        model["protocol"].as_str(),
        model["vendor"].as_str(),
    );
    let isSeed = vendor == "seedAudio";
    if !validTaskId(taskId) {
        return Err(MediaFailure::bad(if isSeed {
            "上游语音任务标识无效"
        } else {
            "上游音乐任务标识无效"
        }));
    }
    if isSeed {
        let deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
        let mut transient = 0u32;
        loop {
            if transport.cancel.is_cancelled() {
                return Err(MediaFailure::new(499, "任务已取消"));
            }
            match transport
                .json("/v1/tts/getAudioStatus", true, Some(json!({ "taskICode": taskId })), None)
                .await
            {
                Ok(raw) => {
                    let Some(status) = raw["status"].as_str().or_else(|| raw["data"]["status"].as_str()) else {
                        return Err(MediaFailure::badGateway("语音任务返回了异常状态"));
                    };
                    let lower = status.to_ascii_lowercase();
                    if matches!(lower.as_str(), "success" | "completed" | "succeeded") {
                        let assetVal = raw["data"]["data"]
                            .as_str()
                            .or_else(|| raw["data"]["audio_url"].as_str())
                            .or_else(|| raw["data"]["url"].as_str())
                            .or_else(|| raw["audio_url"].as_str())
                            .or_else(|| raw["url"].as_str())
                            .map(|s| Value::String(s.to_owned()))
                            .unwrap_or(Value::Null);
                        return Ok(vec![seedAudioAsset(&assetVal, transport.outputSizeLimit)?]);
                    }
                    if matches!(lower.as_str(), "failed" | "failure" | "error" | "rejected" | "cancelled" | "canceled") {
                        return Err(MediaFailure::bad("上游语音生成未成功").terminal());
                    }
                    if !matches!(
                        lower.as_str(),
                        "queued" | "pending" | "processing" | "in_progress" | "running" | "submitted" | "not_start" | "queueing"
                    ) {
                        return Err(MediaFailure::badGateway("语音任务返回了异常状态"));
                    }
                    transient = 0;
                }
                Err(err) => {
                    transient += 1;
                    if !transport.isTransientPollError(&err)
                        || transient >= 5
                        || Instant::now() >= deadline
                    {
                        return Err(err);
                    }
                }
            }
            if Instant::now() >= deadline {
                return Err(MediaFailure::unavailable("语音任务等待结果超时"));
            }
            transport.waitPoll().await?;
        }
    }
    if endpointStyle == Some("official") && matches!(vendor, "suno" | "minimaxMusic" | "lyria") {
        let out = recoverOfficialMusic(transport, vendor, taskId).await?;
        return match out {
            MusicOutcome::Media { assets } => {
                Ok(assets.into_iter().filter(|a| a.mediaType() == "audio").collect())
            }
            MusicOutcome::Text { .. } => Err(MediaFailure::badGateway("音乐任务未返回音频")),
        };
    }
    let path = format!("/music/v1/tasks/{}", percentEncodeSegment(taskId));
    let deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
    let mut transient = 0u32;
    loop {
        if transport.cancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        match transport.json(&path, true, None, None).await {
            Ok(raw) => {
                let (_, complete) = parseMusicStatus(&raw, Some(taskId))?;
                if complete {
                    return unifiedAudioArtifacts(transport, taskId).await;
                }
                transient = 0;
            }
            Err(err) => {
                transient += 1;
                if !transport.isTransientPollError(&err) || transient >= 5 || Instant::now() >= deadline {
                    return Err(err);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(MediaFailure::unavailable("音乐任务等待结果超时"));
        }
        transport.waitPoll().await?;
    }
}

pub async fn executeCompatAudio(
    transport: &CompatTransport,
    model: &Value,
    req: &Map<String, Value>,
    images: &[(String, String)],
    audios: &[(String, String)],
    endpointStyle: Option<&str>,
) -> Result<Vec<RawMediaAsset>, MediaFailure> {
    assertCompatAudioRequest(model, req)?;
    let text = req["prompt"].as_str().unwrap_or_default().trim();
    let modelId = req["modelId"].as_str().unwrap_or_default();
    let proto = model["protocol"].as_str().unwrap_or_default();
    let vendor = resolveModelVendor(modelId, "audio", Some(proto), model["vendor"].as_str());
    if vendor == "seedAudio" {
        let fmt = match req.get("format").and_then(Value::as_str) {
            Some("opus") => "ogg_opus",
            Some(f) => f,
            None => "mp3",
        };
        let imgUrl = images
            .first()
            .map(|(b64, mime)| format!("data:{mime};base64,{b64}"));
        let audUrl = audios
            .first()
            .map(|(b64, mime)| format!("data:{mime};base64,{b64}"));
        let mut refs = Vec::new();
        if let Some(ref a) = audUrl {
            refs.push(json!({ "audio_url": a }));
        }
        if let Some(ref i) = imgUrl {
            refs.push(json!({ "image_url": i }));
        }
        let speed = req.get("speed").and_then(Value::as_f64).unwrap_or(1.0);
        let volume = req.get("volume").and_then(Value::as_f64).unwrap_or(0.0);
        let pitch = req.get("pitch").and_then(Value::as_f64).unwrap_or(0.0);
        let mut body = Map::new();
        body.insert("model".into(), json!(modelId));
        body.insert("text".into(), json!(text));
        body.insert("format".into(), json!(fmt));
        if !refs.is_empty() {
            body.insert("references".into(), Value::Array(refs));
        }
        if let Some(ref i) = imgUrl {
            body.insert("image_url".into(), json!(i));
        }
        if let Some(ref a) = audUrl {
            body.insert("audio_url".into(), json!(a));
        }
        if let Some(v) = req.get("voice") {
            body.insert("voice".into(), v.clone());
        }
        if let Some(d) = req.get("duration") {
            body.insert("duration".into(), d.clone());
        }
        body.insert(
            "sampleRate".into(),
            json!(req.get("sampleRate").and_then(Value::as_i64).unwrap_or(24000)),
        );
        body.insert("speechRate".into(), json!(((speed - 1.0) * 100.0).round() as i64));
        body.insert(
            "loudnessRate".into(),
            json!(((10.0_f64.powf(volume / 20.0) - 1.0) * 100.0).round() as i64),
        );
        body.insert("pitchRate".into(), json!(pitch));
        let encoded = serde_json::to_vec(&Value::Object(body))
            .map_err(|_| MediaFailure::bad("语音请求序列化失败"))?;
        let reply = transport
            .send(
                "/v1/tts/create",
                false,
                Some(("application/json".into(), encoded)),
                None,
                None,
            )
            .await?;
        let mime = reply
            .contentType
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if mime.starts_with("audio/") {
            if reply.body.is_empty() {
                return Err(MediaFailure::badGateway("语音接口返回了空音频"));
            }
            if reply.body.len() > maxMediaSize {
                return Err(MediaFailure::new(413, "语音结果超过大小限制"));
            }
            return Ok(vec![RawMediaAsset::Binary {
                mediaType: "audio".into(),
                data: reply.body,
                mimeType: mime,
                artifactId: None,
                music: None,
            }]);
        }
        let parsed: Value = serde_json::from_slice(&reply.body)
            .map_err(|_| MediaFailure::badGateway("站点媒体服务响应不是有效 JSON"))?;
        let direct = parsed["audio_url"]
            .as_str()
            .or_else(|| parsed["url"].as_str())
            .or_else(|| parsed["data"]["audio_url"].as_str())
            .or_else(|| parsed["data"]["url"].as_str())
            .or_else(|| parsed["data"]["data"].as_str())
            .or_else(|| parsed["data"].as_str());
        if let Some(d) = direct
            && (d.starts_with("https://")
                || d.starts_with("http://")
                || d.to_ascii_lowercase().starts_with("data:audio/"))
        {
            return Ok(vec![seedAudioAsset(
                &Value::String(d.to_owned()),
                transport.outputSizeLimit,
            )?]);
        }
        let tid = parsed["taskICode"]
            .as_str()
            .or_else(|| parsed["task_id"].as_str())
            .or_else(|| parsed["id"].as_str())
            .or_else(|| parsed["data"]["taskICode"].as_str())
            .or_else(|| parsed["data"].as_str());
        let Some(taskId) = tid.filter(|s| validTaskId(s)) else {
            return Err(MediaFailure::badGateway("语音任务提交未返回有效的任务标识"));
        };
        transport.report(taskId).await?;
        return recoverCompatAudio(transport, model, taskId, endpointStyle).await;
    }

    if proto == "newApiMusicAsync" {
        if endpointStyle == Some("official") && matches!(vendor, "suno" | "minimaxMusic" | "lyria") {
            let out =
                executeOfficialMusic(transport, model, vendor, &json!({ "prompt": text }), None)
                    .await?;
            return match out {
                MusicOutcome::Media { assets } => {
                    Ok(assets.into_iter().filter(|a| a.mediaType() == "audio").collect())
                }
                MusicOutcome::Text { .. } => Err(MediaFailure::badGateway("音乐任务未返回音频")),
            };
        }
        let raw = transport
            .json(
                "/music/v1/tasks",
                false,
                Some(json!({ "model": modelId, "prompt": text })),
                None,
            )
            .await?;
        let (taskId, complete) = parseMusicStatus(&raw, None)?;
        transport.report(&taskId).await?;
        if complete {
            return unifiedAudioArtifacts(transport, &taskId).await;
        }
        return recoverCompatAudio(transport, model, &taskId, endpointStyle).await;
    }

    let fmt = req.get("format").and_then(Value::as_str).unwrap_or("mp3");
    let mime = audioFormatMime(fmt).ok_or_else(|| MediaFailure::bad("语音格式无效"))?;
    let mut body = Map::new();
    body.insert("model".into(), json!(modelId));
    body.insert("input".into(), json!(text));
    body.insert("response_format".into(), json!(fmt));
    if let Some(v) = req.get("voice") {
        body.insert("voice".into(), v.clone());
    }
    if let Some(s) = req.get("speed") {
        body.insert("speed".into(), s.clone());
    }
    if let Some(d) = req.get("duration") {
        body.insert("duration".into(), d.clone());
    }
    let encoded = serde_json::to_vec(&Value::Object(body))
        .map_err(|_| MediaFailure::bad("语音请求序列化失败"))?;
    let reply = transport
        .send(
            "/v1/audio/speech",
            false,
            Some(("application/json".into(), encoded)),
            None,
            None,
        )
        .await?;
    let respMime = reply
        .contentType
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !respMime.starts_with("audio/") {
        return Err(MediaFailure::badGateway("语音接口未返回明确的音频内容"));
    }
    if reply.body.is_empty() {
        return Err(MediaFailure::badGateway("语音接口返回了空音频"));
    }
    if reply.body.len() > maxMediaSize {
        return Err(MediaFailure::new(413, "语音结果超过大小限制"));
    }
    Ok(vec![RawMediaAsset::Binary {
        mediaType: "audio".into(),
        data: reply.body,
        mimeType: mime.to_owned(),
        artifactId: None,
        music: None,
    }])
}
