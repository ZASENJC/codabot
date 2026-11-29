//! 视频模型渠道适配器与预设能力表，对照 `packages/providers/src/compat/videoChannels/`
//! 与 `packages/providers/src/compat/endpoints.ts` 的 `compatVideoPresets`。
//!
//! 原则：按精确模型 ID 逐个登记，不按前缀猜；旧 ID 只增不删。
//! 已完整移植全部 3 个已登记渠道适配器：`flow2api`（6）、`video-botcf01`（9）、`video-03`（12），共 27 个模型。
#![allow(non_snake_case, non_upper_case_globals)]
use regex::Regex;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

#[derive(Clone, Debug)]
pub struct VideoChannelModel {
    pub label: &'static str,
    pub vendor: Option<&'static str>,
    pub modes: Value,
    pub durationResolutionMap: Value,
    pub audio: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub struct VideoMediaInput {
    pub kind: VideoInputKind,
    pub mimeType: String,
    pub dataOrUrl: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoInputKind {
    Url,
    Base64,
}

impl VideoMediaInput {
    pub fn toDataOrUrl(&self, expectedType: &str) -> Result<String, String> {
        match self.kind {
            VideoInputKind::Url => {
                let parsed = url::Url::parse(&self.dataOrUrl)
                    .map_err(|_| "参考素材地址无效".to_owned())?;
                if !matches!(parsed.scheme(), "http" | "https")
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                {
                    return Err("参考素材地址无效".to_owned());
                }
                Ok(parsed.to_string())
            }
            VideoInputKind::Base64 => {
                if !self.mimeType.starts_with(&format!("{expectedType}/")) {
                    return Err("参考素材类型无效".to_owned());
                }
                if expectedType == "image" && self.dataOrUrl.starts_with("data:") {
                    Ok(self.dataOrUrl.clone())
                } else {
                    Ok(format!("data:{};base64,{}", self.mimeType, self.dataOrUrl))
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct CompatVideoRequest {
    pub model: String,
    pub prompt: String,
    pub firstFrame: Option<VideoMediaInput>,
    pub lastFrame: Option<VideoMediaInput>,
    pub images: Vec<VideoMediaInput>,
    pub videos: Vec<VideoMediaInput>,
    pub audios: Vec<VideoMediaInput>,
    pub ratio: Option<String>,
    pub resolution: Option<String>,
    pub duration: Option<f64>,
    pub generateAudio: Option<bool>,
    pub watermark: Option<bool>,
    pub mode: Option<Value>,
}

pub fn videoContentItems(req: &CompatVideoRequest) -> Result<Vec<Value>, String> {
    let mut items = Vec::new();
    if let Some(first) = &req.firstFrame {
        items.push(json!({
            "type": "image_url",
            "image_url": { "url": first.toDataOrUrl("image")? },
            "role": "first_frame",
        }));
    }
    if let Some(last) = &req.lastFrame {
        items.push(json!({
            "type": "image_url",
            "image_url": { "url": last.toDataOrUrl("image")? },
            "role": "last_frame",
        }));
    }
    for img in &req.images {
        items.push(json!({
            "type": "image_url",
            "image_url": { "url": img.toDataOrUrl("image")? },
            "role": "reference_image",
        }));
    }
    for vid in &req.videos {
        items.push(json!({
            "type": "video_url",
            "video_url": { "url": vid.toDataOrUrl("video")? },
            "role": "reference_video",
        }));
    }
    for aud in &req.audios {
        items.push(json!({
            "type": "audio_url",
            "audio_url": { "url": aud.toDataOrUrl("audio")? },
            "role": "reference_audio",
        }));
    }
    Ok(items)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterKind {
    Flow2Api,
    Botcf,
    Video03,
}

#[derive(Clone, Debug)]
pub struct VideoChannelAdapter {
    pub id: &'static str,
    pub kind: AdapterKind,
    pub modelId: &'static str,
    pub spec: VideoChannelModel,
}

fn secondsList(min: u32, max: u32) -> Vec<u32> {
    (min..=max).collect()
}

fn frameModes() -> Value {
    json!([
        "text",
        "singleImage",
        "startFrameOptional",
        "startEndRequired",
        "endFrameOptional"
    ])
}

fn botcfSeedance(label: &'static str, resolution: &[&str], max: u32) -> VideoChannelModel {
    VideoChannelModel {
        label,
        vendor: Some("seedance"),
        modes: json!([
            "text",
            "singleImage",
            "startFrameOptional",
            "startEndRequired",
            "endFrameOptional",
            ["imageReference:9", "videoReference:3", "audioReference:3"]
        ]),
        durationResolutionMap: json!([{ "duration": secondsList(1, max), "resolution": resolution }]),
        audio: Some("optional"),
    }
}

struct Video03Spec {
    id: &'static str,
    label: &'static str,
    vendor: Option<&'static str>,
    resolution: &'static [&'static str],
    min: u32,
    max: u32,
    images: usize,
    requireImage: bool,
    audio: bool,
    ratios: Option<&'static [&'static str]>,
    maxPromptLength: Option<usize>,
}

const allVideo03Ratios: &[&str] = &["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "21:9"];
const standardVideo03Ratios: &[&str] = &["16:9", "9:16", "1:1", "4:3", "3:4", "21:9"];
const botcfRatios: &[&str] = &["16:9", "9:16", "1:1", "4:3", "3:4", "21:9", "adaptive"];

const video03Specs: &[Video03Spec] = &[
    Video03Spec {
        id: "seedance-cn-2.0-03-aitreez",
        label: "Seedance 2.0 国内 03",
        vendor: Some("seedance"),
        resolution: &["480p", "720p"],
        min: 4,
        max: 15,
        images: 9,
        requireImage: true,
        audio: false,
        ratios: Some(standardVideo03Ratios),
        maxPromptLength: Some(8000),
    },
    Video03Spec {
        id: "seedance-cn-2.0-fast-03-aitreez",
        label: "Seedance 2.0 Fast 国内 03",
        vendor: Some("seedance"),
        resolution: &["480p", "720p"],
        min: 4,
        max: 15,
        images: 9,
        requireImage: true,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "seedance-cn-2.0-fast-gw-03-aitreez",
        label: "Seedance 2.0 Fast GW 国内 03",
        vendor: Some("seedance"),
        resolution: &["480p", "720p"],
        min: 4,
        max: 15,
        images: 9,
        requireImage: true,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "seedance-cn-2.0-gw-03-aitreez",
        label: "Seedance 2.0 GW 国内 03",
        vendor: Some("seedance"),
        resolution: &["480p", "720p"],
        min: 4,
        max: 15,
        images: 9,
        requireImage: false,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "seedance-cn-2.0-mini-03-aitreez",
        label: "Seedance 2.0 Mini 国内 03",
        vendor: Some("seedance"),
        resolution: &["720p"],
        min: 5,
        max: 15,
        images: 9,
        requireImage: false,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "seedance-cn-2.5-03-aitreez",
        label: "Seedance 2.5 国内 03",
        vendor: Some("seedance"),
        resolution: &["480p", "720p", "1080p"],
        min: 4,
        max: 30,
        images: 30,
        requireImage: false,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "seedance-cn-2.5-gw-03-aitreez",
        label: "Seedance 2.5 GW 国内 03",
        vendor: Some("seedance"),
        resolution: &["480p", "720p"],
        min: 4,
        max: 30,
        images: 30,
        requireImage: false,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "seedance-cn-2.5-pro-03-aitreez",
        label: "Seedance 2.5 Pro 国内 03",
        vendor: Some("seedance"),
        resolution: &["720p"],
        min: 10,
        max: 30,
        images: 30,
        requireImage: false,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "minimax-h3-768p-03-aitreez",
        label: "MiniMax H3 768P 03",
        vendor: Some("hailuo"),
        resolution: &["768P"],
        min: 4,
        max: 15,
        images: 9,
        requireImage: false,
        audio: true,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "minimax-h3-2k-03-aitreez",
        label: "MiniMax H3 2K 03",
        vendor: Some("hailuo"),
        resolution: &["2K"],
        min: 4,
        max: 15,
        images: 9,
        requireImage: false,
        audio: true,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "minimax-h3-req-03-aitreez",
        label: "MiniMax H3 按次 03",
        vendor: Some("hailuo"),
        resolution: &["720p", "1080p"],
        min: 4,
        max: 15,
        images: 9,
        requireImage: false,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
    Video03Spec {
        id: "wan-3.0-pro-03-aitreez",
        label: "Wan 3.0 Pro 03",
        vendor: None,
        resolution: &["720p", "1080p"],
        min: 4,
        max: 30,
        images: 9,
        requireImage: false,
        audio: false,
        ratios: None,
        maxPromptLength: None,
    },
];

fn veoSpec(label: &'static str) -> VideoChannelModel {
    VideoChannelModel {
        label,
        vendor: None,
        modes: json!(["text", "singleImage", "startEndRequired"]),
        durationResolutionMap: json!([
            { "duration": [4, 6, 8], "resolution": [], "modes": ["text"] },
            { "duration": [4, 6], "resolution": [], "modes": ["singleImage", "startEndRequired"] }
        ]),
        audio: None,
    }
}

fn referenceVeoSpec(label: &'static str) -> VideoChannelModel {
    VideoChannelModel {
        label,
        vendor: None,
        modes: json!([["imageReference:3"]]),
        durationResolutionMap: json!([{ "duration": [8], "resolution": [] }]),
        audio: None,
    }
}

/// 按精确模型 ID 查找已登记视频渠道适配器；未登记模型返回 `None`（走通用 `/v1/videos` 路径）。
pub fn findVideoChannelAdapter(modelId: &str) -> Option<VideoChannelAdapter> {
    let id = modelId.trim();
    match id {
        "veo-3.1-lite-aitreez" => Some(VideoChannelAdapter {
            id: "flow2api",
            kind: AdapterKind::Flow2Api,
            modelId: "veo-3.1-lite-aitreez",
            spec: veoSpec("Veo 3.1 Lite"),
        }),
        "veo-3.1-fast-aitreez" => Some(VideoChannelAdapter {
            id: "flow2api",
            kind: AdapterKind::Flow2Api,
            modelId: "veo-3.1-fast-aitreez",
            spec: veoSpec("Veo 3.1 Fast"),
        }),
        "veo-3.1-quality-aitreez" => Some(VideoChannelAdapter {
            id: "flow2api",
            kind: AdapterKind::Flow2Api,
            modelId: "veo-3.1-quality-aitreez",
            spec: veoSpec("Veo 3.1 Quality"),
        }),
        "veo-3.1-lite-r2v-aitreez" => Some(VideoChannelAdapter {
            id: "flow2api",
            kind: AdapterKind::Flow2Api,
            modelId: "veo-3.1-lite-r2v-aitreez",
            spec: referenceVeoSpec("Veo 3.1 Lite 参考生视频"),
        }),
        "veo-3.1-fast-r2v-aitreez" => Some(VideoChannelAdapter {
            id: "flow2api",
            kind: AdapterKind::Flow2Api,
            modelId: "veo-3.1-fast-r2v-aitreez",
            spec: referenceVeoSpec("Veo 3.1 Fast 参考生视频"),
        }),
        "omni-1.1-flash-aitreez" => Some(VideoChannelAdapter {
            id: "flow2api",
            kind: AdapterKind::Flow2Api,
            modelId: "omni-1.1-flash-aitreez",
            spec: VideoChannelModel {
                label: "Omni 1.1 Flash",
                vendor: None,
                modes: json!(["text", ["imageReference:3"]]),
                durationResolutionMap: json!([{ "duration": [4, 6, 8, 10], "resolution": [] }]),
                audio: None,
            },
        }),
        "seedance-cn-2.0-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "seedance-cn-2.0-aitreez",
            spec: botcfSeedance("Seedance 2.0 国内", &["480p", "720p", "1080p", "4k"], 15),
        }),
        "seedance-cn-2.0-fast-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "seedance-cn-2.0-fast-aitreez",
            spec: botcfSeedance("Seedance 2.0 Fast 国内", &["480p", "720p"], 15),
        }),
        "seedance-cn-2.0-mini-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "seedance-cn-2.0-mini-aitreez",
            spec: botcfSeedance("Seedance 2.0 Mini 国内", &["480p", "720p"], 15),
        }),
        "seedance-cn-2.5-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "seedance-cn-2.5-aitreez",
            spec: botcfSeedance("Seedance 2.5 国内", &["480p", "720p", "1080p"], 30),
        }),
        "seedance-intl-2.0-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "seedance-intl-2.0-aitreez",
            spec: botcfSeedance("Seedance 2.0 国际", &["480p", "720p", "1080p", "4k"], 15),
        }),
        "seedance-intl-2.0-fast-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "seedance-intl-2.0-fast-aitreez",
            spec: botcfSeedance("Seedance 2.0 Fast 国际", &["480p", "720p"], 15),
        }),
        "seedance-intl-2.0-mini-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "seedance-intl-2.0-mini-aitreez",
            spec: botcfSeedance("Seedance 2.0 Mini 国际", &["480p", "720p"], 15),
        }),
        "seedance-intl-2.5-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "seedance-intl-2.5-aitreez",
            spec: botcfSeedance("Seedance 2.5 国际", &["480p", "720p", "1080p"], 30),
        }),
        "minimax-h3-768p-aitreez" => Some(VideoChannelAdapter {
            id: "video-botcf01",
            kind: AdapterKind::Botcf,
            modelId: "minimax-h3-768p-aitreez",
            spec: VideoChannelModel {
                label: "MiniMax H3 768P",
                vendor: Some("hailuo"),
                modes: frameModes(),
                durationResolutionMap: json!([{ "duration": secondsList(1, 15), "resolution": ["768P"] }]),
                audio: None,
            },
        }),
        _ => video03Specs.iter().find(|s| s.id == id).map(|s| {
            let mut modes = Vec::new();
            if !s.requireImage {
                modes.push(json!("text"));
            }
            modes.push(json!([format!("imageReference:{}", s.images)]));
            VideoChannelAdapter {
                id: "video-03",
                kind: AdapterKind::Video03,
                modelId: s.id,
                spec: VideoChannelModel {
                    label: s.label,
                    vendor: s.vendor,
                    modes: Value::Array(modes),
                    durationResolutionMap: json!([{
                        "duration": secondsList(s.min, s.max),
                        "resolution": s.resolution,
                    }]),
                    audio: s.audio.then_some("optional"),
                },
            }
        }),
    }
}

/// 兼容层 5 个预设视频模型（对照 `packages/providers/src/compat/endpoints.ts` 的 `compatVideoPresets`）。
pub fn compatVideoPreset(modelId: &str) -> Option<VideoChannelModel> {
    match modelId.trim() {
        "MiniMax-H3-768P" => Some(VideoChannelModel {
            label: "MiniMax-H3-768P",
            vendor: Some("hailuo"),
            modes: frameModes(),
            durationResolutionMap: json!([{ "duration": [5, 10], "resolution": ["768p"] }]),
            audio: None,
        }),
        "MiniMax-H3-2K" => Some(VideoChannelModel {
            label: "MiniMax-H3-2K",
            vendor: Some("hailuo"),
            modes: frameModes(),
            durationResolutionMap: json!([{ "duration": [5, 10], "resolution": ["2K"] }]),
            audio: None,
        }),
        "MiniMax-H3" => Some(VideoChannelModel {
            label: "MiniMax-H3",
            vendor: Some("hailuo"),
            modes: frameModes(),
            durationResolutionMap: json!([{ "duration": [5, 10], "resolution": ["768p", "2K"] }]),
            audio: None,
        }),
        "seedance-2-0-pro-fast" => Some(VideoChannelModel {
            label: "Seedance 2.0 Pro Fast",
            vendor: Some("seedance"),
            modes: json!([
                "text",
                "singleImage",
                "startFrameOptional",
                "startEndRequired",
                "endFrameOptional",
                ["imageReference:9", "videoReference:3", "audioReference:3"]
            ]),
            durationResolutionMap: json!([{ "duration": [5, 10], "resolution": ["1080p"] }]),
            audio: Some("optional"),
        }),
        "minimax-hailuo-video" => Some(VideoChannelModel {
            label: "海螺 Hailuo 视频",
            vendor: Some("hailuo"),
            modes: frameModes(),
            durationResolutionMap: json!([{ "duration": [6, 10], "resolution": ["768p", "1080p"] }]),
            audio: Some("true"),
        }),
        _ => None,
    }
}

static groupSuffixPattern: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.+)@[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
        .expect("static regex")
});

pub fn resolveAdapterModelId(modelId: &str, upstreamModelId: Option<&str>) -> String {
    if let Some(upstream) = upstreamModelId.map(str::trim).filter(|s| !s.is_empty()) {
        return upstream.to_owned();
    }
    let id = modelId.trim();
    if findVideoChannelAdapter(id).is_some() {
        return id.to_owned();
    }
    groupSuffixPattern
        .captures(id)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_owned())
        .unwrap_or_else(|| id.to_owned())
}

static flowImagePattern: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(https://|data:image/(png|jpeg|webp);base64,)").expect("static regex")
});
static refImageTag: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:@Image|参考图)\s*(\d+)").expect("static regex"));
static refVideoTag: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:@Video|参考视频)\s*(\d+)").expect("static regex"));
static refAudioTag: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:@Audio|参考音频)\s*(\d+)").expect("static regex"));

fn isIntDuration(duration: f64) -> Option<u32> {
    if duration.is_finite() && duration.fract() == 0.0 && (1.0..=3600.0).contains(&duration) {
        Some(duration as u32)
    } else {
        None
    }
}

impl VideoChannelAdapter {
    pub fn assertRequest(
        &self,
        req: &CompatVideoRequest,
        declaredResolution: bool,
    ) -> Result<(), String> {
        match self.kind {
            AdapterKind::Flow2Api => {
                let duration = req.duration.ok_or("请选择视频时长")?;
                if req.resolution.is_some() {
                    return Err("Flow 视频由比例决定画面尺寸，不接受分辨率参数".into());
                }
                if req.generateAudio.is_some()
                    || req.watermark.is_some()
                    || !req.videos.is_empty()
                    || !req.audios.is_empty()
                {
                    return Err("Flow 视频只接受提示词、时长、比例与参考图片".into());
                }
                if let Some(ratio) = req.ratio.as_deref()
                    && !matches!(ratio, "16:9" | "9:16")
                {
                    return Err("Flow 视频比例仅支持 16:9 或 9:16".into());
                }
                if req.prompt.trim().encode_utf16().count() > 16000 {
                    return Err("视频提示词不能超过 16000 个字符".into());
                }
                let isRefModel = matches!(
                    self.modelId,
                    "veo-3.1-lite-r2v-aitreez" | "veo-3.1-fast-r2v-aitreez"
                );
                let isOmni = self.modelId == "omni-1.1-flash-aitreez";
                if (isRefModel || isOmni) && (req.firstFrame.is_some() || req.lastFrame.is_some()) {
                    return Err("该模型不区分首尾帧，请改用参考图".into());
                }
                let images = usize::from(req.firstFrame.is_some())
                    + usize::from(req.lastFrame.is_some())
                    + req.images.len();
                let sec = isIntDuration(duration).unwrap_or(0);
                let allowed = if isRefModel {
                    (1..=3).contains(&images) && sec == 8
                } else if isOmni {
                    images <= 3 && matches!(sec, 4 | 6 | 8 | 10)
                } else if images == 0 {
                    matches!(sec, 4 | 6 | 8)
                } else {
                    images <= 2 && matches!(sec, 4 | 6)
                };
                if !allowed {
                    return Err("Flow 视频要求：文生 4/6/8 秒；图生 1-2 张图 4/6 秒；参考生视频 1-3 张图 8 秒；Omni 至多 3 张图 4/6/8/10 秒".into());
                }
                Ok(())
            }
            AdapterKind::Botcf => {
                let duration = req.duration.ok_or("请选择视频时长与分辨率")?;
                let resolution = req
                    .resolution
                    .as_deref()
                    .ok_or("请选择视频时长与分辨率")?;
                let sec = isIntDuration(duration);
                let entries = self
                    .spec
                    .durationResolutionMap
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let ok = entries.iter().any(|entry| {
                    let durMatch = sec.is_some_and(|s| {
                        entry["duration"]
                            .as_array()
                            .is_some_and(|arr| arr.iter().any(|v| v.as_u64() == Some(u64::from(s))))
                    });
                    let resMatch = declaredResolution
                        || entry["resolution"]
                            .as_array()
                            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(resolution)));
                    durMatch && resMatch
                });
                if !ok {
                    return Err("所选视频时长与分辨率不受该模型支持".into());
                }
                let hasFrames = req.firstFrame.is_some() || req.lastFrame.is_some();
                let hasRefs =
                    !req.images.is_empty() || !req.videos.is_empty() || !req.audios.is_empty();
                if hasFrames && hasRefs {
                    return Err("BotCF 视频参考素材数量或模式冲突".into());
                }
                if let Some(ratio) = req.ratio.as_deref() {
                    if !botcfRatios.contains(&ratio) {
                        return Err(format!("视频比例仅支持 {}", botcfRatios.join("、")));
                    }
                    if ratio == "adaptive" && !hasFrames && !hasRefs {
                        return Err("自适应比例需要参考素材".into());
                    }
                }
                if req.watermark.is_some() {
                    return Err("Coda 暂未开放该渠道的水印参数".into());
                }
                Ok(())
            }
            AdapterKind::Video03 => {
                let spec = video03Specs
                    .iter()
                    .find(|s| s.id == self.modelId)
                    .ok_or("所选视频模型不受支持")?;
                let duration = req.duration.ok_or("请选择视频时长与分辨率")?;
                let resolution = req
                    .resolution
                    .as_deref()
                    .ok_or("请选择视频时长与分辨率")?;
                let sec = isIntDuration(duration);
                if sec.is_none_or(|s| s < spec.min || s > spec.max)
                    || (!declaredResolution && !spec.resolution.contains(&resolution))
                {
                    return Err(format!(
                        "该模型支持 {}-{} 秒，分辨率 {}",
                        spec.min,
                        spec.max,
                        spec.resolution.join("、")
                    ));
                }
                if req.firstFrame.is_some() || req.lastFrame.is_some() {
                    return Err("该渠道不区分首尾帧，请改用参考图".into());
                }
                if !req.videos.is_empty() || !req.audios.is_empty() {
                    return Err("该渠道暂只接受参考图，不接受参考视频或音频".into());
                }
                let images = req.images.len();
                if images > spec.images {
                    return Err(format!("该模型最多 {} 张参考图", spec.images));
                }
                if spec.requireImage && images == 0 {
                    return Err("该模型需要至少一张参考图".into());
                }
                let allowedRatios = spec.ratios.unwrap_or(allVideo03Ratios);
                if let Some(ratio) = req.ratio.as_deref()
                    && !allowedRatios.contains(&ratio)
                {
                    return Err(format!("视频比例仅支持 {}", allowedRatios.join("、")));
                }
                if let Some(maxLen) = spec.maxPromptLength
                    && req.prompt.trim().chars().count() > maxLen
                {
                    return Err(format!("视频提示词不能超过 {maxLen} 个字符"));
                }
                if req.generateAudio.is_some() && !spec.audio {
                    return Err("该模型不支持音频选项".into());
                }
                if req.watermark.is_some() {
                    return Err("Coda 暂未开放该渠道的水印参数".into());
                }
                for (pattern, count) in [(&*refImageTag, images), (&*refVideoTag, 0), (&*refAudioTag, 0)] {
                    for cap in pattern.captures_iter(&req.prompt) {
                        if let Some(num) = cap.get(1).and_then(|m| m.as_str().parse::<usize>().ok())
                            && num > count
                        {
                            return Err("提示词引用的参考素材序号超出已提供的数量".into());
                        }
                    }
                }
                Ok(())
            }
        }
    }

    pub fn buildPayload(&self, req: &CompatVideoRequest) -> Result<Value, String> {
        let mut out = Map::new();
        out.insert("model".into(), json!(req.model));
        out.insert("prompt".into(), json!(req.prompt.trim()));
        match self.kind {
            AdapterKind::Flow2Api => {
                let mut images = Vec::new();
                for item in req
                    .firstFrame
                    .iter()
                    .chain(req.lastFrame.iter())
                    .chain(req.images.iter())
                {
                    let value = item.toDataOrUrl("image")?;
                    if !flowImagePattern.is_match(&value) {
                        return Err(
                            "Flow 参考图片仅支持 HTTPS 地址或 PNG、JPEG、WebP 图片".into()
                        );
                    }
                    images.push(Value::String(value));
                }
                if let Some(d) = req.duration {
                    out.insert("seconds".into(), json!(d));
                }
                if !images.is_empty() {
                    out.insert("images".into(), Value::Array(images));
                }
                if let Some(ratio) = &req.ratio {
                    out.insert("aspect_ratio".into(), json!(ratio));
                }
            }
            AdapterKind::Botcf => {
                let content = videoContentItems(req)?;
                if let Some(d) = req.duration {
                    out.insert("seconds".into(), json!(d));
                }
                if let Some(res) = &req.resolution {
                    out.insert("resolution".into(), json!(res));
                }
                if !content.is_empty() {
                    out.insert("content".into(), Value::Array(content));
                }
                if let Some(ratio) = &req.ratio {
                    out.insert("ratio".into(), json!(ratio));
                }
                if let Some(audio) = req.generateAudio {
                    out.insert("generate_audio".into(), json!(audio));
                }
            }
            AdapterKind::Video03 => {
                let mut images = Vec::with_capacity(req.images.len());
                for item in &req.images {
                    images.push(Value::String(item.toDataOrUrl("image")?));
                }
                if let Some(d) = req.duration {
                    out.insert("seconds".into(), json!(d));
                }
                if let Some(res) = &req.resolution {
                    out.insert("resolution".into(), json!(res));
                }
                if !images.is_empty() {
                    out.insert("images".into(), Value::Array(images));
                }
                if let Some(ratio) = &req.ratio {
                    out.insert("aspect_ratio".into(), json!(ratio));
                }
                if let Some(audio) = req.generateAudio {
                    out.insert("enable_audio".into(), json!(audio));
                }
            }
        }
        Ok(Value::Object(out))
    }
}
